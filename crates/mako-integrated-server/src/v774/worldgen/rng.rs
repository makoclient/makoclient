//! Random sources for 1.21.11 world generation.
//!
//! Sources: Xoroshiro128++ (Blackman and Vigna, public domain reference C); the 64-to-128-bit seed
//! upgrade, `nextInt`, `nextDouble` and `nextFloat` follow cubiomes `rng.h` (`xSetSeed`,
//! `xNextLong`, `xNextInt`, `xNextDouble`, `xNextFloat`, MIT). The per-name positional seeding
//! (two longs from the world seed, XOR with the MD5 of the name) follows cubiomes `biomenoise.c`
//! (`setBiomeSeed`, `init_climate_seed`).

use super::md5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Xoroshiro {
    lo: u64,
    hi: u64,
}

impl Xoroshiro {
    /// cubiomes `xSetSeed`: SplitMix64-style mixing of `seed ^ 0x6a09e667f3bcc909` and that plus
    /// the golden ratio constant.
    pub fn from_seed(seed: u64) -> Self {
        const XL: u64 = 0x9e37_79b9_7f4a_7c15;
        const XH: u64 = 0x6a09_e667_f3bc_c909;
        const A: u64 = 0xbf58_476d_1ce4_e5b9;
        const B: u64 = 0x94d0_49bb_1331_11eb;
        let mut l = seed ^ XH;
        let mut h = l.wrapping_add(XL);
        l = (l ^ (l >> 30)).wrapping_mul(A);
        h = (h ^ (h >> 30)).wrapping_mul(A);
        l = (l ^ (l >> 27)).wrapping_mul(B);
        h = (h ^ (h >> 27)).wrapping_mul(B);
        Self {
            lo: l ^ (l >> 31),
            hi: h ^ (h >> 31),
        }
    }

    pub fn from_parts(lo: u64, hi: u64) -> Self {
        Self { lo, hi }
    }

    /// Xoroshiro128++ step.
    pub fn next_long(&mut self) -> u64 {
        let l = self.lo;
        let mut h = self.hi;
        let n = l.wrapping_add(h).rotate_left(17).wrapping_add(l);
        h ^= l;
        self.lo = l.rotate_left(49) ^ h ^ (h << 21);
        self.hi = h.rotate_left(28);
        n
    }

    /// cubiomes `xNextInt`: a value in `0..n` by multiply-and-reject on the low 32 bits.
    pub fn next_int(&mut self, n: u32) -> u32 {
        let mut r = (self.next_long() & 0xFFFF_FFFF).wrapping_mul(u64::from(n));
        if (r as u32) < n {
            let threshold = n.wrapping_neg() % n;
            while (r as u32) < threshold {
                r = (self.next_long() & 0xFFFF_FFFF).wrapping_mul(u64::from(n));
            }
        }
        (r >> 32) as u32
    }

    pub fn next_double(&mut self) -> f64 {
        (self.next_long() >> (64 - 53)) as f64 * 1.110_223_024_625_156_5E-16
    }

    pub fn next_float(&mut self) -> f32 {
        (self.next_long() >> (64 - 24)) as f32 * 5.960_464_5E-8_f32
    }

    pub fn skip(&mut self, count: usize) {
        for _ in 0..count {
            self.next_long();
        }
    }
}

/// Makes a separate random for each named thing from one world seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Positional {
    lo: u64,
    hi: u64,
}

impl Positional {
    pub fn from_world_seed(seed: i64) -> Self {
        let mut r = Xoroshiro::from_seed(seed as u64);
        let lo = r.next_long();
        let hi = r.next_long();
        Self { lo, hi }
    }

    /// Takes two longs from `random` (cubiomes `xOctaveInit`, start).
    pub fn fork(random: &mut Xoroshiro) -> Self {
        let lo = random.next_long();
        let hi = random.next_long();
        Self { lo, hi }
    }

    pub fn from_hash_of(&self, name: &str) -> Xoroshiro {
        let (a, b) = md5::digest_u64_pair(name);
        Xoroshiro::from_parts(self.lo ^ a, self.hi ^ b)
    }
}

/// Java `String.hashCode` (Java SE API specification): `s[0]*31^(n-1) + ... + s[n-1]` over UTF-16
/// code units, in 32-bit wrapping arithmetic.
pub fn java_string_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |h, unit| {
        h.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// World seed from the text a player types: a 64-bit integer if it parses as one, otherwise the
/// Java string hash (Minecraft Wiki, "World seed"). An empty text has no fixed seed.
pub fn seed_from_text(text: &str) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(
        text.parse::<i64>()
            .unwrap_or_else(|_| i64::from(java_string_hash(text))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xoroshiro_is_the_reference_generator() {
        // The reference algorithm on a state set directly: first output = rotl(lo + hi, 17) + lo.
        let mut r = Xoroshiro::from_parts(1, 2);
        assert_eq!(r.next_long(), (3u64.rotate_left(17)) + 1);
    }

    #[test]
    fn next_int_stays_in_range() {
        let mut r = Xoroshiro::from_seed(12345);
        for n in [1u32, 2, 3, 7, 256, 1000, u32::MAX] {
            for _ in 0..100 {
                assert!(r.next_int(n) < n);
            }
        }
    }

    #[test]
    fn text_seeds() {
        assert_eq!(java_string_hash(""), 0);
        // "abc".hashCode() = 96354 (97*31^2 + 98*31 + 99).
        assert_eq!(java_string_hash("abc"), 96354);
        assert_eq!(seed_from_text("-1"), Some(-1));
        assert_eq!(seed_from_text("abc"), Some(96354));
        assert_eq!(seed_from_text(""), None);
    }
}
