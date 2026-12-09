use anyhow::Result;

#[cfg(any(target_os = "linux", target_os = "android"))]
fn max_freq(cpu: usize) -> Option<u64> {
    let path = format!("/sys/devices/system/cpu/cpu{cpu}/cpufreq/cpuinfo_max_freq");
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn fast() -> Vec<usize> {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    let freqs: Vec<(usize, u64)> = (0..n).filter_map(|c| max_freq(c).map(|f| (c, f))).collect();
    let top = freqs.iter().map(|f| f.1).max().unwrap_or(0);
    freqs.iter().filter(|f| f.1 == top).map(|f| f.0).collect()
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn fast() -> Vec<usize> {
    Vec::new()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn pin(cpus: &[usize]) {
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for &cpu in cpus {
            libc::CPU_SET(cpu, &mut set);
        }
        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn pin(_: &[usize]) {}

pub fn pool(threads: Option<usize>) -> Result<()> {
    let fast = fast();
    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mixed = !fast.is_empty() && fast.len() < all;
    let threads = threads.unwrap_or(if mixed { fast.len() } else { all });
    let mut builder = rayon::ThreadPoolBuilder::new().num_threads(threads);
    if mixed {
        pin(&fast);
    }
    if mixed && threads <= fast.len() {
        builder = builder.start_handler(move |i| pin(&fast[i % fast.len()..][..1]));
    } else if mixed {
        builder = builder.start_handler(move |_| pin(&(0..all).collect::<Vec<_>>()));
    }
    builder.build_global()?;
    Ok(())
}
