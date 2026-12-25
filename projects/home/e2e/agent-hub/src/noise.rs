use rand::rngs::StdRng;
use rand::{RngExt as _, SeedableRng as _};

pub struct Noise(StdRng);

impl Noise {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(StdRng::seed_from_u64(seed))
    }

    pub fn below(&mut self, limit: usize) -> usize {
        self.0.random_range(0..limit)
    }

    pub fn bytes(&mut self, longest: usize) -> Vec<u8> {
        let length = self.0.random_range(0..=longest);
        (0..length).map(|_| self.0.random()).collect()
    }

    pub fn damaged(&mut self, original: &[u8]) -> Vec<u8> {
        let mut input = original.to_vec();
        for _ in 0..self.0.random_range(1..6) {
            let at = self.0.random_range(0..=input.len());
            match self.0.random_range(0..4) {
                0 => input.insert(at, self.0.random()),
                1 if at < input.len() => {
                    input.remove(at);
                }
                2 => input.truncate(at.max(1)),
                _ if at < input.len() => input[at] ^= self.0.random_range(1..=255_u8),
                _ => input.push(self.0.random()),
            }
        }
        input
    }

    pub fn input(&mut self, originals: &[Vec<u8>]) -> Vec<u8> {
        if self.0.random_bool(0.2) {
            return self.bytes(512);
        }
        let original = &originals[self.below(originals.len())];
        self.damaged(original)
    }
}
