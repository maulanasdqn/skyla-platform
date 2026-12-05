use skyla_types::Settings;
use std::collections::VecDeque;

const REPEAT_WINDOW: usize = 64;
const REPEAT_PENALTY: f32 = 1.1;

pub struct Sampler {
    temp: f32,
    top_k: usize,
    top_p: f32,
    penalty: f32,
    state: u64,
    recent: VecDeque<u32>,
}

impl Sampler {
    pub fn new(temp: f32, top_k: usize, top_p: f32, seed: u64) -> Self {
        Self {
            temp,
            top_k: top_k.max(1),
            top_p,
            penalty: REPEAT_PENALTY,
            state: seed | 1,
            recent: VecDeque::with_capacity(REPEAT_WINDOW),
        }
    }

    pub fn without_penalty(mut self) -> Self {
        self.penalty = 1.0;
        self
    }

    pub fn from_settings(s: &Settings, seed: u64) -> Self {
        Self::new(s.temperature, s.top_k, s.top_p, seed)
    }

    fn uniform(&mut self) -> f32 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        let bits = self.state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 40;
        bits as f32 / (1u64 << 24) as f32
    }

    pub fn sample(&mut self, logits: &[f32]) -> u32 {
        if self.temp <= 0.0 {
            return skyla_ref::argmax(logits);
        }
        let token = self.pick(logits);
        if self.recent.len() == REPEAT_WINDOW {
            self.recent.pop_front();
        }
        self.recent.push_back(token);
        token
    }

    /// The `top_k` tokens with the highest penalized logits, best first. The
    /// penalty only lowers a logit, so these are among the top
    /// `top_k + recent` raw logits, and only that many are kept in one pass.
    fn candidates(&self, logits: &[f32]) -> Vec<(u32, f32)> {
        let mut seen: Vec<u32> = self.recent.iter().copied().collect();
        seen.sort_unstable();
        seen.dedup();
        let k = self.top_k.min(logits.len());
        let want = (k + seen.len()).min(logits.len());
        let by_logit = |a: &(u32, f32), b: &(u32, f32)| b.1.total_cmp(&a.1);
        let mut cand: Vec<(u32, f32)> = Vec::with_capacity(2 * want);
        let mut floor = f32::NEG_INFINITY;
        // Most blocks of 16 hold nothing above the floor; their maximum
        // vectorizes, so they are skipped without a branch per logit.
        let (blocks, _) = logits.as_chunks::<16>();
        for (b, block) in blocks.iter().enumerate() {
            if cand.len() >= want && block.iter().fold(f32::NEG_INFINITY, |m, &l| m.max(l)) <= floor {
                continue;
            }
            for (j, &l) in block.iter().enumerate() {
                if l > floor || cand.len() < want {
                    cand.push(((b * 16 + j) as u32, l));
                    if cand.len() == 2 * want {
                        cand.select_nth_unstable_by(want - 1, by_logit);
                        cand.truncate(want);
                        floor = cand[want - 1].1;
                    }
                }
            }
        }
        for (i, &l) in logits.iter().enumerate().skip(blocks.len() * 16) {
            if l > floor || cand.len() < want {
                cand.push((i as u32, l));
            }
        }
        for (t, l) in &mut cand {
            if seen.binary_search(t).is_ok() {
                *l = if *l > 0.0 { *l / self.penalty } else { *l * self.penalty };
            }
        }
        cand.sort_by(by_logit);
        cand.truncate(k);
        cand
    }

    fn pick(&mut self, logits: &[f32]) -> u32 {
        let cand = self.candidates(logits);

        let max = cand[0].1;
        let mut probs: Vec<f32> = cand.iter().map(|c| ((c.1 - max) / self.temp).exp()).collect();
        let sum: f32 = probs.iter().sum();
        probs.iter_mut().for_each(|p| *p /= sum);

        let mut kept = 0.0;
        let mut cut = probs.len();
        for (i, p) in probs.iter().enumerate() {
            kept += p;
            if kept >= self.top_p {
                cut = i + 1;
                break;
            }
        }

        let mut r = self.uniform() * probs[..cut].iter().sum::<f32>();
        for (c, p) in cand.iter().zip(&probs[..cut]) {
            r -= p;
            if r <= 0.0 {
                return c.0;
            }
        }
        cand[cut - 1].0
    }
}

pub fn seed_from_clock() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The penalized logits of the best `top_k` tokens by a full sort.
    fn reference(s: &Sampler, logits: &[f32]) -> Vec<f32> {
        let mut cand = logits.to_vec();
        let mut seen: Vec<u32> = s.recent.iter().copied().collect();
        seen.sort_unstable();
        seen.dedup();
        for t in seen {
            let l = &mut cand[t as usize];
            *l = if *l > 0.0 { *l / s.penalty } else { *l * s.penalty };
        }
        cand.sort_by(|a, b| b.total_cmp(a));
        cand.truncate(s.top_k.min(cand.len()));
        cand
    }

    #[test]
    fn candidates_match_a_full_sort() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for round in 0..200 {
            let n = 50 + (rand() % 3000) as usize;
            let logits: Vec<f32> = (0..n).map(|_| (rand() % 1_000_003) as f32 / 50_000.0 - 10.0).collect();
            let mut s = Sampler::new(0.8, 1 + (rand() % 64) as usize, 0.9, 1);
            for _ in 0..(round % REPEAT_WINDOW) {
                s.recent.push_back((rand() % n as u64) as u32);
            }
            let got: Vec<f32> = s.candidates(&logits).iter().map(|c| c.1).collect();
            assert_eq!(got, reference(&s, &logits), "round {round}");
        }
    }
}
