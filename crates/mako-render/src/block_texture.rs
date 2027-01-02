use std::borrow::Cow;

use mako_assets::{BlockAtlas, Image, MAX_ATLAS_SIZE};

use crate::atlas::{downsample, mip_chain};

/// The longest side of the one-page copy of a taller atlas, for all that cannot read pages.
const FLAT_SIDE: u32 = 4096;

/// The levels of a paged atlas that are uploaded page by page.
const LARGE_LEVELS: usize = 2;
/// The memory a machine needs for each page. The client takes about 1.1 GiB for one while it starts
/// (5.6 GiB with five, run 53226824003), and the system and other programs need some too.
const BYTES_A_PAGE_OF_MEMORY: u64 = 3 << 30;
/// The pages of a graphics card that shares the memory, and of a machine that does not say how much
/// it has.
const PAGES_OF_SHARED_MEMORY: u32 = 2;

/// Tells the asset loader how many atlas pages the memory of this machine is enough for. The first
/// atlas is packed before the graphics card is known.
pub fn allow_atlas_pages_by_memory() {
    mako_assets::set_atlas_pages(pages_by_memory(mako_sysmem::total_memory()));
}

/// The same, now that the card is known.
pub(crate) fn allow_pages(device_type: wgpu::DeviceType) {
    let by_memory = pages_by_memory(mako_sysmem::total_memory());
    mako_assets::set_atlas_pages(by_memory.min(pages_by_card(device_type)));
}

fn pages_by_memory(total: Option<u64>) -> u32 {
    total.map_or(PAGES_OF_SHARED_MEMORY, |bytes| {
        u32::try_from(bytes / BYTES_A_PAGE_OF_MEMORY).unwrap_or(u32::MAX)
    })
}

fn pages_by_card(device_type: wgpu::DeviceType) -> u32 {
    if device_type == wgpu::DeviceType::DiscreteGpu {
        mako_assets::MAX_ATLAS_PAGES
    } else {
        PAGES_OF_SHARED_MEMORY
    }
}

/// How many pages of its own width an atlas is high.
pub(crate) fn pages(width: u32, height: u32) -> u32 {
    if height > width && height.is_multiple_of(width) {
        height / width
    } else {
        1
    }
}

/// The finest tile of the atlas, in texels.
fn finest_tile(atlas: &BlockAtlas) -> u32 {
    let width = atlas.image.width as f32;
    atlas
        .tiles
        .values()
        .map(|r| ((r.u1 - r.u0) * width).round() as u32 + 1)
        .max()
        .unwrap_or(0)
}

/// The atlas at half its size. Its tiles stay where their parts of it say.
fn halve(atlas: &BlockAtlas) -> BlockAtlas {
    let mips = atlas.mips.as_ref().map(|mips| {
        let mut rest: Vec<Image> = mips.iter().skip(1).cloned().collect();
        if let Some(last) = rest.last().or_else(|| mips.first()) {
            let next = downsample(last);
            rest.push(next);
        }
        rest
    });
    let image = match atlas.mips.as_ref().and_then(|mips| mips.first()) {
        Some(first) => first.clone(),
        None => downsample(&atlas.image),
    };
    let finest = finest_tile(atlas);
    let [wanted, kept] = atlas.shrunk.unwrap_or([finest, finest]);
    BlockAtlas {
        image,
        tiles: atlas.tiles.clone(),
        mips,
        gutter: atlas.gutter / 2,
        shrunk: Some([wanted, kept / 2]),
    }
}

/// What the device is to hold of an atlas.
pub(crate) struct BlockTexture {
    pub(crate) texture: wgpu::Texture,
    /// A one-page copy of a paged texture, and the level of `texture` it starts at.
    pub(crate) flat: Option<(wgpu::Texture, u32)>,
    /// How many times the atlas was halved to fit the device.
    pub(crate) shift: u32,
    pub(crate) shrunk: Option<[u32; 2]>,
}

/// Uploads `atlas` with `levels` smaller copies, halving it until the device takes it.
pub(crate) fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    atlas: &BlockAtlas,
    levels: u8,
) -> BlockTexture {
    let limits = device.limits();
    let max_side = limits.max_texture_dimension_2d;
    let budget = u64::from(mako_assets::atlas_pages()) * u64::from(MAX_ATLAS_SIZE).pow(2);
    let mut atlas = Cow::Borrowed(atlas);
    let mut shift = 0;
    loop {
        let (width, height) = (atlas.image.width, atlas.image.height);
        let layers = pages(width, height);
        let page_height = height / layers;
        let too_large = width > max_side
            || page_height > max_side
            || layers > limits.max_texture_array_layers
            || u64::from(width) * u64::from(height) > budget;
        if !too_large {
            let chain = chain(&atlas, levels);
            if let Some(texture) = try_upload(device, queue, &chain, layers, width <= 512) {
                let flat = (layers > 1).then(|| flat_copy(device, queue, &chain));
                if let Some([wanted, kept]) = atlas.shrunk.filter(|_| shift > 0) {
                    log::warn!(
                        "the block textures of {wanted} pixels do not fit the graphics card, \
                         {kept} are used"
                    );
                }
                let bytes: usize = chain.iter().map(|image| image.rgba.len()).sum();
                log::info!(
                    "block atlas {width}x{page_height}, {layers} pages, {} MiB",
                    bytes >> 20
                );
                return BlockTexture {
                    texture,
                    flat,
                    shift,
                    shrunk: atlas.shrunk,
                };
            }
            log::warn!("no memory for a {width}x{height} block atlas, halving it");
        }
        atlas = Cow::Owned(halve(&atlas));
        shift += 1;
    }
}

fn chain(atlas: &BlockAtlas, levels: u8) -> Vec<Cow<'_, Image>> {
    match &atlas.mips {
        Some(mips) => std::iter::once(&atlas.image)
            .chain(mips.iter().take(usize::from(levels)))
            .map(Cow::Borrowed)
            .collect(),
        None => mip_chain(&atlas.image, levels),
    }
}

/// `None` if the device has no memory left for it, unless `must` be kept anyway.
fn try_upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    chain: &[Cow<'_, Image>],
    layers: u32,
    must: bool,
) -> Option<wgpu::Texture> {
    let (width, height) = (chain[0].width, chain[0].height / layers);
    // Only an atlas of several pages is large enough to ask.
    let scope =
        (layers > 1 && !must).then(|| device.push_error_scope(wgpu::ErrorFilter::OutOfMemory));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("block atlas"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: layers,
        },
        mip_level_count: chain.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    if let Some(scope) = scope
        && pollster::block_on(scope.pop()).is_some()
    {
        return None;
    }
    for (level, image) in chain.iter().enumerate() {
        let bytes = image.rgba.len() / layers as usize;
        for (layer, rgba) in image.rgba.chunks_exact(bytes).enumerate() {
            write_level(
                queue,
                &texture,
                level as u32,
                layer as u32,
                image.width,
                rgba,
            );
            // The queue keeps a copy of what it was given until it is sent to the card.
            if layers > 1 && level < LARGE_LEVELS {
                queue.submit([]);
                if let Err(error) = device.poll(wgpu::PollType::wait_indefinitely()) {
                    log::warn!("cannot wait for the block atlas: {error}");
                }
            }
        }
    }
    Some(texture)
}

fn write_level(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    level: u32,
    layer: u32,
    width: u32,
    rgba: &[u8],
) {
    let height = (rgba.len() / (width as usize * 4)) as u32;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: layer,
            },
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

/// The first copy of the atlas that is no higher than [`FLAT_SIDE`], and the ones below it.
fn flat_copy(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    chain: &[Cow<'_, Image>],
) -> (wgpu::Texture, u32) {
    let side = FLAT_SIDE.min(device.limits().max_texture_dimension_2d);
    let from = chain
        .iter()
        .position(|image| image.height <= side)
        .unwrap_or(chain.len() - 1);
    let rest = &chain[from..];
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("block atlas copy"),
        size: wgpu::Extent3d {
            width: rest[0].width,
            height: rest[0].height,
            depth_or_array_layers: 1,
        },
        mip_level_count: rest.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, image) in rest.iter().enumerate() {
        write_level(queue, &texture, level as u32, 0, image.width, &image.rgba);
    }
    (texture, from as u32)
}

/// `atlas` no higher than `side`, for what holds it in one piece.
pub(crate) fn flattened(atlas: &BlockAtlas, side: u32) -> BlockAtlas {
    let mut image = Cow::Borrowed(&atlas.image);
    while image.height > side {
        image = Cow::Owned(downsample(&image));
    }
    let halved = image.height != atlas.image.height;
    BlockAtlas {
        image: image.into_owned(),
        tiles: atlas.tiles.clone(),
        mips: atlas.mips.clone().filter(|_| !halved),
        gutter: atlas.gutter,
        shrunk: atlas.shrunk,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mako_assets::UvRect;

    use super::*;

    fn atlas(width: u32, height: u32) -> BlockAtlas {
        BlockAtlas {
            image: Image {
                width,
                height,
                rgba: vec![7; (width * height * 4) as usize],
            },
            tiles: HashMap::from([(
                "stone".to_string(),
                UvRect {
                    u0: 0.5 / width as f32,
                    v0: 0.5 / height as f32,
                    u1: 63.5 / width as f32,
                    v1: 63.5 / height as f32,
                },
            )]),
            mips: None,
            gutter: 0,
            shrunk: None,
        }
    }

    #[test]
    fn a_machine_gets_pages_for_its_memory_and_card() {
        let gib = |count: f64| Some((count * f64::from(1 << 30)) as u64);
        // What systems with 8, 16 and 32 GB say they have.
        assert_eq!(pages_by_memory(gib(7.6)), 2);
        assert_eq!(pages_by_memory(gib(15.3)), 5);
        assert!(pages_by_memory(gib(31.0)) >= mako_assets::MAX_ATLAS_PAGES);
        assert_eq!(pages_by_memory(None), 2);
        assert_eq!(pages_by_card(wgpu::DeviceType::IntegratedGpu), 2);
        assert_eq!(pages_by_card(wgpu::DeviceType::DiscreteGpu), 8);
    }

    #[test]
    fn a_tall_atlas_is_paged() {
        assert_eq!(pages(128, 128), 1);
        assert_eq!(pages(128, 384), 3);
        assert_eq!(pages(128, 200), 1);
        assert_eq!(pages(256, 128), 1);
    }

    #[test]
    fn halving_keeps_the_pages_and_says_what_is_left() {
        let half = halve(&atlas(128, 384));
        assert_eq!((half.image.width, half.image.height), (64, 192));
        assert_eq!(pages(half.image.width, half.image.height), 3);
        assert_eq!(half.shrunk, Some([64, 32]));
        assert_eq!(halve(&half).shrunk, Some([64, 16]));
    }

    #[test]
    fn a_flat_copy_is_no_higher_than_asked() {
        let flat = flattened(&atlas(128, 384), 100);
        assert_eq!((flat.image.width, flat.image.height), (32, 96));
        assert_eq!(flattened(&atlas(128, 128), 128).image.width, 128);
    }
}
