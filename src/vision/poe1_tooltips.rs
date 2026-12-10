//! PoE1 has colored, centered item/gem plaques and separate square-framed
//! character-skill summaries. Both float over the game in a dark rectangle.
use super::{Capture, Rect, Run};

/// Long horizontal rims often meet the amber HUD trim. Keep different
/// rarity colors distinct so a tooltip clamped at the top keeps its own edges.
fn rim_shade(p: [u8; 3]) -> u8 {
    let [r, g, b] = p.map(i16::from);
    let hue = if r > g + 10 && r * 2 > g * 3 && g >= b {
        1
    } else if r >= g && g > b + 6 {
        2
    } else if g > r + 7 && g > b {
        3
    } else if b > r + 7 {
        4
    } else {
        0
    };
    42 * hue + p.into_iter().max().unwrap() / 8
}

impl Capture<'_> {
    fn poe1_rims(&self) -> Vec<Run> {
        let mut rims = Vec::new();
        let depth = self.units(2);
        for y in (0..self.height).step_by((self.height / 900).max(1) as usize) {
            let a = y.saturating_sub(depth);
            let b = (y + depth).min(self.height - 1);
            let samples = (0..self.width).step_by(self.step as usize).map(|x| {
                let p = self.pixel(x, y);
                let v = p.into_iter().max().unwrap();
                let near = self.brightness(x, a).min(self.brightness(x, b));
                (
                    x,
                    (v >= 34 && v >= near.saturating_add(9)).then(|| rim_shade(p)),
                )
            });
            super::super::hud::horizontal_runs(
                samples,
                self.step,
                self.units(85),
                2,
                |left, right| {
                    rims.push(Run { left, right, y });
                },
            );
        }
        rims
    }

    // Text in the middle of the colored plaque is brighter than the unlettered
    // sections on both sides. PoE1 rare and unique plaques can exceed 60 RGB
    // throughout the upper line, unlike the darker PoE2 plaques.
    fn poe1_title(&self, upper: Run, lower: Run) -> bool {
        let left = upper.left.max(lower.left);
        let right = upper.right.min(lower.right);
        if right <= left || right - left < (lower.y - upper.y) * 3 {
            return false;
        }
        let columns = self.columns(left, right);
        let mut rows = 0;
        let step = self.units(2);
        for y in (upper.y + step..lower.y).step_by(step as usize) {
            let mut outer = [0; 8];
            for (j, i) in [3, 4, 5, 6, 25, 26, 27, 28].into_iter().enumerate() {
                outer[j] = self.brightness(columns[i], y);
            }
            outer.sort_unstable();
            let background = outer[4];
            if (7..25)
                .filter(|&i| {
                    self.brightness(columns[i], y) >= background.saturating_add(23).max(64)
                })
                .count()
                >= 2
            {
                rows += 1;
            }
        }
        rows >= 2
    }

    fn modifier_text(&self, left: u32, right: u32, top: u32, bottom: u32) -> bool {
        if right <= left || bottom <= top {
            return false;
        }
        let cx = self.columns(left, right);
        let mut dark = 0;
        let mut rows = 0;
        let mut total = 0;
        for y in (top..bottom).step_by(self.units(3) as usize) {
            let mut colored = 0;
            for &x in &cx {
                let [r, g, b] = self.pixel(x, y);
                dark += u32::from(r.max(g).max(b) <= 52);
                total += 1;
                colored +=
                    u32::from(b >= 65 && b >= r.saturating_add(15) && b >= g.saturating_add(14));
            }
            rows += u32::from(colored > 0);
        }
        dark * 100 >= total * 57 && rows >= 2
    }

    fn poe1_item(&self, upper: Run, lower: Run) -> Option<[u32; 4]> {
        if !self.poe1_title(upper, lower) {
            return None;
        }
        let seed_left = upper.left.min(lower.left);
        let seed_right = upper.right.max(lower.right);
        let top = lower.y + self.units(2);
        let contrast = |inside, outside, y| {
            let inner = self.brightness(inside, y);
            inner <= 54 && self.brightness(outside, y) >= inner.saturating_add(4)
        };
        let bottom = self
            .item_bottom(seed_left, seed_right, lower.y)
            .or_else(|| {
                // Chat or other dark UI behind an item may reveal only a faint
                // horizontal transition. Its vertical opacity step still stops
                // at exactly the same row.
                let d = self.units(2);
                let sample = (top + self.units(54)).min(self.height);
                if sample <= top {
                    return None;
                }
                let (_, l) = self.vertical_edge(seed_left, top, sample, true, d, contrast);
                let (_, r) = self.vertical_edge(seed_right - 1, top, sample, false, d, contrast);
                if r <= l {
                    return None;
                }
                let columns = self.columns(l, r);
                let active = |y| {
                    contrast((l + d).min(self.width - 1), l.saturating_sub(d), y)
                        || contrast(r.saturating_sub(d), (r + d).min(self.width - 1), y)
                };
                (sample..self.height.saturating_sub(self.units(7)))
                    .find(|&y| {
                        let outside = y + 1;
                        let jumps = columns
                            .iter()
                            .filter(|&&x| {
                                self.brightness(x, y) <= 22
                                    && self.brightness(x, outside)
                                        >= self.brightness(x, y).saturating_add(3)
                            })
                            .count();
                        jumps >= 19
                            && (1..=self.units(6)).filter(|&j| active(y - j)).count() >= 3
                            && (1..=self.units(6)).filter(|&j| active(y + j)).count() <= 2
                    })
                    .map(|y| y + 1)
            })?;
        let edge = |x, left| self.vertical_edge(x, top, bottom, left, self.units(2), contrast);
        let (ls, l) = edge(seed_left, true);
        let (rs, r) = edge(seed_right - 1, false);
        if ls.max(rs) < 15
            || ls.min(rs) < 5
            || r <= l
            || bottom - upper.y > 3 * (r - l)
            || !self.modifier_text(l, r, top, bottom)
        {
            return None;
        }
        Some([l, upper.y, r + 1, bottom])
    }

    // Follow the thin bronze side of a boxed skill description through the
    // header, description and modifier section. A capture can miss either
    // side; a card against the window boundary has just one visible side.
    fn skill_side(&self, seed: u32, row: u32, left: bool) -> Option<(u32, u32, u32)> {
        let mut best = None;
        let slack = self.units(12);
        let d = self.units(3);
        for x in seed.saturating_sub(slack)..=(seed + slack).min(self.width - 1) {
            let inside = if left {
                (x + d).min(self.width - 1)
            } else {
                x.saturating_sub(d)
            };
            let border = |y| {
                let [r, g, b] = self.pixel(x, y).map(i16::from);
                r >= 44
                    && r >= g - 4
                    && g >= b + 1
                    && r >= b + 4
                    && r >= i16::from(self.brightness(inside, y)) + 15
            };
            let mut top = row;
            let mut bottom = row;
            let gap = self.units(13);
            for y in (0..row).rev() {
                if border(y) {
                    top = y;
                } else if top - y > gap {
                    break;
                }
            }
            for y in row + 1..self.height {
                if border(y) {
                    bottom = y;
                } else if y - bottom > gap {
                    break;
                }
            }
            if bottom - top >= self.units(55) && best.is_none_or(|(_, t, b)| bottom - top > b - t) {
                best = Some((x, top, bottom));
            }
        }
        best
    }

    fn poe1_skill(&self, rim: Run) -> Option<[u32; 4]> {
        if rim.right - rim.left < self.units(216) {
            return None;
        }
        let left = self.skill_side(rim.left, rim.y, true);
        let right = self.skill_side(rim.right - 1, rim.y, false);
        let (l, r, top, bottom) = match (left, right) {
            (Some((l, t, b)), Some((r, rt, rb))) if b.min(rb) > t.max(rt) => {
                (l, r + 1, t.min(rt), b.max(rb) + 1)
            }
            (Some((l, t, b)), _) if self.width - rim.right < self.units(12) => {
                (l, self.width, t, b + 1)
            }
            (_, Some((r, t, b))) if rim.left < self.units(12) => (0, r + 1, t, b + 1),
            _ => return None,
        };
        if r <= l + self.units(240)
            || bottom - top < self.units(55)
            || (bottom - top > self.height * 4 / 5
                && (l < self.units(12) || r + self.units(12) > self.width))
        {
            return None;
        }
        // A colorful square icon fills the left end of the top row. The
        // horizontal rule below it survives even if the capture missed the
        // outer rim. It locates the top to within one sample at any UI scale.
        let title = self.units(36);
        let columns = self.columns(l + self.units(39), r);
        let upper = top.saturating_sub(self.units(45));
        let lower = (top + self.units(51)).min(bottom - self.units(3));
        let mut best = None;
        for y in upper.saturating_add(title)..=lower {
            let mut colored = 0;
            let y0 = y - title;
            for i in 1..8 {
                for j in 1..8 {
                    let p = self.pixel(l + title * i / 8, y0 + title * j / 8);
                    let high = p.into_iter().max().unwrap();
                    colored += u32::from(high >= 75 && high - p.into_iter().min().unwrap() >= 30);
                }
            }
            if colored < 13 {
                continue;
            }
            let hits = columns
                .iter()
                .filter(|&&x| {
                    let v = self.brightness(x, y);
                    v >= 40
                        && v >= self.brightness(x, y - self.units(2)).saturating_add(10)
                        && v >= self.brightness(x, y + self.units(2)).saturating_add(10)
                })
                .count();
            if hits >= 8 && best.is_none_or(|(score, _)| hits > score) {
                best = Some((hits, y0));
            }
        }
        let (_, t) = best?;
        self.modifier_text(l, r, t + title, bottom)
            .then_some([l, t, r, bottom])
    }
}

pub(super) fn cards(image: &image::RgbImage) -> Vec<Rect> {
    // Use the same sampling density for the thin native rims at desktop
    // and 4K resolutions. Long rows of high-resolution modifier text can
    // otherwise look like another rim. Bounds stay in window fractions.
    let step = image.height().div_ceil(900).max(image.height() / 540);
    let sampled;
    let image = if step > 1 {
        sampled = image::RgbImage::from_fn(
            image.width().div_ceil(step),
            image.height().div_ceil(step),
            |x, y| *image.get_pixel(x * step, y * step),
        );
        &sampled
    } else {
        image
    };
    let (width, height) = image.dimensions();
    let capture = Capture {
        image,
        width,
        height,
        step: (height / 180).max(2),
    };
    let rims = capture.poe1_rims();
    let mut cards: Vec<[u32; 4]> = Vec::new();
    for (i, &upper) in rims.iter().enumerate() {
        let inside = cards.iter().any(|&[l, t, r, b]| {
            upper.y >= t
                && upper.y <= b
                && upper.left >= l.saturating_sub(capture.step)
                && upper.right <= r + capture.step
        });
        if inside {
            continue;
        }
        let tolerance = capture.units(14);
        let first =
            i + 1 + rims[i + 1..].partition_point(|row| row.y < upper.y + capture.units(12));
        let item = || {
            rims[first..]
                .iter()
                .take_while(|row| row.y <= upper.y + capture.units(52))
                .filter(|row| {
                    upper.left.abs_diff(row.left) <= tolerance
                        && upper.right.abs_diff(row.right) <= tolerance
                })
                .find_map(|&lower| capture.poe1_item(upper, lower))
        };
        if let Some(card) = capture.poe1_skill(upper).or_else(item) {
            if !cards.iter().any(|&[l, t, r, b]| {
                card[0].abs_diff(l) <= tolerance
                    && card[1].abs_diff(t) <= tolerance
                    && card[2].abs_diff(r) <= tolerance
                    && card[3].abs_diff(b) <= tolerance
            }) {
                cards.push(card);
            }
        }
        if cards.len() >= 8 {
            break;
        }
    }
    let margin = capture.units(2);
    cards
        .into_iter()
        .map(|[l, t, r, b]| {
            let left = l.saturating_sub(margin);
            let top = t.saturating_sub(margin);
            let right = (r + margin).min(capture.width);
            let bottom = (b + margin).min(capture.height);
            Rect {
                x: f64::from(left) / f64::from(capture.width),
                y: f64::from(top) / f64::from(capture.height),
                width: f64::from(right - left) / f64::from(capture.width),
                height: f64::from(bottom - top) / f64::from(capture.height),
            }
        })
        .collect()
}
