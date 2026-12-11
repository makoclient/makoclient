//! Improved Perlin noise, octave stacks, the two-stack "normal" noise and the legacy blended noise.
//!
//! Sources: Ken Perlin, "Improving Noise" (2002) for the fade curve and the 12+4 gradient table;
//! cubiomes `noise.c` (MIT) for the permutation setup (`xPerlinInit`), the sample order
//! (`samplePerlin`, including the y smear arguments), octave setup from `firstOctave` and
//! `amplitudes` (`xOctaveInit`), and the two-stack noise (`xDoublePerlinInit`,
//! `sampleDoublePerlin`); cubiomes `biomenoise.c` (`sampleSurfaceNoise`) for the blended noise.

use super::rng::{Positional, Xoroshiro};

/// A random that can set up a permutation table.
pub trait PerlinRandom {
    fn next_double(&mut self) -> f64;
    fn next_int(&mut self, bound: u32) -> u32;
}

impl PerlinRandom for Xoroshiro {
    fn next_double(&mut self) -> f64 {
        Xoroshiro::next_double(self)
    }
    fn next_int(&mut self, bound: u32) -> u32 {
        Xoroshiro::next_int(self, bound)
    }
}

/// `java.util.Random` (Java SE API specification: 48-bit LCG, multiplier 0x5DEECE66D, addend 0xB).
#[derive(Debug, Clone, Copy)]
pub struct JavaRandom(u64);

impl JavaRandom {
    const MASK: u64 = (1 << 48) - 1;

    pub fn new(seed: i64) -> Self {
        Self((seed as u64 ^ 0x5_DEEC_E66D) & Self::MASK)
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = (self.0.wrapping_mul(0x5_DEEC_E66D).wrapping_add(0xB)) & Self::MASK;
        (self.0 >> (48 - bits)) as i64 as i32
    }
}

impl PerlinRandom for JavaRandom {
    fn next_double(&mut self) -> f64 {
        let hi = i64::from(self.next(26));
        let lo = i64::from(self.next(27));
        ((hi << 27) + lo) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    fn next_int(&mut self, bound: u32) -> u32 {
        let n = bound as i32;
        if n & n.wrapping_neg() == n {
            return ((i64::from(n) * i64::from(self.next(31))) >> 31) as u32;
        }
        loop {
            let bits = self.next(31);
            let val = bits % n;
            if bits.wrapping_sub(val).wrapping_add(n - 1) >= 0 {
                return val as u32;
            }
        }
    }
}

/// The coordinate wrap the reference keeps for precision (cubiomes `noise.h`, `maintainPrecision`,
/// commented formula). It is the identity for |x| below 2^24.
#[inline]
fn wrap(x: f64) -> f64 {
    const PERIOD: f64 = 33_554_432.0;
    x - (x / PERIOD + 0.5).floor() * PERIOD
}

#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

#[inline]
fn grad(hash: u8, a: f64, b: f64, c: f64) -> f64 {
    match hash & 15 {
        0 => a + b,
        1 => -a + b,
        2 => a - b,
        3 => -a - b,
        4 => a + c,
        5 => -a + c,
        6 => a - c,
        7 => -a - c,
        8 => b + c,
        9 => -b + c,
        10 => b - c,
        11 => -b - c,
        12 => a + b,
        13 => -b + c,
        14 => -a + b,
        _ => -b - c,
    }
}

/// One improved-noise octave.
#[derive(Clone)]
pub struct Perlin {
    perm: [u8; 257],
    a: f64,
    b: f64,
    c: f64,
}

impl Perlin {
    pub fn new(random: &mut impl PerlinRandom) -> Self {
        let a = random.next_double() * 256.0;
        let b = random.next_double() * 256.0;
        let c = random.next_double() * 256.0;
        let mut perm = [0u8; 257];
        for (i, p) in perm.iter_mut().enumerate().take(256) {
            *p = i as u8;
        }
        for i in 0..256u32 {
            let j = (random.next_int(256 - i) + i) as usize;
            perm.swap(i as usize, j);
        }
        perm[256] = perm[0];
        Self { perm, a, b, c }
    }

    /// Plain sample (no y smear).
    #[inline]
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        self.sample_smeared(x, y, z, 0.0, 0.0, 0.0)
    }

    /// cubiomes `samplePerlin`. With `y_amp != 0` the y used for the gradients is snapped down by
    /// a multiple of `y_amp` (the "smear"), while the fade curve still uses the unsnapped y.
    /// `y_min_steps` is `floor(y_min / y_amp)` worked out exactly by the caller: the oracle
    /// (stage P_3DRAW, run 48787430822) shows vanilla gets the exact whole number there, where
    /// dividing the two rounded products can land just below it.
    pub fn sample_smeared(
        &self,
        x: f64,
        y: f64,
        z: f64,
        y_amp: f64,
        y_min: f64,
        y_min_steps: f64,
    ) -> f64 {
        let x = x + self.a;
        let y = y + self.b;
        let z = z + self.c;
        let xf = x.floor();
        let yf = y.floor();
        let zf = z.floor();
        let d1 = x - xf;
        let mut d2 = y - yf;
        let d3 = z - zf;
        let h1 = (xf as i32) as u8;
        let h2 = (yf as i32) as u8;
        let h3 = (zf as i32) as u8;
        let t1 = fade(d1);
        let t2 = fade(d2);
        let t3 = fade(d3);
        if y_amp != 0.0 {
            let steps = if y_min < d2 {
                y_min_steps
            } else {
                (d2 / y_amp).floor()
            };
            d2 -= steps * y_amp;
        }
        let p = &self.perm;
        let a1 = p[h1 as usize].wrapping_add(h2);
        let b1 = p[h1 as usize + 1].wrapping_add(h2);
        let a2 = p[a1 as usize].wrapping_add(h3);
        let b2 = p[b1 as usize].wrapping_add(h3);
        let a3 = p[a1 as usize + 1].wrapping_add(h3);
        let b3 = p[b1 as usize + 1].wrapping_add(h3);
        let l1 = grad(p[a2 as usize], d1, d2, d3);
        let l2 = grad(p[b2 as usize], d1 - 1.0, d2, d3);
        let l3 = grad(p[a3 as usize], d1, d2 - 1.0, d3);
        let l4 = grad(p[b3 as usize], d1 - 1.0, d2 - 1.0, d3);
        let l5 = grad(p[a2 as usize + 1], d1, d2, d3 - 1.0);
        let l6 = grad(p[b2 as usize + 1], d1 - 1.0, d2, d3 - 1.0);
        let l7 = grad(p[a3 as usize + 1], d1, d2 - 1.0, d3 - 1.0);
        let l8 = grad(p[b3 as usize + 1], d1 - 1.0, d2 - 1.0, d3 - 1.0);
        let l1 = lerp(t1, l1, l2);
        let l3 = lerp(t1, l3, l4);
        let l5 = lerp(t1, l5, l6);
        let l7 = lerp(t1, l7, l8);
        let l1 = lerp(t2, l1, l3);
        let l5 = lerp(t2, l5, l7);
        lerp(t3, l1, l5)
    }
}

/// An octave stack set up from `firstOctave` and `amplitudes` (cubiomes `xOctaveInit`).
#[derive(Clone)]
pub struct Octaves {
    octaves: Vec<(Perlin, f64, f64)>, // (noise, amplitude, frequency)
}

impl Octaves {
    pub fn new(random: &mut Xoroshiro, first_octave: i32, amplitudes: &[f64]) -> Self {
        let len = amplitudes.len() as i32;
        let fork = Positional::fork(random);
        let mut frequency = 2f64.powi(first_octave);
        // 2^(len-1) / (2^len - 1), cubiomes `persist_ini`.
        let mut persistence = 2f64.powi(len - 1) / (2f64.powi(len) - 1.0);
        let mut octaves = Vec::new();
        for (i, &amp) in amplitudes.iter().enumerate() {
            if amp != 0.0 {
                let mut r = fork.from_hash_of(&format!("octave_{}", first_octave + i as i32));
                octaves.push((Perlin::new(&mut r), amp * persistence, frequency));
            }
            frequency *= 2.0;
            persistence *= 0.5;
        }
        Self { octaves }
    }

    #[inline]
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let mut v = 0.0;
        for (noise, amplitude, frequency) in &self.octaves {
            v += amplitude
                * noise.sample(
                    wrap(x * frequency),
                    wrap(y * frequency),
                    wrap(z * frequency),
                );
        }
        v
    }
}

/// Two octave stacks added, the second at a slightly larger scale (cubiomes `xDoublePerlinInit`,
/// `sampleDoublePerlin`).
#[derive(Clone)]
pub struct NormalNoise {
    first: Octaves,
    second: Octaves,
    amplitude: f64,
}

impl NormalNoise {
    pub fn new(random: &mut Xoroshiro, first_octave: i32, amplitudes: &[f64]) -> Self {
        let first = Octaves::new(random, first_octave, amplitudes);
        let second = Octaves::new(random, first_octave, amplitudes);
        let start = amplitudes.iter().position(|a| *a != 0.0);
        let end = amplitudes.iter().rposition(|a| *a != 0.0);
        let len = match (start, end) {
            (Some(s), Some(e)) => (e - s + 1) as u32,
            _ => 0,
        };
        // (5/3) * len / (len + 1), written as one division like the cubiomes table `amp_ini`.
        let amplitude = f64::from(5 * len) / f64::from(3 * (len + 1));
        Self {
            first,
            second,
            amplitude,
        }
    }

    #[inline]
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        const F: f64 = 337.0 / 331.0;
        let v = self.first.sample(x, y, z) + self.second.sample(x * F, y * F, z * F);
        v * self.amplitude
    }
}

/// Parameters of an `old_blended_noise` density function (JSON fields of the same names).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendedParams {
    pub xz_scale: f64,
    pub y_scale: f64,
    pub xz_factor: f64,
    pub y_factor: f64,
    pub smear_scale_multiplier: f64,
}

/// The legacy min/max/main noise (cubiomes `SurfaceNoise`, `sampleSurfaceNoise`): 16 + 16 + 8
/// octaves, each set up in order from one random, highest frequency first.
#[derive(Clone)]
pub struct BlendedNoise {
    min: Vec<Perlin>,
    max: Vec<Perlin>,
    main: Vec<Perlin>,
    params: BlendedParams,
}

impl BlendedNoise {
    pub fn new(random: &mut impl PerlinRandom, params: BlendedParams) -> Self {
        let min = (0..16).map(|_| Perlin::new(random)).collect();
        let max = (0..16).map(|_| Perlin::new(random)).collect();
        let main = (0..8).map(|_| Perlin::new(random)).collect();
        Self {
            min,
            max,
            main,
            params,
        }
    }

    /// Value at a block position. The cubiomes reference works in cell units; in block units the
    /// scale is `684.412 * xz_scale` (`y_scale`), and the smear step is the y scale times
    /// `smear_scale_multiplier` (the End uses 4 with 4-block cells, the overworld 8 with 8-block
    /// cells). The sum is mapped to about -1..1 by dividing by 128 (oracle stage S0 checks this).
    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        let p = self.params;
        let xz = 684.412 * p.xz_scale;
        let ys = 684.412 * p.y_scale;
        let xz_main = xz / p.xz_factor;
        let y_main = ys / p.y_factor;
        let smear = ys * p.smear_scale_multiplier;
        let smear_main = y_main * p.smear_scale_multiplier;

        // y_min / y_amp is y / smear_scale_multiplier for every octave.
        let steps = (y / p.smear_scale_multiplier).floor();
        let mut main = 0.0;
        let mut persist = 1.0;
        for octave in &self.main {
            let dy = wrap(y * y_main * persist);
            main += octave.sample_smeared(
                wrap(x * xz_main * persist),
                dy,
                wrap(z * xz_main * persist),
                smear_main * persist,
                dy,
                steps,
            ) / persist;
            persist *= 0.5;
        }
        let t = 0.5 + 0.05 * main;
        let need_min = t < 1.0;
        let need_max = t > 0.0;
        let mut lo = 0.0;
        let mut hi = 0.0;
        let mut persist = 1.0;
        for i in 0..16 {
            let sx = wrap(x * xz * persist);
            let sy = wrap(y * ys * persist);
            let sz = wrap(z * xz * persist);
            let amp = smear * persist;
            if need_min {
                lo += self.min[i].sample_smeared(sx, sy, sz, amp, sy, steps) / persist;
            }
            if need_max {
                hi += self.max[i].sample_smeared(sx, sy, sz, amp, sy, steps) / persist;
            }
            persist *= 0.5;
        }
        let v = if t <= 0.0 {
            lo / 512.0
        } else if t >= 1.0 {
            hi / 512.0
        } else {
            lerp(t, lo / 512.0, hi / 512.0)
        };
        v / 128.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_random_matches_the_javadoc_algorithm() {
        // new Random(0).nextInt() = -1155484576 (well-known first output of the Java LCG for seed 0).
        let mut r = JavaRandom::new(0);
        assert_eq!(r.next(32), -1_155_484_576);
    }

    #[test]
    fn perlin_is_zero_on_lattice_points() {
        let mut r = Xoroshiro::from_seed(1);
        let p = Perlin::new(&mut r);
        // Gradient noise vanishes where all three fractions are 0.
        let v = p.sample(-p.a, -p.b, -p.c);
        assert!(v.abs() < 1e-12, "{v}");
    }

    /// Climate noises against cubiomes, bit for bit. Octave ranges and amplitudes are the ones in
    /// cubiomes `biomenoise.c` `init_climate_seed`; the table was printed by cubiomes itself.
    #[test]
    fn climate_noises_match_cubiomes_bit_for_bit() {
        let table = include_str!("testdata/cubiomes_climate.txt");
        let make = |p: &Positional, name: &str, first: i32, amps: &[f64]| {
            let mut r = p.from_hash_of(name);
            NormalNoise::new(&mut r, first, amps)
        };
        let mut rows = 0;
        for line in table.lines().filter(|l| !l.starts_with('#')) {
            let f: Vec<&str> = line.split_whitespace().collect();
            let seed: i64 = f[0].parse().unwrap_or_default();
            let x: f64 = f[1].parse().unwrap_or_default();
            let z: f64 = f[2].parse().unwrap_or_default();
            let want: Vec<f64> = f[3..]
                .iter()
                .map(|h| f64::from_bits(u64::from_str_radix(h, 16).unwrap_or_default()))
                .collect();
            let p = Positional::from_world_seed(seed);
            let shift = make(&p, "minecraft:offset", -3, &[1.0, 1.0, 1.0, 0.0]);
            let sx = shift.sample(x, 0.0, z) * 4.0;
            let sz = shift.sample(z, x, 0.0) * 4.0;
            let (px, pz) = (x + sx, z + sz);
            let got = [
                sx,
                sz,
                make(
                    &p,
                    "minecraft:continentalness",
                    -9,
                    &[1.0, 1.0, 2.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0],
                )
                .sample(px, 0.0, pz),
                make(&p, "minecraft:erosion", -9, &[1.0, 1.0, 0.0, 1.0, 1.0]).sample(px, 0.0, pz),
                make(&p, "minecraft:ridge", -7, &[1.0, 2.0, 1.0, 0.0, 0.0, 0.0])
                    .sample(px, 0.0, pz),
                make(
                    &p,
                    "minecraft:temperature",
                    -10,
                    &[1.5, 0.0, 1.0, 0.0, 0.0, 0.0],
                )
                .sample(px, 0.0, pz),
                make(
                    &p,
                    "minecraft:vegetation",
                    -8,
                    &[1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
                )
                .sample(px, 0.0, pz),
            ];
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(g.to_bits(), w.to_bits(), "{line}: value {i}: {g} != {w}");
            }
            rows += 1;
        }
        assert_eq!(rows, 40);
    }

    #[test]
    fn normal_noise_amplitude_table() {
        let mut r = Xoroshiro::from_seed(1);
        let n = NormalNoise::new(&mut r, -3, &[1.0, 1.0, 1.0, 0.0]);
        assert_eq!(n.amplitude, 15.0 / 12.0);
    }
}
