use super::super::rng::Xoroshiro;

#[derive(Debug, Clone)]
pub struct FeatureRandom {
    source: Xoroshiro,
    spare_gaussian: Option<f64>,
}

impl FeatureRandom {
    pub fn from_seed(seed: u64) -> Self {
        Self {
            source: Xoroshiro::from_seed(seed),
            spare_gaussian: None,
        }
    }

    pub fn for_feature(population_seed: u64, step: usize, index: usize) -> Self {
        Self::from_seed(
            population_seed
                .wrapping_add(index as u64)
                .wrapping_add(10_000 * step as u64),
        )
    }

    fn bits(&mut self, count: u32) -> u32 {
        (self.source.next_long() >> (64 - count)) as u32
    }

    pub fn next_long(&mut self) -> i64 {
        let high = self.bits(32) as i32;
        let low = self.bits(32) as i32;
        (i64::from(high) << 32).wrapping_add(i64::from(low))
    }

    pub fn next_int(&mut self, bound: i32) -> i32 {
        let bound = bound.max(1);
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.bits(31))) >> 31) as i32;
        }
        loop {
            let bits = self.bits(31) as i32;
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }

    pub fn between(&mut self, low: i32, high: i32) -> i32 {
        low + self.next_int(high - low + 1)
    }

    pub fn next_bool(&mut self) -> bool {
        self.bits(1) != 0
    }

    pub fn next_float(&mut self) -> f32 {
        self.bits(24) as f32 * 5.960_464_5E-8_f32
    }

    pub fn next_double(&mut self) -> f64 {
        let high = u64::from(self.bits(26)) << 27;
        (high + u64::from(self.bits(27))) as f64 * 1.110_223_024_625_156_5E-16
    }

    pub fn next_gaussian(&mut self) -> f64 {
        if let Some(value) = self.spare_gaussian.take() {
            return value;
        }
        loop {
            let a = 2.0 * self.next_double() - 1.0;
            let b = 2.0 * self.next_double() - 1.0;
            let s = a * a + b * b;
            if s < 1.0 && s != 0.0 {
                let scale = (-2.0 * s.ln() / s).sqrt();
                self.spare_gaussian = Some(b * scale);
                return a * scale;
            }
        }
    }
}

pub fn population_seed(world_seed: i64, block_x: i32, block_z: i32) -> u64 {
    let mut random = FeatureRandom::from_seed(world_seed as u64);
    let a = random.next_long() | 1;
    let b = random.next_long() | 1;
    let mixed = i64::from(block_x)
        .wrapping_mul(a)
        .wrapping_add(i64::from(block_z).wrapping_mul(b));
    (mixed ^ world_seed) as u64
}

pub struct PatchNoise {
    permutation: [u8; 256],
}

const PATCH_NOISE_SEED: u64 = 2345;
const LCG_MULTIPLIER: u64 = 0x5_DEEC_E66D;
const LCG_MASK: u64 = (1 << 48) - 1;
const GRADIENTS: [(f64, f64); 12] = [
    (1.0, 1.0),
    (-1.0, 1.0),
    (1.0, -1.0),
    (-1.0, -1.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.0, 1.0),
    (0.0, -1.0),
];

impl Default for PatchNoise {
    fn default() -> Self {
        Self::from_seed(PATCH_NOISE_SEED)
    }
}

impl PatchNoise {
    pub fn from_seed(seed: u64) -> Self {
        let mut state = (seed ^ LCG_MULTIPLIER) & LCG_MASK;
        let mut bits31 = || {
            state = state.wrapping_mul(LCG_MULTIPLIER).wrapping_add(11) & LCG_MASK;
            (state >> 17) as i32
        };
        for _ in 0..6 {
            bits31();
        }
        let mut permutation = [0u8; 256];
        for (i, slot) in permutation.iter_mut().enumerate() {
            *slot = i as u8;
        }
        for i in 0..256usize {
            let bound = 256 - i as i32;
            let pick = if bound & (bound - 1) == 0 {
                ((i64::from(bound) * i64::from(bits31())) >> 31) as i32
            } else {
                loop {
                    let bits = bits31();
                    let value = bits % bound;
                    if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                        break value;
                    }
                }
            };
            permutation.swap(i, i + pick as usize);
        }
        Self { permutation }
    }

    fn hash(&self, index: i32) -> i32 {
        i32::from(self.permutation[(index & 255) as usize])
    }

    pub fn sample(&self, x: f64, z: f64) -> f64 {
        let root = 3.0f64.sqrt();
        let skew = 0.5 * (root - 1.0);
        let unskew = (3.0 - root) / 6.0;
        let shift = (x + z) * skew;
        let cell_x = (x + shift).floor() as i32;
        let cell_z = (z + shift).floor() as i32;
        let back = f64::from(cell_x + cell_z) * unskew;
        let x0 = x - (f64::from(cell_x) - back);
        let z0 = z - (f64::from(cell_z) - back);
        let (step_x, step_z) = if x0 > z0 { (1, 0) } else { (0, 1) };
        let corners = [
            (x0, z0, 0, 0),
            (
                x0 - f64::from(step_x) + unskew,
                z0 - f64::from(step_z) + unskew,
                step_x,
                step_z,
            ),
            (x0 - 1.0 + 2.0 * unskew, z0 - 1.0 + 2.0 * unskew, 1, 1),
        ];
        let mut total = 0.0;
        for (dx, dz, ox, oz) in corners {
            let falloff = 0.5 - dx * dx - dz * dz;
            if falloff < 0.0 {
                continue;
            }
            let gradient = self.hash(cell_x + ox + self.hash(cell_z + oz)) % 12;
            let (gx, gz) = GRADIENTS[gradient as usize];
            let falloff = falloff * falloff;
            total += falloff * falloff * (gx * dx + gz * dz);
        }
        70.0 * total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_draws_stay_in_range() {
        let mut random = FeatureRandom::from_seed(5);
        for bound in [1, 2, 3, 16, 251, i32::MAX] {
            for _ in 0..200 {
                assert!((0..bound).contains(&random.next_int(bound)));
            }
        }
        for _ in 0..200 {
            assert!((0.0..1.0).contains(&random.next_double()));
            assert!((0.0..1.0).contains(&random.next_float()));
        }
    }

    #[test]
    fn population_seed_of_the_origin_is_the_world_seed() {
        assert_eq!(population_seed(42, 0, 0), 42);
        assert_ne!(population_seed(42, 16, 0), population_seed(42, 0, 16));
    }

    #[test]
    fn patch_noise_uses_every_permutation_entry_once() {
        let noise = PatchNoise::default();
        let mut seen = noise.permutation;
        seen.sort_unstable();
        assert!(seen.iter().enumerate().all(|(i, &v)| i == usize::from(v)));
        assert!(noise.sample(3.7, -12.4).abs() <= 1.0);
    }
}
