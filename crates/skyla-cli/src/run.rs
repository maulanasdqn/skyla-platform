use crate::KvCache;
use anyhow::{ensure, Result};
use clap::Args;
use skyla_engine::{Engine, Speculative};
use skyla_gguf::Gguf;
use skyla_ref::{argmax, softmax, Model};
use std::path::PathBuf;
use std::time::Instant;

#[derive(Args)]
pub struct RunArgs {
    model: PathBuf,
    #[arg(
        long,
        value_delimiter = ',',
        required = true,
        help = "Prompt as comma-separated token ids"
    )]
    tokens: Vec<u32>,
    #[arg(short, default_value_t = 32, help = "Tokens to generate")]
    n: usize,
    #[arg(long, default_value_t = 2048, help = "Maximum context length (KV cache size)")]
    ctx: usize,
    #[arg(long, value_enum, default_value_t = KvCache::V8, help = "KV cache precision (v8: f16 keys, q8 values)")]
    kv: KvCache,
    #[arg(long, help = "Run the CPU reference in lockstep and compare logits every step")]
    check: bool,
    #[arg(long, help = "Time every stage of the last decode step with GPU timestamps")]
    profile: bool,
    #[arg(
        long,
        help = "Run the prompt once before timing, as llama-bench and mlx_lm.benchmark do"
    )]
    warmup: bool,
    #[arg(long, help = "A small model with the same vocabulary, for speculative decoding")]
    draft: Option<PathBuf>,
    #[arg(long, default_value_t = 4, help = "Draft tokens for each verify step")]
    draft_tokens: usize,
}

pub fn run(args: RunArgs) -> Result<()> {
    let (prompt, n) = (args.tokens.as_slice(), args.n);
    let g = Gguf::open(&args.model)?;
    let t = Instant::now();
    let mut engine = Engine::new(&g, args.ctx, args.kv.precision(), args.profile)?;
    println!(
        "{} | {} MiB of packed weights in {} buffers | loaded in {:.2?}",
        engine.device_name(),
        engine.weight_bytes() >> 20,
        engine.weight_buffers(),
        t.elapsed()
    );
    if args.warmup {
        engine.prefill(prompt)?;
        engine.reset();
    }
    if let Some(path) = &args.draft {
        ensure!(!args.check, "--check does not support --draft");
        let dg = Gguf::open(path)?;
        let mut draft = Engine::new(&dg, args.ctx, args.kv.precision(), false)?;
        let mut spec = Speculative::new(&mut engine, &mut draft, args.draft_tokens)?;
        if args.warmup {
            spec.prefill(prompt)?;
            spec.step()?;
        }
        return speculate(&mut spec, prompt, n);
    }
    match args.check {
        true => compare(&g, &mut engine, prompt, n)?,
        false => generate(&mut engine, prompt, n)?,
    }
    if args.profile {
        print_profile(&engine, true)?;
        print_profile(&engine, false)?;
    }
    Ok(())
}

fn print_profile(engine: &Engine, prefill: bool) -> Result<()> {
    let marks = engine.last_step_profile(prefill)?;
    let total: f64 = marks.iter().map(|m| m.1).sum();
    let mut by_label: Vec<(&str, f64, usize)> = Vec::new();
    for (label, ns) in marks {
        match by_label.iter_mut().find(|e| e.0 == label) {
            Some(e) => {
                e.1 += ns;
                e.2 += 1;
            }
            None => by_label.push((label, ns, 1)),
        }
    }
    by_label.sort_by(|a, b| b.1.total_cmp(&a.1));
    let what = if prefill { "prefill batch" } else { "decode step" };
    println!("\nlast {what} on the GPU: {:.2} ms", total / 1e6);
    for (label, ns, count) in by_label {
        let pct = 100.0 * ns / total;
        println!("  {label:<16} {:>8.3} ms  {pct:>5.1}%  x{count}", ns / 1e6);
    }
    Ok(())
}

fn generate(engine: &mut Engine, prompt: &[u32], n: usize) -> Result<()> {
    let t = Instant::now();
    let mut next = argmax(engine.prefill(prompt)?);
    let prefill = t.elapsed();

    let t = Instant::now();
    let mut out = vec![next.to_string()];
    for _ in 1..n {
        next = argmax(engine.step(next)?);
        out.push(next.to_string());
    }
    let decode = t.elapsed();
    println!("generated: {}", out.join(","));
    println!(
        "prefill {} tok in {:.2?} ({:.1} tok/s) | decode {} tok at {:.2} tok/s",
        prompt.len(),
        prefill,
        prompt.len() as f64 / prefill.as_secs_f64(),
        n - 1,
        (n - 1) as f64 / decode.as_secs_f64()
    );
    Ok(())
}

fn speculate(spec: &mut Speculative, prompt: &[u32], n: usize) -> Result<()> {
    let t = Instant::now();
    let mut out = vec![spec.prefill(prompt)?];
    let prefill = t.elapsed();
    spec.proposed = 0;
    spec.accepted = 0;

    let t = Instant::now();
    let mut steps = 0;
    while out.len() < n {
        out.extend(spec.step()?);
        steps += 1;
    }
    let decode = t.elapsed();
    let made = out.len() - 1;
    out.truncate(n);
    let list: Vec<String> = out.iter().map(u32::to_string).collect();
    println!("generated: {}", list.join(","));
    println!(
        "prefill {} tok in {:.2?} ({:.1} tok/s) | decode {made} tok at {:.2} tok/s",
        prompt.len(),
        prefill,
        prompt.len() as f64 / prefill.as_secs_f64(),
        made as f64 / decode.as_secs_f64()
    );
    println!(
        "speculative: {steps} verify steps, {} of {} draft tokens accepted ({:.0}%)",
        spec.accepted,
        spec.proposed,
        100.0 * spec.accepted as f64 / spec.proposed.max(1) as f64
    );
    Ok(())
}

fn report(i: usize, gpu: &[f32], cpu: &[f32], worst: &mut f32, disagreements: &mut usize) -> u32 {
    let diff = gpu.iter().zip(cpu).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    *worst = worst.max(diff);
    let (g_top, c_top) = (argmax(gpu), argmax(cpu));
    let mut p = cpu.to_vec();
    softmax(&mut p);
    let mark = match g_top == c_top {
        true => "ok",
        false => {
            *disagreements += 1;
            "DIFF"
        }
    };
    println!(
        "pos {i:>3}  gpu {g_top:>6}  cpu {c_top:>6} (p={:.4} vs {:.4})  max|dlogit| {diff:.4}  {mark}",
        p[c_top as usize], p[g_top as usize]
    );
    g_top
}

fn compare(g: &Gguf, engine: &mut Engine, prompt: &[u32], n: usize) -> Result<()> {
    let mut reference = Model::load(g)?;
    let mut worst = 0.0f32;
    let mut disagreements = 0;

    let gpu = engine.prefill(prompt)?.to_vec();
    let mut cpu = Vec::new();
    for &tok in prompt {
        cpu = reference.forward(tok);
    }
    let mut next = report(prompt.len() - 1, &gpu, &cpu, &mut worst, &mut disagreements);

    for i in 1..n {
        let gpu = engine.step(next)?.to_vec();
        let cpu = reference.forward(next);
        next = report(prompt.len() - 1 + i, &gpu, &cpu, &mut worst, &mut disagreements);
    }
    println!(
        "worst |dlogit| {worst:.4}, {disagreements} top-1 disagreements over {n} steps (prompt via batched prefill)"
    );
    Ok(())
}
