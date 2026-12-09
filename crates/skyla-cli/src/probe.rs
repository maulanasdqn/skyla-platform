use anyhow::Result;
use skyla_metal::Context;

pub fn run() -> Result<()> {
    let ctx = Context::new()?;
    println!("device          {}", ctx.device_name());
    println!("simdgroup size  32");
    println!("tensor units    {}", ctx.has_tensor_units());
    println!("max allocation  {} MiB", ctx.max_allocation_size >> 20);
    println!("max buffer      {} MiB", ctx.max_buffer() >> 20);
    Ok(())
}
