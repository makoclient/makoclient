use std::io::{Cursor, Write};

use super::*;

const META: &[u8] =
    br#"{"pack":{"pack_format":1,"description":{"text":"Local","extra":[{"text":" pack"}]}}}"#;
const STONE: &str = "assets/minecraft/textures/blocks/stone.png";
const SOUNDS: &str = "assets/minecraft/sounds/example.ogg";
const LANG: &str = "assets/minecraft/lang/en_US.lang";

#[test]
fn folder_and_zip_overlay_jar_resources_in_priority_order() {
    let temp = crate::tests::TempDir::new();
    let minecraft = MinecraftDir::at(&temp.0);
    let local = minecraft.resource_pack_dir();
    let folder = local.join("A folder");
    std::fs::create_dir_all(folder.join("assets/minecraft/lang")).unwrap();
    std::fs::write(folder.join("pack.mcmeta"), META).unwrap();
    std::fs::write(folder.join(LANG), b"local=value").unwrap();

    let red_pixel = Image {
        width: 1,
        height: 1,
        rgba: vec![255, 0, 0, 255],
    };
    let png = encode_png(&red_pixel).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in [
        ("pack.mcmeta", META),
        ("pack.png", &png),
        (STONE, &png),
        (LANG, b"local=new"),
        (SOUNDS, b"sound"),
    ] {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    let zip = zip.finish().unwrap().into_inner();
    std::fs::write(local.join("B archive.zip"), &zip).unwrap();
    std::fs::write(local.join("invalid.zip"), b"not a zip").unwrap();

    // The file system decides the order, like the real client.
    let mut packs = minecraft.resource_packs().unwrap();
    packs.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(packs.len(), 2);
    assert_eq!(packs[0].name, "A folder");
    assert_eq!(packs[0].description, "Local pack");
    assert_eq!(packs[1].name, "B archive.zip");
    assert_eq!(packs[1].icon.as_deref(), Some(&red_pixel));
    assert_eq!(
        ResourcePack::from_zip("Server".into(), zip).unwrap().format,
        1
    );
    crate::tests::write_jar(&temp.0, "test", &[(LANG, b"base=value".to_vec())]);

    let mut jar = minecraft.version("test").unwrap().with_packs(packs.clone());
    assert_eq!(jar.read(LANG).unwrap(), b"local=new");
    assert_eq!(
        jar.read_layers(LANG).unwrap(),
        [
            b"base=value".to_vec(),
            b"local=value".to_vec(),
            b"local=new".to_vec()
        ]
    );
    let atlas = jar.block_atlas().unwrap();
    assert_eq!(atlas.image, red_pixel);

    let store = AssetStore::from_index(br#"{"objects":{}}"#, temp.0.join("objects"))
        .unwrap()
        .with_packs(packs);
    assert!(store.contains("minecraft/sounds/example.ogg"));
    assert_eq!(
        store.read("minecraft/sounds/example.ogg").unwrap(),
        b"sound"
    );
}

#[test]
fn pack_rejects_invalid_metadata_and_paths() {
    let temp = crate::tests::TempDir::new();
    let root = temp.0.join("pack");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("pack.mcmeta"), b"{}").unwrap();
    assert!(ResourcePack::open(&root).is_err());

    std::fs::write(root.join("pack.mcmeta"), META).unwrap();
    std::fs::write(temp.0.join("outside"), b"out").unwrap();
    let pack = ResourcePack::open(&root).unwrap();
    for path in [
        "../outside",
        "/outside",
        "C:/outside",
        r"..\outside",
        "file:stream",
    ] {
        assert!(pack.read(path).is_err(), "{path}");
    }
}

fn picture(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    encode_png(&Image {
        width,
        height,
        rgba: [rgb[0], rgb[1], rgb[2], 255].repeat((width * height) as usize),
    })
    .unwrap()
}

const GAME: [u8; 3] = [10, 20, 30];
const PACK: [u8; 3] = [200, 100, 50];

/// A game with every picture the client cannot start without, and a pack on top of it.
fn game_with_pack(temp: &crate::tests::TempDir, files: &[(&str, Vec<u8>)]) -> VersionJar {
    game_and_pack(temp, &[], files)
}

fn game_and_pack(
    temp: &crate::tests::TempDir,
    own: &[(&str, Vec<u8>)],
    files: &[(&str, Vec<u8>)],
) -> VersionJar {
    let mut entries: Vec<(&str, Vec<u8>)> = GUI_SHEETS
        .iter()
        .map(|sheet| (sheet.path, picture(sheet.size, sheet.size, GAME)))
        .collect();
    for (path, edge) in [
        (STEVE_SKIN, 64),
        (ALEX_SKIN, 64),
        (SUN_TEXTURE, 32),
        (MOON_PHASES_TEXTURE, 32),
        (SWORD, 16),
    ] {
        entries.push((path, picture(edge, edge, GAME)));
    }
    entries.extend_from_slice(own);
    crate::tests::write_jar(&temp.0, "test", &entries);

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("pack.mcmeta", options).unwrap();
    zip.write_all(META).unwrap();
    for (path, bytes) in files {
        zip.start_file(*path, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let zip = zip.finish().unwrap().into_inner();
    let pack = ResourcePack::from_zip("Mine".into(), zip).unwrap();
    MinecraftDir::at(&temp.0)
        .version("test")
        .unwrap()
        .with_packs(vec![pack])
}

const SWORD: &str = "assets/minecraft/textures/items/iron_sword.png";

fn gui_colour(atlas: &GuiAtlas, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * atlas.image.width + x) * 4) as usize;
    atlas.image.rgba[at..at + 3].try_into().unwrap()
}

fn block_colour(atlas: &BlockAtlas, name: &str) -> [u8; 3] {
    let edge = atlas.image.width as f32;
    let uv = atlas.tiles[name];
    let at = ((uv.v0 * edge) as u32 * atlas.image.width + (uv.u0 * edge) as u32) as usize * 4;
    atlas.image.rgba[at..at + 3].try_into().unwrap()
}

#[test]
fn an_unreadable_picture_falls_back_to_the_games_own() {
    let temp = crate::tests::TempDir::new();
    let broken = || b"not a picture".to_vec();
    let mut jar = game_with_pack(
        &temp,
        &[
            (GUI_WIDGETS.path, broken()),
            (GUI_ICONS.path, picture(256, 256, PACK)),
            (GUI_TILE_DIRT.path, broken()),
            (STONE, picture(16, 16, PACK)),
            (STEVE_SKIN, broken()),
            (SUN_TEXTURE, broken()),
            (SWORD, broken()),
        ],
    );
    let decoded = jar.decode_block_textures().unwrap();
    let blocks = jar.block_atlas_from(&decoded).unwrap();
    assert_eq!(block_colour(&blocks, "dirt"), GAME);
    assert_eq!(block_colour(&blocks, "stone"), PACK);
    let gui = jar.gui_atlas_with(Some(&decoded), None, None).unwrap();
    assert_eq!(gui_colour(&gui, GUI_WIDGETS.x, GUI_WIDGETS.y), GAME);
    assert_eq!(gui_colour(&gui, GUI_ICONS.x, GUI_ICONS.y), PACK);
    let [x, y, _] = gui.icons["items/iron_sword"];
    assert_eq!(gui_colour(&gui, x as u32, y as u32), GAME);
    assert_eq!(jar.default_skins().unwrap().0.rgba[..3], GAME);
    assert_eq!(jar.sky_textures().unwrap().0.rgba[..3], GAME);
}

#[test]
fn a_pack_may_bring_sheets_of_any_size_and_animated_blocks() {
    let temp = crate::tests::TempDir::new();
    for (width, height) in [(16, 64), (8, 8), (100, 300)] {
        let mut frames = decode_png(&picture(width, height, GAME)).unwrap();
        for pixel in frames.rgba[..(width * width * 4) as usize].chunks_mut(4) {
            pixel[..3].copy_from_slice(&PACK);
        }
        let mut jar = game_with_pack(
            &temp,
            &[
                (STONE, encode_png(&frames).unwrap()),
                (GUI_WIDGETS.path, picture(128, 128, PACK)),
                (GUI_ICONS.path, picture(1024, 1024, PACK)),
                (GUI_INVENTORY.path, picture(300, 256, PACK)),
                (STEVE_SKIN, picture(64, 32, PACK)),
            ],
        );
        let gui = jar.gui_atlas().unwrap();
        for sheet in [GUI_TILE_STONE, GUI_WIDGETS, GUI_ICONS, GUI_INVENTORY] {
            let far = sheet.size - 1;
            for (x, y) in [(0, 0), (far, 0), (0, far), (far, far)] {
                let colour = gui_colour(&gui, sheet.x + x, sheet.y + y);
                assert_eq!(colour, PACK, "{} {x} {y}", sheet.path);
            }
        }
        assert_eq!(jar.default_skins().unwrap().0.rgba[..3], GAME);
    }
}

#[test]
fn a_stretched_sheet_keeps_every_part_in_its_place() {
    let quarters = |edge: u32| Image {
        width: edge,
        height: edge,
        rgba: (0..edge * edge)
            .flat_map(|i| {
                [
                    (i % edge * 2 / edge) as u8,
                    (i / edge * 2 / edge) as u8,
                    0,
                    255,
                ]
            })
            .collect(),
    };
    for edge in [128, 512, 1024] {
        assert_eq!(
            fit_sheet(quarters(edge), 256),
            Some(quarters(256)),
            "{edge}"
        );
    }
}

#[test]
fn one_very_large_texture_does_not_refuse_the_pack() {
    let temp = crate::tests::TempDir::new();
    let names: Vec<String> = (0..450)
        .map(|i| format!("assets/minecraft/textures/blocks/b{i}.png"))
        .collect();
    let mut files: Vec<(&str, Vec<u8>)> = names
        .iter()
        .map(|name| (name.as_str(), picture(1, 1, GAME)))
        .collect();
    files.push((STONE, picture(512, 1024, PACK)));
    let mut jar = game_with_pack(&temp, &files);
    let decoded = jar.decode_block_textures().unwrap();
    let stone = decoded.tiles.iter().find(|(stem, _)| stem == "stone");
    let stone = &stone.unwrap().1;
    assert_eq!((stone.width, stone.height), (512, 1024));
    let atlas = jar.block_atlas_from(&decoded).unwrap();
    assert!(atlas.image.width <= MAX_ATLAS_SIZE);
    assert_eq!(block_colour(&atlas, "stone"), PACK);
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn damage(&mut self, bytes: &mut Vec<u8>) {
        for _ in 0..=self.below(3) {
            let at = self.below(bytes.len());
            match self.below(4) {
                0 => bytes[at] ^= 1 << self.below(8),
                1 => bytes[at] = self.below(256) as u8,
                2 => bytes[at] = 0xff,
                _ => bytes.truncate(at.max(1)),
            }
        }
    }
}

/// A server chooses the bytes of its pack.
#[test]
fn damaged_packs_never_panic() {
    let whole: &[u8] = include_bytes!("../../mako-client-base/tests/fixtures/resource-pack.zip");
    assert!(ResourcePack::from_zip("whole".into(), whole.to_vec()).is_ok());
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..3000 {
        let mut bytes = whole.to_vec();
        rng.damage(&mut bytes);
        let Ok(pack) = ResourcePack::from_zip("damaged".into(), bytes) else {
            continue;
        };
        for name in pack.names() {
            let _ = pack.read(name);
        }
    }
}

fn png_crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

/// Chunks with a wrong checksum are refused before they are read, so the checksums are mended.
fn mend_png(bytes: &mut [u8]) {
    let mut at = 8;
    while let Some(head) = bytes.get(at..at + 4) {
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let end = at.saturating_add(8).saturating_add(length);
        if end.saturating_add(4) > bytes.len() {
            return;
        }
        let crc = png_crc(&bytes[at + 4..end]);
        bytes[end..end + 4].copy_from_slice(&crc.to_be_bytes());
        at = end + 4;
    }
}

#[test]
fn damaged_pictures_never_panic() {
    let rgba = (0..16 * 16 * 4).map(|i| (i * 7) as u8).collect();
    let whole = crate::encode_png(&Image {
        width: 16,
        height: 16,
        rgba,
    })
    .unwrap();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..3000 {
        let mut bytes = whole.clone();
        rng.damage(&mut bytes);
        mend_png(&mut bytes);
        let _ = crate::decode_png(&bytes);
        let _ = crate::player_skin(&bytes);
        let _ = crate::player_cape(&bytes);
    }
}

#[test]
fn item_models_of_a_newer_pack_draw_its_pictures() {
    let temp = crate::tests::TempDir::new();
    let json = |text: &str| text.as_bytes().to_vec();
    let game = |layer: &str| {
        json(&format!(
            r#"{{"parent":"builtin/generated","textures":{{"layer0":"{layer}"}}}}"#
        ))
    };
    let own = [
        (
            "assets/minecraft/models/item/apple.json",
            game("items/apple"),
        ),
        (
            "assets/minecraft/models/item/stick.json",
            game("items/stick"),
        ),
        (
            "assets/minecraft/models/item/glass.json",
            game("blocks/glass"),
        ),
        (
            "assets/minecraft/models/block/cube_all.json",
            json(
                r##"{"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"#all"},"down":{"texture":"#all"},"north":{"texture":"#all"},"south":{"texture":"#all"},"east":{"texture":"#all"},"west":{"texture":"#all"}}}]}"##,
            ),
        ),
    ];
    let files = [
        (
            "assets/minecraft/models/item/apple.json",
            json(
                r#"{"parent":"minecraft:item/generated","textures":{"layer0":"minecraft:item/apple"}}"#,
            ),
        ),
        (
            "assets/minecraft/models/item/generated.json",
            json(r#"{"parent":"builtin/generated"}"#),
        ),
        (
            "assets/minecraft/models/item/stick.json",
            json(r#"{"parent":"shop:item/base","textures":{"layer0":"shop:item/stick"}}"#),
        ),
        (
            "assets/shop/models/item/base.json",
            json(r#"{"parent":"minecraft:builtin/generated"}"#),
        ),
        (
            "assets/minecraft/models/item/glass.json",
            json(r#"{"parent":"minecraft:block/cube_all","textures":{"all":"block/glass"}}"#),
        ),
        (
            "assets/minecraft/textures/item/apple.png",
            picture(256, 256, PACK),
        ),
        ("assets/shop/textures/item/stick.png", picture(16, 16, PACK)),
        (
            "assets/minecraft/textures/block/glass.png",
            picture(16, 16, PACK),
        ),
    ];
    let mut jar = game_and_pack(&temp, &own, &files);
    let gui = jar.gui_atlas().unwrap();
    let models = jar.item_models(&gui.icons, &gui.image.rgba, gui.image.width);
    for (name, texture, size) in [
        ("apple", "item/apple", 128.0),
        ("stick", "shop:item/stick", 16.0),
    ] {
        let [x, y, side] = gui.icons[texture];
        assert_eq!(side, size, "{name}");
        assert_eq!(gui_colour(&gui, x as u32, y as u32), PACK, "{name}");
        let Some(ItemModel::Flat(layers)) = models.get(name) else {
            panic!("{name} is not flat");
        };
        assert_eq!(layers[0].icon, [x, y, side], "{name}");
    }
    assert!(gui.icons.contains_key("block/glass"));
    let Some(ItemModel::Block(quads)) = models.get("glass") else {
        panic!("glass is not a block");
    };
    assert!(!quads.is_empty());
}

#[test]
fn hd_packs_of_every_size_make_an_atlas_and_say_what_they_cost() {
    const BLOCKS: usize = 80;
    let path = |name: &str| format!("assets/minecraft/textures/blocks/{name}.png");
    let picture = |side: u32, frames: u32| {
        let rgba = (0..side * side * frames)
            .flat_map(|i| [(i % side) as u8, (i / side) as u8, 90, 255])
            .collect();
        encode_png(&Image {
            width: side,
            height: side * frames,
            rgba,
        })
        .unwrap()
    };
    let names: Vec<String> = (0..BLOCKS).map(|i| format!("block{i}")).collect();
    let temp = crate::tests::TempDir::new();
    let vanilla = picture(16, 1);
    let entries: Vec<(String, Vec<u8>)> = names
        .iter()
        .map(|name| (path(name), vanilla.clone()))
        .chain([
            (path("water_still"), picture(16, 32)),
            (
                format!("{}.mcmeta", path("water_still")),
                br#"{"animation":{}}"#.to_vec(),
            ),
        ])
        .collect();
    let entries: Vec<(&str, Vec<u8>)> = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect();
    crate::tests::write_jar(&temp.0, "test", &entries);
    for size in [16, 64, 256, 1024] {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let (block, water) = (picture(size, 1), picture(size, 32));
        let water_path = path("water_still");
        let files = names
            .iter()
            .map(|name| (path(name), block.as_slice()))
            .chain([
                ("pack.mcmeta".to_string(), META),
                (water_path, water.as_slice()),
            ]);
        for (name, bytes) in files {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        let pack = ResourcePack::from_zip("hd".into(), zip.finish().unwrap().into_inner()).unwrap();
        let mut jar = MinecraftDir::at(&temp.0)
            .version("test")
            .unwrap()
            .with_packs(vec![pack]);

        let started = std::time::Instant::now();
        let decoded = jar.decode_block_textures().unwrap();
        let atlas = jar.block_atlas_from(&decoded).unwrap();
        let animations = jar.block_animations_from(&atlas, Some(&decoded));
        let taken = started.elapsed();

        let held: usize = decoded.tiles.iter().map(|(_, i)| i.rgba.len()).sum();
        println!(
            "{size}x: atlas {}x{} ({} MiB), decoded {} MiB, shrunk {:?}, {} ms",
            atlas.image.width,
            atlas.image.height,
            atlas.image.rgba.len() >> 20,
            held >> 20,
            atlas.shrunk,
            taken.as_millis()
        );
        assert_eq!(atlas.shrunk, None, "{size}x");
        assert_eq!(animations.len(), 1, "{size}x");
        for name in names.iter().map(String::as_str).chain(["water_still"]) {
            let (_, y, side) = crate::animation::tile_origin(&atlas, name).unwrap();
            assert_eq!(side, size, "{name} at {size}x");
            let page = atlas.image.width;
            assert_eq!(y / page, (y + side - 1) / page, "{name} at {size}x");
        }
        let pages = atlas.image.height / atlas.image.width;
        assert_eq!(pages, if size == 1024 { 2 } else { 1 }, "{size}x");
    }
}
