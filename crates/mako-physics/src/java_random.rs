/// The 48-bit linear congruential generator of `java.util.Random`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JavaRandom(i64, Option<u64>);

impl JavaRandom {
    const MULTIPLIER: i64 = 0x5DEECE66D;
    const MASK: i64 = (1 << 48) - 1;

    pub fn new(seed: i64) -> Self {
        Self((seed ^ Self::MULTIPLIER) & Self::MASK, None)
    }

    pub(crate) fn from_state(state: i64) -> Self {
        Self(state & Self::MASK, None)
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = (self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(0xB)) & Self::MASK;
        (self.0 >> (48 - bits)) as i32
    }

    pub fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1 << 24) as f32
    }

    pub fn next_double(&mut self) -> f64 {
        let high = i64::from(self.next(26)) << 27;
        (high + i64::from(self.next(27))) as f64 / (1_i64 << 53) as f64
    }

    pub fn next_bool(&mut self) -> bool {
        self.next(1) != 0
    }

    pub fn next_gaussian(&mut self) -> f64 {
        if let Some(kept) = self.1.take() {
            return f64::from_bits(kept);
        }
        loop {
            let a = 2.0 * self.next_double() - 1.0;
            let b = 2.0 * self.next_double() - 1.0;
            let s = a * a + b * b;
            if s < 1.0 && s != 0.0 {
                let scale = (-2.0 * s.ln() / s).sqrt();
                self.1 = Some((b * scale).to_bits());
                return a * scale;
            }
        }
    }

    pub fn next_long(&mut self) -> i64 {
        (i64::from(self.next(32)) << 32).wrapping_add(i64::from(self.next(32)))
    }

    pub fn next_int(&mut self, bound: i32) -> i32 {
        if bound <= 0 {
            return 0;
        }
        if bound & (bound - 1) == 0 {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_known_java_values() {
        let mut random = JavaRandom::new(0);
        assert!((random.next_float() - 0.730_967_76).abs() < 1e-7);
        assert_eq!(
            JavaRandom::from_state(JavaRandom::new(0).0),
            JavaRandom::new(0)
        );
        assert_eq!(JavaRandom::new(42).next_int(10), 0);
        assert!((JavaRandom::new(42).next_double() - 0.727_563_680_032_868_1).abs() < 1e-15);
        assert!((JavaRandom::new(42).next_gaussian() - 1.141_905_315_473_054_7).abs() < 1e-14);
        assert_eq!(JavaRandom::new(42).next_long(), -5_025_562_857_975_149_833);
    }
}
