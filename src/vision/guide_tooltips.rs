//! Native item plaques and illustrated skill-gem hover cards in a game-only capture.
use super::GuidePanels;
use crate::{game::Game, overlay::Rect};
use image::RgbImage;

#[path = "poe1_tooltips.rs"]
mod poe1;

#[derive(Clone, Copy, Debug)]
struct Run {
    left: u32,
    right: u32,
    y: u32,
}

struct Capture<'a> {
    image: &'a RgbImage,
    width: u32,
    height: u32,
    step: u32,
}

impl Capture<'_> {
    fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        self.image.get_pixel(x, y).0
    }
    fn brightness(&self, x: u32, y: u32) -> u8 {
        self.pixel(x, y).into_iter().max().unwrap()
    }
    // Dimensions of the game chrome scale with a 720-pixel-high reference.
    fn units(&self, count: u32) -> u32 {
        ((self.height * count + 360) / 720).max(1)
    }

    fn runs(&self, y: u32, shade: impl Fn(u32) -> Option<u8>, mut visit: impl FnMut(Run)) {
        let samples = (0..self.width)
            .step_by(self.step as usize)
            .map(|x| (x, shade(x)));
        super::hud::horizontal_runs(samples, self.step, self.units(91), 3, |left, right| {
            visit(Run { left, right, y })
        });
    }

    fn columns(&self, left: u32, right: u32) -> [u32; 32] {
        std::array::from_fn(|i| left + ((right - left) * (2 * i as u32 + 1)) / 64)
    }

    // Item rarities have different rim colors. Their pair of long, flat
    // horizontal ridges bounds a dark plaque with a centered, bright title.
    fn item_plaque(&self, top: Run, lower: Run) -> bool {
        let left = top.left.min(lower.left);
        let right = top.right.max(lower.right);
        let height = lower.y - top.y;
        let width = right - left;
        if width < height * 3 {
            return false;
        }
        if self
            .columns(top.left, top.right)
            .iter()
            .filter(|&&x| self.brightness(x, top.y) >= 57)
            .count()
            < 23
        {
            return false;
        }
        let mut ink = [0; 4];
        let mut dim = 0;
        let mut total = 0;
        for y in (top.y + height / 5..=lower.y - height / 5).step_by(self.units(2) as usize) {
            for (i, x) in self
                .columns(left + width / 10, right - width / 10)
                .into_iter()
                .enumerate()
            {
                let v = self.brightness(x, y);
                ink[i / 8] += u32::from(v >= 74);
                dim += u32::from(v <= 60);
                total += 1;
            }
        }
        let center = ink[1] + ink[2];
        if dim * 100 < total * 65
            || center < 3
            || center < 2 * (ink[0] + ink[3])
            || ink[1].min(ink[2]) == 0
        {
            return false;
        }
        // A broad row of an inventory grid/skills panel can have the same
        // rims. A real body immediately under the plaque is predominantly dark.
        let y = (lower.y + self.units(6)).min(self.height - 1);
        self.columns(left, right)
            .into_iter()
            .filter(|&x| self.brightness(x, y) < 54)
            .count()
            >= 21
    }

    fn item_bottom(&self, left: u32, right: u32, header: u32) -> Option<u32> {
        let columns = self.columns(left, right);
        let depth = self.units(2);
        for y in header + self.units(19)..self.height {
            // A whole row of terrain reappears at the bottom, including
            // both flanks. A line of modifier text or a short rule cannot
            // supply the two outer transitions.
            let outside = (y + 1).min(self.height - 1);
            let mut hits = [0; 4];
            let mut continuing = 0;
            let mut black = 0;
            for (i, &x) in columns.iter().enumerate() {
                let inner = self.brightness(x, y);
                let outer = self.brightness(x, outside);
                black += u32::from(inner < 23);
                if inner <= 60 && outer >= inner.saturating_add(4) {
                    hits[i / 8] += 1;
                }
                let inner = self.brightness(x, y.saturating_sub(depth));
                let outer = self.brightness(x, (y + depth).min(self.height - 1));
                continuing += u32::from(inner <= 58 && outer >= inner.saturating_add(4));
            }
            if black >= 22
                && hits.iter().sum::<u32>() >= 23
                && hits.iter().all(|&v| v >= 3)
                && hits[0] + hits[3] >= 11
                && continuing >= 18
            {
                return Some(y + 1);
            }
        }
        let footer = self.height - 1;
        (header + self.units(19) < footer
            && columns
                .iter()
                .filter(|&&x| self.brightness(x, footer) <= 22)
                .count()
                >= 24)
            .then_some(self.height)
    }

    fn vertical_edge(
        &self,
        seed: u32,
        top: u32,
        bottom: u32,
        left: bool,
        pixel_step: u32,
        matches: impl Fn(u32, u32, u32) -> bool,
    ) -> (u32, u32) {
        let distance = self.units(25);
        let mut best = (0, seed);
        for x in seed.saturating_sub(distance)..=(seed + distance).min(self.width - 1) {
            let inside = if left {
                (x + pixel_step).min(self.width - 1)
            } else {
                x.saturating_sub(pixel_step)
            };
            let outside = if left {
                x.saturating_sub(pixel_step)
            } else {
                (x + pixel_step).min(self.width - 1)
            };
            let mut hits = 0;
            for i in 0..23 {
                let y = top + (bottom - top) * (i * 2 + 1) / 46;
                hits += u32::from(matches(inside, outside, y));
            }
            if hits > best.0 || (hits == best.0 && x.abs_diff(seed) < best.1.abs_diff(seed)) {
                best = (hits, x);
            }
        }
        if best.0 < 12 && ((left && seed < distance) || (!left && self.width - seed <= distance)) {
            (23, if left { 0 } else { self.width - 1 })
        } else {
            best
        }
    }

    fn item_bounds(&self, top: Run, lower: Run) -> Option<[u32; 4]> {
        let (seed_left, seed_right) = (top.left.min(lower.left), top.right.max(lower.right));
        if !self.item_plaque(top, lower) {
            return None;
        }
        let bottom = self.item_bottom(seed_left, seed_right, lower.y)?;
        let start = lower.y + self.units(3);
        let contrast = |inside, outside, y| {
            let inner = self.brightness(inside, y);
            let outer = self.brightness(outside, y);
            inner <= 55
                && outer >= inner.saturating_add(6)
                && u32::from(outer) * 4 >= u32::from(inner) * 5
        };
        let (left_support, left) =
            self.vertical_edge(seed_left, start, bottom, true, self.units(2), contrast);
        let (right_support, right) = self.vertical_edge(
            seed_right - 1,
            start,
            bottom,
            false,
            self.units(2),
            contrast,
        );
        if left_support.max(right_support) < 14
            || left_support.min(right_support) < 6
            || right <= left
        {
            return None;
        }
        let width = right - left;
        // Modifier/type/requirement text is centered in the floating body.
        // Persistent skill rows and footer rails have labels at the sides.
        let columns = self.columns(left + width / 9, right - width / 9);
        let mut rows = 0;
        let mut samples = 0;
        let mut dark = 0;
        for y in (start..bottom).step_by(self.units(2) as usize) {
            let mut text = [0; 4];
            for (i, x) in columns.into_iter().enumerate() {
                let [red, green, blue] = self.pixel(x, y);
                samples += 1;
                dark += u32::from(red.max(green).max(blue) <= 15);
                let glyph =
                    blue >= 70 && (red.abs_diff(green) <= 23 && blue.saturating_add(8) >= red);
                text[i / 8] += u32::from(glyph);
            }
            rows += u32::from(text[1] > 0 && text[2] > 0 && text[0] + text[3] <= text[1] + text[2]);
        }
        (rows >= 2 && dark * 10 >= samples).then_some([left, top.y, right + 1, bottom])
    }

    fn charcoal(&self, x: u32, y: u32) -> bool {
        let p = self.pixel(x, y);
        let hi = p.into_iter().max().unwrap();
        let lo = p.into_iter().min().unwrap();
        (8..=26).contains(&hi) && hi - lo <= 3
    }

    fn gem_bounds(&self, bottom: Run) -> Option<[u32; 4]> {
        let (left, right, base) = (bottom.left, bottom.right, bottom.y);
        if right - left > self.units(700) || base < self.units(54) {
            return None;
        }
        let depth = self.units(3);
        let columns = self.columns(left, right);
        // The footer is a solid charcoal band. Require a sustained transition
        // back to the game across its width, not a blank line between stats.
        if columns
            .iter()
            .filter(|&&x| self.charcoal(x, base - depth))
            .count()
            < 17
        {
            return None;
        }
        let mut gray = columns.map(|x| self.brightness(x, base));
        gray.sort_unstable();
        if gray[27] - gray[4] > 3 {
            return None;
        }
        // At a horizontal edge all four quarters of the solid footer end
        // together. Blank rows and individual lines inside the tooltip do not.
        let exposed = (base + depth).min(self.height - 1);
        if base + depth < self.height
            && columns.chunks_exact(8).any(|xs| {
                xs.iter()
                    .filter(|&&x| {
                        let p = self.pixel(x, exposed);
                        p.into_iter().any(|k| k.abs_diff(gray[16]) > 3)
                    })
                    .count()
                    < 3
            })
        {
            return None;
        }
        // The italic footer text can split the last scanline. Recover its
        // entire charcoal panel on neighboring rows before looking for the title.
        let edge = |go_right: bool| {
            let inset = ((right - left) / 4).min(self.units(22));
            let origin = if go_right {
                right - 1 - inset
            } else {
                left + inset
            };
            let mut last = origin;
            let mut x = origin;
            while let Some(next) = if go_right {
                x.checked_add(self.step).filter(|&at| at < self.width)
            } else {
                x.checked_sub(self.step)
            } {
                x = next;
                let matching = (0..8)
                    .filter(|i| {
                        self.pixel(x, base.saturating_sub(i * self.units(2)))
                            .into_iter()
                            .all(|channel| channel.abs_diff(gray[16]) <= 2)
                    })
                    .count();
                if matching >= 3 {
                    last = x;
                } else if x.abs_diff(last) > self.units(15) {
                    break;
                }
            }
            last
        };
        let left = edge(false);
        let right = (edge(true) + 1).min(self.width);
        if right - left < self.units(91) {
            return None;
        }
        let width = right - left;
        let title_start = left + (width / 12).min(self.units(35));
        let title_end = left + width * 2 / 3;
        let mut top = None;
        for y in (base.saturating_sub(self.units(650))..base - self.units(41)).rev() {
            let mut first = None;
            let mut last = 0;
            let hits = (title_start..title_end)
                .step_by(self.units(2) as usize)
                .filter(|&x| {
                    let [red, green, blue] = self.pixel(x, y);
                    let cyan = green >= 68
                        && green >= red.saturating_add(25)
                        && blue >= red.saturating_add(21)
                        && green.abs_diff(blue) <= 49;
                    if cyan {
                        first.get_or_insert(x);
                        last = x;
                    }
                    cyan
                })
                .count();
            if hits >= 5
                && first.is_some_and(|x| last - x >= self.units(37) && x - left <= self.units(66))
            {
                top = Some(y);
            }
        }
        let title = top?;
        let top_edge = title.saturating_sub(self.units(8));
        // The gem body is almost uniformly neutral dark behind its text.
        let start = (title + self.units(32)).min(base);
        let neutral = (0..8)
            .map(|i| {
                let y = start + (base - start) * (2 * i + 1) / 16;
                columns.iter().filter(|&&x| self.charcoal(x, y)).count()
            })
            .sum::<usize>();
        if neutral < 8 * 16 {
            return None;
        }
        // A dark patch of terrain can extend a single footer row beyond its
        // right edge. Fit the sustained vertical change in the lower body.
        let contrast = |inside: u32, outside: u32, y: u32| {
            let inner = self.pixel(inside, y);
            let outer = self.pixel(outside, y);
            let deeper = self.pixel(inside.saturating_sub(3 * self.units(1)), y);
            self.charcoal(inside, y)
                && (0..3).all(|i| inner[i].abs_diff(deeper[i]) <= 4)
                && (0..3).any(|i| inner[i].abs_diff(outer[i]) >= 4)
        };
        let (support, edge) = self.vertical_edge(
            right - 1,
            top_edge + (base - top_edge) / 2,
            base,
            false,
            self.units(1),
            contrast,
        );
        let right = if support >= 13 { edge + 1 } else { right };
        Some([
            left,
            top_edge,
            (right + self.step).min(self.width),
            (base + depth).min(self.height),
        ])
    }
}

/// Bounds of visible cards in normalized game-window coordinates, including their outer rims.
pub fn guide_tooltips(image: &RgbImage, panels: GuidePanels) -> Vec<Rect> {
    guide_tooltips_for(image, panels, Game::Poe2)
}

pub fn guide_tooltips_for(image: &RgbImage, panels: GuidePanels, game: Game) -> Vec<Rect> {
    let (width, height) = image.dimensions();
    if width < 160 || height < 120 {
        return Vec::new();
    }
    if game == Game::Poe1 {
        return poe1::cards(image);
    }
    let capture = Capture {
        image,
        width,
        height,
        step: (height / 180).max(2),
    };
    let mut rims = Vec::new();
    let mut gems = Vec::new();
    let d = capture.units(2);
    for y in (0..height).step_by((height / 900).max(1) as usize) {
        let above = y.saturating_sub(d);
        let below = (y + d).min(height - 1);
        capture.runs(
            y,
            |x| {
                let a = capture.brightness(x, y);
                (a >= 32
                    && a >= capture
                        .brightness(x, above)
                        .min(capture.brightness(x, below))
                        .saturating_add(12))
                .then_some(0)
            },
            |run| rims.push(run),
        );
        if y >= d && y.is_multiple_of(capture.units(2)) {
            capture.runs(
                y,
                |x| capture.charcoal(x, y).then(|| capture.brightness(x, y)),
                |run| {
                    if let Some(card) = capture.gem_bounds(run) {
                        gems.push(card);
                    }
                },
            );
        }
    }
    let left_wall = panels
        .skills
        .map(|p| p.edge)
        .or_else(|| panels.inventory.map(|p| 1. - p.edge));
    let right_wall = panels
        .inventory
        .map(|p| p.edge)
        .or_else(|| panels.skills.map(|p| 1. - p.edge));
    let near_wall = |x: u32, wall: Option<f64>| {
        wall.is_some_and(|edge| {
            (f64::from(x) - edge * f64::from(width)).abs() <= f64::from(capture.units(24))
        })
    };
    let mut cards = Vec::<[u32; 4]>::new();
    for (i, &top) in rims.iter().enumerate() {
        if cards
            .iter()
            .any(|&[l, t, r, b]| top.left >= l && top.right <= r && top.y >= t && top.y < b)
        {
            continue;
        }
        let first = rims[i + 1..].partition_point(|row| row.y < top.y + capture.units(13)) + i + 1;
        for &lower in rims[first..]
            .iter()
            .take_while(|row| row.y <= top.y + capture.units(68))
        {
            if top.left.abs_diff(lower.left) > capture.units(24) + capture.step
                || top.right.abs_diff(lower.right) > capture.units(24) + capture.step
            {
                continue;
            }
            if let Some(card) = capture.item_bounds(top, lower) {
                let [left, top, right, bottom] = card;
                // The support-capacity heading and long side rails can bound an
                // entire Skills panel when another tooltip darkens its contents.
                // Its inner wall and near-full-height frame are independently known.
                if (capture.units(21)..capture.units(115)).contains(&top)
                    && bottom - top > capture.units(300)
                    && ((left < capture.units(24) && near_wall(right, left_wall))
                        || (width - right < capture.units(24) && near_wall(left, right_wall)))
                {
                    continue;
                }
                cards.push(card);
                break;
            }
        }
    }
    cards.extend(gems);
    cards.sort_by_key(|[left, top, right, bottom]| {
        std::cmp::Reverse(u64::from(right - left) * u64::from(bottom - top))
    });
    let mut distinct = Vec::<[u32; 4]>::new();
    for [left, top, right, bottom] in cards {
        if let Some(old) = distinct.iter_mut().find(|old| {
            // Several scanlines can measure the same card. Keep partial
            // overlaps between different pinned or comparison tooltips.
            let slop = capture.units(8);
            left >= old[0].saturating_sub(slop)
                && top >= old[1].saturating_sub(slop)
                && right <= old[2].saturating_add(slop)
                && bottom <= old[3].saturating_add(slop)
        }) {
            *old = [
                left.min(old[0]),
                top.min(old[1]),
                right.max(old[2]),
                bottom.max(old[3]),
            ];
        } else if distinct.len() < 8 {
            distinct.push([left, top, right, bottom]);
        }
    }
    let margin = capture.units(3);
    distinct
        .into_iter()
        .map(|[left, top, right, bottom]| {
            let left = left.saturating_sub(margin);
            let top = top.saturating_sub(margin);
            let right = (right + margin).min(width);
            let bottom = (bottom + margin).min(height);
            Rect {
                x: f64::from(left) / f64::from(width),
                y: f64::from(top) / f64::from(height),
                width: f64::from(right - left) / f64::from(width),
                height: f64::from(bottom - top) / f64::from(height),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn fill(image: &mut RgbImage, [l, t, r, b]: [u32; 4], color: [u8; 3]) {
        for y in t..b {
            for x in l..r {
                image.put_pixel(x, y, Rgb(color));
            }
        }
    }

    #[test]
    fn clipped_item_plaque_and_illustrated_gem_are_separate_from_the_rest_of_the_screen() {
        let mut image = RgbImage::from_pixel(960, 540, Rgb([53, 42, 34]));
        // A rare item clamped to the top, with a dark translucent body.
        fill(&mut image, [380, 0, 690, 165], [5, 5, 7]);
        fill(&mut image, [380, 0, 690, 3], [178, 154, 71]);
        fill(&mut image, [380, 24, 690, 26], [111, 94, 54]);
        for x in (495..575).step_by(5) {
            fill(&mut image, [x, 8, x + 2, 18], [196, 172, 75]);
        }
        for y in (45..150).step_by(16) {
            for x in (460..610).step_by(6) {
                fill(&mut image, [x, y, x + 3, y + 5], [124, 126, 239]);
            }
        }
        // Gem tooltips have an illustrated header with a cyan title and
        // solid charcoal body. They do not have the item's paired gold rims.
        fill(&mut image, [20, 172, 300, 388], [14, 14, 14]);
        fill(&mut image, [20, 172, 300, 212], [25, 27, 26]);
        for x in (48..136).step_by(5) {
            fill(&mut image, [x, 178, x + 2, 185], [65, 190, 185]);
        }
        for y in (235..370).step_by(16) {
            for x in (90..235).step_by(6) {
                fill(&mut image, [x, y, x + 2, y + 4], [133, 132, 239]);
            }
        }
        let masks = guide_tooltips(&image, GuidePanels::default());
        let covered = |x, y| masks.iter().any(|r| r.contains(x / 960., y / 540.));
        assert!(
            covered(381., 1.) && covered(688., 163.) && covered(21., 173.) && covered(298., 386.),
            "{masks:?}"
        );
        assert!(
            !covered(365., 35.)
                && !covered(540., 175.)
                && !covered(12., 240.)
                && !covered(160., 400.)
        );
        assert!(guide_tooltips(
            &RgbImage::from_pixel(960, 540, Rgb([53, 42, 34])),
            GuidePanels::default()
        )
        .is_empty());
    }
    #[test]
    fn moving_a_gem_across_the_skills_panel_keeps_the_guide_visible_outside_the_card() {
        let width = 960.;
        let height = 540.;
        let mut game = RgbImage::from_fn(960, 540, |x, y| {
            let shade = (x / 5 + y / 7) % 19;
            Rgb([
                10 + shade as u8,
                11 + (shade / 2) as u8,
                14 + (shade / 3) as u8,
            ])
        });
        // Two native rails, a centered heading and skill rows surround the
        // left-hand panel. Placing a dark card over them can imitate an item body.
        fill(&mut game, [0, 45, 332, 428], [8, 7, 6]);
        fill(&mut game, [0, 45, 332, 48], [126, 112, 75]);
        fill(&mut game, [0, 76, 332, 79], [91, 78, 51]);
        for x in (102..235).step_by(5) {
            fill(&mut game, [x, 53, x + 2, 64], [200, 182, 132]);
        }
        for y in (95..414).step_by(25) {
            for x in (115..207).step_by(5) {
                fill(&mut game, [x, y, x + 2, y + 6], [114, 119, 164]);
            }
        }
        let panels = GuidePanels {
            gemcutting: None,
            inventory: Some(super::super::GuidePanelPosition {
                edge: 1. - 332. / width,
                anchor: [0.67, 0.83],
            }),
            skills: None,
        };
        assert!(guide_tooltips(&game, panels).is_empty());
        for (left, top) in [(161, 107), (105, 29)] {
            let mut hovered = game.clone();
            let right = left + 318;
            let bottom = top + 220;
            fill(&mut hovered, [left, top, right, bottom], [13, 13, 13]);
            fill(&mut hovered, [left, top, right, top + 47], [22, 24, 24]);
            for x in (left + 34..left + 142).step_by(5) {
                fill(&mut hovered, [x, top + 5, x + 2, top + 12], [77, 199, 191]);
            }
            for y in (top + 75..bottom - 14).step_by(14) {
                for x in (left + 53..right - 43).step_by(4) {
                    fill(&mut hovered, [x, y, x + 2, y + 4], [129, 129, 231]);
                }
            }
            fill(
                &mut hovered,
                [left + 18, bottom - 3, left + 46, bottom],
                [76, 78, 80],
            );
            let masks = guide_tooltips(&hovered, panels);
            assert_eq!(masks.len(), 1, "{masks:?}");
            let card = masks[0];
            assert!(card.contains(f64::from(left + 1) / width, f64::from(top + 2) / height));
            assert!(card.contains(f64::from(right - 1) / width, f64::from(bottom - 2) / height));
            assert!(!card.contains(
                f64::from(left - 12) / width,
                f64::from(bottom - 10) / height
            ));
            assert!(!card.contains(
                f64::from(right + 12) / width,
                f64::from(bottom - 10) / height
            ));
        }
    }
}
