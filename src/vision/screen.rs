//! Identify the visible passive canvas, including native game side windows.
//! All measurements use rendered colors and geometry, not game state.
use super::tree_area;
use image::RgbImage;

/// Horizontal limits of the currently unobscured game tree, expressed as
/// fractions of the capture width so every sampled/pyramid level agrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeSurface {
    left: f64,
    right: f64,
}

impl Default for TreeSurface {
    fn default() -> Self {
        Self {
            left: 0.0,
            right: 1.0,
        }
    }
}

impl TreeSurface {
    /// Construct a visible horizontal strip in normalized capture coordinates.
    pub fn from_width_fractions(left: f64, right: f64) -> Option<Self> {
        (left.is_finite() && right.is_finite() && left >= 0.0 && right <= 1.0 && left < right)
            .then_some(Self { left, right })
    }

    pub fn bounds(self, width: f64) -> (f64, f64) {
        (self.left * width, self.right * width)
    }

    pub fn width_fraction(self) -> f64 {
        self.right - self.left
    }

    pub fn contains(self, x: f64, y: f64, width: f64, height: f64, pad: f64) -> bool {
        let (left, right) = self.bounds(width);
        x >= left + pad && x < right - pad && tree_area(x, y, width, height, pad)
    }

    pub fn content_position(self, x: f64, y: f64, width: u32, height: u32) -> bool {
        let unit = (f64::from(height) / 720.0).clamp(0.75, 3.0);
        self.contains(x, y, f64::from(width), f64::from(height), 3.0 * unit)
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
    let (w, h) = image.dimensions();
    if w < 320 || h < 220 || w < h / 2 {
        return None;
    }
    let step = (h / 400).max(1);
    let frac = |rect, classify| fraction(image, rect, step, classify);
    let (wf, hf) = (w as f64, h as f64);
    let middle = wf * 0.5;
    // The native passive heading stays centered even when side windows
    // cover the canvas. Keep the original plaque and flank checks.
    let gold = frac(
        [
            middle - 0.12 * hf,
            0.006 * hf,
            middle + 0.12 * hf,
            0.045 * hf,
        ],
        warm_gold,
    );
    let left = frac(
        [middle - 0.32 * hf, 0.0, middle - 0.18 * hf, 0.05 * hf],
        warm_gold,
    );
    let right = frac(
        [middle + 0.18 * hf, 0.0, middle + 0.32 * hf, 0.05 * hf],
        warm_gold,
    );
    if gold < 0.24 || left > gold * 0.45 || right > gold * 0.45 {
        return None;
    }
    let left_panel = side_panel_edge(image, true);
    let right_panel = side_panel_edge(image, false);
    let surface =
        TreeSurface::from_width_fractions(left_panel.unwrap_or(0.0), right_panel.unwrap_or(1.0))?;
    let (l, r) = surface.bounds(wf);
    if r - l < 0.26 * hf {
        return None;
    }
    let dark = if left_panel.is_none() && right_panel.is_none() {
        frac([0.05 * wf, 0.07 * hf, 0.85 * wf, 0.72 * hf], navy)
    } else {
        let inset = (r - l) * 0.03;
        frac([l + inset, 0.07 * hf, r - inset, 0.72 * hf], navy)
    };
    if dark <= 0.50 {
        return None;
    }
    if right_panel.is_some() {
        // Inventory physically hides the two native point bars. With the
        // left side exposed, require the tree's cyan shortcut icon instead.
        // If Character also covers that icon, the two independently
        // verified side frames and the centered heading establish the
        // exposed tree strip; registration still requires current graph
        // evidence before it can draw any nodes.
        let cyan = frac([0.0, 0.0, 0.064 * hf, 0.067 * hf], |p| {
            let [r, g, b] = p.map(i32::from);
            g > 100 && b > 110 && g > r + 25 && b > r + 35
        });
        return (left_panel.is_some() || cyan >= 0.02).then_some(surface);
    }
    // With no right-side occlusion, keep requiring both point bars and the
    // darker weapon-set rows. This rejects unrelated dark game menus.
    let counters = [0.8, 0.9, 1.0, 1.1, 1.2, 1.3].into_iter().any(|ui_scale| {
        let unit = hf * ui_scale;
        let brown = |top: f64, bottom: f64| {
            frac(
                [
                    wf - 0.225 * unit,
                    top * unit,
                    wf - 0.01 * unit,
                    bottom * unit,
                ],
                bronze,
            )
        };
        let first = brown(0.017, 0.041);
        let second = brown(0.130, 0.165);
        let valley = (brown(0.057, 0.078) + brown(0.097, 0.118)) * 0.5;
        first > 0.25 && second > 0.25 && first > valley * 1.65 && second > valley * 1.65
    });
    counters.then_some(surface)
}
