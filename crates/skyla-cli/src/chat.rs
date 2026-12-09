use anyhow::Result;
use skyla_chat::{Sampler, Session};
use skyla_engine::KvPrecision;
use skyla_gguf::Gguf;
use skyla_tok::Tokenizer;
use std::path::Path;

pub struct Options {
    pub ctx: usize,
    pub kv: KvPrecision,
    pub max_tokens: usize,
    pub system: Option<String>,
    pub sampler: Sampler,
}

pub fn run(path: &Path, mut opts: Options) -> Result<()> {
    let g = Gguf::open(path)?;
    let tok = Tokenizer::from_gguf(&g)?;
    let mut session = Session::new(&g, &tok, opts.ctx, opts.kv)?;
    skyla_chat::repl(&mut session, &mut opts.sampler, opts.max_tokens, opts.system.as_deref())
}
