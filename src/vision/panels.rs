use super::titles::{self, Heading};
use crate::game::Game;
use image::RgbImage;

#[path = "gemcutting.rs"]
mod gemcutting;
pub use gemcutting::GemcuttingPanel;
#[path = "poe1_panels.rs"]
mod poe1;

/// Top corner of the launcher nearest the game center and the panel's inner edge, in window fractions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuidePanelPosition {
    pub anchor: [f64; 2],
    pub edge: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GuidePanels {
    pub inventory: Option<GuidePanelPosition>,
    pub skills: Option<GuidePanelPosition>,
    pub gemcutting: Option<GemcuttingPanel>,
}

/// Locate the Inventory and Skills side windows in the mouse-and-keyboard game UI.
pub fn guide_panels(image: &RgbImage) -> GuidePanels {
    guide_panels_for(image, Game::Poe2)
}

pub fn guide_panels_for(image: &RgbImage, game: Game) -> GuidePanels {
    GuidePanelTracker::default().detect_for(image, game)
}

/// Recheck the exposed panel landmarks at their last measured positions on each capture.
#[derive(Default)]
pub struct GuidePanelTracker {
    inventory: Option<Frame>,
    skills: Option<TrackedSkills>,
    gemcutting: Option<gemcutting::Frame>,
    poe1_character: Option<Frame>,
    game: Option<Game>,
    size: (u32, u32),
}

impl GuidePanelTracker {
    pub fn detect(&mut self, image: &RgbImage) -> GuidePanels {
        self.detect_for(image, Game::Poe2)
    }

    pub fn reset_guide_headers(&mut self, [inventory, skills]: [bool; 2]) {
        if inventory {
            self.inventory = None;
        }
        if skills {
            self.skills = None;
        }
    }

    /// Inventory follows its printed heading on every capture. Skills and
    /// Gemcutting admit on their titles and can persist under a tooltip.
    pub fn detect_presented(&mut self, image: &RgbImage, game: Game) -> GuidePanels {
        self.detect_panels(image, game, true)
    }

    pub fn detect_for(&mut self, image: &RgbImage, game: Game) -> GuidePanels {
        self.detect_panels(image, game, false)
    }

    fn detect_panels(&mut self, image: &RgbImage, game: Game, presented: bool) -> GuidePanels {
        let size = image.dimensions();
        if self.size != size || self.game != Some(game) {
            *self = Self {
                size,
                game: Some(game),
                ..Self::default()
            };
        }
        if size.0 < 160 || size.1 < 120 {
            return GuidePanels::default();
        }
        self.inventory = if presented {
            let heading = match game {
                Game::Poe1 => Heading::Poe1Inventory,
                Game::Poe2 => Heading::Poe2Inventory,
            };
            side_heading(image, Side::Inventory, self.inventory, heading)
        } else if game == Game::Poe1 {
            poe1::inventory(image, self.inventory)
        } else {
            self.inventory
                .filter(|&frame| inventory_still_visible(image, frame))
                .or_else(|| {
                    locate(image, Side::Inventory, |frame| {
                        inventory_below_header(image, frame).then_some(frame)
                    })
                })
                .or_else(|| inventory_under_tooltip(image))
        };
        if game == Game::Poe1 {
            return poe1::detect(image, self.inventory, &mut self.poe1_character, presented);
        }
        self.skills = TrackedSkills::detect(self.skills.take(), image, presented);
        let skills = self.skills.as_ref().map(|tracked| tracked.frame);
        self.gemcutting = gemcutting::detect_for(image, self.gemcutting, presented);
        let gemcutting = self.gemcutting.map(|frame| frame.panel(size));
        let Some(reference) = self.inventory.or(skills) else {
            return GuidePanels {
                gemcutting,
                ..Default::default()
            };
        };
        // The gold strip and the corresponding Skills trim share a baseline.
        // A tooltip may cover either rail, or both.
        let rim = self
            .inventory
            .and_then(|f| f.footer_rim(image, Side::Inventory))
            .or_else(|| {
                self.skills
                    .as_mut()
                    .and_then(|tracked| tracked.footer(image))
            })
            .map(f64::from)
            .unwrap_or_else(|| reference.y(Frame::FOOTER_OFFSET));
        let top = f64::from(in_bounds(rim + 0.010 * reference.width, size.1)) / f64::from(size.1);
        GuidePanels {
            inventory: self
                .inventory
                .map(|frame| frame.launcher(size.0, Side::Inventory, top)),
            skills: skills.map(|frame| frame.launcher(size.0, Side::Skills, top)),
            gemcutting,
        }
    }
}

#[derive(Clone, Copy)]
enum Side {
    Inventory,
    Skills,
}

/// Horizontal extent of the native frame and the height of its close button.
#[derive(Clone, Copy, PartialEq)]
struct Frame {
    left: f64,
    width: f64,
    close_y: f64,
}

impl Frame {
    // Distance from the close button to the gold strip, in panel widths.
    const FOOTER_OFFSET: f64 = 1.245;

    fn x(self, fraction: f64) -> f64 {
        self.left + self.width * fraction
    }

    fn y(self, offset: f64) -> f64 {
        self.close_y + self.width * offset
    }

    fn footer_rim(self, image: &RgbImage, side: Side) -> Option<u32> {
        // Sample the inner half, away from the resource globe on the outer edge.
        let (start, end) = match side {
            Side::Inventory => (0.04, 0.49),
            Side::Skills => (0.51, 0.96),
        };
        let mut rails = Rails::across(image, self, start, end);
        rails.kind = Rail::Divider;
        rails.near(self.y(Self::FOOTER_OFFSET), 0.028 * self.width, 13)
    }

    fn launcher(self, width: u32, side: Side, top: f64) -> GuidePanelPosition {
        let (corner, edge) = match side {
            Side::Inventory => (0.025, 0.),
            Side::Skills => (0.975, 1.),
        };
        GuidePanelPosition {
            anchor: [(self.x(corner) / f64::from(width)).clamp(0., 1.), top],
            edge: (self.x(edge) / f64::from(width)).clamp(0., 1.),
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

pub(super) fn in_bounds(value: f64, extent: u32) -> u32 {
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

fn locate<T>(image: &RgbImage, side: Side, identify: impl Fn(Frame) -> Option<T>) -> Option<T> {
    let mut previous: Option<Frame> = None;
    scan_title_plates(image, side, |first, last, y| {
        let center = (f64::from(first) + f64::from(last)) / 2.;
        if previous.is_some_and(|f| {
            (center - f.x(0.5)).abs() < 0.12 * f.width
                && (f64::from(y) - f.close_y).abs() < 0.05 * f.width
        }) {
            return None;
        }
        let frame = frame_at(image, side, first, last, y)?;
        previous = Some(frame);
        identify(frame)
    })
}

fn scan_title_plates<T>(
    image: &RgbImage,
    side: Side,
    mut identify: impl FnMut(u32, u32, u32) -> Option<T>,
) -> Option<T> {
    let (w, h) = image.dimensions();
    let (start, end) = match side {
        Side::Skills => (0, w / 2),
        Side::Inventory => (w / 2, w),
    };
    let step = (h / 300).max(1);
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
            let dense = hits * step * 100 >= span * 63;
            hits = 0;
            if !(h * 11 / 100..=h * 39 / 100).contains(&span) || !dense {
                continue;
            }
            if let Some(found) = identify(first, last, y) {
                return Some(found);
            }
        }
    }
    None
}

// A thin bronze rail rises sharply above or below its darker surroundings.
// Sample all heights (the rail can be one pixel thick after capture) but just
// 21 columns across the panel. Items or a hover can interrupt the rail.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rail {
    Rim,
    Divider,
    ThinDivider,
}

struct Rails<'a> {
    image: &'a RgbImage,
    columns: [u32; 21],
    depth: u32,
    kind: Rail,
}

impl<'a> Rails<'a> {
    fn new(image: &'a RgbImage, frame: Frame) -> Self {
        Self::across(image, frame, 0.1, 0.9)
    }

    fn across(image: &'a RgbImage, frame: Frame, start: f64, end: f64) -> Self {
        let depth = (frame.width * 0.0045).round().max(1.) as u32;
        Self {
            image,
            columns: std::array::from_fn(|i| {
                in_bounds(
                    frame.x(start + (end - start) * i as f64 / 20.),
                    image.width(),
                )
            }),
            depth,
            kind: Rail::Rim,
        }
    }

    fn hits(&self, y: u32) -> usize {
        let image = self.image;
        if y < self.depth || y + self.depth >= image.height() {
            return 0;
        }
        let (minimum, contrast) = match self.kind {
            Rail::Rim if self.depth == 1 => (20, 9),
            Rail::Rim => (32, 14),
            _ => (14, 7),
        };
        self.columns
            .iter()
            .filter(|&&x| {
                let [r, g, b] = image.get_pixel(x, y).0.map(i16::from);
                if r < minimum || r + 3 < g || g + 2 < b || r < b + 4 {
                    return false;
                }
                let above = image.get_pixel(x, y - self.depth)[0];
                let below = image.get_pixel(x, y + self.depth)[0];
                let neighbor = if self.kind == Rail::ThinDivider {
                    above.max(below)
                } else {
                    above.min(below)
                };
                r >= i16::from(neighbor) + contrast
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

fn helmet_haloes(image: &RgbImage, frame: Frame) -> usize {
    [0.345, 0.654]
        .into_iter()
        .filter(|&cx| {
            let mut gold_samples = 0;
            let mut gold_below = 0;
            for i in 0..7 {
                for j in 0..5 {
                    let x = in_bounds(frame.x(cx - 0.037 + 0.012 * f64::from(i)), image.width());
                    let row = 0.08 + 0.013 * f64::from(j);
                    let y = in_bounds(frame.y(row), image.height());
                    gold_samples += usize::from(gold(image.get_pixel(x, y).0));
                    let below = in_bounds(frame.y(row + 0.09), image.height());
                    gold_below += usize::from(gold(image.get_pixel(x, below).0));
                }
            }
            // Each gold halo ends above the grey statue. A sunlit patch of
            // ground can cover both ornaments and continue straight below.
            gold_samples >= 8 && gold_samples * 2 >= gold_below * 3
        })
        .count()
}

fn mana_blue([r, g, b]: [u8; 3]) -> bool {
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    b >= 50 && b > r + 32 && 100 * b > 125 * g
}

fn flask_visible(image: &RgbImage, frame: Frame, center: f64, color: fn([u8; 3]) -> bool) -> bool {
    let mut hits = 0;
    for dx in [-0.014, 0., 0.014] {
        let x = in_bounds(frame.x(center + dx), image.width());
        for dy in [0.674, 0.695, 0.712] {
            let y = in_bounds(frame.y(dy), image.height());
            hits += usize::from(color(image.get_pixel(x, y).0));
        }
    }
    hits >= 3
}

fn flasks(image: &RgbImage, frame: Frame) -> usize {
    usize::from(flask_visible(image, frame, 0.303, close_red))
        + usize::from(flask_visible(image, frame, 0.697, mana_blue))
}

fn inventory_below_header(image: &RgbImage, frame: Frame) -> bool {
    // The two ends of the raised title plaque stand out from the trim above
    // and below. Desert terrain often matches the plaque and close-button
    // colors but lacks their horizontal outline.
    let above = in_bounds(frame.y(-0.036), image.height());
    let middle = in_bounds(frame.close_y, image.height());
    let below = in_bounds(frame.y(0.042), image.height());
    let shoulder = |start: f64| {
        (0..6)
            .filter(|&i| {
                let x = in_bounds(frame.x(start + 0.015 * f64::from(i)), image.width());
                let pixel = image.get_pixel(x, middle).0;
                let surround = image.get_pixel(x, above)[0].max(image.get_pixel(x, below)[0]);
                gold(pixel) && pixel[0].saturating_sub(surround) >= 35
            })
            .count()
            >= 3
    };
    if !shoulder(0.335) || !shoulder(0.59) {
        return false;
    }
    // The title and close button have already fixed the frame. Its paired
    // helmet artwork or an ornament and a flask survive a covered backpack.
    let haloes = helmet_haloes(image, frame);
    if haloes == 2 {
        return true;
    }
    let flasks = flasks(image, frame);
    let equipment = haloes == 1 && flasks >= 1;
    equipment
        || ((haloes == 1 || flasks == 2) && exposed_backpack(image, frame, Rail::Divider).is_some())
}

// Recheck the last measured frame in its actual location, including on
// ultrawide displays. Never retain it solely because it was open before.
fn inventory_still_visible(image: &RgbImage, frame: Frame) -> bool {
    let equipment = helmet_haloes(image, frame) + flasks(image, frame);
    equipment >= 3 || (equipment > 0 && exposed_backpack(image, frame, Rail::Rim).is_some())
}

fn backpack(mut rails: Rails<'_>, frame: Frame, detail: Rail) -> Option<(u32, u32)> {
    let top = rails.near(frame.y(0.777), 0.020 * frame.width, 12)?;
    let bottom = rails.near(
        f64::from(top) + 0.405 * frame.width,
        0.019 * frame.width,
        12,
    )?;
    if detail == Rail::Rim {
        return Some((top, bottom));
    }
    // After confirming both outer rims, match the thinner internal seams.
    // Half-resolution captures can retain only the darker edge of a seam.
    rails.kind = detail;
    let needed = if detail == Rail::ThinDivider { 13 } else { 10 };
    let dividers = (1..5)
        .filter(|&i| {
            let y = f64::from(top) + (0.008 + 0.079 * f64::from(i)) * frame.width;
            rails.near(y, 0.012 * frame.width, needed).is_some()
        })
        .take(3)
        .count();
    (dividers == 3).then_some((top, bottom))
}

// A tall tooltip can cover over half the bag. Check both rims and the
// any required dividers on the same exposed part of the grid.
fn exposed_backpack(image: &RgbImage, frame: Frame, detail: Rail) -> Option<(u32, u32)> {
    [(0.06, 0.31), (0.69, 0.94), (0.37, 0.63)]
        .into_iter()
        .find_map(|(start, end)| backpack(Rails::across(image, frame, start, end), frame, detail))
}

// A visible flask or the right edge fixes the candidate's horizontal position.
// The backpack rims measure the UI scale independently of the flask height.
fn inventory_at_landmark(image: &RgbImage, width: f64, x: f64, fraction: f64) -> Option<Frame> {
    let w = f64::from(image.width());
    let frame = Frame {
        left: x - fraction * width,
        width,
        close_y: 0.102 * width,
    };
    let visible_flasks = flasks(image, frame);
    if visible_flasks == 0 || (visible_flasks == 1 && helmet_haloes(image, frame) == 0) {
        return None;
    }
    // Away from the screen edge, reject broad stripes in the world: an
    // interior seam must rise above both neighbors across most of the strip.
    let detail = if fraction == 1. {
        Rail::Divider
    } else {
        Rail::ThinDivider
    };
    let (top, bottom) = exposed_backpack(image, frame, detail)?;
    let width = (f64::from(top) + f64::from(bottom)) / (0.879 + 1.284);
    (width <= w).then(|| Frame {
        left: (x - fraction * width).clamp(0., w - width),
        width,
        close_y: 0.102 * width,
    })
}

// A tooltip can hide the title and close button before the first capture.
// Check the usual right dock, then the exposed flask on either side of an
// inset inventory. A colour run by itself never establishes a panel.
fn inventory_under_tooltip(image: &RgbImage) -> Option<Frame> {
    let (w, h) = image.dimensions();
    let widths = (h * 4 / 100..h * 11 / 100)
        .step_by((h / 850).max(1) as usize)
        .map(|y| f64::from(y) / 0.102)
        .filter(|&width| width <= f64::from(w));
    for width in widths.clone() {
        if let Some(frame) = inventory_at_landmark(image, width, f64::from(w), 1.) {
            return Some(frame);
        }
    }
    for width in widths {
        let y = in_bounds(0.797 * width, h);
        let step = (0.012 * width).round().max(1.) as u32;
        for (fraction, color) in [
            (0.303, close_red as fn([u8; 3]) -> bool),
            (0.697, mana_blue),
        ] {
            let start = in_bounds(f64::from(w) * 0.5 + (fraction - 0.5) * width, w);
            let end = in_bounds(f64::from(w) - (1. - fraction) * width, w);
            let mut run = None;
            for x in (start..=end).step_by(step as usize).chain([end + 1]) {
                if x <= end && color(image.get_pixel(x, y).0) {
                    let (first, _) = run.unwrap_or((x, x));
                    run = Some((first, x));
                } else if let Some((first, last)) = run.take() {
                    if f64::from(last - first) <= 0.075 * width {
                        let center = (f64::from(first) + f64::from(last)) * 0.5;
                        if let Some(frame) = inventory_at_landmark(image, width, center, fraction) {
                            return Some(frame);
                        }
                    }
                }
            }
        }
    }
    None
}

fn skills_frame(image: &RgbImage, frame: Frame) -> Option<Frame> {
    if skills_title(image, frame) {
        return Some(frame);
    }
    let rails = Rails::new(image, frame);
    let list = capacity_bar(&rails, frame)?;
    (skill_caption(image, frame) || repeated_skill_rows(&rails, frame, list)).then_some(frame)
}

fn localized_title(image: &RgbImage, frame: Frame, heading: Heading) -> bool {
    titles::printed(
        image,
        heading,
        frame.x(0.5),
        frame.y(0.004),
        frame.width / 444.,
        None,
    )
    .is_some()
}

fn skills_title(image: &RgbImage, frame: Frame) -> bool {
    english_skills_title(image, frame) || localized_title(image, frame, Heading::Poe2Skills)
}

// Match the lettering itself on the native gold plaque. The four rows give
// the ink density of the English small-cap word "Skills", left to right.
// Normalizing the printed bounds removes the subpixel shift in the header
// measurement and keeps lettering from other native panels distinct.
fn english_skills_title(image: &RgbImage, frame: Frame) -> bool {
    let (w, h) = image.dimensions();
    let center = in_bounds(frame.y(0.004), h);
    let paper = [0.42, 0.435, 0.565, 0.58]
        .into_iter()
        .filter(|&x| gold(image.get_pixel(in_bounds(frame.x(x), w), center).0))
        .count();
    if paper < 3 {
        return false;
    }

    let middle = in_bounds(frame.y(-0.001), h)..=in_bounds(frame.y(0.011), h);
    let needed = ((middle.end() - middle.start() + 1) as f64 * 0.12)
        .round()
        .max(1.) as usize;
    let mut letters = (in_bounds(frame.x(0.392), w)..=in_bounds(frame.x(0.608), w)).filter(|&x| {
        middle
            .clone()
            .filter(|&y| image.get_pixel(x, y)[0] < 128)
            .take(needed)
            .count()
            == needed
    });
    let Some(left) = letters.next() else {
        return false;
    };
    let width = letters.next_back().unwrap_or(left) - left + 1;
    if !(0.071 * frame.width..=0.111 * frame.width).contains(&f64::from(width)) {
        return false;
    }
    // Use the common cap height; the initial S also has fine serifs
    // extending above and below the smaller capital letters.
    let needed = (f64::from(width) * 0.073).round().max(2.) as usize;
    let text_row = |y| {
        (left..left + width)
            .filter(|&x| image.get_pixel(x, y)[0] < 128)
            .take(needed)
            .count()
            == needed
    };
    if !text_row(center) {
        return false;
    }
    let (mut top, mut bottom) = (center, center);
    while top > in_bounds(frame.y(-0.014), h) && text_row(top - 1) {
        top -= 1;
    }
    while bottom < in_bounds(frame.y(0.021), h) && text_row(bottom + 1) {
        bottom += 1;
    }
    let height = bottom - top + 1;
    if !(0.011 * frame.width..=0.029 * frame.width).contains(&f64::from(height)) {
        return false;
    }

    let ink = image::GrayImage::from_fn(width, height, |x, y| {
        image::Luma([180u8.saturating_sub(image.get_pixel(left + x, top + y)[0])])
    });
    const SKILLS: &[u8; 96] = b"\
        820075151064181007300524\
        373066200063171007200541\
        028366520063171007200047\
        104364252075194318532325";
    matches_title_ink(&ink, SKILLS, 0.50)
}

fn side_heading(
    image: &RgbImage,
    side: Side,
    previous: Option<Frame>,
    heading: Heading,
) -> Option<Frame> {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let width = h * (444. / 720.);
    let standard = Frame {
        left: match side {
            Side::Inventory => w - width,
            Side::Skills => 0.,
        },
        width,
        close_y: h * (45. / 720.),
    };
    let mut measured: Vec<Frame> = Vec::new();
    let mut matches = |frame: Frame| {
        let english = match heading {
            Heading::Poe1Inventory | Heading::Poe2Inventory => inventory_title(image, frame),
            Heading::Poe2Skills => english_skills_title(image, frame),
            _ => false,
        };
        if english {
            return Some(frame);
        }
        // Consecutive rows of one plaque often yield the same frame. Its
        // lettering already received the full localized alignment tolerance.
        if measured.iter().any(|f| {
            (f.x(0.5) - frame.x(0.5)).abs() < 0.004 * frame.width
                && (f.close_y - frame.close_y).abs() < 0.007 * frame.width
                && (f.width - frame.width).abs() < 0.025 * frame.width
        }) {
            return None;
        }
        measured.push(frame);
        localized_title(image, frame, heading).then_some(frame)
    };
    previous
        .and_then(&mut matches)
        .or_else(|| matches(standard))
        .or_else(|| {
            scan_title_plates(image, side, |first, last, y| {
                if let Some(frame) = frame_at(image, side, first, last, y).and_then(&mut matches) {
                    return Some(frame);
                }
                // Estimate the panel from the plaque itself when the close button is covered.
                let center = (f64::from(first) + f64::from(last)) / 2.;
                let width = f64::from(last - first) / 0.37;
                let width = match side {
                    Side::Inventory if (center + width / 2. - w).abs() < 0.04 * width => {
                        2. * (w - center)
                    }
                    Side::Skills if (center - width / 2.).abs() < 0.04 * width => 2. * center,
                    _ => width,
                };
                let frame = Frame {
                    left: center - width / 2.,
                    width,
                    close_y: f64::from(y),
                };
                (frame.left >= 0. && frame.x(1.) <= w + 1.)
                    .then(|| matches(frame))
                    .flatten()
            })
        })
}

fn inventory_title(image: &RgbImage, frame: Frame) -> bool {
    const INVENTORY: &[u8] = b"\
        71101221021211002122101102211202\
        72723434133516416144241245451533\
        72436506413515347144150055650360\
        92403303303624115033023224333260";
    printed_panel_title(image, frame.x(0.5), frame.y(0.004), frame.width, INVENTORY)
}

/// Inventory and Gemcutting both use a dark, centered small-cap caption on
/// a gold plaque. Bound the printed word, then compare all four rows of ink.
fn printed_panel_title(image: &RgbImage, cx: f64, cy: f64, width: f64, letters: &[u8]) -> bool {
    let (w, h) = image.dimensions();
    let x = |fraction| in_bounds(cx + width * fraction, w);
    let y = |fraction| in_bounds(cy + width * fraction, h);
    // At small UI scales the capitals are six or seven pixels tall. Blended
    // edge pixels still carry letter shapes against the bright gold plaque.
    let (dark_limit, ink_ceiling): (u8, u8) = if width < 400. {
        (155, 184)
    } else if width < 550. {
        (135, 168)
    } else {
        (105, 118)
    };
    let dark = |x, y| image.get_pixel(x, y)[0] < dark_limit;
    for dy in [0., -0.005, 0.005, -0.010, 0.010, -0.016, 0.016] {
        let mid = y(dy);
        if [-0.124, -0.114, 0.114, 0.124]
            .iter()
            .filter(|&&offset| gold(image.get_pixel(x(offset), mid).0))
            .count()
            < 3
        {
            continue;
        }
        let mut columns = (x(-0.107)..=x(0.107))
            .filter(|&col| (y(dy - 0.005)..=y(dy + 0.005)).any(|row| dark(col, row)));
        let Some(left) = columns.next() else { continue };
        let right = columns.next_back().unwrap_or(left);
        let word_width = right - left + 1;
        if !(0.141 * width..=0.205 * width).contains(&f64::from(word_width)) {
            continue;
        }
        let needed = (0.013 * width).round().max(2.) as usize;
        let ink_row = |row| {
            (left..=right)
                .filter(|&col| dark(col, row))
                .take(needed)
                .count()
                == needed
        };
        if !ink_row(mid) {
            continue;
        }
        let (mut top, mut bottom) = (mid, mid);
        while top > y(dy - 0.029) && ink_row(top - 1) {
            top -= 1;
        }
        while bottom < y(dy + 0.029) && ink_row(bottom + 1) {
            bottom += 1;
        }
        let height = bottom - top + 1;
        if !(0.011 * width..=0.035 * width).contains(&f64::from(height)) {
            continue;
        }
        let ink = image::GrayImage::from_fn(word_width, height, |dx, dy| {
            image::Luma([ink_ceiling.saturating_sub(image.get_pixel(left + dx, top + dy)[0])])
        });
        if matches_title_ink(&ink, letters, 0.50) {
            return true;
        }
    }
    false
}

/// Compare the measured lettering to four rows of normalized ink density.
pub(super) fn matches_title_ink(ink: &image::GrayImage, title: &[u8], minimum: f64) -> bool {
    let ink = image::imageops::resize(
        ink,
        (title.len() / 4) as u32,
        4,
        image::imageops::FilterType::Triangle,
    );
    let mut ink_sum = 0.;
    let mut glyph_sum = 0.;
    let (mut product, mut ink_squared, mut glyph_squared) = (0., 0., 0.);
    for (&value, &glyph) in ink.as_raw().iter().zip(title) {
        let value = f64::from(value);
        let glyph = f64::from(glyph - b'0');
        ink_sum += value;
        glyph_sum += glyph;
        product += value * glyph;
        ink_squared += value * value;
        glyph_squared += glyph * glyph;
    }
    let samples = title.len() as f64;
    let covariance = product - ink_sum * glyph_sum / samples;
    let variance = (ink_squared - ink_sum * ink_sum / samples)
        * (glyph_squared - glyph_sum * glyph_sum / samples);
    variance > 0. && covariance >= minimum * variance.sqrt()
}

fn repeated_skill_rows(rails: &Rails<'_>, frame: Frame, list: u32) -> bool {
    let pitch = 0.223 * frame.width;
    let end = in_bounds(f64::from(list) + 2.5 * pitch, rails.image.height());
    (list + rails.depth..end).any(|y| {
        rails.hits(y) >= 13
            && rails
                .near(f64::from(y) + pitch, 0.012 * frame.width, 13)
                .is_some()
            && rails
                .near(f64::from(y) + 2. * pitch, 0.019 * frame.width, 13)
                .is_some()
    })
}

fn capacity_bar(rails: &Rails<'_>, frame: Frame) -> Option<u32> {
    rails.near(frame.y(0.039), 0.012 * frame.width, 14)?;
    rails.near(frame.y(0.132), 0.014 * frame.width, 14)
}

// The two short lines of pale lettering are bounded by dark margins.
// Other panels put portraits or artwork through these same bands.
fn skill_caption(image: &RgbImage, frame: Frame) -> bool {
    let columns = Rails::across(image, frame, 0.34, 0.66).columns;
    let rows = |start, end| {
        in_bounds(frame.y(start), image.height())..=in_bounds(frame.y(end), image.height())
    };
    let text = |y| {
        let is_letter = |&&x: &&u32| {
            let [r, g, _] = image.get_pixel(x, y).0;
            r >= 74 && g >= 65
        };
        let (left, right) = columns.split_at(columns.len() / 2);
        let left = left.iter().filter(is_letter).count();
        let right = right.iter().filter(is_letter).count();
        left >= 2 && right >= 2 && left + right <= 15
    };
    let dark = |y, ceiling| {
        columns
            .iter()
            .filter(|&&x| image.get_pixel(x, y)[0] > ceiling)
            .take(2)
            .count()
            <= 1
    };
    let lower = rows(0.105, 0.116);
    let height = lower.end() - lower.start() + 1;
    rows(0.051, 0.073).any(text)
        && rows(0.081, 0.103).any(text)
        && rows(0.073, 0.082).any(|y| dark(y, 62))
        && lower.filter(|&y| dark(y, 42)).count() * 2 >= height as usize
        && rows(0.044, 0.053).any(|y| dark(y, 46))
}

struct TrackedSkills {
    frame: Frame,
    header: Option<[usize; 2]>,
    rim: Option<u32>,
}

impl TrackedSkills {
    fn detect(previous: Option<Self>, image: &RgbImage, presented: bool) -> Option<Self> {
        let visible = previous.filter(|tracked| tracked.visible(image));
        if let Some(tracked) = &visible {
            if let Some(previous) = tracked.header {
                let current = Self::header_landmarks(image, tracked.frame);
                if current == previous || current[0] < previous[0] || current[1] < previous[1] {
                    return visible;
                }
            }
        }
        if presented {
            let prior = visible.as_ref().map(|tracked| tracked.frame);
            return side_heading(image, Side::Skills, prior, Heading::Poe2Skills)
                .map(|frame| Self {
                    frame,
                    header: Some(Self::header_landmarks(image, frame)),
                    rim: visible
                        .as_ref()
                        .filter(|t| t.frame == frame)
                        .and_then(|t| t.rim),
                })
                .or(visible);
        }
        // Use the measured title as soon as it appears. A partial plaque or
        // close button also gets remeasured when more of its pixels return.
        if let Some(frame) = locate(image, Side::Skills, |frame| {
            skills_frame(image, frame)
                .or_else(|| find_skill_cards(image, Some(frame)).map(|_| frame))
        }) {
            return Some(Self {
                frame,
                header: Some(Self::header_landmarks(image, frame)),
                rim: visible
                    .filter(|tracked| tracked.frame == frame)
                    .and_then(|tracked| tracked.rim),
            });
        }
        visible.or_else(|| {
            find_skill_cards(image, None).map(|frame| Self {
                frame,
                header: None,
                rim: None,
            })
        })
    }

    fn header_landmarks(image: &RgbImage, frame: Frame) -> [usize; 2] {
        let count = |left, right, spacing: f64, color: fn([u8; 3]) -> bool| {
            let step = (frame.width * spacing).round().max(1.) as usize;
            let xs =
                in_bounds(frame.x(left), image.width())..=in_bounds(frame.x(right), image.width());
            let ys = in_bounds(frame.y(-0.04), image.height())
                ..=in_bounds(frame.y(0.04), image.height());
            ys.step_by(step)
                .map(|y| {
                    xs.clone()
                        .step_by(step)
                        .filter(|&x| color(image.get_pixel(x, y).0))
                        .count()
                })
                .sum()
        };
        [
            count(0.26, 0.74, 0.006, gold),
            count(0.90, 0.995, 0.003, close_red),
        ]
    }

    fn visible(&self, image: &RgbImage) -> bool {
        let rails = Rails::new(image, self.frame);
        capacity_bar(&rails, self.frame).is_some_and(|list| {
            skill_caption(image, self.frame) || repeated_skill_rows(&rails, self.frame, list)
        }) || (self.header.is_some()
            && skills_title(image, self.frame)
            && Self::header_landmarks(image, self.frame)[1] >= 3)
            || find_skill_cards(image, Some(self.frame)).is_some()
    }

    fn footer(&mut self, image: &RgbImage) -> Option<u32> {
        if let Some(row) = self.frame.footer_rim(image, Side::Skills) {
            if self.rim.is_none() || (self.rim != Some(row) && self.footer_exposed(image, row)) {
                self.rim = Some(row);
            }
        }
        self.rim
    }

    fn footer_exposed(&self, image: &RgbImage, row: u32) -> bool {
        let frame = self.frame;
        // A tooltip edge can win the initial inner-half measurement. Replace
        // it when the rule reaches the outer trim, stops at the native
        // panel edge and the list is exposed across its width.
        let mut outer = Rails::across(image, frame, 0.27, 0.39);
        outer.kind = Rail::Divider;
        let mut beyond = Rails::across(image, frame, 1.01, 1.07);
        beyond.kind = Rail::Divider;
        if beyond.hits(row) >= 16
            || outer
                .near(f64::from(row), (0.003 * frame.width).max(1.), 7)
                .is_none()
        {
            return false;
        }
        let rails = Rails::new(image, frame);
        capacity_bar(&rails, frame).is_some_and(|list| repeated_skill_rows(&rails, frame, list))
    }
}

// Each skill card has a raised vertical rim beside a dark gutter. Two
// adjacent cards provide their height and pitch, even when only one end
// of the rows is exposed. The transverse rule of each socket tray provides
// an independent check inside the same exposed end.
fn card_span(image: &RgbImage, x: u32, gutter: u32, y: u32, gap: u32) -> Option<(u32, u32)> {
    let seed = image.get_pixel(x, y).0;
    let on_edge = |y| {
        let [r, g, b] = image.get_pixel(x, y).0.map(i16::from);
        r >= 14
            && r >= b + 2
            && r + 3 >= g
            && r >= i16::from(image.get_pixel(gutter, y)[0]) + 5
            && (r - i16::from(seed[0])).abs() <= 14
    };
    let stride = (image.height() / 60).max(1);
    if y < stride
        || y + stride >= image.height()
        || ![y - stride, y, y + stride].into_iter().all(on_edge)
    {
        return None;
    }
    let mut start = y;
    for row in (0..y).rev() {
        if on_edge(row) {
            start = row;
        } else if start - row > gap {
            break;
        }
    }
    let mut end = y;
    for row in y + 1..image.height() {
        if on_edge(row) {
            end = row;
        } else if row - end > gap {
            break;
        }
    }
    Some((start, end))
}

// Filled and empty support sockets share a bright metal ring. Sample the
// rim in several directions against the darker tray outside each socket.
fn support_socket(image: &RgbImage, cx: f64, cy: f64, width: f64) -> bool {
    let inner = (0.023 * width).round() as u32;
    let outer = (0.038 * width).round() as u32;
    [
        (0., -1.),
        (-0.8, -0.6),
        (0.8, -0.6),
        (-1., 0.),
        (1., 0.),
        (0., 1.),
    ]
    .into_iter()
    .filter(|&(dx, dy)| {
        let pixel = |radius| {
            image
                .get_pixel(
                    in_bounds(cx + dx * radius, image.width()),
                    in_bounds(cy + dy * radius, image.height()),
                )
                .0
        };
        let outside = pixel(0.049 * width)[0];
        (inner..=outer).any(|radius| {
            let [r, g, b] = pixel(f64::from(radius)).map(i16::from);
            r >= 50 && r + 8 >= g && g + 8 >= b && r >= i16::from(outside) + 24
        })
    })
    .take(5)
    .count()
        == 5
}

// With a measured header, one complete card can identify Skills when a
// tall tooltip clips both neighboring cards. Require the native card height,
// a transverse rule and two support sockets on the same tray.
fn card_with_sockets(image: &RgbImage, frame: Frame, top: u32, bottom: u32) -> bool {
    let width = f64::from(bottom - top) / 0.19;
    if (width - frame.width).abs() > 0.040 * frame.width
        || f64::from(top) < frame.y(0.12)
        || f64::from(bottom) > frame.y(1.21)
    {
        return false;
    }
    let mut rails = Rails::new(image, frame);
    rails.kind = Rail::Divider;
    if ![0., 0.078, 0.189].into_iter().any(|dy| {
        rails
            .near(f64::from(top) + dy * width, (0.005 * width).max(1.), 14)
            .is_some()
    }) {
        return false;
    }
    let cy = f64::from(top) + 0.132 * frame.width;
    [0.32, 0.44, 0.56, 0.68, 0.80]
        .into_iter()
        .filter(|&cx| support_socket(image, frame.x(cx), cy, frame.width))
        .take(2)
        .count()
        == 2
}

fn card_at_edge(
    image: &RgbImage,
    x: u32,
    y: u32,
    direction: f64,
    known: Option<Frame>,
) -> Option<Frame> {
    let (w, h) = image.dimensions();
    let gutter = in_bounds(f64::from(x) - direction * 0.005 * f64::from(h), w);
    let gap = (h / 450).max(1);
    let (top, bottom) = card_span(image, x, gutter, y, gap)?;
    let height = f64::from(bottom - top);
    let estimate = height / 0.19;
    if !(0.30 * f64::from(h)..=1.05 * f64::from(h)).contains(&estimate) {
        return None;
    }
    let side = if direction > 0. { 0.077 } else { 0.923 };
    if let Some(frame) = known {
        if card_with_sockets(image, frame, top, bottom) {
            return Some(frame);
        }
    }
    let next_center = in_bounds(f64::from(top) + (0.223 + 0.095) * estimate, h);
    let (next, end) = card_span(image, x, gutter, next_center, gap)?;
    let width =
        (f64::from(next) + f64::from(end) - f64::from(top) - f64::from(bottom)) / (2. * 0.223);
    if !(0.30 * f64::from(h)..=1.05 * f64::from(h)).contains(&width)
        || [height, f64::from(end - next)]
            .into_iter()
            .any(|length| (length - 0.19 * width).abs() > 0.009 * width + 1.)
    {
        return None;
    }
    let left = f64::from(x) - side * width;
    if left < -0.012 * width || left + width > f64::from(w / 2) + 0.012 * width {
        return None;
    }
    let frame = Frame {
        left: left.max(0.),
        width,
        close_y: 0.102 * width,
    };
    if let Some(known) = known {
        if (width - known.width).abs() > 0.030 * width || (left - known.left).abs() > 0.025 * width
        {
            return None;
        }
    }
    let expected = known.unwrap_or(frame);
    if f64::from(top) < expected.y(0.12) || f64::from(end) > expected.y(1.21) {
        return None;
    }
    let mut rails = Rails::across(
        image,
        frame,
        side + direction * 0.028,
        side + direction * 0.18,
    );
    rails.kind = Rail::Divider;
    [0., 0.078, 0.189]
        .into_iter()
        .any(|dy| {
            [top, next].into_iter().all(|row| {
                rails
                    .near(f64::from(row) + dy * width, (0.005 * width).max(1.), 14)
                    .is_some()
            })
        })
        .then_some(frame)
}

fn find_skill_cards(image: &RgbImage, known: Option<Frame>) -> Option<Frame> {
    let (w, h) = image.dimensions();
    for (direction, side) in [(1., 0.077), (-1., 0.923)] {
        let (start, end) = known.map_or((0, w / 2), |f| {
            (
                in_bounds(f.x(side - 0.016), w),
                in_bounds(f.x(side + 0.016), w),
            )
        });
        for y in (h / 7..h * 80 / 100).step_by((h / 22).max(1) as usize) {
            for x in start..=end {
                if let Some(frame) = card_at_edge(image, x, y, direction, known) {
                    return Some(frame);
                }
            }
        }
    }
    None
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
        rect(image, left, 0, 333, 452, Rgb([17, 16, 14]));
        rect(image, left + 7, 447, 319, 2, BRASS);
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

    fn skills_with_card_frames(image: &mut RgbImage, left: u32, scroll: u32) {
        skills(image, left, scroll);
        for x in (113..222).step_by(6) {
            for y in [54, 64] {
                rect(image, left + x, y, 3, 3, Rgb([166, 142, 95]));
            }
        }
        for row in 0..5 {
            let top = 91 + row * 74 - scroll;
            let start = top.max(81);
            let end = (top + 65).min(425);
            if start < end {
                for x in [25, 306] {
                    rect(image, left + x, start, 2, end - start, BRASS);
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

    fn inventory_with_flasks(image: &mut RgbImage, left: u32) {
        inventory(image, left);
        rect(image, left + 95, 254, 13, 19, Rgb([152, 25, 20]));
        rect(image, left + 225, 255, 14, 20, Rgb([22, 57, 157]));
        for y in [321, 348, 374, 400] {
            rect(image, left + 8, y + 1, 317, 1, Rgb([26, 21, 13]));
        }
    }

    #[test]
    fn inventory_tooltips_leave_the_items_guide_at_the_same_footer() {
        let left = 627;
        let mut base = RgbImage::new(960, 540);
        inventory_with_flasks(&mut base, left);
        for (label, x, y, w, h) in [
            ("backpack", 0, 284, 333, 148),
            ("flasks and top bag rows", 0, 186, 333, 174),
            ("title and close button", 0, 0, 333, 103),
            ("left half including title", 0, 0, 196, 430),
            ("right half including close button", 137, 0, 196, 430),
        ] {
            let mut covered = base.clone();
            rect(&mut covered, left + x, y, w, h, Rgb([16, 13, 18]));
            for (step, dx, dy) in SAMPLING {
                let found = guide_panels(&sampled(&covered, step, dx, dy));
                assert!(
                    found.inventory.is_some(),
                    "lost inventory under {label}, sample {step} ({dx},{dy})"
                );
                check_position(found.inventory, base.dimensions(), [635., 453.], 627., 6.);
            }
        }
    }

    #[test]
    fn launchers_align_below_the_gold_strip_on_the_inner_edges() {
        let mut image = RgbImage::new(960, 540);
        inventory(&mut image, 627);
        skills(&mut image, 0, 0);
        // At this scale the gold counter ends at y=448 and the HUD controls
        // start at y=470. Neither the first skill row nor the backpack is here.
        for (step, dx, dy) in SAMPLING {
            let panels = guide_panels(&sampled(&image, step, dx, dy));
            let items = panels.inventory.unwrap();
            let gems = panels.skills.unwrap();
            assert!(
                (449.0..=459.0).contains(&(items.anchor[1] * 540.)),
                "{items:?}"
            );
            assert_eq!(items.anchor[1], gems.anchor[1]);
            assert!((3.0..=12.0).contains(&((items.anchor[0] - items.edge) * 960.)));
            assert!((3.0..=12.0).contains(&((gems.edge - gems.anchor[0]) * 960.)));
        }
    }

    #[test]
    fn an_inset_inventory_stays_open_under_a_tooltip_and_closes_with_the_game_panel() {
        let mut clear = RgbImage::new(1280, 540);
        skills(&mut clear, 19, 0);
        let closed = clear.clone();
        inventory_with_flasks(&mut clear, 900);
        let mut covered = clear.clone();
        rect(&mut covered, 900, 0, 333, 153, Rgb([16, 13, 18]));
        for (step, dx, dy) in SAMPLING {
            let mut tracker = GuidePanelTracker::default();
            let start = tracker.detect(&sampled(&clear, step, dx, dy));
            assert!(start.skills.is_some() && start.inventory.is_some());
            for _ in 0..4 {
                let hovered = tracker.detect(&sampled(&covered, step, dx, dy));
                assert_eq!(
                    hovered, start,
                    "tooltip moved or closed the inset inventory"
                );
            }
            let remaining = tracker.detect(&sampled(&closed, step, dx, dy));
            assert_eq!(remaining.skills, start.skills);
            assert!(remaining.inventory.is_none());
        }
    }

    #[test]
    fn an_inset_inventory_can_open_with_the_item_tooltip_already_visible() {
        let mut image = RgbImage::new(1280, 540);
        inventory_with_flasks(&mut image, 900);
        // Only the left-hand ornament, life flask and left part of the bag
        // remain visible. The panel is inset and the close button is hidden.
        rect(&mut image, 1037, 0, 196, 430, Rgb([16, 13, 18]));
        for (step, dx, dy) in SAMPLING {
            let found = guide_panels(&sampled(&image, step, dx, dy));
            check_position(found.inventory, image.dimensions(), [908., 453.], 900., 6.);
        }
    }

    #[test]
    fn desert_colors_surrounding_a_plaque_do_not_open_or_retain_inventory() {
        let left = 627;
        let mut world = RgbImage::new(960, 540);
        // A light rock face crosses both expected helmet ornaments. Scattered
        // gold and red patches above it can also resemble the title and close.
        rect(&mut world, left + 104, 27, 124, 15, Rgb([229, 199, 131]));
        rect(&mut world, left + 309, 29, 10, 10, Rgb([137, 31, 12]));
        rect(&mut world, left + 74, 52, 178, 54, Rgb([176, 148, 82]));
        rect(&mut world, left + 95, 254, 13, 19, Rgb([152, 25, 20]));
        let mut open = world.clone();
        inventory_with_flasks(&mut open, left);
        for (step, dx, dy) in SAMPLING {
            let closed = sampled(&world, step, dx, dy);
            let mut tracker = GuidePanelTracker::default();
            assert!(
                tracker.detect(&closed).inventory.is_none(),
                "terrain opened Inventory"
            );
            assert!(tracker
                .detect(&sampled(&open, step, dx, dy))
                .inventory
                .is_some());
            assert!(
                tracker.detect(&closed).inventory.is_none(),
                "terrain retained Inventory"
            );
        }
    }

    #[test]
    #[ignore = "requires OVEREXILE_GUIDE_INVENTORY_IMAGE and OVEREXILE_GUIDE_WORLD_IMAGES"]
    fn replay_inventory_closing_to_world() {
        let open = image::open(std::env::var_os("OVEREXILE_GUIDE_INVENTORY_IMAGE").unwrap())
            .unwrap()
            .into_rgb8();
        let paths = std::env::var_os("OVEREXILE_GUIDE_WORLD_IMAGES").unwrap();
        for path in std::env::split_paths(&paths) {
            let world = image::open(&path).unwrap().into_rgb8();
            assert_eq!(open.dimensions(), world.dimensions());
            for (step, dx, dy) in SAMPLING {
                let closed = sampled(&world, step, dx, dy);
                let mut tracker = GuidePanelTracker::default();
                assert!(
                    tracker.detect(&closed).inventory.is_none(),
                    "opened on {path:?} at {step} ({dx},{dy})"
                );
                assert!(tracker
                    .detect(&sampled(&open, step, dx, dy))
                    .inventory
                    .is_some());
                assert!(
                    tracker.detect(&closed).inventory.is_none(),
                    "stayed open on {path:?} at {step} ({dx},{dy})"
                );
            }
        }
    }

    #[test]
    fn searching_for_an_inset_inventory_rejects_broad_bands_in_the_game_world() {
        let left = 900;
        let mut image = RgbImage::new(1280, 540);
        inventory_with_flasks(&mut image, left);
        rect(&mut image, left, 0, 333, 48, Rgb([12, 13, 15]));
        rect(&mut image, left, 285, 333, 148, Rgb([17, 16, 14]));
        for y in [292, 321, 348, 374, 400, 427] {
            rect(&mut image, left + 8, y, 317, 6, BRASS);
        }
        assert!(guide_panels(&image).inventory.is_none());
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
                check_position(found.skills, frame.dimensions(), [344., 453.], 352., 5.);
                check_position(found.inventory, frame.dimensions(), [908., 453.], 900., 5.);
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
            check_position(panels.inventory, frame.dimensions(), [635., 453.], 627., 6.);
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
            check_position(panels.skills, frame.dimensions(), [325., 453.], 333., 5.);
        }
    }

    #[test]
    fn small_inventory_caption_matches_its_blended_letters() {
        use image::imageops::{crop_imm, resize, FilterType};
        let glyphs = image::load_from_memory(include_bytes!(
            "../../tests/fixtures/panel-title-glyphs.png"
        ))
        .unwrap()
        .to_luma8();
        let frame = Frame {
            left: 0.,
            width: 334.,
            close_y: 39.,
        };
        // The small title is six pixels high after downsampling. Its strokes
        // blend with the plaque even at the darkest point of a letter.
        for (row, expected) in [(2, true), (3, false)] {
            let mut image = RgbImage::from_pixel(334, 80, Rgb([218, 182, 117]));
            let source = crop_imm(&glyphs, 0, row * 25, 180, 25).to_image();
            for (x, y, ink) in resize(&source, 68, 10, FilterType::Triangle).enumerate_pixels() {
                let pixel = image.get_pixel_mut(133 + x, 35 + y);
                let shade = (255 - ink[0]).max(134);
                pixel.0 = pixel
                    .0
                    .map(|v| (u16::from(v) * u16::from(shade) / 255) as u8);
            }
            assert_eq!(inventory_title(&image, frame), expected);
        }
    }

    #[test]
    fn guide_buttons_require_the_matching_word_on_every_mouse_open() {
        use image::imageops::{crop_imm, resize, FilterType};
        let glyphs = image::load_from_memory(include_bytes!(
            "../../tests/fixtures/panel-title-glyphs.png"
        ))
        .unwrap()
        .to_luma8();
        let mut base = RgbImage::new(960, 540);
        inventory_with_flasks(&mut base, 627);
        skills(&mut base, 0, 0);
        let wrong = resize(&base, 1920, 1080, FilterType::Nearest);
        let mut titled = wrong.clone();
        for (row, offset) in [(0, 0), (2, 1254)] {
            let word = crop_imm(&glyphs, 0, row * 25, 180, 25).to_image();
            for (x, y, ink) in resize(&word, 135, 19, FilterType::Triangle).enumerate_pixels() {
                let paper = titled.get_pixel_mut(offset + 265 + x, 60 + y);
                paper.0 = paper
                    .0
                    .map(|v| (u16::from(v) * u16::from(255 - ink[0]) / 255) as u8);
            }
        }
        let mut tracker = GuidePanelTracker::default();
        let closed = RgbImage::new(1920, 1080);
        let mut title_only = closed.clone();
        image::imageops::replace(
            &mut title_only,
            &crop_imm(&titled, 1455, 43, 266, 48).to_image(),
            1455,
            43,
        );
        for _ in 0..3 {
            assert_eq!(
                tracker.detect_presented(&wrong, Game::Poe2),
                GuidePanels::default()
            );
            let both = tracker.detect_presented(&titled, Game::Poe2);
            assert!(
                both.inventory.is_some() && both.skills.is_some(),
                "{both:?}"
            );
            let covered = tracker.detect_presented(&wrong, Game::Poe2);
            assert!(covered.inventory.is_none() && covered.skills.is_some());
            tracker.reset_guide_headers([true, false]);
            let reopened = tracker.detect_presented(&wrong, Game::Poe2);
            assert!(reopened.inventory.is_none() && reopened.skills.is_some());
            for game in [Game::Poe1, Game::Poe2] {
                for _ in 0..2 {
                    assert!(tracker.detect_presented(&title_only, game).inventory.is_some(),
                        "Inventory title with the close button and entire body obscured in {game:?}");
                }
            }
            assert_eq!(
                tracker.detect_presented(&closed, Game::Poe2),
                GuidePanels::default()
            );
        }
    }

    #[test]
    fn english_skills_title_identifies_the_panel_with_its_entire_body_covered() {
        use image::imageops::{crop_imm, resize, FilterType};
        // Only the glyphs are present in the fixture. The rows are Skills,
        // Character, Inventory, and a same-width Stash title.
        let glyphs = image::load_from_memory(include_bytes!(
            "../../tests/fixtures/panel-title-glyphs.png"
        ))
        .unwrap()
        .into_luma8();
        let mut native = RgbImage::new(960, 540);
        header(&mut native, 0);
        let blank = resize(&native, 1920, 1080, FilterType::Nearest);
        let titled = |index| {
            let word = crop_imm(&glyphs, 0, index * 25, 180, 25).to_image();
            let word = resize(&word, 135, 19, FilterType::Triangle);
            let mut frame = blank.clone();
            for (x, y, ink) in word.enumerate_pixels() {
                let paper = frame.get_pixel_mut(265 + x, 60 + y);
                paper.0 = paper
                    .0
                    .map(|v| (u16::from(v) * u16::from(255 - ink[0]) / 255) as u8);
            }
            frame
        };
        let skills = titled(0_u32);
        let mut missing_close = skills.clone();
        rect(&mut missing_close, 610, 54, 35, 31, Rgb([17, 16, 14]));
        let other_titles = [
            blank.clone(),
            titled(1),
            titled(2),
            titled(3),
            missing_close,
        ];
        for (step, dx, dy) in SAMPLING {
            let hovered = sampled(&skills, step, dx, dy);
            let mut tracker = GuidePanelTracker::default();
            let found = tracker.detect(&hovered);
            assert!(
                found.skills.is_some(),
                "title alone, sample {step} ({dx},{dy})"
            );
            assert_eq!(tracker.detect(&hovered), found);
            for other in &other_titles {
                let other = sampled(other, step, dx, dy);
                assert_eq!(tracker.detect(&hovered), found);
                assert!(tracker.detect(&other).skills.is_none());
                assert!(guide_panels(&other).skills.is_none());
            }
        }
    }

    #[test]
    fn skills_survives_dim_or_occluded_first_rows() {
        let mut frame = RgbImage::new(960, 540);
        skills(&mut frame, 0, 0);
        rect(&mut frame, 25, 81, 283, 156, Rgb([19, 17, 15]));
        for (step, dx, dy) in SAMPLING {
            let panels = guide_panels(&sampled(&frame, step, dx, dy));
            check_position(panels.skills, frame.dimensions(), [325., 453.], 333., 5.);
        }
    }

    #[test]
    fn support_tooltip_leaves_one_skill_card_and_its_socket_tray_exposed() {
        let mut closed = RgbImage::new(960, 540);
        inventory_with_flasks(&mut closed, 627);
        let mut clear = closed.clone();
        skills_with_card_frames(&mut clear, 0, 0);
        // The visible fourth card and the tail of the third have socket rims.
        for top in [239_i32, 313] {
            for cx in [107, 147] {
                for y in -11..=11 {
                    for x in -11..=11 {
                        if (8 * 8..=11 * 11).contains(&(x * x + y * y)) {
                            clear.put_pixel(
                                (cx + x) as u32,
                                (top + 44 + y) as u32,
                                Rgb([176, 160, 126]),
                            );
                        }
                    }
                }
            }
        }
        let mut hovered = clear.clone();
        // Vilenta's Propulsion covers the second caption line and most of
        // the scrolling list, across its entire width and beyond the frame.
        rect(&mut hovered, 0, 59, 337, 210, Rgb([16, 13, 18]));
        let mut without_sockets = hovered.clone();
        for top in [239, 313] {
            rect(
                &mut without_sockets,
                133,
                top + 31,
                28,
                27,
                Rgb([17, 16, 14]),
            );
        }
        for (step, dx, dy) in SAMPLING {
            let clean = sampled(&clear, step, dx, dy);
            let tooltip = sampled(&hovered, step, dx, dy);
            let mut tracker = GuidePanelTracker::default();
            let expected = tracker.detect(&clean);
            assert!(expected.skills.is_some() && expected.inventory.is_some());
            assert_eq!(guide_panels(&tooltip), expected, "cold {step} ({dx},{dy})");
            for _ in 0..3 {
                assert_eq!(
                    tracker.detect(&tooltip),
                    expected,
                    "hover {step} ({dx},{dy})"
                );
            }
            let shut = tracker.detect(&sampled(&closed, step, dx, dy));
            assert!(shut.skills.is_none() && shut.inventory.is_some());
            assert!(guide_panels(&sampled(&without_sockets, step, dx, dy))
                .skills
                .is_none());
        }
    }

    #[test]
    fn skills_tooltips_leave_the_guide_at_the_measured_inner_edge() {
        let left = 19;
        let mut base = RgbImage::new(1280, 540);
        skills_with_card_frames(&mut base, left, 31);
        for (label, x, y, w, h) in [
            ("capacity strip", 0, 43, 333, 77),
            ("left side of the cards", 0, 42, 216, 400),
            ("right side of the cards", 112, 42, 221, 400),
            ("title and upper cards", 0, 0, 333, 225),
            ("central skill details", 26, 112, 281, 218),
            ("left side including the title", 0, 0, 194, 440),
            ("right side including the close button", 137, 0, 196, 440),
            ("entire list", 0, 82, 333, 350),
        ] {
            let mut covered = base.clone();
            rect(&mut covered, left + x, y, w, h, Rgb([16, 13, 18]));
            for (step, dx, dy) in SAMPLING {
                let input = sampled(&covered, step, dx, dy);
                let found = guide_panels(&input);
                assert!(
                    found.skills.is_some(),
                    "lost Skills under {label}, sample {step} ({dx},{dy})"
                );
                check_position(found.skills, base.dimensions(), [344., 453.], 352., 5.);
            }
        }
    }

    #[test]
    fn tracked_skills_checks_exposed_landmarks_on_every_hover_and_close() {
        let left = 19;
        let mut clear = RgbImage::new(1280, 540);
        inventory_with_flasks(&mut clear, 900);
        let closed = clear.clone();
        skills_with_card_frames(&mut clear, left, 0);
        let mut other = closed.clone();
        inventory(&mut other, left);
        for (step, dx, dy) in SAMPLING {
            let mut tracker = GuidePanelTracker::default();
            let clear_sample = sampled(&clear, step, dx, dy);
            let start = tracker.detect(&clear_sample);
            assert!(start.skills.is_some() && start.inventory.is_some());
            for (x, y, w, h) in [
                (0, 0, 194, 439),
                (137, 0, 196, 439),
                (0, 0, 333, 166),
                (0, 82, 333, 351),
            ] {
                let mut covered = clear.clone();
                rect(&mut covered, left + x, y, w, h, Rgb([16, 13, 18]));
                let hovered = sampled(&covered, step, dx, dy);
                for _ in 0..4 {
                    assert_eq!(
                        tracker.detect(&hovered),
                        start,
                        "Skills under ({x},{y},{w},{h})"
                    );
                }
            }
            for replacement in [&other, &closed] {
                assert_eq!(tracker.detect(&clear_sample), start);
                let after = tracker.detect(&sampled(replacement, step, dx, dy));
                assert!(after.skills.is_none());
                assert_eq!(after.inventory, start.inventory);
            }
        }
    }

    #[test]
    fn two_lines_of_text_above_a_character_portrait_do_not_identify_skills() {
        let mut image = RgbImage::new(960, 540);
        skills_with_card_frames(&mut image, 0, 0);
        rect(&mut image, 0, 81, 333, 348, Rgb([17, 16, 14]));
        // The portrait and its trim continue below the second line, where
        // Skills has a dark, empty margin inside the capacity bar.
        rect(&mut image, 140, 68, 53, 7, Rgb([66, 49, 30]));
        for (step, dx, dy) in SAMPLING {
            assert!(
                guide_panels(&sampled(&image, step, dx, dy))
                    .skills
                    .is_none(),
                "sample {step} ({dx},{dy})"
            );
        }
    }

    #[test]
    fn skills_measures_the_footer_when_an_initial_tooltip_moves_off_it() {
        let mut clear = RgbImage::new(960, 540);
        skills_with_card_frames(&mut clear, 0, 0);
        rect(&mut clear, 0, 445, 333, 12, Rgb([17, 16, 14]));
        rect(&mut clear, 7, 454, 319, 2, BRASS);
        let mut covered = clear.clone();
        rect(&mut covered, 0, 441, 333, 21, Rgb([16, 13, 18]));
        let mut tracker = GuidePanelTracker::default();
        assert!(tracker.detect(&covered).skills.is_some());
        let measured = tracker.detect(&clear).skills.unwrap();
        assert!(
            (456.0..=460.0).contains(&(measured.anchor[1] * 540.)),
            "{measured:?}"
        );
    }

    #[test]
    fn skills_remeasures_a_cold_tooltip_estimate_when_the_panel_is_exposed() {
        let left = 19;
        let mut clear = RgbImage::new(1280, 540);
        skills_with_card_frames(&mut clear, left, 31);
        for (label, x, top) in [
            ("title and footer", 136, 0),
            ("footer only", 136, 433),
            ("full-width footer tooltip", 0, 433),
        ] {
            let mut covered = clear.clone();
            rect(
                &mut covered,
                left + x,
                top,
                366 - x,
                462 - top,
                Rgb([16, 13, 18]),
            );
            // A bright line in the tooltip can lie near the native footer.
            rect(&mut covered, left + x, 442, 366 - x, 2, BRASS);
            for (step, dx, dy) in SAMPLING {
                let mut tracker = GuidePanelTracker::default();
                let hovered = sampled(&covered, step, dx, dy);
                let clean = sampled(&clear, step, dx, dy);
                let expected = guide_panels(&clean);
                assert!(expected.skills.is_some() && tracker.detect(&hovered).skills.is_some());
                assert_eq!(
                    tracker.detect(&clean),
                    expected,
                    "{label}, sample {step} ({dx},{dy})"
                );
                assert_eq!(
                    tracker.detect(&hovered),
                    expected,
                    "a later tooltip moved the measured guide"
                );
            }
        }
    }

    #[test]
    fn skills_remeasures_a_partially_visible_title_or_close_button() {
        let mut clear = RgbImage::new(960, 540);
        skills_with_card_frames(&mut clear, 0, 0);
        for (x, width) in [(104, 19), (309, 4)] {
            let mut covered = clear.clone();
            rect(&mut covered, x, 25, width, 18, Rgb([16, 13, 18]));
            for (step, dx, dy) in SAMPLING {
                let mut tracker = GuidePanelTracker::default();
                let clean = sampled(&clear, step, dx, dy);
                let hovered = sampled(&covered, step, dx, dy);
                let expected = guide_panels(&clean);
                assert!(expected.skills.is_some() && tracker.detect(&hovered).skills.is_some());
                assert_eq!(
                    tracker.detect(&clean),
                    expected,
                    "header at {x}, sample {step} ({dx},{dy})"
                );
                assert_eq!(tracker.detect(&hovered), expected);
            }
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
    #[ignore = "requires OVEREXILE_GUIDE_SKILLS_CLEAR_IMAGE and OVEREXILE_GUIDE_SUPPORT_TOOLTIP_IMAGE"]
    fn replay_real_support_tooltip() {
        let load = |env| {
            image::open(std::env::var_os(env).unwrap())
                .unwrap()
                .into_rgb8()
        };
        let clear = load("OVEREXILE_GUIDE_SKILLS_CLEAR_IMAGE");
        let covered = load("OVEREXILE_GUIDE_SUPPORT_TOOLTIP_IMAGE");
        for (step, dx, dy) in SAMPLING {
            let mut tracker = GuidePanelTracker::default();
            let expected = tracker.detect(&sampled(&clear, step, dx, dy));
            assert!(expected.skills.is_some());
            let hovered = sampled(&covered, step, dx, dy);
            assert_eq!(guide_panels(&hovered), expected, "cold {step} ({dx},{dy})");
            assert_eq!(
                tracker.detect(&hovered),
                expected,
                "hover {step} ({dx},{dy})"
            );
        }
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
