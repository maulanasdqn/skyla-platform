use anyhow::Result;
use clap::{Parser, Subcommand};
use skyla_chat::{seed_from_clock, Backend, Cpu, Sampler, Session};
use skyla_gguf::Gguf;
use skyla_ref::argmax;
use skyla_tok::Tokenizer;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Parser)]
#[command(name = "skyla-cpu", version, about = "LLM chat on the CPU")]
struct Cli {
    #[arg(long, global = true, help = "Worker threads (default: one for each core)")]
    threads: Option<usize>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Chat with the model, streaming tokens from the CPU forward pass")]
    Chat {
        model: PathBuf,
        #[arg(long, default_value_t = 4096, help = "Context length")]
        ctx: usize,
        #[arg(long, default_value_t = 1024, help = "Maximum tokens per reply, thinking included")]
        max_tokens: usize,
        #[arg(long, default_value_t = 0.6, help = "Sampling temperature; 0 is greedy")]
        temp: f32,
        #[arg(long, default_value_t = 40)]
        top_k: usize,
        #[arg(long, default_value_t = 0.95)]
        top_p: f32,
        #[arg(long, help = "Random seed (default: current time)")]
        seed: Option<u64>,
        #[arg(long, help = "System prompt")]
        system: Option<String>,
    },
    #[command(about = "Measure the prompt and generation speeds")]
    Bench {
        model: PathBuf,
        #[arg(long, default_value_t = 128, help = "Prompt tokens")]
        prompt: usize,
        #[arg(short, default_value_t = 64, help = "Tokens to generate")]
        n: usize,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Some(threads) = cli.threads {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build_global()?;
    }
    match cli.command {
        Command::Chat {
            model,
            ctx,
            max_tokens,
            temp,
            top_k,
            top_p,
            seed,
            system,
        } => {
            let g = Gguf::open(&model)?;
            let tok = Tokenizer::from_gguf(&g)?;
            let mut session = Session::with_backend(&g, &tok, Box::new(Cpu::new(&g)?), ctx);
            let mut sampler = Sampler::new(temp, top_k, top_p, seed.unwrap_or_else(seed_from_clock));
            skyla_chat::repl(&mut session, &mut sampler, max_tokens, system.as_deref())
        }
        Command::Bench { model, prompt, n } => bench(&model, prompt, n),
    }
}

fn bench(path: &Path, prompt: usize, n: usize) -> Result<()> {
    let g = Gguf::open(path)?;
    let mut cpu = Cpu::new(&g)?;
    println!("{} | {}", g.meta_str("general.name").unwrap_or("model"), cpu.device());
    let ids: Vec<u32> = (0..prompt.max(1) as u32).map(|i| 1000 + i * 37 % 20000).collect();
    cpu.prefill(&ids[..ids.len().min(8)])?;
    cpu.reset();

    let t = Instant::now();
    let mut next = argmax(cpu.prefill(&ids)?);
    let prefill = t.elapsed().as_secs_f64();
    let t = Instant::now();
    for _ in 0..n {
        next = argmax(cpu.step(next)?);
    }
    let decode = t.elapsed().as_secs_f64();
    println!(
        "prompt {} tok in {prefill:.2}s ({:.1} tok/s) | generation {n} tok at {:.2} tok/s",
        ids.len(),
        ids.len() as f64 / prefill,
        n as f64 / decode
    );
    Ok(())
}
