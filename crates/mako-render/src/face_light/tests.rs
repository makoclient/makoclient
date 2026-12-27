use super::*;

const MIDDLE: usize = 8 * PAD_LAYER + 8 * PAD + 8;

struct Scene {
    padded: Box<[BlockState; PAD_VOLUME]>,
    light: Box<[u8; PAD_VOLUME]>,
}

impl Scene {
    fn lit(level: u8) -> Self {
        Self {
            padded: Box::new([BlockState::AIR; PAD_VOLUME]),
            light: Box::new([level; PAD_VOLUME]),
        }
    }

    fn put(&mut self, i: usize, id: u16) {
        self.padded[i] = BlockState::new(id, 0);
    }

    fn cells(&self) -> Cells<'_> {
        Cells {
            padded: &self.padded,
            light: &self.light,
            flags: crate::block_flags::block_flags(),
            fancy: true,
            first_reads: FirstReads::default(),
            uncovered: false,
        }
    }
}

#[test]
fn see_through_blocks_take_the_brightest_neighbour_and_solids_do_not() {
    let mut scene = Scene::lit(0x30);
    scene.light[MIDDLE - 1] = 0xA5;
    scene.put(MIDDLE, 31);
    assert_eq!(scene.cells().brightness(MIDDLE), 0xA5);
    scene.put(MIDDLE, 18);
    assert_eq!(scene.cells().brightness(MIDDLE), 0x30);
}

#[test]
fn the_first_reader_decides_whether_a_block_glows() {
    let mut scene = Scene::lit(0x0E);
    scene.put(MIDDLE, 10);
    let cells = scene.cells();
    assert_eq!(cells.brightness(MIDDLE), 0x0F);
    assert_eq!(cells.liquid_light(MIDDLE).block, 15 * 16);
    let cells = scene.cells();
    assert_eq!(cells.liquid_light(MIDDLE).block, 14 * 16);
    assert_eq!(cells.brightness(MIDDLE), 0x0E);
}

#[test]
fn leaves_darken_corners_but_glass_does_not() {
    let mut scene = Scene::lit(0xF0);
    scene.put(MIDDLE, 1);
    scene.put(MIDDLE + PAD_LAYER + 1, 18);
    assert_eq!(scene.cells().smooth(MIDDLE, 0, true)[1][0].shadow, 0.2);
    scene.put(MIDDLE + PAD_LAYER + 1, 20);
    assert_eq!(scene.cells().smooth(MIDDLE, 0, true)[1][0].shadow, 0.0);
}

#[test]
fn mixing_keeps_the_corners_and_rounds_down() {
    let corner = |sky, shadow| VertexLight {
        sky,
        block: 0,
        shadow,
    };
    let corners = [
        [corner(0, 0.4), corner(0, 0.4)],
        [corner(15, 0.0), corner(15, 0.0)],
    ];
    assert_eq!(mix_corners(&corners, 0.0, 1.0), corner(0, 0.4));
    assert_eq!(mix_corners(&corners, 1.0, 0.0), corner(15, 0.0));
    assert_eq!(mix_corners(&corners, 0.5, 0.5).sky, 7);
}
