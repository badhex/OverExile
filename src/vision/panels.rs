use image::RgbImage;

/// Bottom-left launcher anchor and the panel's edge toward the game, in window fractions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuidePanelPosition {
    pub anchor: [f64; 2],
    pub edge: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuidePanels {
    pub inventory: Option<GuidePanelPosition>,
    pub skills: Option<GuidePanelPosition>,
}

/// Locate the Inventory and Skills side windows in the mouse-and-keyboard game UI.
pub fn guide_panels(image: &RgbImage) -> GuidePanels {
    if image.width() < 160 || image.height() < 120 {
        return GuidePanels::default();
    }
    GuidePanels {
        inventory: locate(image, Side::Inventory).or_else(|| inventory_under_tooltip(image)),
        skills: locate(image, Side::Skills),
    }
}

#[derive(Clone, Copy)]
enum Side {
    Inventory,
    Skills,
}

/// Horizontal extent of the native frame and the height of its close button.
#[derive(Clone, Copy)]
struct Frame {
    left: f64,
    width: f64,
    close_y: f64,
}

impl Frame {
    fn x(self, fraction: f64) -> f64 {
        self.left + self.width * fraction
    }

    fn y(self, offset: f64) -> f64 {
        self.close_y + self.width * offset
    }

    fn position(self, image: &RgbImage, anchor_x: f64, y: u32, edge: f64) -> GuidePanelPosition {
        GuidePanelPosition {
            anchor: [
                self.x(anchor_x) / f64::from(image.width()),
                f64::from(y) / f64::from(image.height()),
            ],
            edge: self.x(edge).clamp(0., f64::from(image.width())) / f64::from(image.width()),
        }
    }
}

fn gold([r, g, b]: [u8; 3]) -> bool {
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    r >= 108 && g >= 80 && r >= g && g > b + 14 && 100 * r < 158 * g
}

fn close_red([r, g, b]: [u8; 3]) -> bool {
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    r >= 54 && r > g + 28 && r > b + 24 && 100 * g < 70 * r
}

fn in_bounds(value: f64, extent: u32) -> u32 {
    value.round().clamp(0., f64::from(extent - 1)) as u32
}

// Both windows use a wide gold title plate and a small red close button on
// its right. The measured distance between them provides the native UI scale,
// including when the capture is subsampled or the UI is inset on ultrawide.
fn frame_at(image: &RgbImage, side: Side, first: u32, last: u32, y: u32) -> Option<Frame> {
    let (w, h) = image.dimensions();
    let span = f64::from(last - first);
    let center = f64::from(first) + span / 2.;
    let step = (span / 85.).round().max(1.) as usize;
    let top = in_bounds(f64::from(y) - 0.13 * span, h);
    let bottom = in_bounds(f64::from(y) + 0.13 * span, h);
    let start = in_bounds(center + 0.91 * span, w);
    let end = in_bounds(center + 1.52 * span, w);
    let mut count = 0;
    let (mut sum_x, mut sum_y) = (0., 0.);
    let (mut first_red, mut last_red) = (start, start);
    let button_width = |first, last| f64::from(last - first) <= span * 0.16;
    // The search can extend past the native panel into the animated world.
    // Keep the close button separate from any red object beyond its border.
    for x in (start..=end).step_by(step) {
        if count > 0 && x - last_red > 3 * step as u32 {
            if count >= 3 && button_width(first_red, last_red) {
                break;
            }
            (count, sum_x, sum_y) = (0, 0., 0.);
        }
        for row in (top..=bottom).step_by(step) {
            if close_red(image.get_pixel(x, row).0) {
                if count == 0 {
                    first_red = x;
                }
                last_red = x;
                sum_x += f64::from(x);
                sum_y += f64::from(row);
                count += 1;
            }
        }
    }
    if count < 3 || !button_width(first_red, last_red) {
        return None;
    }
    let (close_x, close_y) = (sum_x / f64::from(count), sum_y / f64::from(count));
    let offset = close_x - center;

    // Use the middle of the plaque at the close button's height. Trim the
    // decorated ends. Dark title lettering can interrupt the center.
    let start = in_bounds(center - 0.55 * offset, w);
    let end = in_bounds(center + 0.55 * offset, w);
    let rows = [-0.014, 0., 0.014].map(|d| in_bounds(close_y + d * offset, h));
    let columns: Vec<u32> = (start..=end)
        .step_by(step)
        .filter(|&x| {
            rows.iter()
                .filter(|&&row| gold(image.get_pixel(x, row).0))
                .count()
                >= 2
        })
        .collect();
    if (columns.len() * step) as f64 <= offset * 0.47 {
        return None;
    }
    let trim = columns.len() / 20;
    let center = (f64::from(columns[trim]) + f64::from(columns[columns.len() - 1 - trim])) / 2.;
    let width = (close_x - center) * 2.24;
    if !(0.30 * f64::from(h)..=1.05 * f64::from(h)).contains(&width) {
        return None;
    }
    let left = center - 0.5 * width;
    let right = center + 0.5 * width;
    let (left, width) = match side {
        Side::Skills if left.abs() <= 0.018 * width => (0., 2. * center),
        Side::Inventory if (right - f64::from(w)).abs() <= 0.018 * width => {
            let width = 2. * (f64::from(w) - center);
            (f64::from(w) - width, width)
        }
        _ => (left, width),
    };
    // Ignore an incomplete menu at the edge of a video or a desktop capture.
    (left >= -1. && left + width <= f64::from(w) + 1.).then_some(Frame {
        left,
        width,
        close_y,
    })
}

fn locate(image: &RgbImage, side: Side) -> Option<GuidePanelPosition> {
    let (w, h) = image.dimensions();
    let (start, end) = match side {
        Side::Skills => (0, w / 2),
        Side::Inventory => (w / 2, w),
    };
    let step = (h / 300).max(1);
    let mut previous: Option<Frame> = None;
    for y in (0..h * 14 / 100).step_by(step as usize) {
        let (mut first, mut last, mut hits) = (start, start, 0);
        for x in (start..end).step_by(step as usize).chain([end]) {
            if x < end && gold(image.get_pixel(x, y).0) {
                if hits == 0 {
                    first = x;
                }
                hits += 1;
                last = x;
                continue;
            }
            if hits == 0 || (x < end && x - last < (h / 115).max(step * 3)) {
                continue;
            }
            let span = last - first;
            let center = f64::from(first) + f64::from(span) / 2.;
            let dense = hits * step * 100 >= span * 63;
            hits = 0;
            if !(h * 11 / 100..=h * 39 / 100).contains(&span)
                || !dense
                || previous.is_some_and(|f| {
                    (center - f.x(0.5)).abs() < 0.12 * f.width
                        && (f64::from(y) - f.close_y).abs() < 0.05 * f.width
                })
            {
                continue;
            }
            if let Some(frame) = frame_at(image, side, first, last, y) {
                let position = match side {
                    Side::Inventory => inventory_position(image, frame),
                    Side::Skills => skills_position(image, frame),
                };
                if position.is_some() {
                    return position;
                }
                previous = Some(frame);
            }
        }
    }
    None
}

// A thin bronze rail rises sharply above or below its darker surroundings.
// Sample all heights (the rail can be one pixel thick after capture) but just
// 21 columns across the panel. Items or a hover can interrupt the rail.
struct Rails<'a> {
    image: &'a RgbImage,
    columns: [u32; 21],
    depth: u32,
}

impl<'a> Rails<'a> {
    fn new(image: &'a RgbImage, frame: Frame) -> Self {
        Self {
            image,
            columns: std::array::from_fn(|i| {
                in_bounds(frame.x(0.1 + 0.04 * i as f64), image.width())
            }),
            depth: (frame.width * 0.0045).round().max(1.) as u32,
        }
    }

    fn hits(&self, y: u32) -> usize {
        let image = self.image;
        if y < self.depth || y + self.depth >= image.height() {
            return 0;
        }
        // A one-pixel bag rim can average below 30 after a small frame is
        // resized and sampled again, while its relative contrast survives.
        let (minimum, contrast) = if self.depth == 1 { (20, 9) } else { (32, 14) };
        self.columns
            .iter()
            .filter(|&&x| {
                let [r, g, b] = image.get_pixel(x, y).0.map(i16::from);
                if r < minimum || r + 3 < g || g + 2 < b || r < b + 4 {
                    return false;
                }
                let above = image.get_pixel(x, y - self.depth)[0];
                let below = image.get_pixel(x, y + self.depth)[0];
                r >= i16::from(above.min(below)) + contrast
            })
            .count()
    }

    fn near(&self, y: f64, tolerance: f64, needed: usize) -> Option<u32> {
        let top = in_bounds(y - tolerance, self.image.height());
        let bottom = in_bounds(y + tolerance, self.image.height());
        let center = in_bounds(y, self.image.height());
        (top..=bottom)
            .map(|row| (row, self.hits(row)))
            .filter(|&(_, score)| score >= needed)
            .max_by_key(|&(row, score)| (score, std::cmp::Reverse(row.abs_diff(center))))
            .map(|(row, _)| row)
    }
}

fn inventory_position(image: &RgbImage, frame: Frame) -> Option<GuidePanelPosition> {
    // The gold haloes in the equipment artwork flank the helmet. They remain
    // visible with empty or equipped gear. Accept one under a partial tooltip
    // only when the backpack's evenly spaced rows provide additional proof.
    let haloes = [0.345, 0.654]
        .into_iter()
        .filter(|&cx| {
            let mut gold_samples = 0;
            for i in 0..7 {
                for j in 0..5 {
                    let x = in_bounds(frame.x(cx - 0.037 + 0.012 * f64::from(i)), image.width());
                    let y = in_bounds(frame.y(0.08 + 0.013 * f64::from(j)), image.height());
                    gold_samples += usize::from(gold(image.get_pixel(x, y).0));
                }
            }
            gold_samples >= 8
        })
        .count();
    if haloes == 0 {
        return None;
    }
    let rails = Rails::new(image, frame);
    let (top, _) = backpack(&rails, frame, usize::from(haloes == 1))?;
    Some(frame.position(image, 0.025, top.saturating_sub(rails.depth), 0.))
}

fn backpack(rails: &Rails<'_>, frame: Frame, required_dividers: usize) -> Option<(u32, u32)> {
    let top = rails.near(frame.y(0.777), 0.020 * frame.width, 12)?;
    let bottom = rails.near(
        f64::from(top) + 0.405 * frame.width,
        0.019 * frame.width,
        12,
    )?;
    let dividers = (1..5)
        .filter(|&i| {
            let y = f64::from(top) + (0.008 + 0.079 * f64::from(i)) * frame.width;
            rails.near(y, 0.012 * frame.width, 10).is_some()
        })
        .take(required_dividers)
        .count();
    (dividers == required_dividers).then_some((top, bottom))
}

// An equipped item's tooltip can cover the entire title and both helmet
// ornaments. Look for the exposed close button on the right-docked frame,
// the two different flask colours, and three dividers of the five-row bag.
fn inventory_under_tooltip(image: &RgbImage) -> Option<GuidePanelPosition> {
    let (w, h) = image.dimensions();
    for y in (h * 4 / 100..h * 11 / 100).step_by((h / 850).max(1) as usize) {
        let width = f64::from(y) / 0.102;
        if width > f64::from(w) {
            continue;
        }
        let frame = Frame {
            left: f64::from(w) - width,
            width,
            close_y: f64::from(y),
        };
        if ![0.942, 0.950, 0.958]
            .into_iter()
            .any(|x| close_red(image.get_pixel(in_bounds(frame.x(x), w), y).0))
        {
            continue;
        }
        let flask = |center, color: fn([u8; 3]) -> bool| {
            let mut hits = 0;
            for dx in [-0.014, 0., 0.014] {
                for height in [0.776, 0.797, 0.814] {
                    let x = in_bounds(frame.x(center + dx), w);
                    let y = in_bounds(width * height, h);
                    hits += usize::from(color(image.get_pixel(x, y).0));
                }
            }
            hits >= 3
        };
        if !flask(0.303, close_red)
            || !flask(0.697, |p| {
                let [r, g, b] = p.map(i32::from);
                b >= 50 && b > r + 32 && 100 * b > 125 * g
            })
        {
            continue;
        }
        let rails = Rails::new(image, frame);
        if let Some((top, bottom)) = backpack(&rails, frame, 3) {
            // Both grid edges measure the top-anchored frame independently.
            let width = (f64::from(top) + f64::from(bottom)) / (0.879 + 1.284);
            let frame = Frame {
                width,
                left: f64::from(w) - width,
                ..frame
            };
            return Some(frame.position(image, 0.025, top.saturating_sub(rails.depth), 0.));
        }
    }
    None
}

fn skills_position(image: &RgbImage, frame: Frame) -> Option<GuidePanelPosition> {
    let rails = Rails::new(image, frame);
    // Two raised rules enclose Support Gem Capacity. Below that fixed
    // strip, equally spaced skill cards scroll independently of the title.
    rails.near(frame.y(0.039), 0.012 * frame.width, 14)?;
    let list = rails.near(frame.y(0.132), 0.014 * frame.width, 14)?;
    let pitch = 0.223 * frame.width;
    let end = in_bounds(f64::from(list) + 2.5 * pitch, image.height());
    let repeated = (list + rails.depth..end).any(|y| {
        rails.hits(y) >= 13
            && rails
                .near(f64::from(y) + pitch, 0.012 * frame.width, 13)
                .is_some()
            && rails
                .near(f64::from(y) + 2. * pitch, 0.019 * frame.width, 13)
                .is_some()
    });
    repeated.then(|| frame.position(image, 0.077, list, 1.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    // Draw only the structural landmarks of a 333 px native panel. Nothing
    // in the scene behind the panel identifies the passive tree.
    const BRASS: Rgb<u8> = Rgb([92, 75, 50]);

    fn rect(image: &mut RgbImage, x: u32, y: u32, w: u32, h: u32, color: Rgb<u8>) {
        for row in y..y + h {
            for col in x..x + w {
                image.put_pixel(col, row, color);
            }
        }
    }

    fn header(image: &mut RgbImage, left: u32) {
        rect(image, left, 0, 333, 433, Rgb([17, 16, 14]));
        rect(image, left + 104, 27, 124, 15, Rgb([229, 199, 131]));
        rect(image, left + 309, 29, 10, 10, Rgb([137, 31, 12]));
    }

    fn inventory(image: &mut RgbImage, left: u32) {
        header(image, left);
        // The equipment artwork has gold haloes flanking the helmet.
        for x in [114, 217] {
            rect(image, left + x - 8, 63, 16, 12, Rgb([176, 148, 82]));
        }
        for y in [292, 295, 321, 348, 374, 400, 427] {
            rect(image, left + 8, y, 317, 2, BRASS);
        }
        for col in 0..=12 {
            rect(image, left + 8 + col * 26, 295, 1, 132, BRASS);
        }
    }

    fn skills(image: &mut RgbImage, left: u32, scroll: u32) {
        header(image, left);
        for y in [45, 47, 74, 78] {
            rect(image, left + 5, y, 323, 2, BRASS);
        }
        for row in 0..5 {
            let top = 91 + row * 74 - scroll;
            for y in [top, top + 26, top + 63] {
                if (81..425).contains(&y) {
                    rect(image, left + 25, y, 283, 2, BRASS);
                }
            }
        }
    }

    fn check_position(
        position: Option<GuidePanelPosition>,
        dimensions: (u32, u32),
        anchor: [f64; 2],
        edge: f64,
        tolerance: f64,
    ) {
        let position = position.expect("visible native panel");
        let (w, h) = (f64::from(dimensions.0), f64::from(dimensions.1));
        let observed = [
            position.anchor[0] * w,
            position.anchor[1] * h,
            position.edge * w,
        ];
        for (got, want) in observed.into_iter().zip([anchor[0], anchor[1], edge]) {
            assert!(
                (got - want).abs() <= tolerance,
                "got {observed:?}, expected {anchor:?} edge {edge}"
            );
        }
    }

    const SAMPLING: [(u32, u32, u32); 5] = [(1, 0, 0), (2, 0, 0), (2, 1, 0), (2, 0, 1), (2, 1, 1)];

    fn sampled(image: &RgbImage, step: u32, dx: u32, dy: u32) -> RgbImage {
        RgbImage::from_fn(
            (image.width() - dx).div_ceil(step),
            (image.height() - dy).div_ceil(step),
            |x, y| *image.get_pixel(x * step + dx, y * step + dy),
        )
    }

    #[test]
    fn locates_both_panels_independently_of_the_screen_center_and_scroll_position() {
        // Inset both frames horizontally and make the window ultrawide.
        let mut frame = RgbImage::from_pixel(1280, 540, Rgb([40, 51, 38]));
        inventory(&mut frame, 900);
        for scroll in [0, 31] {
            skills(&mut frame, 19, scroll);
            for (step, dx, dy) in SAMPLING {
                let found = guide_panels(&sampled(&frame, step, dx, dy));
                check_position(found.skills, frame.dimensions(), [44., 78.], 352., 5.);
                check_position(found.inventory, frame.dimensions(), [908., 291.], 900., 5.);
            }
        }
    }

    #[test]
    fn inventory_hover_can_hide_the_title_and_helmet_while_the_backpack_stays_visible() {
        let mut frame = RgbImage::new(960, 540);
        inventory(&mut frame, 627);
        rect(&mut frame, 627, 14, 248, 125, Rgb([5, 5, 6]));
        rect(&mut frame, 722, 254, 13, 19, Rgb([152, 25, 20]));
        rect(&mut frame, 852, 255, 14, 20, Rgb([22, 57, 157]));
        for (step, dx, dy) in SAMPLING {
            let panels = guide_panels(&sampled(&frame, step, dx, dy));
            check_position(panels.inventory, frame.dimensions(), [635., 291.], 627., 6.);
        }

        // The close button and a pair of coloured objects alone are insufficient.
        rect(&mut frame, 628, 286, 331, 144, Rgb([18, 20, 17]));
        assert_eq!(guide_panels(&frame), GuidePanels::default());
    }

    #[test]
    fn skills_close_button_is_recognized_next_to_red_objects_in_the_game_world() {
        let mut frame = RgbImage::new(960, 540);
        skills(&mut frame, 0, 0);
        rect(&mut frame, 335, 22, 6, 24, Rgb([130, 52, 12]));
        for (step, dx, dy) in SAMPLING {
            let panels = guide_panels(&sampled(&frame, step, dx, dy));
            check_position(panels.skills, frame.dimensions(), [25., 78.], 333., 5.);
        }
    }

    #[test]
    fn skills_survives_dim_or_occluded_first_rows() {
        let mut frame = RgbImage::new(960, 540);
        skills(&mut frame, 0, 0);
        rect(&mut frame, 25, 81, 283, 156, Rgb([19, 17, 15]));
        for (step, dx, dy) in SAMPLING {
            let panels = guide_panels(&sampled(&frame, step, dx, dy));
            check_position(panels.skills, frame.dimensions(), [25., 78.], 333., 5.);
        }
    }

    #[test]
    fn a_shared_game_window_header_or_a_grid_alone_cannot_identify_either_panel() {
        let mut frame = RgbImage::new(960, 540);
        // A stash on the left and a different panel on the right.
        inventory(&mut frame, 0);
        skills(&mut frame, 627, 0);
        assert_eq!(guide_panels(&frame), GuidePanels::default());
        // A correctly positioned grid needs the distinct equipment artwork.
        inventory(&mut frame, 627);
        rect(&mut frame, 627, 51, 333, 40, Rgb([25, 23, 20]));
        assert_eq!(guide_panels(&frame), GuidePanels::default());
        // A tooltip or world texture with repeated rules lacks a native title.
        skills(&mut frame, 0, 0);
        inventory(&mut frame, 627);
        rect(&mut frame, 0, 0, 960, 43, Rgb([6, 8, 15]));
        assert_eq!(guide_panels(&frame), GuidePanels::default());
        assert_eq!(guide_panels(&RgbImage::new(0, 0)), GuidePanels::default());
    }

    #[test]
    #[ignore = "requires OVEREXILE_GUIDE_INVENTORY_IMAGE and OVEREXILE_GUIDE_SKILLS_IMAGE"]
    fn replay_real_panel_captures() {
        for (env, inventory_open) in [
            ("OVEREXILE_GUIDE_INVENTORY_IMAGE", true),
            ("OVEREXILE_GUIDE_SKILLS_IMAGE", false),
        ] {
            let frame = image::open(std::env::var(env).unwrap())
                .unwrap()
                .into_rgb8();
            for (step, dx, dy) in SAMPLING {
                let input = sampled(&frame, step, dx, dy);
                let start = std::time::Instant::now();
                let panels = guide_panels(&input);
                eprintln!(
                    "{env} {:?} phase ({dx}, {dy}): {panels:?} in {:?}",
                    input.dimensions(),
                    start.elapsed()
                );
                assert_eq!(panels.inventory.is_some(), inventory_open);
                assert_eq!(panels.skills.is_some(), !inventory_open);
            }
        }
    }
}
