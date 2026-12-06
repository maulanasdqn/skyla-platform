use anyhow::Result;
use skyla_metal::{Buffer, Context};
use std::hint::black_box;
use std::time::Instant;

const WG_SIZES: [u32; 3] = [64, 128, 256];
const GROUP_COUNTS: [u32; 5] = [64, 256, 1024, 4096, 16384];

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

pub fn bandwidth(size: u64, reps: u32) -> Result<()> {
    let ctx = Context::new()?;
    println!("device: {}\n", ctx.device_name());
    gpu(&ctx, size, reps)?;
    println!();
    cpu(size, reps);
    Ok(())
}

fn gpu(ctx: &Context, size: u64, reps: u32) -> Result<()> {
    let bytes = size.min(ctx.max_buffer()) & !0xffff;
    let src = ctx.alloc_host(bytes)?;
    let dst = ctx.alloc_host((WG_SIZES[2] * GROUP_COUNTS[4]) as u64 * 4)?;
    println!("GPU streaming read, {} MiB per pass", bytes >> 20);
    println!("  {:>9}  {:>6} {:>7}", "GB/s", "wg", "groups");
    let mut best = (0.0f64, 0u32, 0u32);
    for &wg in &WG_SIZES {
        for &groups in &GROUP_COUNTS {
            let ns = time_read(ctx, &src, &dst, wg, groups, reps)?;
            let gbs = bytes as f64 / ns;
            println!("  {gbs:>9.2}  {wg:>6} {groups:>7}");
            if gbs > best.0 {
                best = (gbs, wg, groups);
            }
        }
    }
    println!("best {:.2} GB/s with {} threads x {} groups", best.0, best.1, best.2);
    Ok(())
}

fn time_read(ctx: &Context, src: &Buffer, dst: &Buffer, wg: u32, groups: u32, reps: u32) -> Result<f64> {
    let pipeline = ctx.create_pipeline("bandwidth", &[wg])?;
    pipeline.bind_buffers(&[src, dst]);
    let push = [(src.size / 16) as u32];
    let recording = ctx.record(true, |r| {
        r.dispatch(&pipeline, [groups, 1, 1], &push);
        r.mark("read");
    })?;
    ctx.replay(&recording)?;
    let mut times = Vec::new();
    for _ in 0..reps {
        ctx.replay(&recording)?;
        times.push(ctx.marks(&recording)?[0].1);
    }
    Ok(median(times))
}

fn cpu(size: u64, reps: u32) {
    let words = (size / 8) as usize;
    let data: Vec<u64> = (0..words as u64).collect();
    let max_threads = std::thread::available_parallelism().map_or(8, |n| n.get());

    println!("CPU streaming read, {} MiB per pass", size >> 20);
    let mut threads = 1;
    while threads <= max_threads {
        let chunk = words.div_ceil(threads);
        let times: Vec<f64> = (0..reps)
            .map(|_| {
                let t = Instant::now();
                std::thread::scope(|s| {
                    for part in data.chunks(chunk) {
                        s.spawn(move || {
                            let mut acc = [0u64; 8];
                            for w in part.as_chunks::<8>().0 {
                                for i in 0..8 {
                                    acc[i] ^= w[i];
                                }
                            }
                            black_box(acc);
                        });
                    }
                });
                t.elapsed().as_nanos() as f64
            })
            .collect();
        println!("  {threads:>2} threads  {:>7.2} GB/s", size as f64 / median(times));
        threads *= 2;
    }
}
