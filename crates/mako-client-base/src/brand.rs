use mako_render::{Color, Ui, Weight, rgb};

const WHITE: u32 = 0xeef4fa;
pub const MARK_ASPECT: f32 = 1.5298;
const MARK_HEIGHT: f32 = 1.45;
const GAP: f32 = 0.5;
const TRACKING: f32 = 0.16;

#[derive(Clone, Copy)]
pub struct Colors {
    pub body: Color,
    pub shade: Color,
    pub word: Color,
}

impl Colors {
    pub fn themed(accent: u32) -> Self {
        let (shade, word) = mako_mods::logo_colors(accent);
        Self {
            body: rgb(WHITE),
            shade: rgb(shade),
            word: rgb(word),
        }
    }

    pub fn flat(color: Color) -> Self {
        Self {
            body: color,
            shade: color,
            word: color,
        }
    }
}

impl Default for Colors {
    fn default() -> Self {
        Self::themed(mako_mods::BRAND_BLUE)
    }
}

const BODY: &[(f32, f32)] = &[
    (0.005, 0.7225),
    (0.0311, 0.6899),
    (0.0587, 0.6584),
    (0.0878, 0.6279),
    (0.118, 0.5984),
    (0.1492, 0.5697),
    (0.1811, 0.5419),
    (0.2134, 0.5148),
    (0.246, 0.4884),
    (0.2792, 0.4627),
    (0.3133, 0.4378),
    (0.348, 0.4137),
    (0.3834, 0.3905),
    (0.4193, 0.3682),
    (0.4557, 0.3468),
    (0.4925, 0.3263),
    (0.5295, 0.307),
    (0.534, 0.2689),
    (0.5337, 0.2304),
    (0.529, 0.1918),
    (0.5205, 0.1534),
    (0.5087, 0.1156),
    (0.4943, 0.0786),
    (0.4777, 0.0429),
    (0.4596, 0.0086),
    (0.5129, 0.009),
    (0.566, 0.0184),
    (0.6183, 0.0354),
    (0.6693, 0.0589),
    (0.7183, 0.0875),
    (0.7648, 0.1201),
    (0.8081, 0.1554),
    (0.8477, 0.1921),
    (0.8895, 0.1842),
    (0.9319, 0.177),
    (0.9747, 0.1707),
    (1.0177, 0.1654),
    (1.0608, 0.1615),
    (1.1038, 0.1591),
    (1.1465, 0.1585),
    (1.1887, 0.1599),
    (1.23, 0.1626),
    (1.2727, 0.1664),
    (1.3163, 0.1717),
    (1.3599, 0.1789),
    (1.4028, 0.1885),
    (1.4442, 0.2009),
    (1.4835, 0.2164),
    (1.5199, 0.2354),
    (1.476, 0.2586),
    (1.4304, 0.2811),
    (1.3836, 0.3021),
    (1.3357, 0.321),
    (1.2872, 0.337),
    (1.2385, 0.3493),
    (1.1897, 0.3572),
    (1.1414, 0.3599),
    (1.0912, 0.3607),
    (1.0411, 0.3632),
    (0.9911, 0.3673),
    (0.9411, 0.3729),
    (0.8914, 0.3799),
    (0.8418, 0.3882),
    (0.7925, 0.3977),
    (0.7434, 0.4083),
    (0.6944, 0.42),
    (0.6457, 0.4328),
    (0.5972, 0.4466),
    (0.5491, 0.4614),
    (0.5013, 0.4773),
    (0.4538, 0.4941),
    (0.4068, 0.5118),
    (0.3603, 0.5305),
    (0.314, 0.5505),
    (0.2684, 0.5721),
    (0.2234, 0.5949),
    (0.1789, 0.6189),
    (0.1348, 0.6439),
    (0.0912, 0.6696),
    (0.0479, 0.6958),
];
const SHADE: &[(f32, f32)] = &[
    (0.1036, 0.7099),
    (0.164, 0.6773),
    (0.2261, 0.6472),
    (0.2895, 0.6194),
    (0.3541, 0.594),
    (0.4195, 0.5708),
    (0.4857, 0.5497),
    (0.5522, 0.5307),
    (0.6189, 0.5136),
    (0.6123, 0.5408),
    (0.6083, 0.5668),
    (0.607, 0.5917),
    (0.6086, 0.6159),
    (0.6132, 0.6395),
    (0.621, 0.6628),
    (0.6321, 0.686),
    (0.6467, 0.7093),
    (0.6545, 0.6846),
    (0.664, 0.6604),
    (0.6752, 0.6368),
    (0.688, 0.6139),
    (0.7022, 0.592),
    (0.7179, 0.571),
    (0.7349, 0.5512),
    (0.7533, 0.5328),
    (0.7727, 0.5155),
    (0.7929, 0.499),
    (0.8139, 0.4835),
    (0.8356, 0.4692),
    (0.8582, 0.4564),
    (0.8817, 0.4453),
    (0.906, 0.4363),
    (0.9311, 0.4295),
    (0.9564, 0.4241),
    (0.9819, 0.4189),
    (1.0075, 0.4142),
    (1.0332, 0.41),
    (1.0589, 0.4065),
    (1.0847, 0.4038),
    (1.1106, 0.4022),
    (1.1364, 0.4017),
    (1.1613, 0.4),
    (1.1863, 0.3952),
    (1.2112, 0.3877),
    (1.2358, 0.3782),
    (1.2602, 0.3673),
    (1.284, 0.3555),
    (1.3073, 0.3433),
    (1.3298, 0.3315),
    (1.3527, 0.3195),
    (1.3757, 0.3075),
    (1.3987, 0.2955),
    (1.4219, 0.2836),
    (1.4451, 0.2718),
    (1.4684, 0.2604),
    (1.4918, 0.2492),
    (1.5152, 0.2384),
    (1.4941, 0.2672),
    (1.4703, 0.2944),
    (1.4443, 0.32),
    (1.4165, 0.3442),
    (1.3873, 0.3669),
    (1.357, 0.3884),
    (1.326, 0.4087),
    (1.2947, 0.4278),
    (1.263, 0.446),
    (1.2307, 0.4632),
    (1.1977, 0.4793),
    (1.1641, 0.4943),
    (1.1301, 0.5084),
    (1.0956, 0.5215),
    (1.0609, 0.5336),
    (1.0258, 0.5447),
    (0.9917, 0.5571),
    (0.9584, 0.573),
    (0.9263, 0.5921),
    (0.896, 0.6143),
    (0.8681, 0.6392),
    (0.8431, 0.6666),
    (0.8215, 0.6962),
    (0.804, 0.7278),
    (0.7935, 0.7605),
    (0.7912, 0.795),
    (0.7961, 0.8304),
    (0.807, 0.8659),
    (0.8228, 0.9006),
    (0.8423, 0.9337),
    (0.8645, 0.9642),
    (0.8881, 0.9914),
    (0.8545, 0.9778),
    (0.8216, 0.9619),
    (0.7895, 0.9441),
    (0.7581, 0.9248),
    (0.7274, 0.9041),
    (0.6974, 0.8825),
    (0.6679, 0.8603),
    (0.6391, 0.8377),
    (0.6106, 0.8143),
    (0.5822, 0.7897),
    (0.5534, 0.7652),
    (0.524, 0.7417),
    (0.4937, 0.7204),
    (0.4621, 0.7022),
    (0.429, 0.6882),
    (0.394, 0.6795),
    (0.3579, 0.6756),
    (0.3214, 0.6752),
    (0.2848, 0.6776),
    (0.2482, 0.6823),
    (0.2117, 0.6885),
    (0.1753, 0.6956),
    (0.1393, 0.7029),
];
const GILL: &[(f32, f32)] = &[
    (1.1394, 0.2358),
    (1.1598, 0.2368),
    (1.1804, 0.2377),
    (1.201, 0.2387),
    (1.2216, 0.2399),
    (1.2421, 0.2414),
    (1.2626, 0.2434),
    (1.2829, 0.2462),
    (1.303, 0.2497),
    (1.2932, 0.2546),
    (1.2828, 0.2588),
    (1.272, 0.2625),
    (1.2609, 0.2658),
    (1.2495, 0.2689),
    (1.2381, 0.2721),
    (1.2267, 0.2754),
    (1.2156, 0.2791),
    (1.2099, 0.2788),
    (1.2008, 0.2756),
    (1.1894, 0.2704),
    (1.1769, 0.2637),
    (1.1644, 0.2562),
    (1.1532, 0.2486),
    (1.1445, 0.2416),
];

pub fn mark_lockup_height(size: f32) -> f32 {
    (size * MARK_HEIGHT).max(size * mako_render::ui::LINE_HEIGHT)
}

pub fn lockup_size(ui: &mut Ui, size: f32, name: bool) -> (f32, f32) {
    let mark_h = size * MARK_HEIGHT;
    let mut width = mark_h * MARK_ASPECT;
    if name {
        width += size * GAP + wordmark_width(ui, size);
    }
    (width, mark_h.max(ui.line_height(size)))
}

pub fn lockup(ui: &mut Ui, (x, y): (f32, f32), size: f32, name: bool, colors: Colors) -> f32 {
    let mark_h = size * MARK_HEIGHT;
    let line = ui.line_height(size);
    let middle = y + mark_h.max(line) / 2.0;
    let mark_w = mark(ui, (x, middle - mark_h / 2.0), mark_h, colors);
    if !name {
        return mark_w;
    }
    let text_x = x + mark_w + size * GAP;
    let at = Some((text_x, middle - line / 2.0));
    mark_w + size * GAP + wordmark(ui, at, size, colors, "CLIENT")
}

pub fn lockup_store(ui: &mut Ui, (x, y): (f32, f32), size: f32, colors: Colors) -> f32 {
    let mark_h = size * MARK_HEIGHT;
    let line = ui.line_height(size);
    let middle = y + mark_h.max(line) / 2.0;
    let mark_w = mark(ui, (x, middle - mark_h / 2.0), mark_h, colors);
    let text_x = x + mark_w + size * GAP;
    let at = Some((text_x, middle - line / 2.0));
    mark_w + size * GAP + wordmark(ui, at, size, colors, "STORE")
}

fn wordmark_width(ui: &mut Ui, size: f32) -> f32 {
    wordmark(ui, None, size, Colors::default(), "CLIENT")
}

fn wordmark(ui: &mut Ui, at: Option<(f32, f32)>, size: f32, colors: Colors, second: &str) -> f32 {
    let tracking = size * TRACKING;
    let space = ui.text_width(" ", size, Weight::Brand);
    let mut buf = [0u8; 4];
    let mut width = 0.0;
    for (index, (word, color)) in [("MAKO", colors.body), (second, colors.word)]
        .into_iter()
        .enumerate()
    {
        if index > 0 {
            width += space + tracking;
        }
        for (i, c) in word.chars().enumerate() {
            if i > 0 {
                width += tracking;
            }
            let glyph = c.encode_utf8(&mut buf);
            if let Some((x, y)) = at {
                ui.text(x + width, y, glyph, size, Weight::Brand, color);
            }
            width += ui.text_width(glyph, size, Weight::Brand);
        }
    }
    width
}

pub fn mark(ui: &mut Ui, (x, y): (f32, f32), height: f32, colors: Colors) -> f32 {
    let scale = ui.scale().max(1.0);
    let step = 1.0 / scale;
    let y = (y * scale).round() / scale;
    for (shape, color) in [
        (BODY, colors.body),
        (SHADE, colors.shade),
        (GILL, colors.shade),
    ] {
        fill(ui, shape, (x, y), height, step, color);
    }
    height * MARK_ASPECT
}

/// Fills a shape whose points are shares of `height`, one row of `step` at a time.
pub fn fill(
    ui: &mut Ui,
    shape: &[(f32, f32)],
    (x, y): (f32, f32),
    height: f32,
    step: f32,
    color: Color,
) {
    let rows = (height / step).ceil() as usize;
    let mut crossings = [0.0f32; 32];
    for row in 0..rows {
        let top = row as f32 * step;
        let level = (top + step / 2.0) / height;
        let mut count = 0;
        for (i, &(ax, ay)) in shape.iter().enumerate() {
            let (bx, by) = shape[(i + 1) % shape.len()];
            if (ay <= level) != (by <= level) && count < crossings.len() {
                crossings[count] = ax + (level - ay) / (by - ay) * (bx - ax);
                count += 1;
            }
        }
        let hits = &mut crossings[..count];
        hits.sort_by(f32::total_cmp);
        for &[left, right] in hits.as_chunks::<2>().0 {
            ui.rect(
                x + left * height,
                y + top,
                (right - left) * height,
                step,
                color,
                0.0,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lockup_width_matches_what_is_drawn() {
        let mut ui = Ui::new();
        ui.begin(1280, 720, 2.0);
        let (width, height) = lockup_size(&mut ui, 7.0, true);
        let drawn = lockup(&mut ui, (10.0, 10.0), 7.0, true, Colors::default());
        assert!((width - drawn).abs() < 0.01);
        assert!(height >= 7.0 * MARK_HEIGHT);
        let (mark_only, _) = lockup_size(&mut ui, 7.0, false);
        assert!(mark_only < width);
    }

    #[test]
    fn themed_colors_change_the_blue_parts_only() {
        let plain = Colors::default();
        assert_eq!(plain.shade, rgb(mako_mods::BRAND_BLUE));
        let pink = Colors::themed(0xe0508a);
        assert_eq!(pink.body, plain.body);
        assert_eq!(pink.shade, rgb(0xe0508a));
        assert_ne!(pink.word, plain.word);
    }

    #[test]
    fn mark_shapes_are_closed_and_inside_the_box() {
        for shape in [BODY, SHADE, GILL] {
            assert!(shape.len() >= 3);
            assert!(
                shape
                    .iter()
                    .all(|&(x, y)| (0.0..=MARK_ASPECT).contains(&x) && (0.0..=1.0).contains(&y))
            );
        }
    }
}
