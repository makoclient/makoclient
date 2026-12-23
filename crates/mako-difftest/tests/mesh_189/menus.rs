//! Items the way menus show them, against `MenuProbe.java` in tools/oracle-189.

use std::fs::File;
use std::io::{BufReader, Read};

use flate2::read::GzDecoder;
use mako_assets::MinecraftDir;
use mako_client_base::items::ItemIcons;
use mako_render::Ui;
use mako_render::frame_arena::FrameArena;
use mako_render::ui::UiRenderer;
use mako_world::{Enchantment, ItemStack};

use crate::input::Input;
use crate::judge::Gallery;
use crate::pixels::{self, View};
use crate::render::{COLOR, DEPTH, Stage};
use crate::studio::GLINT_SECONDS;
use crate::{Result, VERSION, traces};

const MAGIC: &[u8; 8] = b"MKMENU01";
const SCALE: usize = 2;
const CELL: usize = 18;

struct Menu {
    stage: Stage,
    renderer: UiRenderer,
    arena: FrameArena,
    icons: ItemIcons,
    ui: Ui,
}

impl Menu {
    fn new() -> Result<Self> {
        let mut jar = MinecraftDir::locate()?.version(VERSION)?;
        let stage = Stage::new()?;
        let mut gui = jar.gui_atlas()?;
        let mut models = jar.item_models(&gui.icons, &gui.image.rgba, gui.image.width);
        jar.tile_item_models(&mut gui.image.rgba, &mut models);
        let renderer = UiRenderer::new(
            &stage.device,
            stage.queue.raw(),
            &stage.uniforms,
            COLOR,
            DEPTH,
        );
        renderer.set_gui(&stage.queue, &gui.image.rgba);
        let glint = jar.glint_texture().ok_or("no glint texture")?;
        renderer.set_glint(&stage.queue, &glint.rgba);
        Ok(Self {
            arena: FrameArena::new(&stage.device),
            icons: ItemIcons::new(models, &gui),
            ui: Ui::new(),
            renderer,
            stage,
        })
    }

    fn draw(&mut self, view: &View, stacks: &[ItemStack]) -> Result<Vec<[u8; 3]>> {
        let columns = view.width as usize / SCALE / CELL;
        self.ui.begin(view.width, view.height, SCALE as f32);
        self.ui.set_glint_time(GLINT_SECONDS);
        for (i, stack) in stacks.iter().enumerate() {
            let [x, y] = [i % columns, i / columns].map(|at| (at * CELL + 1) as f32);
            self.icons.draw(&mut self.ui, x, y, stack);
        }
        let Stage {
            device,
            queue,
            uniforms,
            ..
        } = &mut self.stage;
        self.renderer
            .prepare(device, queue, uniforms, &mut self.arena, &mut self.ui);
        uniforms.flush(queue);
        self.arena.flush(device, queue);
        self.stage
            .picture(view, |pass| self.renderer.draw_in_depth_pass(pass))
    }
}

/// The part of a picture around one item.
fn cell(picture: &[[u8; 3]], width: usize, index: usize) -> Vec<[u8; 3]> {
    let side = CELL * SCALE;
    let columns = width / side;
    let (left, top) = (index % columns * side, index / columns * side);
    (top..top + side)
        .flat_map(|y| picture[y * width + left..][..side].iter().copied())
        .collect()
}

fn stacks(input: &mut Input, enchanted: bool) -> Result<Vec<ItemStack>> {
    let count = input.i32()?;
    (0..count)
        .map(|_| {
            let (id, damage) = (input.i32()?, input.i32()?);
            let mut stack = ItemStack::new(u16::try_from(id)?, 1, damage as i16);
            if enchanted {
                stack.enchantments.push(Enchantment { id: 34, level: 1 });
            }
            Ok(stack)
        })
        .collect()
}

#[test]
#[ignore = "requires the 1.8.9 jar, a recording of the real client and a graphics card"]
fn items_in_menus_match_the_real_client() -> Result {
    let path = traces().join("block-mesh-189.bin.gz.menus.gz");
    let mut data = Vec::new();
    GzDecoder::new(BufReader::new(File::open(path)?)).read_to_end(&mut data)?;
    let mut input = Input::new(data);
    assert_eq!(&input.array::<8>()?, MAGIC);
    let mut menu = Menu::new()?;
    let mut gallery = Gallery::new("menu-pixels-189")?;
    while input.flag()? {
        let enchanted = input.flag()?;
        let stacks = stacks(&mut input, enchanted)?;
        let sheet = pixels::view(&mut input, String::new())?;
        let ours = menu.draw(&sheet, &stacks)?;
        let width = sheet.width as usize;
        for (i, stack) in stacks.iter().enumerate() {
            let shine = if enchanted { "-enchanted" } else { "" };
            let side = (CELL * SCALE) as u32;
            let view = View {
                name: format!("{}-{}{shine}", stack.item, stack.damage),
                width: side,
                height: side,
                pixels: cell(&sheet.pixels, width, i),
                light: pixels::Light {
                    inputs: sheet.light.inputs,
                    label: String::new(),
                    texture: Vec::new(),
                },
                fog: pixels::Fog::Exponential { density: 0.0 },
                ..sheet
            };
            if gallery.wants(&view) {
                gallery.show(&view, &cell(&ours, width, i))?;
            }
        }
    }
    gallery.close()
}
