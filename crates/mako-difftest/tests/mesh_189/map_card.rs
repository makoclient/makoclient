//! The map that `ObjectCases.java` in tools/oracle-189 hangs in frames.

use mako_render::MapCardIcon;
use mako_world::{MapIcon, MapPatch, Maps};

const SIZE: usize = 128;
/// The number of the map; one more is a map that the server has not sent.
pub const MAP: i16 = 7;
pub const ITEM_MAP: u16 = 358;

/// Its picture and its icons.
pub fn card() -> (Vec<u8>, Vec<MapCardIcon>) {
    let data: Vec<u8> = (0..SIZE * SIZE)
        .map(|i| ((i % SIZE / 8 + i / 1024 * 16) % 144) as u8)
        .collect();
    let icons = (0..6i32).map(|i| MapIcon {
        kind: (i % 3) as u8,
        rotation: (i * 3) as u8,
        x: (i * 30 - 80) as i8,
        z: (60 - i * 20) as i8,
    });
    let patch = MapPatch {
        columns: SIZE,
        rows: SIZE,
        x: 0,
        z: 0,
        data: &data,
    };
    let mut maps = Maps::default();
    maps.update(i32::from(MAP), 0, icons, Some(patch));
    let mut rgba = vec![0; SIZE * SIZE * 4];
    let Some(map) = maps.get(i32::from(MAP)) else {
        return (rgba, Vec::new());
    };
    map.write_rgba(&mut rgba);
    let icons = map.icons.iter().map(|icon| MapCardIcon {
        kind: icon.kind,
        rotation: icon.rotation,
        x: icon.x,
        z: icon.z,
    });
    (rgba, icons.collect())
}
