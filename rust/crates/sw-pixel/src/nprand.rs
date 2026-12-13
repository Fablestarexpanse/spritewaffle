//! numpy's `np.random.default_rng(seed)`, as far as the palette fit uses it: the seed spread by
//! `SeedSequence`, the PCG64 generator (XSL-RR output), `random()`, `choice(n, p=...)` and
//! `integers(n)`. The palette is fitted with a seeded k-means, so the same seed must draw the same
//! numbers as numpy or the palette comes out different.

const XSHIFT: u32 = 16;
const INIT_A: u32 = 0x43b0_d7e5;
const MULT_A: u32 = 0x931e_8875;
const INIT_B: u32 = 0x8b51_f9dd;
const MULT_B: u32 = 0x58f3_8ded;
const MIX_MULT_L: u32 = 0xca01_f9dd;
const MIX_MULT_R: u32 = 0x4973_f715;
const PCG_MULT: u128 = (2549297995355413924u128 << 64) + 4865540595714422341u128;

/// `SeedSequence(seed).generate_state(4, uint64)`, for a seed below 2^32.
fn seed_words(seed: u32) -> [u64; 4] {
    let mut hash_const = INIT_A;
    let mut hash = |value: u32| -> u32 {
        let mut v = value ^ hash_const;
        hash_const = hash_const.wrapping_mul(MULT_A);
        v = v.wrapping_mul(hash_const);
        v ^ (v >> XSHIFT)
    };
    let mix = |x: u32, y: u32| -> u32 {
        let r = MIX_MULT_L.wrapping_mul(x).wrapping_sub(MIX_MULT_R.wrapping_mul(y));
        r ^ (r >> XSHIFT)
    };
    let entropy = [seed];
    let mut pool = [0u32; 4];
    for (i, word) in pool.iter_mut().enumerate() {
        *word = hash(entropy.get(i).copied().unwrap_or(0));
    }
    for src in 0..4 {
        for dst in 0..4 {
            if src != dst {
                let h = hash(pool[src]);
                pool[dst] = mix(pool[dst], h);
            }
        }
    }
    let mut hash_const = INIT_B;
    let mut state = [0u32; 8];
    for (i, word) in state.iter_mut().enumerate() {
        let mut v = pool[i % 4] ^ hash_const;
        hash_const = hash_const.wrapping_mul(MULT_B);
        v = v.wrapping_mul(hash_const);
        *word = v ^ (v >> XSHIFT);
    }
    // the uint32 words read as uint64, little end first
    std::array::from_fn(|i| state[2 * i] as u64 | (state[2 * i + 1] as u64) << 32)
}

/// numpy's `Generator(PCG64(seed))`.
pub struct Rng {
    state: u128,
    inc: u128,
    /// The second half of a 64-bit draw, kept for the next 32-bit one.
    spare: Option<u32>,
}

impl Rng {
    pub fn new(seed: u32) -> Rng {
        let w = seed_words(seed);
        let (init, seq) = ((w[0] as u128) << 64 | w[1] as u128, (w[2] as u128) << 64 | w[3] as u128);
        let mut rng = Rng { state: 0, inc: seq << 1 | 1, spare: None };
        rng.step();
        rng.state = rng.state.wrapping_add(init);
        rng.step();
        rng
    }

    fn step(&mut self) {
        self.state = self.state.wrapping_mul(PCG_MULT).wrapping_add(self.inc);
    }

    pub fn next_u64(&mut self) -> u64 {
        self.step();
        let s = self.state;
        ((s >> 64) as u64 ^ s as u64).rotate_right((s >> 122) as u32)
    }

    fn next_u32(&mut self) -> u32 {
        if let Some(v) = self.spare.take() {
            return v;
        }
        let v = self.next_u64();
        self.spare = Some((v >> 32) as u32);
        v as u32
    }

    /// `rng.random()`: a double in [0, 1).
    pub fn random(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / 9007199254740992.0)
    }

    /// `rng.choice(len(p), p=p)`: the first index whose running total of `p` (scaled so the last is 1)
    /// is above a uniform draw.
    pub fn choice(&mut self, p: &[f64]) -> usize {
        let mut cdf = Vec::with_capacity(p.len());
        let mut total = 0.0;
        for v in p {
            total += v;
            cdf.push(total);
        }
        let last = *cdf.last().expect("choice from nothing");
        for v in cdf.iter_mut() {
            *v /= last;
        }
        let u = self.random();
        cdf.partition_point(|&c| c <= u)
    }

    /// `rng.choice(len(p), n, p=p)`: as `choice` n times, the running totals made once.
    pub fn choice_n(&mut self, p: &[f64], n: usize) -> Vec<usize> {
        let mut cdf = Vec::with_capacity(p.len());
        let mut total = 0.0;
        for v in p {
            total += v;
            cdf.push(total);
        }
        let last = *cdf.last().expect("choice from nothing");
        for v in cdf.iter_mut() {
            *v /= last;
        }
        (0..n).map(|_| {
            let u = self.random();
            cdf.partition_point(|&c| c <= u)
        }).collect()
    }

    /// `rng.integers(n)` (int64): 0..n, Lemire's method on 32 bits as numpy does for n <= 2^32.
    pub fn integers(&mut self, n: u64) -> u64 {
        assert!(n >= 1, "integers(0)");
        let rng = n - 1;
        if rng == 0 {
            return 0;
        }
        assert!(rng < 0xFFFF_FFFF, "only ranges below 2^32 are ported");
        let excl = rng + 1;
        let mut m = self.next_u32() as u64 * excl;
        let mut leftover = m & 0xFFFF_FFFF;
        if leftover < excl {
            let threshold = (0xFFFF_FFFF - rng) % excl;
            while leftover < threshold {
                m = self.next_u32() as u64 * excl;
                leftover = m & 0xFFFF_FFFF;
            }
        }
        m >> 32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers printed by numpy 2.1 (`np.random.default_rng(s)`).
    #[test]
    fn draws_what_numpy_draws() {
        assert_eq!(Rng::new(0).random(), 0.6369616873214543);
        let mut r = Rng::new(0);
        let got: Vec<f64> = (0..3).map(|_| r.random()).collect();
        assert_eq!(got, [0.6369616873214543, 0.2697867137638703, 0.04097352393619469]);
        let r = Rng::new(123);
        assert_eq!((r.state, r.inc), (160078363690744033601390112987726904141, 17686443629577124697969402389330893883));
        // choice, then integers (32-bit draws keep the spare half), then random again, as numpy interleaves them
        let mut r = Rng::new(5);
        let p = [0.1, 0.0, 0.3, 0.6];
        assert_eq!((0..8).map(|_| r.choice(&p)).collect::<Vec<_>>(), [3, 3, 3, 2, 0, 2, 3, 0]);
        assert_eq!((0..6).map(|_| r.integers(7)).collect::<Vec<_>>(), [0, 0, 1, 6, 1, 4]);
        assert_eq!(r.random(), 0.23451020166982395);
        assert_eq!((0..3).map(|_| r.integers(1000003)).collect::<Vec<_>>(), [282238, 434948, 263238]);
    }
}
