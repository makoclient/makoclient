use winit::window::Icon;

const LOGO: &[u8] = include_bytes!("../../mako-client/assets/icon.png");

pub fn mako_icon() -> Option<Icon> {
    let image = mako_assets::decode_png(LOGO).ok()?;
    Icon::from_rgba(image.rgba, image.width, image.height).ok()
}
