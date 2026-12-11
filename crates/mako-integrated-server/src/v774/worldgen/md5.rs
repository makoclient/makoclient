//! MD5 (RFC 1321), used only to turn noise and octave names into random seeds.
//! Written from the RFC: the shift table and the sine-derived constants are section 3.4 of the RFC.

const SHIFTS: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

fn constants() -> [u32; 64] {
    // T[i] = floor(2^32 * |sin(i + 1)|), RFC 1321 section 3.4.
    let mut t = [0u32; 64];
    for (i, value) in t.iter_mut().enumerate() {
        *value = ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32;
    }
    t
}

/// The 16-byte MD5 digest of `input`.
pub fn digest(input: &[u8]) -> [u8; 16] {
    let t = constants();
    let mut state: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut message = input.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_le_bytes());
    let (blocks, _) = message.as_chunks::<64>();
    for block in blocks {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            *word = u32::from_le_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        let [mut a, mut b, mut c, mut d] = state;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(t[i])
                .wrapping_add(m[g])
                .rotate_left(SHIFTS[i]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(rotated);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

/// The digest split into two big-endian 64-bit halves (the form cubiomes `noise.c` lists them in).
pub fn digest_u64_pair(input: &str) -> (u64, u64) {
    let d = digest(input.as_bytes());
    let mut lo = [0u8; 8];
    let mut hi = [0u8; 8];
    lo.copy_from_slice(&d[..8]);
    hi.copy_from_slice(&d[8..]);
    (u64::from_be_bytes(lo), u64::from_be_bytes(hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(d: [u8; 16]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn rfc_1321_test_suite() {
        assert_eq!(hex(digest(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(digest(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(digest(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            )),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn octave_names_match_cubiomes_table() {
        // cubiomes noise.c, xOctaveInit, md5_octave_n.
        assert_eq!(
            digest_u64_pair("octave_0"),
            (0xd507_0808_6cef_4d7c, 0x6e16_51ec_c7f4_3309)
        );
        assert_eq!(
            digest_u64_pair("octave_-12"),
            (0xb198_de63_a801_2672, 0x7b84_cad4_3ef7_b5a8)
        );
        // cubiomes biomenoise.c, init_climate_seed: md5 "minecraft:offset".
        assert_eq!(
            digest_u64_pair("minecraft:offset"),
            (0x0805_18cf_6af2_5384, 0x3f3d_fb40_a54f_ebd5)
        );
    }
}
