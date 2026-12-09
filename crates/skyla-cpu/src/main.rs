use anyhow::Result;
use clap::{Parser, Subcommand};
use skyla_chat::{seed_from_clock, Cpu, Sampler, Session};
use skyla_gguf::Gguf;
use skyla_tok::Tokenizer;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "skyla-cpu", version, about = "LLM chat on the CPU")]
struct Cli {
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
}

fn main() -> Result<()> {
    match Cli::parse().command {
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
    }
}
