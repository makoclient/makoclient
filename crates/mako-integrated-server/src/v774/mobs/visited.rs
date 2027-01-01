//! The chunks that got their animals. A world never forgets one, so they take one bit each, in
//! memory and in the file.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::save::SavedRegion;

const SIDE: i32 = 32;
const CHUNKS: usize = (SIDE * SIDE) as usize;
type Bits = [u8; CHUNKS / 8];
/// As many chunks are written one by one, which every version reads. Those up to 0.2.1 put the
/// file with all mobs aside when there are more, and do not know the regions.
pub(super) const MOST_LISTED: usize = 262_144;

/// Chunks in squares of 32 x 32.
#[derive(Debug, Clone, Default)]
pub(super) struct Visited(BTreeMap<(i32, i32), Bits>);

fn place((x, z): (i32, i32)) -> ((i32, i32), usize) {
    let bit = (z & (SIDE - 1)) * SIDE + (x & (SIDE - 1));
    ((x >> 5, z >> 5), bit as usize)
}

fn chunks_of(&(x, z): &(i32, i32), bits: &Bits) -> impl Iterator<Item = (i32, i32)> {
    let set = (0..CHUNKS).filter(move |bit| bits[bit / 8] & 1 << (bit % 8) != 0);
    set.map(move |bit| {
        let bit = bit as i32;
        (x * SIDE + bit % SIDE, z * SIDE + bit / SIDE)
    })
}

impl Visited {
    pub(super) fn contains(&self, chunk: (i32, i32)) -> bool {
        let (region, bit) = place(chunk);
        let bits = self.0.get(&region);
        bits.is_some_and(|bits| bits[bit / 8] & 1 << (bit % 8) != 0)
    }

    pub(super) fn insert(&mut self, chunk: (i32, i32)) {
        let (region, bit) = place(chunk);
        self.0.entry(region).or_insert([0; CHUNKS / 8])[bit / 8] |= 1 << (bit % 8);
    }

    pub(super) fn restore(&mut self, region: &SavedRegion) {
        let inside = |v: i32| v.checked_mul(SIDE).is_some();
        let bits = STANDARD.decode(&region.chunks).unwrap_or_default();
        if let Ok(bits) = Bits::try_from(bits)
            && inside(region.x)
            && inside(region.z)
        {
            let known = self
                .0
                .entry((region.x, region.z))
                .or_insert([0; CHUNKS / 8]);
            known
                .iter_mut()
                .zip(bits)
                .for_each(|(known, bits)| *known |= bits);
        }
    }

    /// The chunks to list one by one, and the regions of all others.
    pub(super) fn to_saved(&self) -> (Vec<[i32; 2]>, Vec<SavedRegion>) {
        let (mut listed, mut far) = (Vec::new(), Vec::new());
        for (region, bits) in &self.0 {
            let count: u32 = bits.iter().map(|byte| byte.count_ones()).sum();
            if listed.len() + count as usize <= MOST_LISTED {
                listed.extend(chunks_of(region, bits).map(|(x, z)| [x, z]));
            } else {
                far.push(SavedRegion {
                    x: region.0,
                    z: region.1,
                    chunks: STANDARD.encode(bits),
                });
            }
        }
        listed.sort_unstable();
        (listed, far)
    }

    #[cfg(test)]
    pub(super) fn iter(&self) -> impl Iterator<Item = (i32, i32)> {
        self.0
            .iter()
            .flat_map(|(region, bits)| chunks_of(region, bits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chunk_is_found_again() {
        let ends = [i32::MIN, i32::MIN + 1, -33, -32, -1, 0, 31, 32, i32::MAX];
        let mut visited = Visited::default();
        for x in ends {
            visited.insert((x, -5));
            visited.insert((7, x));
        }
        for x in ends {
            assert!(visited.contains((x, -5)) && visited.contains((7, x)), "{x}");
        }
        assert!(!visited.contains((1, -5)) && !visited.contains((7, 1)));
        assert_eq!(visited.iter().count(), 2 * ends.len());

        let (listed, far) = visited.to_saved();
        assert!(far.is_empty() && listed.is_sorted());
        let mut back = Visited::default();
        listed.iter().for_each(|&[x, z]| back.insert((x, z)));
        assert!(back.iter().eq(visited.iter()));
    }

    #[test]
    fn what_does_not_fit_in_the_list_is_in_the_regions() {
        let mut visited = Visited::default();
        for x in -300..300 {
            for z in -300..300 {
                visited.insert((x, z));
            }
        }
        let (listed, far) = visited.to_saved();
        assert!(listed.len() <= MOST_LISTED && !far.is_empty());
        let mut back = Visited::default();
        listed.iter().for_each(|&[x, z]| back.insert((x, z)));
        assert!(back.iter().count() < visited.iter().count());
        far.iter().for_each(|region| back.restore(region));
        assert!(back.iter().eq(visited.iter()));
    }

    #[test]
    fn a_broken_region_is_left_out() {
        let region = |x, chunks: String| SavedRegion { x, z: 0, chunks };
        let mut visited = Visited::default();
        for broken in ["", "?", "AAAA"] {
            visited.restore(&region(0, broken.into()));
        }
        visited.restore(&region(i32::MAX, STANDARD.encode([255; CHUNKS / 8])));
        assert_eq!(visited.iter().count(), 0);
    }
}
