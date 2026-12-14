//! Compare complete native panel captions in the lettering used by each game.
//! Recognition follows the pixels even when the planner uses another language.

use image::{imageops::FilterType, GrayImage, Luma, RgbImage};

#[derive(Clone, Copy)]
pub(super) enum Heading {
    Poe1Tree = 1,
    Poe1Inventory = 2,
    Poe1Character = 4,
    Poe2Tree = 8,
    Poe2Inventory = 16,
    Poe2Skills = 32,
    Gemcutting = 64,
}

const COLUMNS: usize = 48;
const ROWS: usize = 8;
const SIGNATURES: &[u8] = include_bytes!("../../assets/game-headers/ink.bin");
struct Signature {
    coarse: [u8; 64],
    full: &'static [u8],
}

type FontSamples = std::collections::BTreeMap<(u8, u16, u8), Vec<Signature>>;
static FONTS: std::sync::LazyLock<FontSamples> = std::sync::LazyLock::new(|| {
    let mut fonts = FontSamples::new();
    for s in SIGNATURES.chunks_exact(4 + COLUMNS * ROWS) {
        let full = &s[4..];
        let coarse = std::array::from_fn(|i| {
            let start = (i / 16) * 2 * COLUMNS + (i % 16) * 3;
            let sum: u32 = (0..2)
                .flat_map(|dy| &full[start + dy * COLUMNS..start + dy * COLUMNS + 3])
                .map(|&v| u32::from(v))
                .sum();
            (sum / 6) as u8
        });
        fonts
            .entry((s[0], u16::from_le_bytes([s[1], s[2]]), s[3]))
            .or_default()
            .push(Signature { coarse, full });
    }
    fonts
});

/// Summed-area table for the small title strip. A cheap comparison of 64
/// averages rejects unrelated text before any full-resolution resampling.
struct Integral {
    sums: Vec<u32>,
    stride: usize,
}
impl Integral {
    fn new(ink: &GrayImage) -> Self {
        let stride = ink.width() as usize + 1;
        let mut sums = vec![0; stride * (ink.height() as usize + 1)];
        for (y, row) in ink.rows().enumerate() {
            let mut sum = 0;
            for (x, px) in row.enumerate() {
                sum += u32::from(px[0]);
                sums[(y + 1) * stride + x + 1] = sums[y * stride + x + 1] + sum;
            }
        }
        Self { sums, stride }
    }

    fn coarse(&self, left: u32, top: u32, width: u32, height: u32) -> [u8; 64] {
        let xs: [usize; 17] =
            std::array::from_fn(|i| (left + (i as u32 * width + 8) / 16) as usize);
        let ys: [usize; 5] = std::array::from_fn(|i| (top + (i as u32 * height + 2) / 4) as usize);
        std::array::from_fn(|i| {
            let x = xs[i % 16].min((left + width - 1) as usize);
            let y = ys[i / 16];
            let end_x = xs[i % 16 + 1].max(x + 1);
            let end_y = ys[i / 16 + 1];
            let a = &self.sums[y * self.stride..];
            let b = &self.sums[end_y * self.stride..];
            let value = (b[end_x] - b[x]) - (a[end_x] - a[x]);
            (value / ((end_x - x) * (end_y - y)) as u32) as u8
        })
    }
}

fn gold([r, g, b]: [u8; 3]) -> bool {
    r >= 105 && r > g && g.saturating_sub(b) > 12
}

#[derive(Clone, Copy)]
struct Plaque<'a> {
    image: &'a RgbImage,
    cx: f64,
    cy: f64,
    unit: f64,
    tooltip: Option<[f64; 4]>,
}

/// `unit` is one pixel of the measured 720p UI. The returned vertical center
/// also locates the surrounding passive controls when their heading changes width.
pub(super) fn printed(
    image: &RgbImage,
    heading: Heading,
    cx: f64,
    cy: f64,
    unit: f64,
    tooltip: Option<[f64; 4]>,
) -> Option<f64> {
    let plaque = Plaque {
        image,
        cx,
        cy,
        unit,
        tooltip,
    };
    let (background, uniform) = plaque.paper()?;
    // A uniform plate gives the complete word, including disconnected vowel
    // marks. On a textured plate, measure possible word ends before fitting.
    if uniform.is_some()
        || [-112., 0., 112.].into_iter().all(|dx| {
            [-15., 15.].into_iter().all(|dy| {
                let pixel = image.get_pixel(plaque.x(dx), plaque.y(dy)).0;
                gold(pixel) && (f64::from(pixel[0]) - background).abs() < 12.
            })
        })
    {
        return plaque.flat_heading(plaque.ink(background), uniform, heading);
    }
    let spans = plaque.word_widths(background);
    if spans.is_empty() {
        return None;
    }
    plaque.engraved_heading(&plaque.ink(background), &spans, heading)
}

impl Plaque<'_> {
    fn x(self, offset: f64) -> u32 {
        super::panels::in_bounds(self.cx + offset * self.unit, self.image.width())
    }
    fn y(self, offset: f64) -> u32 {
        super::panels::in_bounds(self.cy + offset * self.unit, self.image.height())
    }
    fn origin(self) -> [u32; 2] {
        [self.x(-118.), self.y(-17.)]
    }
    fn covered(self, l: u32, t: u32, w: u32, h: u32) -> bool {
        self.tooltip.is_some_and(|[left, top, right, bottom]| {
            f64::from(l) < right
                && left < f64::from(l + w)
                && f64::from(t) < bottom
                && top < f64::from(t + h)
        })
    }
    fn paper(self) -> Option<(f64, Option<[u8; 3]>)> {
        // Measure the paper on the same plaque. Classic plaques are darker and
        // the strokes on small, averaged captures can blend almost into the gold.
        let mut paper = [[0; 3]; 27];
        let mut n = 0;
        for dy in [-4., 0., 4.] {
            for dx in [-54., -40., -27., -13., 0., 13., 27., 40., 54.] {
                let pixel = self.image.get_pixel(self.x(dx), self.y(dy)).0;
                if gold(pixel) {
                    paper[n] = pixel;
                    n += 1;
                }
            }
        }
        if n < 9 {
            return None;
        }
        paper[..n].sort_unstable_by_key(|p| p[0]);
        let tint = paper[4 * n / 5];
        // Blended strokes can pass the gold predicate even on a perfectly
        // uniform plate. Compare the exposed paper in all three channels.
        let like_paper = paper[..n]
            .iter()
            .filter(|p| (0..3).all(|i| p[i].abs_diff(tint[i]) <= 3))
            .count();
        let flat_patch = |side| {
            [25., 46., 61., 73.].into_iter().any(|dx| {
                [-8., 0., 7.].into_iter().any(|dy| {
                    [(0., 0.), (2., 0.), (0., 2.), (2., 2.)]
                        .into_iter()
                        .all(|(x, y)| {
                            let p = self
                                .image
                                .get_pixel(self.x(side * dx + x), self.y(dy + y))
                                .0;
                            (0..3).all(|i| p[i].abs_diff(tint[i]) <= 3)
                        })
                })
            })
        };
        let uniform = like_paper >= 4 && flat_patch(-1.) && flat_patch(1.);
        Some((f64::from(paper[2 * n / 3][0]), uniform.then_some(tint)))
    }
    fn ink(self, background: f64) -> GrayImage {
        let [origin_x, origin_y] = self.origin();
        let ceiling = (background * 0.78) as u8;
        GrayImage::from_fn(
            self.x(118.) - origin_x + 1,
            self.y(17.) - origin_y + 1,
            |dx, dy| {
                Luma(
                    [
                        ceiling
                            .saturating_sub(self.image.get_pixel(origin_x + dx, origin_y + dy)[0]),
                    ],
                )
            },
        )
    }
    fn flat_heading(
        self,
        mut ink: GrayImage,
        uniform: Option<[u8; 3]>,
        heading: Heading,
    ) -> Option<f64> {
        let [origin_x, origin_y] = self.origin();
        let unit = self.unit;
        let cx = self.cx;
        if let Some(first_gold) = uniform {
            // Outside the rectangular paper the dark frame pips are not ink.
            // Each scanline's first and last paper pixel bound its lettering.
            for row in 0..ink.height() {
                let mut cols = (0..ink.width()).filter(|&col| {
                    let p = self.image.get_pixel(origin_x + col, origin_y + row).0;
                    (0..3).all(|i| p[i].abs_diff(first_gold[i]) <= 4)
                });
                let left = cols.next().unwrap_or(ink.width());
                let right = cols.next_back().unwrap_or(left);
                let width = ink.width() as usize;
                let data = &mut ink.as_mut()[row as usize * width..(row as usize + 1) * width];
                for (col, p) in data.iter_mut().enumerate() {
                    if col as u32 <= left || col as u32 >= right {
                        *p = 0;
                    }
                }
            }
        }
        let mut previous_bounds = None;
        for level in [3, 22, 45, 65] {
            let (mut l, mut t, mut r, mut b) = (ink.width(), ink.height(), 0, 0);
            for (dx, dy, p) in ink.enumerate_pixels() {
                if p[0] > level {
                    l = l.min(dx);
                    r = r.max(dx);
                    t = t.min(dy);
                    b = b.max(dy);
                }
            }
            if l >= r
                || t >= b
                || (0.5 * f64::from(l + r) + f64::from(origin_x) - cx).abs() > 4.5 * unit
            {
                continue;
            }
            if previous_bounds == Some((l, t, r, b)) {
                continue;
            }
            previous_bounds = Some((l, t, r, b));
            let (width, height) = (r - l + 1, b - t + 1);
            if self.covered(l + origin_x, t + origin_y, width, height) {
                continue;
            }
            let section = image::imageops::crop_imm(&ink, l, t, width, height);
            let measured = image::imageops::resize(
                &*section,
                COLUMNS as u32,
                ROWS as u32,
                FilterType::Triangle,
            );
            if FONTS.iter().any(|(&(groups, w, h), templates)| {
                let rw = f64::from(width) * 4. / (unit * f64::from(w));
                let rh = f64::from(height) * 4. / (unit * f64::from(h));
                groups & heading as u8 != 0
                    && (0.62..1.35).contains(&rw)
                    && (0.57..1.46).contains(&rh)
                    && templates
                        .iter()
                        .any(|s| same_title(measured.as_raw(), s.full))
            }) {
                return Some(0.5 * f64::from(t + b) + f64::from(origin_y));
            }
        }
        None
    }
    fn word_widths(self, background: f64) -> Vec<u32> {
        let unit = self.unit;
        let cx = self.cx;
        let threshold = (background * if unit < 0.95 { 0.67 } else { 0.51 }) as u8;
        let (first, last) = (self.x(-110.), self.x(110.));
        let gap = (4. * unit).round().max(2.) as u32;
        let mut spans = Vec::new();
        for dy in [0., -3., 3.] {
            let (upper, lower) = (self.y(dy - 3.), self.y(dy + 3.));
            let mut runs = Vec::new();
            let mut run = None;
            for col in first..=last {
                if (upper..=lower).any(|row| self.image.get_pixel(col, row)[0] < threshold) {
                    let (start, _) = run.unwrap_or((col, col));
                    run = Some((start, col));
                } else if let Some((start, end)) = run {
                    if col - end >= gap {
                        runs.push((start, end));
                        run = None;
                    }
                }
            }
            for &(left, _) in &runs {
                if f64::from(left) >= cx || left < first + gap {
                    continue;
                }
                for &(_, right) in &runs {
                    let center = 0.5 * f64::from(left + right);
                    if f64::from(right) <= cx || (center - cx).abs() > 4.5 * unit {
                        continue;
                    }
                    let width = right - left + 1;
                    if f64::from(width) >= 12. * unit && !spans.contains(&width) {
                        spans.push(width);
                    }
                }
            }
        }
        // A wide translation may end against the native bevel. Paired ink inside
        // its ends can still propose the full-width caption for exact matching.
        for side in [65., 72., 79.] {
            if [-1., 1.].into_iter().all(|sign| {
                let a = self.x(sign * (side - 2.));
                let b = self.x(sign * (side + 2.));
                (a.min(b)..=a.max(b)).any(|col| {
                    (self.y(-4.)..=self.y(4.))
                        .any(|row| self.image.get_pixel(col, row)[0] < threshold)
                })
            }) {
                let width = (side * 2. * unit).round() as u32;
                if !spans.contains(&width) {
                    spans.push(width);
                }
            }
        }
        spans
    }
    fn engraved_heading(self, ink: &GrayImage, spans: &[u32], heading: Heading) -> Option<f64> {
        let unit = self.unit;
        let cx = self.cx;
        let cy = self.cy;
        let areas = Integral::new(ink);
        for (&(panels, width, height), templates) in &*FONTS {
            if panels & heading as u8 == 0 {
                continue;
            }
            let nominal_w = f64::from(width) * unit / 4.;
            let mut widths = Vec::new();
            for &span in spans {
                if !(0.65 * nominal_w..=1.30 * nominal_w).contains(&f64::from(span)) {
                    continue;
                }
                for w in [
                    span,
                    span + (unit * 1.5).round() as u32,
                    nominal_w.round() as u32,
                ] {
                    if !widths.contains(&w) {
                        widths.push(w);
                    }
                }
            }
            for w in widths {
                let h = (f64::from(height) * f64::from(w) / f64::from(width)).round() as u32;
                if w < 8 || h < 5 || w + 2 >= ink.width() || h + 2 >= ink.height() {
                    continue;
                }
                for dy in [0., -1.5, 1.5, -3., 3., 4.5] {
                    let center_y = cy + dy * unit;
                    let top = (center_y - 0.5 * f64::from(h)).round() as u32;
                    for dx in [0., -1.3, 1.3] {
                        let left = (cx + dx * unit - 0.5 * f64::from(w)).round() as u32;
                        if self.matches_at(ink, &areas, [left, top, w, h], templates) {
                            return Some(center_y);
                        }
                    }
                }
            }
        }
        None
    }
    fn matches_at(
        self,
        ink: &GrayImage,
        areas: &Integral,
        rect: [u32; 4],
        templates: &[Signature],
    ) -> bool {
        let [left, top, w, h] = rect;
        let [origin_x, origin_y] = self.origin();
        let unit = self.unit;
        if left < origin_x
            || top < origin_y
            || left + w > origin_x + ink.width()
            || top + h > origin_y + ink.height()
            || self.covered(left, top, w, h)
        {
            return false;
        }
        let edge = (unit * 2.).round().max(1.) as u32;
        let paper_at = |x: u32| {
            (top + h / 4..=top + (3 * h) / 4)
                .filter(|&y| {
                    let [r, g, b] = self.image.get_pixel(x, y).0;
                    // Bright highlights on the paper can clip both red and green.
                    gold([r, g, b]) || (r >= 194 && g >= r.saturating_sub(24) && b <= g)
                })
                .count() as u32
                * 3
                >= h
        };
        if left < edge
            || left + w + edge >= self.image.width()
            || (f64::from(w) < 128. * unit
                && (!paper_at(left - edge) || !paper_at(left + w + edge)))
        {
            return false;
        }
        let coarse = areas.coarse(left - origin_x, top - origin_y, w, h);
        let mut sample = None;
        for template in templates {
            if !correlates(&coarse, &template.coarse, 0.54) {
                continue;
            }
            let sample = sample.get_or_insert_with(|| {
                let section = image::imageops::crop_imm(ink, left - origin_x, top - origin_y, w, h);
                image::imageops::resize(
                    &*section,
                    COLUMNS as u32,
                    ROWS as u32,
                    FilterType::Triangle,
                )
            });
            if same_title(sample.as_raw(), template.full) {
                return true;
            }
        }
        false
    }
}

// Several native titles share whole words or ideographs. A good overall
// score also has to agree in the beginning, middle and end of the caption.
fn same_title(ink: &[u8], model: &[u8]) -> bool {
    if !correlates(ink, model, 0.74) {
        return false;
    }
    [0, 16, 32].into_iter().all(|start| {
        let a: [u8; 128] = std::array::from_fn(|i| ink[(i / 16) * COLUMNS + start + i % 16]);
        let b: [u8; 128] = std::array::from_fn(|i| model[(i / 16) * COLUMNS + start + i % 16]);
        correlates(&a, &b, 0.55)
    })
}

fn correlates(ink: &[u8], template: &[u8], minimum: f64) -> bool {
    let (mut a, mut b, mut aa, mut bb, mut ab) = (0i64, 0i64, 0i64, 0i64, 0i64);
    for (&x, &y) in ink.iter().zip(template) {
        let (x, y) = (i64::from(x), i64::from(y));
        a += x;
        b += y;
        aa += x * x;
        bb += y * y;
        ab += x * y;
    }
    let n = ink.len() as i64;
    let covariance = (n * ab - a * b) as f64;
    let variance = (n * aa - a * a) as f64 * (n * bb - b * b) as f64;
    covariance > 0. && covariance * covariance >= minimum * minimum * variance
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::imageops::{crop_imm, flip_horizontal, resize};
    use image::Rgb;

    #[test]
    fn similar_words_and_other_panels_do_not_match() {
        let atlas = image::load_from_memory(include_bytes!(
            "../../tests/fixtures/localized-distractors.png"
        ))
        .unwrap()
        .to_luma8();
        let headings = [
            Heading::Poe2Tree,
            Heading::Poe2Tree,
            Heading::Poe2Inventory,
            Heading::Poe2Skills,
            Heading::Gemcutting,
        ];
        for row in 0..3 {
            for (col, &heading) in headings.iter().enumerate() {
                let tile = crop_imm(&atlas, col as u32 * 400, row * 55, 400, 55).to_image();
                let ink = resize(&tile, 200, 28, FilterType::Triangle);
                let plaque = RgbImage::from_fn(200, 28, |x, y| {
                    let shade = u16::from(255 - ink.get_pixel(x, y)[0]);
                    Rgb([221u8, 183, 107].map(|v| (u16::from(v) * shade / 255) as u8))
                });
                assert!(
                    printed(&plaque, heading, 100., 14., 1., None).is_none(),
                    "similar caption in row {row}, column {col}"
                );
            }
        }
    }

    #[test]
    fn reads_simplified_chinese_lettering_from_the_regional_clients() {
        // Only the engraved strokes from the Tencent client screenshots.
        // 17173 guide (PoE2) and Baidu Jingyan 4dc40848e1849d89d946f1d6 (PoE1).
        let atlas = image::load_from_memory(include_bytes!(
            "../../tests/fixtures/chinese-client-headings.png"
        ))
        .unwrap()
        .to_luma8();
        let mut misses = Vec::new();
        for (i, (heading, unit)) in [
            (Heading::Poe2Tree, 608. / 720.),
            (Heading::Gemcutting, 1.43),
            (Heading::Poe2Inventory, 1.38),
            (Heading::Poe1Tree, 1.42),
        ]
        .into_iter()
        .enumerate()
        {
            let ink = crop_imm(&atlas, 0, i as u32 * 36, 100, 36).to_image();
            let mut plaque = RgbImage::from_pixel(310, 60, Rgb([224, 191, 131]));
            for (x, y, p) in ink.enumerate_pixels() {
                let pixel = plaque.get_pixel_mut(105 + x, 12 + y);
                pixel.0 = pixel
                    .0
                    .map(|c| (u16::from(c) * u16::from(255 - p[0]) / 255) as u8);
            }
            if printed(&plaque, heading, 155., 30., unit, None).is_none() {
                misses.push(i);
            }
            assert!(printed(
                &plaque,
                heading,
                155.,
                30.,
                unit,
                Some([120., 17., 188., 42.])
            )
            .is_none());
        }
        assert!(misses.is_empty(), "{misses:?}");
    }

    #[test]
    fn reads_shaped_client_headings_across_games_scripts_and_capture_scales() {
        // This independent reference sheet uses Pango/Cairo's glyph placement
        // and antialiasing with the shipped game faces, including Thai shaping.
        let atlas = image::load_from_memory(include_bytes!(
            "../../tests/fixtures/localized-game-headings.png"
        ))
        .unwrap()
        .to_luma8();
        let mut missed = Vec::new();
        for (row, line) in include_str!("../../assets/game-headers/titles.tsv")
            .lines()
            .skip(1)
            .enumerate()
        {
            let fields: Vec<_> = line.split('\t').collect();
            let headings = if fields[0] == "poe1" {
                [
                    Heading::Poe1Tree,
                    Heading::Poe1Tree,
                    Heading::Poe1Inventory,
                    Heading::Poe1Character,
                    Heading::Gemcutting,
                ]
            } else {
                [
                    Heading::Poe2Tree,
                    Heading::Poe2Tree,
                    Heading::Poe2Inventory,
                    Heading::Poe2Skills,
                    Heading::Gemcutting,
                ]
            };
            for (col, heading) in headings.into_iter().enumerate() {
                if fields.get(col + 2).is_none_or(|s| s.is_empty())
                    || fields[1] == "english" && !(fields[0] == "poe1" && [1, 3].contains(&col))
                {
                    continue;
                }
                let tile = crop_imm(&atlas, col as u32 * 400, row as u32 * 55, 400, 55).to_image();
                for unit in [0.75, 1., 1.5, 2.] {
                    let ink = resize(
                        &tile,
                        (200. * unit) as u32,
                        (27.5 * unit) as u32,
                        FilterType::Triangle,
                    );
                    for mirror in [false, true] {
                        let glyphs = if mirror {
                            flip_horizontal(&ink)
                        } else {
                            ink.clone()
                        };
                        let plaque = RgbImage::from_fn(ink.width(), ink.height(), |x, y| {
                            let shade = u16::from(255 - glyphs.get_pixel(x, y)[0]);
                            Rgb([221u8, 183, 107].map(|v| (u16::from(v) * shade / 255) as u8))
                        });
                        let cx = f64::from(plaque.width()) * 0.5;
                        let cy = f64::from(plaque.height()) * 0.5;
                        let got = printed(&plaque, heading, cx, cy + unit, unit, None).is_some();
                        if got == mirror {
                            missed.push(format!(
                                "{} {} {} @ {unit}, mirrored={mirror}",
                                fields[0],
                                fields[1],
                                fields[col + 2]
                            ));
                        }
                    }
                }
            }
        }
        assert!(missed.is_empty(), "{}", missed.join("\n"));
    }
}
