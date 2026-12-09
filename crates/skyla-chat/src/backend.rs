use anyhow::Result;
use skyla_gguf::Gguf;
use skyla_ref::Model;

pub trait Backend {
    fn prefill(&mut self, tokens: &[u32]) -> Result<&[f32]>;
    fn step(&mut self, token: u32) -> Result<&[f32]>;
    fn reset(&mut self);
    fn pos(&self) -> usize;
    fn device(&self) -> String;
    fn kv_cache(&self) -> String;
}

#[cfg(target_vendor = "apple")]
impl Backend for skyla_engine::Engine<'_> {
    fn prefill(&mut self, tokens: &[u32]) -> Result<&[f32]> {
        skyla_engine::Engine::prefill(self, tokens)
    }

    fn step(&mut self, token: u32) -> Result<&[f32]> {
        skyla_engine::Engine::step(self, token)
    }

    fn reset(&mut self) {
        skyla_engine::Engine::reset(self)
    }

    fn pos(&self) -> usize {
        self.pos as usize
    }

    fn device(&self) -> String {
        self.device_name()
    }

    fn kv_cache(&self) -> String {
        String::new()
    }
}

const PREFILL_CHUNK: usize = 128;

pub struct Cpu<'g> {
    model: Model<'g>,
    logits: Vec<f32>,
}

impl<'g> Cpu<'g> {
    pub fn new(g: &'g Gguf) -> Result<Self> {
        Ok(Self {
            model: Model::load(g)?,
            logits: Vec::new(),
        })
    }
}

impl Backend for Cpu<'_> {
    fn prefill(&mut self, tokens: &[u32]) -> Result<&[f32]> {
        for chunk in tokens.chunks(PREFILL_CHUNK) {
            self.logits = self.model.prefill(chunk);
        }
        Ok(&self.logits)
    }

    fn step(&mut self, token: u32) -> Result<&[f32]> {
        self.logits = self.model.forward(token);
        Ok(&self.logits)
    }

    fn reset(&mut self) {
        self.model.reset();
    }

    fn pos(&self) -> usize {
        self.model.pos
    }

    fn device(&self) -> String {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        match skyla_riscv::available() {
            true => format!("CPU, {threads} threads, RISC-V vector kernels"),
            false => format!("CPU, {threads} threads"),
        }
    }

    fn kv_cache(&self) -> String {
        "F32".to_string()
    }
}
