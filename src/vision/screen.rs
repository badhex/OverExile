//! Identify the visible passive canvas, including native game side windows.
//! All measurements use rendered colors and geometry, not game state.
use super::hud::{Hud, PointLayout};
use crate::game::Game;

#[path = "poe1_screen.rs"]
mod poe1;
use image::RgbImage;

const FALLBACK_HUD_TOP: f64 = 0.965;
const UI_SCALES: [f64; 6] = [1.0, 0.9, 1.1, 0.8, 1.2, 1.3];

/// Visible region of the game tree. Limits and transient tooltip occlusion
/// are normalized so every sampled/pyramid level uses the same mask.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeSurface {
    left: f64,
    right: f64,
    experience_bar_top: f64,
    hud: NativeHud,
    tooltip: Option<[f64; 4]>,
    projection_safe: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NativeHud {
    Poe1(poe1::Controls),
    Poe2(Hud),
}

impl NativeHud {
    fn occludes(self, x: f64, y: f64, w: f64, h: f64, pad: f64) -> bool {
        match self {
            Self::Poe1(hud) => hud.occludes(x, y, w, h, pad),
            Self::Poe2(hud) => {
                (y < 0.058 * h + pad && (x - w * 0.5).abs() < 0.34 * h)
                    || hud.occludes(x, y, w, h, pad)
            }
        }
    }

    fn rects(self, w: f64, h: f64) -> Vec<[f64; 4]> {
        match self {
            Self::Poe1(hud) => hud.rects(w, h).collect(),
            Self::Poe2(hud) => std::iter::once([w * 0.5 - h * 0.34, 0., h * 0.68, h * 0.058])
                .chain(hud.rects(w, h))
                .collect(),
        }
    }
}

impl Default for TreeSurface {
    fn default() -> Self {
        Self {
            left: 0.0,
            right: 1.0,
            experience_bar_top: FALLBACK_HUD_TOP,
            hud: NativeHud::Poe2(Hud::default()),
            tooltip: None,
            projection_safe: true,
        }
    }
}

impl TreeSurface {
    pub(super) fn game(self) -> Game {
        match self.hud {
            NativeHud::Poe1(_) => Game::Poe1,
            NativeHud::Poe2(_) => Game::Poe2,
        }
    }

    /// Construct a visible horizontal strip in normalized capture coordinates.
    pub fn from_width_fractions(left: f64, right: f64) -> Option<Self> {
        (left.is_finite() && right.is_finite() && left >= 0.0 && right <= 1.0 && left < right)
            .then_some(Self {
                left,
                right,
                ..Self::default()
            })
    }

    /// Add a normalized [left, top, right, bottom] tooltip mask.
    pub fn with_tooltip_fractions(self, rect: [f64; 4]) -> Option<Self> {
        let [left, top, right, bottom] = rect;
        (rect.iter().all(|v| (0.0..=1.0).contains(v)) && left < right && top < bottom).then_some(
            Self {
                tooltip: Some(rect),
                ..self
            },
        )
    }

    pub fn tooltip_bounds(self, width: f64, height: f64) -> Option<[f64; 4]> {
        self.tooltip
            .map(|[l, t, r, b]| [l * width, t * height, r * width, b * height])
    }

    /// A native tooltip can belong to a passive only while the pointer is on
    /// the exposed canvas and close to the card, in the same viewport.
    pub fn tooltip_bounds_near(self, x: f64, y: f64, width: f64, height: f64) -> Option<[f64; 4]> {
        let bounds @ [left, top, right, bottom] = self.tooltip_bounds(width, height)?;
        if !self.contains(x, y, width, height, 0.) {
            return None;
        }
        let distance = (x - x.clamp(left, right)).hypot(y - y.clamp(top, bottom));
        (distance <= height * 0.09).then_some(bounds)
    }

    pub fn tooltip_occludes(self, x: f64, y: f64, width: f64, height: f64, pad: f64) -> bool {
        self.tooltip_bounds(width, height)
            .is_some_and(|[l, t, r, b]| {
                x >= l - pad && x <= r + pad && y >= t - pad && y <= b + pad
            })
    }

    /// Test a stroked segment against the tooltip rectangle, including
    /// partial crossings where neither endpoint lies within the mask.
    pub fn tooltip_intersects_segment(
        self,
        a: (f64, f64),
        b: (f64, f64),
        width: f64,
        height: f64,
        pad: f64,
    ) -> bool {
        let Some([l, t, r, bottom]) = self.tooltip_bounds(width, height) else {
            return false;
        };
        let (mut enter, mut exit) = (0.0f64, 1.0f64);
        for (start, delta, low, high) in [
            (a.0, b.0 - a.0, l - pad, r + pad),
            (a.1, b.1 - a.1, t - pad, bottom + pad),
        ] {
            if delta == 0.0 {
                if start < low || start > high {
                    return false;
                }
            } else {
                let p = (low - start) / delta;
                let q = (high - start) / delta;
                enter = enter.max(p.min(q));
                exit = exit.min(p.max(q));
                if enter > exit {
                    return false;
                }
            }
        }
        true
    }

    pub fn bounds(self, width: f64) -> (f64, f64) {
        (self.left * width, self.right * width)
    }

    pub fn width_fraction(self) -> f64 {
        self.right - self.left
    }

    /// Native tree controls can identify an open passive screen even when
    /// an unusual overlay obscures its canvas with unknown bounds.
    /// In that state keep the planner UI visible, but neither sample
    /// nor draw native tree evidence.
    pub fn can_project(self) -> bool {
        self.projection_safe
    }

    fn with_unverified_occlusion(self) -> Self {
        Self {
            projection_safe: false,
            ..self
        }
    }

    pub fn contains(self, x: f64, y: f64, width: f64, height: f64, pad: f64) -> bool {
        let (left, right) = self.bounds(width);
        self.can_project()
            && x >= left + pad
            && x < right - pad
            && y >= pad
            && y < height * self.experience_bar_top - pad
            && !self.hud.occludes(x, y, width, height, pad)
            && !self.tooltip_occludes(x, y, width, height, pad)
    }

    pub fn content_position(self, x: f64, y: f64, width: u32, height: u32) -> bool {
        let unit = (f64::from(height) / 720.0).clamp(0.75, 3.0);
        self.contains(x, y, f64::from(width), f64::from(height), 3.0 * unit)
    }

    /// Draw-only mask, without the evidence padding needed to identify
    /// an icon/link. Rectangles are disjoint [x,y,width,height] in capture
    /// coordinates. Additional site-owned exclusions use the same space.
    pub fn projection_regions(
        self,
        width: f64,
        height: f64,
        exclusions: &[[f64; 4]],
    ) -> Vec<[f64; 4]> {
        if !self.can_project()
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.
            || height <= 0.
        {
            return Vec::new();
        }
        let (left, right) = self.bounds(width);
        let mut regions = vec![[left, 0., right - left, height * self.experience_bar_top]];
        let tooltip = self
            .tooltip_bounds(width, height)
            .map(|[l, t, r, b]| [l, t, r - l, b - t]);
        for cut in self
            .hud
            .rects(width, height)
            .into_iter()
            .chain(tooltip)
            .chain(exclusions.iter().copied())
        {
            let [_, _, w, h] = cut;
            if !cut.iter().all(|v| v.is_finite()) || w <= 0. || h <= 0. {
                return Vec::new();
            }
            // Remove a rectangle by retaining four nonoverlapping bands.
            // A malformed/extremely fragmented mask fails closed instead
            // of drawing over a site or game UI element.
            let mut next = Vec::new();
            for region in regions {
                next.extend(
                    crate::overlay::Rect::from(region)
                        .without(cut.into())
                        .map(<[f64; 4]>::from),
                );
                if next.len() > 4096 {
                    return Vec::new();
                }
            }
            regions = next;
        }
        regions
    }
}

fn warm_gold(p: &[u8; 3]) -> bool {
    let [r, g, b] = p.map(i32::from);
    r > 110 && r > g && g > b + 13 && r > b + 25
}

fn bronze(p: &[u8; 3]) -> bool {
    let [r, g, b] = p.map(i32::from);
    r >= 30 && r > g + 3 && g > b + 3
}

fn navy(p: &[u8; 3]) -> bool {
    let [r, g, b] = p.map(i32::from);
    r < 39 && g < 39 && b < 45 && b >= r - 2 && b >= g - 1
}

fn fraction(image: &RgbImage, rect: [f64; 4], step: u32, classify: fn(&[u8; 3]) -> bool) -> f64 {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let [left, top, right, bottom] = rect;
    let (x0, x1) = (left.clamp(0.0, w) as u32, right.clamp(0.0, w) as u32);
    let (y0, y1) = (top.clamp(0.0, h) as u32, bottom.clamp(0.0, h) as u32);
    let (mut total, mut matched) = (0u32, 0u32);
    for y in (y0..y1).step_by(step as usize) {
        for x in (x0..x1).step_by(step as usize) {
            total += 1;
            matched += classify(&image.get_pixel(x, y).0) as u32;
        }
    }
    f64::from(matched) / f64::from(total.max(1))
}

/// Read the small-cap title on either PoE2 passive screen. Each title's
/// printed width gives the same native UI scale for the surrounding controls.
fn passive_title_scale(image: &RgbImage, tooltip: Option<[f64; 4]>) -> Option<f64> {
    const PASSIVE_SKILLS: &[u8; 160] = b"\
        6154304335345270427410530553217270170254\
        7335503415235062306410272472016160160162\
        7124610541645036206310027574016160170027\
        6051452332456017107520205544428294394335";
    // The game also renders the same heading with wider letter spacing.
    const PASSIVE_SKILLS_WIDE: &[u8; 160] = b"\
        6250520433435354052730260282407271171154\
        7321550441625326222730055283007171071162\
        7102471163275306512610017586107171071028\
        7005144233347403502930113572518295395335";
    const REFUND_PASSIVES: &[u8; 160] = b"\
        6333738361557075654053606135454654348455\
        7423728261457464416054317335263525318364\
        8833527161444584416053036505346507417229\
        6474838034435175733052051734446705319547";
    let h = f64::from(image.height());
    let middle = f64::from(image.width()) / 2.;
    let match_title = |scale: f64, printed_width: f64, templates: &[&[u8; 160]]| {
        let u = h * scale;
        let radius = (printed_width * 0.5 + 0.017) * u;
        let x0 = (middle - radius) as u32;
        let x1 = (middle + radius) as u32;
        let ys = (0.025 * u) as u32..=(0.034 * u) as u32;
        let mut letters = (x0..=x1).filter(|&x| ys.clone().any(|y| image.get_pixel(x, y)[0] < 110));
        let left = letters.next()?;
        let right = letters.next_back().unwrap_or(left) + 1;
        let width = f64::from(right - left);
        if !((printed_width - 0.022) * u..=(printed_width + 0.017) * u).contains(&width)
            || (0.5 * f64::from(left + right) - middle).abs() > 0.005 * u
        {
            return None;
        }
        // Measure the height of the small capitals, excluding the few serifs
        // of the full capitals that extend past the common baseline.
        let needed = ((width * 0.10) as usize).max(2);
        let text_row = |y| {
            (left..right)
                .filter(|&x| image.get_pixel(x, y)[0] < 112)
                .take(needed)
                .count()
                == needed
        };
        let center = (0.029 * u) as u32;
        if !text_row(center) {
            return None;
        }
        let (mut top, mut end) = (center, center + 1);
        while top > (0.015 * u) as u32 && text_row(top - 1) {
            top -= 1;
        }
        while end <= (0.045 * u) as u32 && text_row(end) {
            end += 1;
        }
        let rect = [left, top, right, end].map(f64::from);
        if !(0.007 * u..=0.021 * u).contains(&f64::from(end - top))
            || tooltip.is_some_and(|[l, t, r, b]| {
                rect[0] < r && l < rect[2] && rect[1] < b && t < rect[3]
            })
            || fraction(image, rect, 1, warm_gold) < 0.53
        {
            return None;
        }
        let ink = image::GrayImage::from_fn(right - left, end - top, |x, y| {
            image::Luma([183u8.saturating_sub(image.get_pixel(left + x, top + y)[0])])
        });
        templates
            .iter()
            .any(|&glyphs| super::panels::matches_title_ink(&ink, glyphs, 0.65))
            .then_some(width / (printed_width * h))
    };
    UI_SCALES
        .into_iter()
        .find_map(|scale| {
            match_title(scale, 0.126, &[PASSIVE_SKILLS, PASSIVE_SKILLS_WIDE])
                .or_else(|| match_title(scale, 0.158, &[REFUND_PASSIVES]))
        })
        .or_else(|| {
            UI_SCALES.into_iter().find_map(|scale| {
                let u = h * scale / 720.;
                super::titles::printed(
                    image,
                    super::titles::Heading::Poe2Tree,
                    middle,
                    21. * u,
                    u,
                    tooltip,
                )
                .map(|center| center / (0.029 * h))
            })
        })
}

/// (Matching fraction, exposed fraction) of the samples outside a verified
/// tooltip. The occluded pixels provide neither positive nor negative
/// evidence about the passive controls behind them.
fn exposed_fraction(
    image: &RgbImage,
    rect: [f64; 4],
    step: u32,
    classify: fn(&[u8; 3]) -> bool,
    tooltip: [f64; 4],
) -> (f64, f64) {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let [left, top, right, bottom] = rect;
    let (x0, x1) = (left.clamp(0.0, w) as u32, right.clamp(0.0, w) as u32);
    let (y0, y1) = (top.clamp(0.0, h) as u32, bottom.clamp(0.0, h) as u32);
    let [l, t, r, b] = tooltip;
    let (mut total, mut exposed, mut matched) = (0u32, 0u32, 0u32);
    for y in (y0..y1).step_by(step as usize) {
        for x in (x0..x1).step_by(step as usize) {
            total += 1;
            if f64::from(x) >= l && f64::from(x) <= r && f64::from(y) >= t && f64::from(y) <= b {
                continue;
            }
            exposed += 1;
            matched += classify(&image.get_pixel(x, y).0) as u32;
        }
    }
    (
        f64::from(matched) / f64::from(exposed.max(1)),
        f64::from(exposed) / f64::from(total.max(1)),
    )
}

#[derive(Clone, Copy)]
struct HeaderRun {
    left: u32,
    right: u32,
    y: u32,
    warm: bool,
}

// The tooltip plaque has thin, possibly almost neutral gold rims at its
// top and bottom. Sample rows sparsely along X but keep thin horizontal
// features along Y. Neither a bright allocated link nor one gold rim is
// enough to identify a tooltip.
fn tooltip_rim(p: &[u8; 3]) -> bool {
    let [r, g, b] = p.map(i16::from);
    r >= 35 && r >= g - 4 && g >= b + 5 && r >= b + 10
}

fn header_runs(image: &RgbImage, x_step: u32, y_step: u32) -> Vec<HeaderRun> {
    let (w, h) = image.dimensions();
    let mut runs = Vec::new();
    let minimum = (f64::from(h) * 0.10).round() as u32;
    let raw = image.as_raw();
    let stride = w as usize * 3;
    // A hover near the top of the tree can clamp the native tooltip to
    // y=0, directly in front of the Passive Skills heading.
    for y in (0..h * 96 / 100).step_by(y_step as usize) {
        let row = &raw[y as usize * stride..(y as usize + 1) * stride];
        let samples = row
            .chunks_exact(3)
            .step_by(x_step as usize)
            .enumerate()
            .map(|(i, p)| {
                (i as u32 * x_step, {
                    let [r, g, b] = [p[0], p[1], p[2]].map(i16::from);
                    let silver = r >= 42 && (r - g).abs() <= 4 && g >= b + 3 && r >= b + 4;
                    (tooltip_rim(&[p[0], p[1], p[2]]) || silver).then_some(0)
                })
            });
        // Tolerate a one-sample interruption in the ornate rim.
        super::hud::horizontal_runs(samples, x_step, minimum, 2, |left, right| {
            let colors = row[left as usize * 3..right as usize * 3]
                .chunks_exact(3)
                .step_by(x_step as usize);
            let total = colors.len();
            let warm =
                colors.filter(|p| tooltip_rim(&[p[0], p[1], p[2]])).count() * 100 >= total * 72;
            runs.push(HeaderRun {
                left,
                right,
                y,
                warm,
            });
        });
    }
    runs
}

fn max_channel(p: &[u8; 3]) -> u8 {
    p[0].max(p[1]).max(p[2])
}

/// The translucent black tooltip body reduces the brightness of the
/// tree abruptly at its vertical edges. Verify that opacity transition
/// at the candidate's approximate X coordinates and refine to pixel bounds.
fn tooltip_body_edge(image: &RgbImage, x: u32, y: u32, left: bool, step: u32) -> bool {
    let outside = if left {
        x.checked_sub(step)
    } else {
        x.checked_add(step).filter(|&x| x < image.width())
    };
    let Some(outside) = outside else {
        return false;
    };
    let inside = max_channel(&image.get_pixel(x, y).0);
    inside <= 12 && max_channel(&image.get_pixel(outside, y).0) >= inside + 6
}

fn refine_tooltip_edge(
    image: &RgbImage,
    x: u32,
    header_bottom: u32,
    left: bool,
    x_step: u32,
    unit: f64,
) -> (f64, u32) {
    let y_step = (unit as u32).max(1);
    let start = header_bottom + (2.0 * unit).round().max(2.0) as u32;
    let end = (header_bottom + (16.0 * unit).round() as u32).min(image.height());
    let mut best = (0.0f64, x);
    for x in x.saturating_sub(2 * x_step)..=(x + 2 * x_step).min(image.width() - 1) {
        let (mut support, mut total) = (0, 0);
        for y in (start..end).step_by(y_step as usize) {
            support += tooltip_body_edge(image, x, y, left, y_step) as u32;
            total += 1;
        }
        let ratio = f64::from(support) / f64::from(total.max(1));
        if ratio > best.0 {
            best = (ratio, x);
        }
    }
    best
}

// An inset title rim can end well inside the actual tooltip. Confirm its
// violet stat text and the horizontal opacity change at the bottom: a tree
// link can continue an apparent vertical edge below the card.
fn stat_body_bottom(
    image: &RgbImage,
    left: u32,
    right: u32,
    header_bottom: u32,
    estimate: u32,
) -> Option<u32> {
    let h = image.height();
    let dy = (h / 720).max(1);
    let step = (h / 180).max(2);
    let from = estimate.saturating_sub(h / 28).max(header_bottom + h / 40);
    let end = estimate.min(h.saturating_sub(2 * dy));
    let bottom = (from..=end).rev().find(|&y| {
        let xs = (left + step..right.saturating_sub(step)).step_by(step as usize);
        let total = xs.len();
        let contrast = xs
            .filter(|&x| {
                let value = |y| max_channel(&image.get_pixel(x, y).0);
                let above = value(y - dy).max(value(y - 2 * dy));
                let below = value(y).min(value(y + dy));
                above <= 13 && below >= above + 6
            })
            .count();
        total > 0 && contrast * 100 >= total * 62
    })?;
    let text = fraction(
        image,
        [
            f64::from(left + step),
            f64::from(header_bottom + dy),
            f64::from(right - step),
            f64::from(bottom),
        ],
        2 * dy,
        |p| {
            let [r, g, b] = p.map(i16::from);
            b >= 60 && b >= r + 18 && b >= g + 18
        },
    );
    (text >= 0.008).then_some(bottom)
}

fn tooltip_bounds(image: &RgbImage, surface: TreeSurface) -> Option<[f64; 4]> {
    let (w, h) = image.dimensions();
    let (wf, hf) = (f64::from(w), f64::from(h));
    let unit = hf / 720.0;
    let x_step = (h / 120).max(2);
    let y_step = (h / 720).max(1);
    let runs = header_runs(image, x_step, y_step);
    let edge_tolerance = (0.027 * hf) as u32 + x_step;
    let min_header = (0.028 * hf) as u32;
    let max_header = (0.095 * hf) as u32;
    let mut result = None;
    // The outer bottom rim is also a reliable edge of the black body.
    // Try lower candidates first so inner rims do not shorten the mask.
    for bottom in runs.iter().rev() {
        if bottom.y + (0.035 * hf) as u32 >= h {
            continue;
        }
        let first = runs.partition_point(|r| r.y < bottom.y.saturating_sub(max_header));
        let last = runs.partition_point(|r| r.y <= bottom.y.saturating_sub(min_header));
        for top in &runs[first..last] {
            // Half-resolution capture may sample an ornate inset rim
            // instead of the thin outer lower rim. Near the top edge,
            // use the wider enclosing rim to seed the vertical edges.
            let near_top = top.y < h * 6 / 100;
            let tolerance = if near_top {
                (0.042 * hf) as u32 + x_step
            } else {
                edge_tolerance
            };
            let title_h = bottom.y - top.y;
            let left_inset = bottom.left.saturating_sub(top.left);
            let right_inset = top.right.saturating_sub(bottom.right);
            let inset_silver = left_inset.min(right_inset) >= x_step;
            let aligned = top.left.abs_diff(bottom.left) <= tolerance
                && top.right.abs_diff(bottom.right) <= tolerance;
            // On small-passive cards the rounded title ends can leave only
            // the middle of the lower metal rim visible at the capture stride.
            let inset_rim = left_inset.min(right_inset) >= 2 * x_step
                && left_inset.abs_diff(right_inset) <= 2 * x_step
                && left_inset.max(right_inset) <= title_h + 2 * x_step
                && bottom.right - bottom.left >= (top.right - top.left) / 2;
            if (!top.warm && !bottom.warm && !inset_silver) || (!aligned && !inset_rim) {
                continue;
            }
            let left = top.left.min(bottom.left);
            let right = top.right.max(bottom.right);
            // Expect a dark title plaque between two aligned horizontal
            // rims, and a much darker (near-black) body beneath the rim.
            // Real tree edges may be adjacent, but lack this opacity step.
            let inset = (f64::from(right - left) * 0.05).round() as u32;
            if fraction(
                image,
                [
                    f64::from(left + inset),
                    f64::from(top.y + title_h * 3 / 10),
                    f64::from(right - inset),
                    f64::from(bottom.y - title_h / 5),
                ],
                (h / 240).max(1),
                |p| max_channel(p) < 55,
            ) < 0.70
            {
                continue;
            }
            let dark_body_below = |y: u32| {
                fraction(
                    image,
                    [
                        f64::from(left + x_step),
                        f64::from(y) + (3.0 * unit).max(2.0),
                        f64::from(right.saturating_sub(x_step)),
                        f64::from(y) + (12.0 * unit).max(4.0),
                    ],
                    y_step,
                    |p| max_channel(p) <= 14,
                ) >= 0.66
            };
            // An inset rim can also satisfy the normal alignment tolerance.
            // Locate the black body below it, even when the row immediately
            // beneath still belongs to the title plaque.
            let ordinary_top = bottom.y
                + if near_top {
                    (3.0 * unit).round() as u32
                } else {
                    0
                };
            let inset_top = bottom.y + title_h / 5;
            let (body_top, deep_inset) = if aligned && dark_body_below(ordinary_top) {
                (ordinary_top, false)
            } else if inset_rim && dark_body_below(inset_top) {
                (inset_top, true)
            } else {
                continue;
            };
            let (seed_l, seed_r) = if near_top || !bottom.warm || deep_inset {
                (left, right - 1)
            } else {
                (bottom.left, bottom.right - 1)
            };
            let (ls, mut l) = refine_tooltip_edge(image, seed_l, body_top, true, x_step, unit);
            let (rs, mut r) = refine_tooltip_edge(image, seed_r, body_top, false, x_step, unit);
            // Either edge can meet a dark side window/screen boundary,
            // but then the other edge must show a sustained transition.
            if !((ls.min(rs) >= 0.22 && ls.max(rs) >= 0.55) || ls.max(rs) >= 0.82) {
                continue;
            }
            if ls < 0.22 {
                l = left.saturating_sub(x_step);
            }
            if rs < 0.22 {
                r = (right + x_step).min(w - 1);
            }
            if r.saturating_sub(l) < (0.10 * hf) as u32 {
                continue;
            }
            let scan_step = (2.0 * unit).round().max(1.0) as u32;
            let permitted_gap = (12.0 * unit).round().max(5.0) as u32;
            let mut last_edge = bottom.y;
            for y in (bottom.y + scan_step..h).step_by(scan_step as usize) {
                if tooltip_body_edge(image, l, y, true, y_step)
                    || tooltip_body_edge(image, r, y, false, y_step)
                {
                    last_edge = y;
                }
                if y - last_edge > permitted_gap {
                    break;
                }
            }
            let b = (last_edge + scan_step).min(h);
            if b - bottom.y < (0.024 * hf) as u32 {
                continue;
            }
            // A fixed control can have an inferred side edge extending a few
            // pixels onto the canvas. Require the card interior to overlap it.
            let inset = (r - l) / 8;
            let overlaps_tree = [l + inset, (l + r) / 2, r - inset].into_iter().any(|x| {
                [top.y, (top.y + b) / 2, b.saturating_sub(1)]
                    .into_iter()
                    .any(|y| surface.contains(f64::from(x), f64::from(y), wf, hf, 0.0))
            });
            if !overlaps_tree {
                continue;
            }
            let margin = (hf * 0.0042).ceil();
            let bottom_edge = if bottom.warm && !deep_inset {
                (f64::from(b) + margin).min(hf)
            } else if let Some(edge) = stat_body_bottom(image, l, r, bottom.y, b) {
                f64::from(edge)
            } else {
                continue;
            };
            result = Some([
                (f64::from(l) - margin).max(0.0) / wf,
                (f64::from(top.y) - margin).max(0.0) / hf,
                (f64::from(r + 1) + margin).min(wf) / wf,
                bottom_edge / hf,
            ]);
            break;
        }
        if result.is_some() {
            break;
        }
    }
    result
}

/// Locate the long raised metal lip on the experience bar. A tree connection
/// can form a bright horizontal line, but lacks the broad metal face below it.
fn experience_bar_top(image: &RgbImage) -> Option<f64> {
    let (w, h) = image.dimensions();
    let depth = (h / 250).max(2);
    let half_span = (h * 26 / 100).min(w / 4);
    let columns: [_; 33] =
        std::array::from_fn(|i| w / 2 - half_span + i as u32 * 2 * half_span / 32);
    for y in (h - h / 16)..(h - depth) {
        let aligned = columns
            .iter()
            .filter(|&&x| {
                let [r, g, b] = image.get_pixel(x, y).0.map(i16::from);
                let above = i16::from(image.get_pixel(x, y - 1)[0]);
                let metal = |offset| {
                    let [r, g, b] = image.get_pixel(x, y + offset).0;
                    r >= 30 && r >= g && g >= b
                };
                r >= 56
                    && r - g >= 3
                    && g - b >= 2
                    && r - b < 70
                    && r - above >= 13
                    && metal(2)
                    && metal(depth)
            })
            .count();
        if aligned >= 25 {
            // Leave one sample above the lip for anti-aliasing and half-resolution capture.
            return Some(f64::from(y - 1) / f64::from(h));
        }
    }
    None
}

fn mask_game_hud(
    image: &RgbImage,
    mut surface: TreeSurface,
    short_layout: Option<(f64, PointLayout)>,
) -> TreeSurface {
    surface.experience_bar_top = experience_bar_top(image).unwrap_or(FALLBACK_HUD_TOP);
    surface.hud = NativeHud::Poe2(Hud::measure(image, short_layout));
    tooltip_bounds(image, surface)
        .and_then(|rect| surface.with_tooltip_fractions(rect))
        .unwrap_or(surface)
}

/// The Character and Inventory windows share a gold heading lower than
/// the passive heading and a long bronze vertical frame at their inner
/// edge. Require both features. A bright node or a tooltip alone cannot
/// establish an occlusion, nor can a dark arbitrary sidebar.
fn side_panel_edge(image: &RgbImage, left: bool) -> Option<f64> {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let step = (image.height() / 180).max(1);
    let from_edge = |x: f64| if left { x } else { w - x };
    let mut candidates = Vec::new();
    for scale in [0.8, 0.9, 1.0, 1.1, 1.2, 1.3] {
        let unit = h * scale;
        let extent = 0.615 * unit;
        // The centered passive title must still be exposed.
        if extent >= w * 0.5 - 0.105 * h {
            continue;
        }
        let center = from_edge(extent * 0.5);
        let title = fraction(
            image,
            [
                center - 0.108 * unit,
                0.05 * unit,
                center + 0.108 * unit,
                0.08 * unit,
            ],
            step,
            warm_gold,
        );
        if title >= 0.42 {
            candidates.push((title, extent, unit));
        }
    }
    candidates.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    for (_, extent, unit) in candidates {
        let nominal = from_edge(extent);
        let x0 = (nominal - 0.045 * unit).max(1.0) as u32;
        let x1 = (nominal + 0.045 * unit).min(w - 2.0) as u32;
        let mut best: Option<(f64, f64)> = None;
        for x in x0..=x1 {
            let x = f64::from(x);
            let border = fraction(image, [x, 0.11 * h, x + 1.0, 0.78 * h], step, bronze);
            if border < 0.74 {
                continue;
            }
            // On its tree-facing side the tall frame gives way to the
            // neutral-blue canvas, not another inventory slot or ornament.
            let (a, b) = if left {
                (x + 0.018 * h, x + 0.056 * h)
            } else {
                (x - 0.056 * h, x - 0.018 * h)
            };
            let backdrop = fraction(image, [a, 0.12 * h, b, 0.72 * h], step, navy);
            if backdrop < 0.58 {
                continue;
            }
            let score = border + 0.2 * backdrop - (x - nominal).abs() / unit;
            if best.is_none_or(|old| score > old.0) {
                best = Some((score, x));
            }
        }
        if let Some((_, x)) = best {
            // Allow for the few-pixel ornamental edge of the window. This
            // margin keeps matching and projected marks off the panel.
            let edge = if left { x + 0.012 * h } else { x - 0.012 * h };
            return Some(edge.clamp(0.0, w) / w);
        }
    }
    None
}

pub fn is_passive_tree(image: &RgbImage) -> bool {
    passive_tree_surface(image).is_some()
}

pub fn passive_tree_surface(image: &RgbImage) -> Option<TreeSurface> {
    passive_tree_surface_with_panels(image, super::guide_panels(image))
}

pub fn passive_tree_surface_with_panels(
    image: &RgbImage,
    panels: super::GuidePanels,
) -> Option<TreeSurface> {
    passive_tree_surface_with_panels_for(image, panels, Game::Poe2)
}

pub fn passive_tree_surface_with_panels_for(
    image: &RgbImage,
    panels: super::GuidePanels,
    game: Game,
) -> Option<TreeSurface> {
    measure_passive_surface(image, panels, game, false)
}

/// An opening requires the actual title lettering. Other landmarks can only
/// maintain a tree the game has already shown, e.g. under an open tooltip.
pub fn passive_tree_opening_surface(
    image: &RgbImage,
    panels: super::GuidePanels,
    game: Game,
) -> Option<TreeSurface> {
    measure_passive_surface(image, panels, game, true)
}

fn measure_passive_surface(
    image: &RgbImage,
    panels: super::GuidePanels,
    game: Game,
    require_title: bool,
) -> Option<TreeSurface> {
    if game == Game::Poe1 {
        return poe1::surface(image, panels, require_title);
    }
    if panels.gemcutting.is_some() {
        return None;
    }
    let (w, h) = image.dimensions();
    if w < 320 || h < 220 || w < h / 2 {
        return None;
    }
    let opening_title = if require_title {
        Some(passive_title_scale(image, None)?)
    } else {
        None
    };
    let step = (h / 400).max(1);
    let frac = |rect, classify| fraction(image, rect, step, classify);
    let (wf, hf) = (w as f64, h as f64);
    let middle = wf * 0.5;
    // The native passive heading stays centered even when side windows
    // cover the canvas. Keep the original plaque and flank checks.
    let heading_rects = [
        [
            middle - 0.12 * hf,
            0.006 * hf,
            middle + 0.12 * hf,
            0.045 * hf,
        ],
        [middle - 0.32 * hf, 0.0, middle - 0.18 * hf, 0.05 * hf],
        [middle + 0.18 * hf, 0.0, middle + 0.32 * hf, 0.05 * hf],
    ];
    let [gold, left, right] = heading_rects.map(|rect| frac(rect, warm_gold));
    let heading = gold >= 0.24 && left <= gold * 0.45 && right <= gold * 0.45;
    // A single-pixel bronze frame can fall between sampled pixels. The
    // inventory grid or skill rows also establish which tree controls are
    // covered. The exposed strip must still pass the passive-screen checks.
    let margin = 0.012 * hf / wf;
    let left_panel =
        side_panel_edge(image, true).or_else(|| panels.skills.map(|p| (p.edge + margin).min(1.)));
    let right_panel = side_panel_edge(image, false)
        .or_else(|| panels.inventory.map(|p| (p.edge - margin).max(0.)));
    let surface =
        TreeSurface::from_width_fractions(left_panel.unwrap_or(0.0), right_panel.unwrap_or(1.0))?;
    let (l, r) = surface.bounds(wf);
    if r - l < 0.26 * hf {
        return None;
    }
    let backdrop = if left_panel.is_none() && right_panel.is_none() {
        [0.05 * wf, 0.07 * hf, 0.85 * wf, 0.72 * hf]
    } else {
        let inset = (r - l) * 0.03;
        [l + inset, 0.07 * hf, r - inset, 0.72 * hf]
    };
    let evidence = |rect, classify, tooltip: Option<[f64; 4]>| {
        if let Some(tooltip) = tooltip {
            let (matching, exposed) = exposed_fraction(image, rect, step, classify, tooltip);
            // Occluded pixels cannot supply evidence of the native UI.
            if exposed < 0.80 {
                return None;
            }
            Some(matching)
        } else {
            Some(frac(rect, classify))
        }
    };
    let cyan_pixel = |p: &[u8; 3]| {
        let [r, g, b] = p.map(i32::from);
        g > 100 && b > 110 && g > r + 25 && b > r + 35
    };
    let planner_shortcut = |tooltip| {
        evidence([0.0, 0.0, 0.064 * hf, 0.067 * hf], cyan_pixel, tooltip)
            .is_some_and(|cyan| cyan >= 0.02)
    };
    let planner_badge = |scale: f64, tooltip| {
        if left_panel.is_some() {
            return false;
        }
        // Distinguish the actual Build Planner badge from a generic
        // cyan pixel or text fragment elsewhere in the corner. Its
        // bright emblem lies inside a muted teal disk and metal frame.
        let u = hf * scale;
        let interior = [0.007 * u, 0.010 * u, 0.044 * u, 0.048 * u];
        let frame = [0.0, 0.0, 0.056 * u, 0.062 * u];
        evidence(interior, cyan_pixel, tooltip).is_some_and(|f| f >= 0.08)
            && evidence(
                interior,
                |p: &[u8; 3]| {
                    let [r, g, b] = p.map(i32::from);
                    g >= 25 && g >= r + 7 && b >= g && b <= 120
                },
                tooltip,
            )
            .is_some_and(|f| f >= 0.22)
            && evidence(
                frame,
                |p: &[u8; 3]| {
                    let [r, g, b] = p.map(i32::from);
                    r >= 30 && r >= g - 2 && g >= b + 3 && r >= b + 5
                },
                tooltip,
            )
            .is_some_and(|f| f >= 0.05)
    };
    let heading_close = |tooltip| {
        // The red close button with its gold rim sits at the right end
        // of the centered title frame. It can remain exposed when the
        // title is entirely behind a tooltip and side panels hide the
        // other passive controls.
        UI_SCALES.into_iter().any(|scale| {
            let u = hf * scale;
            let (x, y) = (middle + 0.238 * u, 0.028 * u);
            let radius = 0.013 * u;
            let rect = [x - radius, y - radius, x + radius, y + radius];
            let red = evidence(
                rect,
                |p: &[u8; 3]| {
                    let [r, g, b] = p.map(i32::from);
                    r >= 65 && r > g + 28 && r > b + 20 && g > b + 2 && 100 * g < 62 * r
                },
                tooltip,
            );
            red.is_some_and(|red| red >= 0.14)
                && evidence(
                    rect,
                    |p| {
                        // The rim must provide a distinct gold color, not
                        // the same red-orange pixels as the button's center.
                        warm_gold(p) && 100 * i32::from(p[1]) >= 72 * i32::from(p[0])
                    },
                    tooltip,
                )
                .is_some_and(|gold| gold >= 0.07)
        })
    };
    let additional_landmark = |tooltip| {
        // An inventory panel alone does not identify the passive tree.
        // When the point counters are covered, require the exposed
        // native header close control as the extra landmark.
        if right_panel.is_some() {
            heading_close(tooltip)
        } else {
            planner_shortcut(tooltip) || heading_close(tooltip)
        }
    };
    let point_bar_rects = |ui_scale: f64| {
        // The skill and ascendancy bars separated by the two dark
        // weapon-set rows identify the actual passive-point controls.
        let unit = hf * ui_scale;
        [
            (0.017, 0.041),
            (0.130, 0.165),
            (0.057, 0.078),
            (0.097, 0.118),
        ]
        .map(|(top, bottom)| {
            [
                wf - 0.225 * unit,
                top * unit,
                wf - 0.01 * unit,
                bottom * unit,
            ]
        })
    };
    let bar_pattern = |[first, second, a, b]: [f64; 4]| {
        let valley = (a + b) * 0.5;
        first > 0.25 && second > 0.25 && first > valley * 1.65 && second > valley * 1.65
    };
    let point_bars =
        |scale, tooltip| match point_bar_rects(scale).map(|r| evidence(r, bronze, tooltip)) {
            [Some(first), Some(second), Some(a), Some(b)] => bar_pattern([first, second, a, b]),
            _ => false,
        };
    let weapon_set_badges = |scale: f64, tooltip| {
        // The Roman numerals I and II use different colors in separate rows.
        let u = hf * scale;
        let rect = |top: f64, bottom: f64| [wf - 0.196 * u, top * u, wf - 0.176 * u, bottom * u];
        let first = evidence(
            rect(0.057, 0.080),
            |p: &[u8; 3]| {
                let [r, g, b] = p.map(i32::from);
                r >= 85 && r > g + 30 && r > b + 22
            },
            tooltip,
        )
        .is_some_and(|f| f >= 0.025);
        let second = |color| evidence(rect(0.093, 0.117), color, tooltip);
        first
            && (second(|p| {
            let [r, g, b] = p.map(i32::from);
            g >= 65 && g > r + 10 && g > b + 18
        }).is_some_and(|f| f >= 0.012)
            // Scaled captures soften the thin green strokes of II to olive.
            // Require a larger patch when using this less saturated color.
            || second(|p| {
                let [r, g, b] = p.map(i32::from);
                g >= 55 && g > r + 5 && g > b + 28
            }).is_some_and(|f| f >= 0.05))
    };
    let native_search = |scale: f64, lift: f64, tooltip| {
        // The same framed search field and its two metal controls move up
        // when the game omits the Weapon Set and Ascendancy Points rows.
        let u = hf * scale;
        let rect = |l: f64, t: f64, r: f64, b: f64| {
            [wf - l * u, (t - lift) * u, wf - r * u, (b - lift) * u]
        };
        let pale = |p: &[u8; 3]| {
            let [r, g, b] = p.map(i32::from);
            r >= 70 && g >= 60 && r >= g - 4 && g >= b + 8
        };
        evidence(
            rect(0.189, 0.186, 0.038, 0.216),
            |p| max_channel(p) <= 55,
            tooltip,
        )
        .is_some_and(|f| f >= 0.60)
            && evidence(rect(0.215, 0.175, 0.012, 0.224), bronze, tooltip)
                .is_some_and(|f| f >= 0.035)
            && evidence(rect(0.208, 0.185, 0.185, 0.214), pale, tooltip).is_some_and(|f| f >= 0.045)
            && evidence(rect(0.043, 0.185, 0.020, 0.214), pale, tooltip).is_some_and(|f| f >= 0.07)
    };
    let expanded_points = |tooltip| {
        UI_SCALES
            .into_iter()
            .any(|scale| point_bars(scale, tooltip))
    };
    let short_points = |scale, tooltip| {
        if evidence(point_bar_rects(scale)[0], bronze, tooltip).is_none_or(|f| f <= 0.25) {
            return None;
        }
        // Search sits directly below the last unlocked control. Both colored
        // weapon-set labels distinguish the three-row layout before Ascendancy.
        if weapon_set_badges(scale, tooltip) && native_search(scale, 32. / 720., tooltip) {
            Some(PointLayout::WeaponSets)
        } else if native_search(scale, 84. / 720., tooltip)
            && (planner_badge(scale, tooltip) || heading_close(tooltip))
        {
            Some(PointLayout::Compact)
        } else {
            None
        }
    };
    let point_panel = right_panel.is_none() && (heading || planner_shortcut(None));
    let expanded = point_panel && expanded_points(None);
    // Prefer the complete stack when it is visible. Its weapon labels can
    // occupy the compact search field's location at a different UI scale.
    let short_surface = if point_panel && !expanded {
        UI_SCALES
            .into_iter()
            .find_map(|scale| short_points(scale, None).map(|layout| (scale, layout)))
            .and_then(|(scale, layout)| {
                let masked = mask_game_hud(image, surface, Some((scale, layout)));
                // A tooltip over the Weapon Set rows can resemble the raised
                // search field. Only exposed controls establish the layout.
                masked
                    .tooltip_bounds(wf, hf)
                    .is_none_or(|tip| short_points(scale, Some(tip)) == Some(layout))
                    .then_some(masked)
            })
    } else {
        None
    };
    let masked_surface = || short_surface.unwrap_or_else(|| mask_game_hud(image, surface, None));
    let side_controls = |tooltip: Option<[f64; 4]>| {
        // Side evidence is a separate positive identification of the
        // current passive screen. It does not depend on the title or
        // on finding any particular tooltip shape.
        if short_surface.is_some() {
            return true;
        }
        let mut panel_support = false;
        for scale in UI_SCALES {
            let badge = planner_badge(scale, tooltip);
            if right_panel.is_some() {
                // Verified Inventory frame plus the remaining distinct
                // native badge, not two generic side panels.
                panel_support |= badge;
            } else {
                let labels = weapon_set_badges(scale, tooltip);
                if !(badge || labels || left_panel.is_some()) || !point_bars(scale, tooltip) {
                    continue;
                }
                let search = native_search(scale, 0., tooltip);
                // The complete right-side stack is distinctive on its own:
                // both point bars, the two colored labels, and the framed
                // search field. A visible planner badge can corroborate
                // the shorter stack when the game hides the search field.
                if (labels && search) || (badge && (labels || search)) {
                    return true;
                }
                panel_support |= left_panel.is_some() && (labels || search);
            }
        }
        if !panel_support {
            return false;
        }
        // A generic side window is weaker than a real passive control.
        // With one control group hidden, corroborate the remaining
        // group's identity with the exposed dark tree backdrop.
        if let Some(rect) = tooltip {
            let (dark, exposed) = exposed_fraction(image, backdrop, step, navy, rect);
            dark > 0.50 && exposed >= 0.35
        } else {
            frac(backdrop, navy) > 0.50
        }
    };
    let independent_controls = |tooltip: Option<[f64; 4]>| {
        if evidence(backdrop, navy, tooltip).is_none_or(|dark| dark <= 0.50) {
            return false;
        }
        if right_panel.is_some() {
            // Inventory physically hides the two native point bars. With the
            // left side exposed, require the tree's cyan shortcut icon instead.
            // If Character also covers that icon, the two independently
            // verified side frames and the centered heading establish the
            // exposed tree strip; registration still requires current graph
            // evidence before it can draw any nodes.
            return left_panel.is_some() || planner_shortcut(tooltip);
        }
        short_surface.is_some()
            || if tooltip.is_none() {
                expanded
            } else {
                expanded_points(tooltip)
            }
    };
    if heading && independent_controls(None) {
        // The original fast, strict passive-screen gate.
        return Some(masked_surface());
    }

    // Retain a fast negative path when neither the gold plaque nor an
    // independent native landmark is present. A very wide tooltip can
    // obscure all gold pixels, so absence of gold is not by itself a
    // reason to close the UI.
    let visible_side_controls = side_controls(None);
    if !visible_side_controls && gold < 0.15 * 0.40 && !additional_landmark(None) {
        return None;
    }
    let surface = masked_surface();
    let tooltip = surface.tooltip_bounds(wf, hf);
    let title_scale = opening_title.or_else(|| passive_title_scale(image, tooltip));
    let Some(tooltip) = tooltip else {
        // The screen is known to be open even though the canvas
        // occlusion could not be bounded. Do not hide the web UI or
        // treat arbitrary popup pixels as passive nodes.
        return (visible_side_controls || title_scale.is_some())
            .then_some(surface.with_unverified_occlusion());
    };
    let [(gold, gold_exposed), (left, left_exposed), (right, right_exposed)] =
        heading_rects.map(|rect| exposed_fraction(image, rect, step, warm_gold, tooltip));
    // The original partial-heading proof still requires surviving gold
    // and at least one visible, dark flank.
    let recovered = (gold_exposed < 1.0 || left_exposed < 1.0 || right_exposed < 1.0)
        && gold_exposed >= 0.15
        && gold >= 0.40
        && (left_exposed >= 0.20 || right_exposed >= 0.20)
        && (left_exposed < 0.20 || left <= gold * 0.45)
        && (right_exposed < 0.20 || right <= gold * 0.45);
    // When the verified tooltip actually covers nearly the whole
    // heading, the surviving native controls identify the still-open
    // tree instead. Never accept an absent heading with an unrelated
    // tooltip elsewhere, or use pixels inside the tooltip as landmarks.
    let covered = gold_exposed <= 0.20
        && tooltip[0] <= middle
        && tooltip[2] >= middle
        && additional_landmark(Some(tooltip));
    if (heading || recovered || covered) && independent_controls(Some(tooltip)) {
        return Some(surface);
    }
    if let Some(scale) = title_scale {
        // A verified card over the missing Weapon Set controls explains the
        // obstruction only if the exposed parts of the stack still agree.
        // A card elsewhere must not authorize unknown popup pixels.
        let rows =
            point_bar_rects(scale).map(|r| exposed_fraction(image, r, step, bronze, tooltip));
        let covered_rows = rows.iter().any(|&(_, exposed)| exposed < 0.80);
        let remaining = std::array::from_fn(|i| {
            let (brown, exposed) = rows[i];
            if exposed >= 0.20 {
                brown
            } else {
                f64::from(i < 2)
            }
        });
        let (dark, exposed) = exposed_fraction(image, backdrop, step, navy, tooltip);
        if covered_rows && bar_pattern(remaining) && dark > 0.50 && exposed >= 0.35 {
            return Some(surface);
        }
    }
    if !side_controls(Some(tooltip)) {
        return title_scale.map(|_| surface.with_unverified_occlusion());
    }
    // Side controls still prove the screen if the title cannot be
    // authenticated. Do not weaken the projection gate: a narrower
    // recognized tooltip cannot explain other missing title pixels.
    let fully_covered = gold_exposed <= 0.20 && tooltip[0] <= middle && tooltip[2] >= middle;
    Some(if heading || recovered || fully_covered {
        surface
    } else {
        surface.with_unverified_occlusion()
    })
}

#[cfg(test)]
mod tooltip_tests {
    use super::*;

    fn plaque(
        rect: [u32; 4],
        lower_rim: [u32; 3],
        body_top: u32,
        scale: u32,
        text: [u8; 3],
    ) -> RgbImage {
        let [left, top, right, bottom] = rect;
        let [rim_left, rim_y, rim_right] = lower_rim;
        RgbImage::from_fn(1280 * scale, 720 * scale, |x, y| {
            let (x, y) = (x / scale, y / scale);
            let rgb = if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
                [15, 16, 22]
            } else if y == top || (y == rim_y && (rim_left..rim_right).contains(&x)) {
                [96, 89, 71]
            } else if y < body_top {
                [27, 25, 20]
            } else if (body_top + 9..body_top + 16).contains(&y)
                && (left + 14..right - 14).contains(&x)
                && x % 7 < 3
            {
                text
            } else {
                [2, 2, 3]
            };
            image::Rgb(rgb)
        })
    }

    #[test]
    fn small_passive_card_has_a_deeply_inset_lower_rim() {
        // Different sample phases see different spans of the same thin lower rim.
        for lower in [[342, 405, 494], [335, 405, 510], [350, 405, 485]] {
            for scale in [1, 2] {
                let image = plaque([311, 372, 525, 471], lower, 412, scale, [120, 116, 191]);
                let bounds = tooltip_bounds(&image, TreeSurface::default())
                    .unwrap_or_else(|| panic!("Attack Area lower rim {lower:?} at scale {scale}"));
                let [left, top, right, bottom] = bounds;
                assert!((left * 1280. - 311.).abs() <= 5.);
                assert!((top * 720. - 372.).abs() <= 5.);
                assert!((right * 1280. - 525.).abs() <= 5.);
                assert!((bottom * 720. - 471.).abs() <= 1.);
            }
        }
    }

    #[test]
    fn a_thin_exposed_sliver_of_the_point_controls_is_not_a_tooltip() {
        let image = plaque(
            [1106, 97, 1262, 152],
            [1106, 131, 1262],
            132,
            1,
            [102, 94, 78],
        );
        assert!(tooltip_bounds(&image, TreeSurface::default()).is_none());
    }
}
