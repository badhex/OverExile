//! Solid mouse-and-keyboard HUD outlines. Distances are measured on a
//! 720-pixel-high game capture, then fitted to the chrome in the current frame.
use image::RgbImage;

/// Find long horizontal runs in one sparsely sampled HUD row. Optional shades
/// distinguish adjoining dark bands. A constant shade tests shape alone.
pub(super) fn horizontal_runs(
    samples: impl Iterator<Item = (u32, Option<u8>)>,
    step: u32,
    minimum_width: u32,
    gap_samples: u32,
    mut visit: impl FnMut(u32, u32),
) {
    let mut first: Option<(u32, u8)> = None;
    let mut last = 0;
    let mut hits = 0;
    let mut finish = |left: u32, last: u32, hits: u32| {
        let width = last + 1 - left;
        if width >= minimum_width && hits * step * 100 >= width * 72 {
            visit(left, last + 1);
        }
    };
    for (x, shade) in samples {
        if let Some((left, reference)) = first {
            if shade.is_some_and(|s| s.abs_diff(reference) <= 3) {
                last = x;
                hits += 1;
                continue;
            }
            if x - last < gap_samples * step {
                continue;
            }
            finish(left, last, hits);
            first = None;
        }
        if let Some(shade) = shade {
            first = Some((x, shade));
            last = x;
            hits = 1;
        }
    }
    if let Some((left, _)) = first {
        finish(left, last, hits);
    }
}

// Each vertical strip ends at the given distance inward from the screen edge.
// Its height follows the crown of the globe, the action bar and its carved end.
const LOWER: &[(f64, f64)] = &[
    (8., 132.),
    (22., 142.),
    (46., 149.),
    (58., 145.),
    (88., 150.),
    (99., 146.),
    (109., 142.),
    (119., 138.),
    (129., 133.),
    (138., 126.),
    (146., 118.),
    (153., 111.),
    (161., 105.),
    (316., 101.),
    (323., 100.),
    (330., 96.),
    (345., 91.),
    (351., 81.),
    (355., 65.),
    (361., 42.),
    (369., 29.),
    (378., 22.),
    (386., 15.),
];
// Bottom and inward extent of each horizontal strip. The info button
// protrudes beyond the point counter, weapon rows, and search frame.
const UPPER: &[(f64, f64)] = &[
    (5., 194.),
    (30., 191.),
    (34., 184.),
    (36., 179.),
    (89., 165.),
    (124., 169.),
    (179., 165.),
];
// In the refund view Your Gold sits between Ascendancy Points and Search.
const REFUND_SEARCH_BOTTOM: f64 = 204.;
const REFUND_UPPER: &[(f64, f64)] = &[
    UPPER[0],
    UPPER[1],
    UPPER[2],
    UPPER[3],
    UPPER[4],
    (149., 169.),
    (REFUND_SEARCH_BOTTOM, 165.),
];
const COMPACT_UPPER: &[(f64, f64)] = &[UPPER[0], UPPER[1], UPPER[2], UPPER[3], (96., 165.)];
const WEAPON_SETS_UPPER: &[(f64, f64)] = &[
    UPPER[0],
    UPPER[1],
    UPPER[2],
    UPPER[3],
    UPPER[4],
    (148., 165.),
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum PointLayout {
    #[default]
    Full,
    Refund,
    SearchHidden,
    WeaponSets,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    scale: f64,
    inset: f64,
}

impl Default for Anchor {
    fn default() -> Self {
        Self {
            scale: 1.,
            inset: 0.,
        }
    }
}

impl Anchor {
    fn units(self, width: f64, height: f64) -> (f64, f64) {
        (self.scale * height / 720., self.inset * width)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Hud {
    lower: [Anchor; 2],
    upper: Anchor,
    points: PointLayout,
}

fn strips(profile: &[(f64, f64)]) -> impl Iterator<Item = (f64, f64, f64)> + '_ {
    let mut start = 0.;
    profile.iter().map(move |&(end, depth)| {
        let previous = start;
        start = end;
        (previous, end, depth)
    })
}

impl Hud {
    pub(super) fn measure(image: &RgbImage, short_layout: Option<(f64, PointLayout)>) -> Self {
        let left = action_bar(image, false);
        let right = action_bar(image, true);
        let lower = [
            left.or(right).unwrap_or_default(),
            right.or(left).unwrap_or_default(),
        ];
        let (upper, points) = match short_layout {
            Some((scale, layout)) => (Anchor { scale, inset: 0. }, layout),
            None => point_controls(image, lower[1]),
        };
        Self {
            lower,
            upper,
            points,
        }
    }

    fn lower_rects(self, right: bool, w: f64, h: f64) -> impl Iterator<Item = [f64; 4]> {
        let (u, inset) = self.lower[usize::from(right)].units(w, h);
        strips(LOWER).map(move |(start, end, rise)| {
            let x = if right {
                w - inset - end * u
            } else {
                inset + start * u
            };
            [x, h - rise * u, (end - start) * u, rise * u]
        })
    }

    fn upper_rects(self, w: f64, h: f64) -> impl Iterator<Item = [f64; 4]> {
        let (u, inset) = self.upper.units(w, h);
        let profile = match self.points {
            PointLayout::Full => UPPER,
            PointLayout::Refund => REFUND_UPPER,
            PointLayout::SearchHidden => &UPPER[..UPPER.len() - 1],
            PointLayout::WeaponSets => WEAPON_SETS_UPPER,
            PointLayout::Compact => COMPACT_UPPER,
        };
        strips(profile).map(move |(top, bottom, width)| {
            [
                w - inset - width * u,
                top * u,
                width * u,
                (bottom - top) * u,
            ]
        })
    }

    pub(super) fn rects(self, w: f64, h: f64) -> impl Iterator<Item = [f64; 4]> {
        self.upper_rects(w, h)
            .chain(self.lower_rects(false, w, h))
            .chain(self.lower_rects(true, w, h))
    }

    pub(super) fn occludes(self, x: f64, y: f64, w: f64, h: f64, pad: f64) -> bool {
        let intersects = |[l, t, rw, rh]: [f64; 4]| {
            x >= l - pad && x < l + rw + pad && y >= t - pad && y < t + rh + pad
        };
        let (u, inset) = self.upper.units(w, h);
        if y - pad < REFUND_SEARCH_BOTTOM * u
            && x + pad >= w - inset - 194. * u
            && self.upper_rects(w, h).any(intersects)
        {
            return true;
        }
        for right in [false, true] {
            let (u, inset) = self.lower[usize::from(right)].units(w, h);
            let inward = if right { w - x } else { x };
            if h - y - pad <= 150. * u
                && inward + pad >= inset
                && inward - pad <= inset + 386. * u
                && self.lower_rects(right, w, h).any(intersects)
            {
                return true;
            }
        }
        false
    }
}

fn metal([r, g, b]: [u8; 3]) -> bool {
    let [r, g, b] = [r, g, b].map(i16::from);
    r >= 55 && r >= g + 3 && g >= b + 2 && r - b < 85
}

/// Find the uninterrupted metal lip above the flask or skill slots. Its
/// height above the bottom gives the UI scale, and its inner end gives the inset.
fn action_bar(image: &RgbImage, right: bool) -> Option<Anchor> {
    let (w, h) = image.dimensions();
    let nominal = f64::from(h) / 720.;
    let step = nominal.round().max(1.) as u32 * 2;
    let pixel = |inward, y| {
        image
            .get_pixel(if right { w - 1 - inward } else { inward }, y)
            .0
    };
    for y in h - (145. * nominal) as u32..h - (65. * nominal) as u32 {
        let u = f64::from(h - y) / 100.;
        let mut start = None;
        let mut last = 0;
        for x in ((115. * u) as u32..w / 2).step_by(step as usize) {
            if metal(pixel(x, y)) {
                start.get_or_insert(x);
                last = x;
                continue;
            }
            if x - last <= step * 2 {
                continue;
            }
            let Some(first) = start.take() else { continue };
            if !(143. * u..=209. * u).contains(&f64::from(last - first)) {
                continue;
            }
            let inset = f64::from(last + step / 2) - 315. * u;
            if inset < -10. * u {
                continue;
            }
            let good = (0..9)
                .filter(|&i| {
                    let at = first + (last - first) * (2 + i) / 12;
                    let [r, g, b] = pixel(at, y + (5. * u).round() as u32);
                    r >= 30
                        && r >= g
                        && g >= b
                        && i16::from(pixel(at, y)[0])
                            >= i16::from(pixel(at, y - (3. * u).round() as u32)[0]) + 18
                })
                .count();
            if good >= 7 {
                return Some(Anchor {
                    scale: u / nominal,
                    inset: if inset <= 8. * u {
                        0.
                    } else {
                        inset / f64::from(w)
                    },
                });
            }
        }
    }
    None
}

/// The two weapon-set rows have black fields above warm point counters.
/// Their lower edge locates the controls independently of the resource HUD.
fn point_controls(image: &RgbImage, lower: Anchor) -> (Anchor, PointLayout) {
    let (w, h) = image.dimensions();
    let nominal = f64::from(h) / 720.;
    let black = |p: [u8; 3]| p.into_iter().all(|value| value <= 10);
    let warm = |[r, g, b]: [u8; 3]| r >= 27 && r > g && g > b;
    let canvas = |[r, g, b]: [u8; 3]| b > r && b >= g && r < 42;
    for inset in [0., lower.inset] {
        for bottom in ((55. * nominal) as u32..=(122. * nominal) as u32).rev() {
            let u = f64::from(bottom) / 84.;
            let row = |y: f64, predicate: fn([u8; 3]) -> bool| {
                (0..16)
                    .filter(|&i| {
                        let x =
                            (inset * f64::from(w) + (20. + 7. * f64::from(i)) * u).round() as u32;
                        x < w && predicate(image.get_pixel(w - 1 - x, (y * u).round() as u32).0)
                    })
                    .count()
            };
            if row(84., black) < 11
                || row(81., black) < 10
                || row(86.5, black) > 5
                || row(54., black) < 9
                || row(103., warm) < 8
            {
                continue;
            }
            // Drop the search footprint only when the exposed tree is visible
            // through both the input and slider positions. Uncertain chrome stays masked.
            let search_hidden = row(141., canvas) >= 12 && row(164., canvas) >= 12;
            // A half-resolution sample can land on either side of the last
            // dark pixel. Prefer the independent bar scale when both agree
            // within one capture pixel.
            let scale = if (f64::from(bottom) - 84. * lower.scale * nominal).abs() <= 1. {
                lower.scale
            } else {
                u / nominal
            };
            let layout = if search_hidden {
                PointLayout::SearchHidden
            } else if row(133., warm) >= 8
                && row(191., black) >= 9
                && (row(164., black) >= 9 || row(175., black) >= 9)
            {
                // Gold counter and slider with a dark search field between them.
                // Lettering can cover one edge of the field at low resolutions.
                PointLayout::Refund
            } else {
                PointLayout::Full
            };
            return (Anchor { scale, inset }, layout);
        }
        if lower.inset == 0. {
            break;
        }
    }
    (Anchor::default(), PointLayout::Full)
}
