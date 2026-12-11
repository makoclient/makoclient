use std::f64::consts::PI;
use std::sync::LazyLock;

use crate::atan_tables::{ASIN, ASIN_COS};

static SIN_TABLE: LazyLock<Box<[f32; 65536]>> = LazyLock::new(|| {
    let mut table = Box::new([0.0f32; 65536]);
    for (i, slot) in table.iter_mut().enumerate() {
        *slot = (i as f64 * PI * 2.0 / 65536.0).sin() as f32;
    }
    table
});

pub fn sin(value: f32) -> f32 {
    SIN_TABLE[((value * 10430.378f32) as i32 & 65535) as usize]
}

pub fn cos(value: f32) -> f32 {
    SIN_TABLE[((value * 10430.378f32 + 16384.0f32) as i32 & 65535) as usize]
}

const FRAC_BIAS: f64 = 17_592_186_044_416.0;
const INV_SQRT_MAGIC: i64 = 6_910_469_410_427_058_090;

fn fast_inv_sqrt(value: f64) -> f64 {
    let half = 0.5 * value;
    let guess = f64::from_bits((INV_SQRT_MAGIC - ((value.to_bits() as i64) >> 1)) as u64);
    guess * (1.5 - half * guess * guess)
}

pub fn atan2(y: f64, x: f64) -> f64 {
    let length = x * x + y * y;
    if length.is_nan() {
        return f64::NAN;
    }
    let negative_y = y < 0.0;
    let y = if negative_y { -y } else { y };
    let negative_x = x < 0.0;
    let x = if negative_x { -x } else { x };
    let swap = y > x;
    let (x, y) = if swap { (y, x) } else { (x, y) };
    let scale = fast_inv_sqrt(length);
    let x = x * scale;
    let y = y * scale;
    let biased = FRAC_BIAS + y;
    let index = biased.to_bits() as i32 as usize;
    let (Some(&asin), Some(&cos)) = (ASIN.get(index), ASIN_COS.get(index)) else {
        return f64::NAN;
    };
    let step = biased - FRAC_BIAS;
    let rest = y * cos - x * step;
    let mut angle = asin + (6.0 + rest * rest) * rest * 0.16666666666666666;
    if swap {
        angle = PI / 2.0 - angle;
    }
    if negative_x {
        angle = PI - angle;
    }
    if negative_y {
        angle = -angle;
    }
    angle
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct JavaRandom(i64);

impl JavaRandom {
    const MULTIPLIER: i64 = 0x5DEECE66D;
    const MASK: i64 = (1 << 48) - 1;

    pub(crate) fn new(seed: i64) -> Self {
        Self((seed ^ Self::MULTIPLIER) & Self::MASK)
    }

    pub(crate) fn from_state(state: i64) -> Self {
        Self(state & Self::MASK)
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = (self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(0xB)) & Self::MASK;
        (self.0 >> (48 - bits)) as i32
    }

    pub(crate) fn next_float(&mut self) -> f32 {
        self.next(24) as f32 / (1 << 24) as f32
    }
}

pub fn skylight_subtracted(world_time: u64) -> u8 {
    let ticks = (world_time % 24_000) as f32;
    let mut fraction = (ticks + 1.0) / 24_000.0 - 0.25;
    if fraction < 0.0 {
        fraction += 1.0;
    }
    if fraction > 1.0 {
        fraction -= 1.0;
    }
    let curved = 1.0 - ((f64::from(fraction) * PI).cos() + 1.0) / 2.0;
    let angle = fraction + (curved as f32 - fraction) / 3.0;
    let dark = (1.0 - (cos(angle * std::f32::consts::PI * 2.0) * 2.0 + 0.5)).clamp(0.0, 1.0);
    let day = 1.0 - dark;
    ((1.0 - day) * 11.0) as u8
}

pub fn sqrt_float(value: f32) -> f32 {
    f64::from(value).sqrt() as f32
}

pub(crate) fn wrap_degrees(angle: f64) -> f64 {
    let mut angle = angle % 360.0;
    if angle >= 180.0 {
        angle -= 360.0;
    }
    if angle < -180.0 {
        angle += 360.0;
    }
    angle
}

pub fn floor_double(value: f64) -> i32 {
    let i = value as i32;
    if value < f64::from(i) {
        i.wrapping_sub(1)
    } else {
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_exact_quadrant_values() {
        assert_eq!(sin(0.0), 0.0);
        assert_eq!(cos(0.0), 1.0);
        assert_eq!(SIN_TABLE[16384], 1.0);
        assert_eq!(SIN_TABLE[49152], -1.0);
        assert_eq!(cos(std::f32::consts::PI).signum(), -1.0);
    }

    #[test]
    fn table_index_follows_the_10430_scale() {
        let v = 1.0f32;
        let index = (v * 10430.378f32) as i32 & 65535;
        assert_eq!(index, 10430);
        assert_eq!(sin(v), SIN_TABLE[10430]);
        assert!((sin(v) - v.sin()).abs() < 1e-3);
    }

    #[test]
    fn negative_inputs_wrap() {
        assert_eq!(sin(-1.0), SIN_TABLE[(-10430i32 & 65535) as usize]);
        assert!(sin(-1.0) < 0.0);
    }

    #[test]
    fn sqrt_goes_through_double() {
        assert_eq!(sqrt_float(4.0), 2.0);
        assert_eq!(sqrt_float(2.0), std::f32::consts::SQRT_2);
    }

    #[test]
    fn fast_atan2_stays_close_to_the_exact_angle() {
        for (y, x) in [
            (1.0, 0.0),
            (0.3, -2.0),
            (-0.7, 0.2),
            (-1.0, -1.0),
            (5.0, 0.001),
        ] {
            assert!((atan2(y, x) - f64::atan2(y, x)).abs() < 1e-5, "{y} {x}");
        }
        assert_eq!(atan2(0.0, 0.0), 0.0);
        assert_eq!(atan2(-0.0, -0.0), 0.0);
        assert!(atan2(f64::NAN, 1.0).is_nan());
    }

    #[test]
    fn java_random_matches_known_java_floats() {
        let mut random = JavaRandom::new(0);
        assert_eq!(random.next_float(), 0.730_967_76);
        assert_eq!(
            JavaRandom::from_state(JavaRandom::new(0).0),
            JavaRandom::new(0)
        );
    }

    #[test]
    fn floor_matches_java_semantics() {
        assert_eq!(floor_double(-0.5), -1);
        assert_eq!(floor_double(-1.0), -1);
        assert_eq!(floor_double(1.999), 1);
        assert_eq!(floor_double(0.0), 0);
    }
}
