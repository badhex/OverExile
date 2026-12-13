//! Frame-to-frame tracking using rendered pixels and public node geometry.
//! No game state, input events, or native-client integration is needed.
#[path = "quick_recovery.rs"]
mod geometry_recovery;
#[path = "quick_zoom.rs"]
mod zoom_recovery;
use super::*;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

const LEVELS: usize = 5;
const NORMAL_TOP: usize = 3;
const GRAPH_CHECK_INTERVAL: u32 = 40;
const AX: usize = 8;
const AY: usize = 6;
const PER_CELL: usize = 2;

struct Gray {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    surface: TreeSurface,
}

impl Gray {
    fn from_rgb(image: &RgbImage, surface: TreeSurface) -> Self {
        Self {
            width: image.width() as usize,
            height: image.height() as usize,
            pixels: image
                .as_raw()
                .chunks_exact(3)
                .map(|p| p[0].max(p[1]).max(p[2]))
                .collect(),
            surface,
        }
    }

    fn half(&self) -> Self {
        let width = self.width / 2;
        let height = self.height / 2;
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            let start = y * 2 * self.width;
            let a = &self.pixels[start..start + width * 2];
            let b = &self.pixels[start + self.width..start + self.width + width * 2];
            for (a, b) in a.chunks_exact(2).zip(b.chunks_exact(2)) {
                let sum = u16::from(a[0]) + u16::from(a[1]) + u16::from(b[0]) + u16::from(b[1]);
                pixels.push(((sum + 2) / 4) as u8);
            }
        }
        Self {
            width,
            height,
            pixels,
            surface: self.surface,
        }
    }

    fn overwrite_rgb(&mut self, image: &RgbImage, surface: TreeSurface) {
        self.surface = surface;
        debug_assert_eq!(
            (self.width, self.height),
            (image.width() as usize, image.height() as usize)
        );
        for (rgb, out) in image.as_raw().chunks_exact(3).zip(&mut self.pixels) {
            *out = rgb[0].max(rgb[1]).max(rgb[2]);
        }
    }

    fn overwrite_half(&mut self, source: &Gray) {
        self.surface = source.surface;
        debug_assert_eq!(
            (self.width, self.height),
            (source.width / 2, source.height / 2)
        );
        for (y, out) in self.pixels.chunks_exact_mut(self.width).enumerate() {
            let start = y * 2 * source.width;
            let a = &source.pixels[start..start + self.width * 2];
            let b = &source.pixels[start + source.width..start + source.width + self.width * 2];
            for ((a, b), pixel) in a.chunks_exact(2).zip(b.chunks_exact(2)).zip(out) {
                let sum = u16::from(a[0]) + u16::from(a[1]) + u16::from(b[0]) + u16::from(b[1]);
                *pixel = ((sum + 2) / 4) as u8;
            }
        }
    }

    fn textured(&self, x: i32, y: i32, radius: i32) -> bool {
        if !self.supports(x, y, radius) {
            return false;
        }
        let side = (radius * 2 + 1) as usize;
        let mut sum = 0i64;
        let mut sum2 = 0i64;
        for yy in y - radius..=y + radius {
            let start = yy as usize * self.width + (x - radius) as usize;
            for &v in &self.pixels[start..start + side] {
                let v = i64::from(v);
                sum += v;
                sum2 += v * v;
            }
        }
        let n = (side * side) as i64;
        n * sum2 - sum * sum >= n * n * 3
    }

    fn supports(&self, x: i32, y: i32, r: i32) -> bool {
        x >= r && y >= r && x < self.width as i32 - r && y < self.height as i32 - r
    }

    fn patch(&self, x: i32, y: i32, radius: i32) -> Option<Patch> {
        if !self.supports(x, y, radius) {
            return None;
        }
        let side = (radius * 2 + 1) as usize;
        if side * side > 225 {
            return None;
        }
        let mut values = [0u8; 225];
        let mut cursor = 0usize;
        let mut sum = 0i64;
        let mut sum2 = 0i64;
        for yy in y - radius..=y + radius {
            let start = yy as usize * self.width + (x - radius) as usize;
            for &value in &self.pixels[start..start + side] {
                values[cursor] = value;
                cursor += 1;
                let v = i64::from(value);
                sum += v;
                sum2 += v * v;
            }
        }
        let n = cursor as i64;
        let variance = n * sum2 - sum * sum;
        (variance >= n * n * 3).then_some(Patch {
            radius,
            values,
            len: cursor,
            sum,
            variance,
        })
    }

    fn scaled_patch(&self, x: i32, y: i32, radius: i32, factor: f64) -> Option<Patch> {
        if (factor - 1.0).abs() < 0.002 {
            return self.patch(x, y, radius);
        }
        if !factor.is_finite() || !(0.70..=1.40).contains(&factor) || radius > 7 {
            return None;
        }
        let source_radius = (f64::from(radius) / factor).ceil() as i32 + 1;
        if !self.supports(x, y, source_radius) {
            return None;
        }
        let mut values = [0u8; 225];
        let mut len = 0usize;
        let mut sum = 0i64;
        let mut sum2 = 0i64;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let sx = f64::from(x) + f64::from(dx) / factor;
                let sy = f64::from(y) + f64::from(dy) / factor;
                let (ix, iy) = (sx.floor() as usize, sy.floor() as usize);
                let (fx, fy) = (sx - ix as f64, sy - iy as f64);
                let base = iy * self.width + ix;
                let a = f64::from(self.pixels[base]) * (1.0 - fx)
                    + f64::from(self.pixels[base + 1]) * fx;
                let b = f64::from(self.pixels[base + self.width]) * (1.0 - fx)
                    + f64::from(self.pixels[base + self.width + 1]) * fx;
                let v = (a * (1.0 - fy) + b * fy).round() as u8;
                values[len] = v;
                len += 1;
                let v = i64::from(v);
                sum += v;
                sum2 += v * v;
            }
        }
        let n = len as i64;
        let variance = n * sum2 - sum * sum;
        (variance >= n * n * 3).then_some(Patch {
            radius,
            values,
            len,
            sum,
            variance,
        })
    }
}

struct Pyramid {
    levels: Vec<Gray>,
}

impl Pyramid {
    #[cfg(test)]
    fn new(image: &RgbImage) -> Self {
        Self::new_in(image, TreeSurface::default())
    }

    fn new_in(image: &RgbImage, surface: TreeSurface) -> Self {
        let mut levels = vec![Gray::from_rgb(image, surface)];
        for _ in 1..LEVELS {
            levels.push(levels.last().unwrap().half());
        }
        Self { levels }
    }

    #[cfg(test)]
    fn overwrite(&mut self, image: &RgbImage) {
        self.overwrite_in(image, TreeSurface::default());
    }

    fn overwrite_in(&mut self, image: &RgbImage, surface: TreeSurface) {
        self.levels[0].overwrite_rgb(image, surface);
        for i in 1..self.levels.len() {
            let (before, after) = self.levels.split_at_mut(i);
            after[0].overwrite_half(&before[i - 1]);
        }
    }

    fn dimensions(&self) -> (usize, usize) {
        (self.levels[0].width, self.levels[0].height)
    }
}

struct Patch {
    radius: i32,
    values: [u8; 225],
    len: usize,
    sum: i64,
    variance: i64,
}

impl Patch {
    fn correlation(&self, current: &Gray, x: i32, y: i32) -> f64 {
        if !current.supports(x, y, self.radius) {
            return -1.0;
        }
        let side = (self.radius * 2 + 1) as usize;
        let mut sum = 0i32;
        let mut sum2 = 0i32;
        let mut dot = 0i32;
        for (row, yy) in self.values[..self.len]
            .chunks_exact(side)
            .zip(y - self.radius..=y + self.radius)
        {
            let start = yy as usize * current.width + (x - self.radius) as usize;
            let pixels = &current.pixels[start..start + side];
            for (&a, &b) in row.iter().zip(pixels) {
                let (a, b) = (i32::from(a), i32::from(b));
                sum += b;
                sum2 += b * b;
                dot += a * b;
            }
        }
        let n = self.len as i64;
        let variance = n * i64::from(sum2) - i64::from(sum) * i64::from(sum);
        let cov = n * i64::from(dot) - self.sum * i64::from(sum);
        if variance < n * n * 3 || cov <= 0 {
            return -1.0;
        }
        cov as f64 / ((self.variance as f64) * (variance as f64)).sqrt()
    }

    fn best(&self, current: &Gray, around: (i32, i32), search: i32) -> Option<(i32, i32, f64)> {
        let (cx, cy) = around;
        let center = self.correlation(current, cx, cy);
        // Correlation cannot exceed one. The center also wins exact score
        // ties by distance, so a perfect predicted patch needs no search.
        if center >= 1.0 - 1e-12 {
            return Some((cx, cy, center));
        }
        let mut best = (cx, cy, center);
        for y in cy - search..=cy + search {
            for x in cx - search..=cx + search {
                if x == cx && y == cy {
                    continue;
                }
                let score = self.correlation(current, x, y);
                // Prefer the predicted center on an exact score tie.
                let distance = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                let previous = (best.0 - cx) * (best.0 - cx) + (best.1 - cy) * (best.1 - cy);
                if score > best.2 || (score == best.2 && distance < previous) {
                    best = (x, y, score);
                }
            }
        }
        (best.2 > 0.0).then_some(best)
    }

    fn subpixel(&self, current: &Gray, x: i32, y: i32, center: f64) -> Point {
        let peak = |a: f64, b: f64| -> f64 {
            let divisor = a + b - 2.0 * center;
            if a < 0.0 || b < 0.0 || divisor >= -0.0001 {
                0.0
            } else {
                (0.5 * (a - b) / divisor).clamp(-0.5, 0.5)
            }
        };
        Point {
            x: f64::from(x)
                + peak(
                    self.correlation(current, x - 1, y),
                    self.correlation(current, x + 1, y),
                ),
            y: f64::from(y)
                + peak(
                    self.correlation(current, x, y - 1),
                    self.correlation(current, x, y + 1),
                ),
        }
    }
}

fn level_center(p: Point, level: usize) -> (i32, i32) {
    let n = (1u32 << level) as f64;
    let offset = (n - 1.0) * 0.5;
    (
        ((p.x - offset) / n).round() as i32,
        ((p.y - offset) / n).round() as i32,
    )
}

#[derive(Clone, Copy)]
struct Anchor {
    pixel: Point,
    score: f64,
}

fn anchors(world: &[Point], pyramid: &Pyramid, registration: Registration) -> Vec<Anchor> {
    let (w, h) = pyramid.dimensions();
    let (width, height) = (w as f64, h as f64);
    let coarse = &pyramid.levels[NORMAL_TOP];
    let full = &pyramid.levels[0];
    let mut cells: Vec<Vec<Anchor>> = vec![Vec::new(); AX * AY];
    for node in world {
        let (x, y) = registration.position(node.x, node.y);
        let pixel = Point {
            x: x.round(),
            y: y.round(),
        };
        if !full.surface.contains(pixel.x, pixel.y, width, height, 26.0) {
            continue;
        }
        let (cx, cy) = level_center(pixel, NORMAL_TOP);
        let Some(patch) = coarse.patch(cx, cy, 3) else {
            continue;
        };
        // Reject empty or effectively one-dimensional patches. An actual
        // node plus its surroundings has variation on both axes.
        let mut gx = 0i32;
        let mut gy = 0i32;
        for y in 0..7 {
            for x in 0..7 {
                let v = i32::from(patch.values[y * 7 + x]);
                if x < 6 {
                    gx += (v - i32::from(patch.values[y * 7 + x + 1])).abs();
                }
                if y < 6 {
                    gy += (v - i32::from(patch.values[(y + 1) * 7 + x])).abs();
                }
            }
        }
        if gx.min(gy) < 22 {
            continue;
        }
        let score =
            f64::from(gx.min(gy)) * (1.0 + f64::from(gx.min(gy)) / f64::from(gx.max(gy).max(1)));
        let cx = ((pixel.x / width * AX as f64) as usize).min(AX - 1);
        let cy = ((pixel.y / height * AY as f64) as usize).min(AY - 1);
        let cell = &mut cells[cy * AX + cx];
        // A bright cluster is one anchor rather than many correlated votes.
        // Only examine the expensive full-resolution texture if this
        // coarse score could actually enter the cell's top candidates.
        if let Some(other) = cell
            .iter_mut()
            .find(|a| a.pixel.distance2(pixel) < 24.0 * 24.0)
        {
            if score <= other.score || !full.textured(pixel.x as i32, pixel.y as i32, 7) {
                continue;
            }
            *other = Anchor { pixel, score };
        } else {
            if cell.len() >= PER_CELL && cell.last().is_some_and(|a| a.score > score) {
                continue;
            }
            if !full.textured(pixel.x as i32, pixel.y as i32, 7) {
                continue;
            }
            cell.push(Anchor { pixel, score });
        }
        cell.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
        cell.truncate(PER_CELL);
    }
    cells.into_iter().flatten().collect()
}

#[derive(Clone, Copy)]
struct Observation {
    old: Point,
    new: Point,
}

fn finish_match(
    previous: &Gray,
    current: &Gray,
    anchor: Anchor,
    template: &Patch,
    x: i32,
    y: i32,
    score: f64,
    factor: f64,
) -> Option<Observation> {
    if score < 0.79 {
        return None;
    }
    let point = template.subpixel(current, x, y, score);
    if !current.surface.contains(
        point.x,
        point.y,
        current.width as f64,
        current.height as f64,
        10.0,
    ) {
        return None;
    }
    // Check the reverse local correspondence. This rejects clipped patches,
    // hover effects, and some otherwise deceptively good neighboring icons.
    let reverse = current.scaled_patch(x, y, template.radius, 1.0 / factor)?;
    let (ox, oy) = level_center(anchor.pixel, 0);
    let (rx, ry, rscore) = reverse.best(previous, (ox, oy), 2)?;
    if (rx - ox).abs() > 1 || (ry - oy).abs() > 1 || rscore < 0.79 {
        return None;
    }
    Some(Observation {
        old: anchor.pixel,
        new: point,
    })
}

fn match_local(
    old: &Pyramid,
    new: &Pyramid,
    anchor: Anchor,
    prediction: Registration,
) -> Option<Observation> {
    let (ox, oy) = level_center(anchor.pixel, 0);
    let patch = old.levels[0].patch(ox, oy, 7)?;
    let (x, y) = prediction.position(anchor.pixel.x, anchor.pixel.y);
    let (x, y, score) = patch.best(&new.levels[0], (x.round() as i32, y.round() as i32), 3)?;
    finish_match(
        &old.levels[0],
        &new.levels[0],
        anchor,
        &patch,
        x,
        y,
        score,
        1.0,
    )
}

fn match_local_scaled(
    old: &Pyramid,
    new: &Pyramid,
    anchor: Anchor,
    prediction: Registration,
) -> Option<Observation> {
    let (ox, oy) = level_center(anchor.pixel, 0);
    let patch = old.levels[0].scaled_patch(ox, oy, 7, prediction.scale)?;
    let (x, y) = prediction.position(anchor.pixel.x, anchor.pixel.y);
    let (x, y, score) = patch.best(&new.levels[0], (x.round() as i32, y.round() as i32), 4)?;
    finish_match(
        &old.levels[0],
        &new.levels[0],
        anchor,
        &patch,
        x,
        y,
        score,
        prediction.scale,
    )
}

fn match_pyramid(
    old: &Pyramid,
    new: &Pyramid,
    anchor: Anchor,
    top: usize,
    prediction: Option<Registration>,
    search_radius: i32,
    factor: f64,
) -> Option<Observation> {
    let mut delta = (0, 0);
    if let Some(motion) = prediction {
        let (x, y) = motion.position(anchor.pixel.x, anchor.pixel.y);
        let (ox, oy) = level_center(anchor.pixel, top);
        let (px, py) = level_center(Point { x, y }, top);
        delta = (px - ox, py - oy);
    }
    for level in (0..=top).rev() {
        let (ox, oy) = level_center(anchor.pixel, level);
        let radius = match level {
            0 => 7,
            1 => 5,
            2 => 4,
            _ => 3,
        };
        let patch = old.levels[level].scaled_patch(ox, oy, radius, factor)?;
        let search = if level == top { search_radius } else { 2 };
        let (x, y, score) = patch.best(&new.levels[level], (ox + delta.0, oy + delta.1), search)?;
        if score < if level == top { 0.60 } else { 0.66 } {
            return None;
        }
        if level == 0 {
            return finish_match(
                &old.levels[0],
                &new.levels[0],
                anchor,
                &patch,
                x,
                y,
                score,
                factor,
            );
        }
        delta = ((x - ox) * 2, (y - oy) * 2);
    }
    None
}

fn residual(r: Registration, p: Observation) -> f64 {
    let (x, y) = r.position(p.old.x, p.old.y);
    (x - p.new.x).powi(2) + (y - p.new.y).powi(2)
}

fn motion_fit(
    observations: &[Observation],
    attempted: usize,
    width: f64,
    height: f64,
    strict: bool,
    surface: TreeSurface,
) -> Option<Registration> {
    let unit = (height / 1440.0).clamp(0.70, 1.75);
    let minimum = if strict {
        (attempted.div_ceil(3)).max(16)
    } else {
        (attempted.div_ceil(7)).max(8)
    };
    if observations.len() < minimum {
        return None;
    }
    let radius = 3.0 * unit;
    let mut best = None::<(Registration, usize, f64)>;
    let mut alternative = None::<(Registration, usize, f64)>;
    for (i, &a) in observations.iter().enumerate() {
        for &b in &observations[i + 1..] {
            if a.old.distance2(b.old) < (height * 0.14).powi(2) {
                continue;
            }
            let mut fit = Fit::default();
            fit.add(a.old, a.new);
            fit.add(b.old, b.new);
            let Some(r) = fit.solve() else {
                continue;
            };
            if !(0.76..=1.32).contains(&r.scale) {
                continue;
            }
            let (x, y) = r.position(width * 0.5, height * 0.5);
            if (x - width * 0.5).abs() > width * 0.28 || (y - height * 0.5).abs() > height * 0.30 {
                continue;
            }
            let mut n = 0usize;
            let mut e = 0.0;
            for &p in observations {
                let error = residual(r, p);
                if error <= radius * radius {
                    n += 1;
                    e += error;
                }
            }
            if n < minimum {
                continue;
            }
            let differs = |a: Registration, b: Registration| {
                let (x1, y1) = a.position(0.0, 0.0);
                let (x2, y2) = b.position(0.0, 0.0);
                let (u1, v1) = a.position(width, height);
                let (u2, v2) = b.position(width, height);
                (x1 - x2).hypot(y1 - y2) > radius * 2.5 || (u1 - u2).hypot(v1 - v2) > radius * 2.5
            };
            let better = |p: Option<(Registration, usize, f64)>| {
                p.is_none_or(|(_, nn, ee)| n > nn || (n == nn && e < ee))
            };
            if better(best) {
                if let Some(old) = best {
                    if differs(old.0, r) && alternative.is_none_or(|alt| old.1 > alt.1) {
                        alternative = Some(old);
                    }
                }
                best = Some((r, n, e));
            } else if best.is_some_and(|b| differs(b.0, r)) && better(alternative) {
                alternative = Some((r, n, e));
            }
        }
    }
    let (mut r, count, _) = best?;
    if count * 100 < observations.len() * if strict { 62 } else { 28 }
        || alternative.is_some_and(|(a, n, _)| {
            let (x, y) = a.position(width, height);
            let (u, v) = r.position(width, height);
            n * 100 >= count * 85
                && ((x - u).hypot(y - v) > radius * 2.5
                    || (a.tx - r.tx).hypot(a.ty - r.ty) > radius * 2.5)
        })
    {
        return None;
    }
    for tolerance in [radius, radius * 0.8] {
        let mut fit = Fit::default();
        for &p in observations {
            if residual(r, p) <= tolerance * tolerance {
                fit.add(p.old, p.new);
            }
        }
        if (fit.count as usize) < minimum {
            return None;
        }
        r = fit.solve()?;
    }
    let (mut lx, mut ly, mut hx, mut hy) = (width, height, 0.0f64, 0.0f64);
    let mut inliers = 0usize;
    let mut error = 0.0;
    let mut cells = [false; AX * AY];
    for &p in observations {
        let e = residual(r, p);
        if e <= radius * radius {
            inliers += 1;
            error += e;
            lx = lx.min(p.old.x);
            ly = ly.min(p.old.y);
            hx = hx.max(p.old.x);
            hy = hy.max(p.old.y);
            let cx = ((p.old.x / width * AX as f64) as usize).min(AX - 1);
            let cy = ((p.old.y / height * AY as f64) as usize).min(AY - 1);
            cells[cy * AX + cx] = true;
        }
    }
    if inliers < minimum
        || hx - lx < width * surface.width_fraction() * 0.18
        || hy - ly < height * 0.18
        || cells.into_iter().filter(|b| *b).count() < 5
        || (error / inliers as f64).sqrt() > 1.6 * unit
    {
        return None;
    }
    r.confidence = inliers as f64 / attempted.max(1) as f64;
    Some(r)
}

fn apply_motion(previous: Registration, motion: Registration) -> Registration {
    Registration {
        scale: previous.scale * motion.scale,
        tx: previous.tx * motion.scale + motion.tx,
        ty: previous.ty * motion.scale + motion.ty,
        confidence: previous.confidence.min(0.75 + 0.25 * motion.confidence),
    }
}

/// Independent absolute graph check: localize a broad sample of projected
/// node rings directly in current pixels, not using patch correspondences.
fn graph_check(
    world: &[Point],
    pyramid: &Pyramid,
    projection: Registration,
) -> Option<Registration> {
    graph_check_with(world, pyramid, projection, 2.6, 55, 16, 0.20, false)
}

fn graph_check_with(
    world: &[Point],
    pyramid: &Pyramid,
    projection: Registration,
    gate_factor: f64,
    minimum_ratio: usize,
    minimum_count: usize,
    blend: f64,
    strict: bool,
) -> Option<Registration> {
    let (full_w, full_h) = pyramid.dimensions();
    let level = usize::from(full_h > 1100 || full_w > 1900);
    let gray = &pyramid.levels[level];
    let step = (1u32 << level) as f64;
    let offset = (step - 1.0) * 0.5;
    let (width, height) = (gray.width as f64, gray.height as f64);
    let unit = (height / 720.0).clamp(0.75, 1.5);
    let predicted: Vec<_> = world
        .iter()
        .filter_map(|&w| {
            let (x, y) = projection.position(w.x, w.y);
            let p = Point {
                x: (x - offset) / step,
                y: (y - offset) / step,
            };
            gray.surface
                .contains(p.x, p.y, width, height, 5.0)
                .then_some((w, p))
        })
        .collect();
    let stride = predicted.len().div_ceil(180).max(1);
    let rings: Vec<_> = [2, 3, 4, 5, 7, 10, 14, 20]
        .into_iter()
        .map(|r| {
            let radius = r as f64;
            let outer = radius + (0.30 * radius).max(1.5);
            let linear = |(x, y): (i32, i32)| y as isize * gray.width as isize + x as isize;
            (
                radius,
                outer.ceil() as i32,
                offsets(radius).map(linear),
                offsets(outer).map(linear),
            )
        })
        .collect();
    let gate = gate_factor * unit;
    let gate2 = gate * gate;
    let mut sampled = 0usize;
    let mut occupied = [false; AX * AY];
    let mut fit = Fit::default();
    let mut used = std::collections::HashSet::new();
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (width, height, 0.0f64, 0.0f64);
    let mut residual_sum = 0.0;
    for &(world, p) in predicted.iter().step_by(stride) {
        sampled += 1;
        let mut best = None::<(f64, Point)>;
        let (cx, cy) = (p.x.round() as i32, p.y.round() as i32);
        let search = gate.ceil() as i32;
        for y in cy - search..=cy + search {
            for x in cx - search..=cx + search {
                let candidate = Point {
                    x: f64::from(x),
                    y: f64::from(y),
                };
                let distance = candidate.distance2(p);
                if distance > gate2 {
                    continue;
                }
                let weight = 1.0 - 0.035 * distance;
                let center = y as isize * gray.width as isize + x as isize;
                for (radius, pad, inner, outer) in &rings {
                    // Padding increases monotonically with radius.
                    if !gray.supports(x, y, *pad)
                        || !gray.surface.contains(
                            candidate.x,
                            candidate.y,
                            width,
                            height,
                            *pad as f64 + 1.0,
                        )
                    {
                        break;
                    }
                    let mut good = 0i32;
                    let mut sum = 0i32;
                    for (&i, &o) in inner.iter().zip(outer) {
                        let delta = i32::from(gray.pixels[(center + i) as usize])
                            - i32::from(gray.pixels[(center + o) as usize]);
                        if delta > 6 {
                            good += 1;
                            sum += delta.min(90);
                        }
                    }
                    if good < if *radius >= 10.0 { 6 } else { 5 } {
                        continue;
                    }
                    let score = f64::from(sum * good * good) / 512.0 * weight;
                    if score >= 8.0 && best.is_none_or(|(s, _)| score > s) {
                        best = Some((score, candidate));
                    }
                }
            }
        }
        if let Some((_, observed)) = best {
            if strict {
                if !used.insert((observed.x as i32, observed.y as i32)) {
                    continue;
                }
                min_x = min_x.min(observed.x);
                min_y = min_y.min(observed.y);
                max_x = max_x.max(observed.x);
                max_y = max_y.max(observed.y);
                residual_sum += observed.distance2(p);
            }
            let p = Point {
                x: observed.x * step + offset,
                y: observed.y * step + offset,
            };
            // Each candidate already lies inside the same radial gate.
            fit.add(world, p);
            let cx = ((p.x / full_w as f64 * AX as f64) as usize).min(AX - 1);
            let cy = ((p.y / full_h as f64 * AY as f64) as usize).min(AY - 1);
            occupied[cy * AX + cx] = true;
        }
    }
    let minimum = (sampled * minimum_ratio / 100).max(minimum_count);
    if (fit.count as usize) < minimum || occupied.into_iter().filter(|b| *b).count() < 5 {
        return None;
    }
    if strict
        && (max_x - min_x < width * gray.surface.width_fraction() * 0.18
            || max_y - min_y < height * 0.18
            || (residual_sum / f64::from(fit.count)).sqrt() > gate * 0.83)
    {
        return None;
    }
    let absolute = fit.solve()?;
    // Independent radial evidence and motion must agree across the screen.
    // Blend only small corrections; larger divergence forces a new global
    // registration rather than following a potentially repeated motif.
    let agreement = |x: f64, y: f64| {
        let wx = (x - projection.tx) / projection.scale;
        let wy = (y - projection.ty) / projection.scale;
        let (ax, ay) = absolute.position(wx, wy);
        (ax - x).hypot(ay - y)
    };
    let w = full_w as f64;
    let h = full_h as f64;
    if agreement(0.0, 0.0) > 3.0 * step * unit || agreement(w, h) > 3.0 * step * unit {
        return None;
    }
    Some(Registration {
        scale: projection.scale * (1.0 - blend) + absolute.scale * blend,
        tx: projection.tx * (1.0 - blend) + absolute.tx * blend,
        ty: projection.ty * (1.0 - blend) + absolute.ty * blend,
        confidence: projection.confidence,
    })
}

/// Independently prove an accurate candidate despite changed icon
/// artwork. Unlike ordinary per-frame motion validation, require a broad
/// one-to-one current graph match and then revalidate at a tighter gate.
fn strict_seed_geometry(
    world: &[Point],
    current: &Pyramid,
    seed: Registration,
) -> Option<Registration> {
    if !seed.scale.is_finite() || seed.scale <= 0.0 || !seed.tx.is_finite() || !seed.ty.is_finite()
    {
        return None;
    }
    let refined = graph_check_with(world, current, seed, 2.7, 72, 25, 1.0, true)?;
    graph_check_with(world, current, refined, 1.45, 65, 25, 0.85, true)
}

/// Confirm a coarse global fit against distinct full-resolution rendered rings.
pub(super) fn confirm_current_geometry(
    image: &RgbImage,
    surface: TreeSurface,
    world: &[Point],
    seed: Registration,
) -> Option<Registration> {
    strict_seed_geometry(world, &Pyramid::new_in(image, surface), seed)
}

fn verified_seeds(
    world: &[Point],
    current: &Pyramid,
    seeds: &[Registration],
) -> Option<Registration> {
    let (w, h) = current.dimensions();
    let mut found = None;
    for &seed in seeds {
        if let Some(r) = strict_seed_geometry(world, current, seed) {
            if found.is_some_and(|old| distinct(old, r, w as f64, h as f64)) {
                return None;
            }
            if found.is_none() {
                found = Some(r);
            }
        }
    }
    found
}

enum FullGraphResult {
    Verified(Registration),
    Inconclusive,
    Contradiction,
}

fn full_graph_check(
    world: &[Point],
    features: FeatureImage,
    registration: Registration,
) -> FullGraphResult {
    let points = features.points();
    let width = features.width as f64;
    let height = features.height as f64;
    let grid =
        PixelGrid::new(&points, features.width, features.height).with_surface(features.surface);
    let prior = features.to_feature_registration(registration);
    // A blurred/occluded historical frame may simply lack enough detected
    // nodes. Distinguish it from strong geometry that contradicts tracking.
    if let Some(verified) = verify(world, &grid, prior, width, height) {
        if verified.recall >= 0.57 && verified.precision >= 0.34 && verified.count >= 25 {
            if distinct(prior, verified.registration, width, height) {
                return FullGraphResult::Contradiction;
            }
            return FullGraphResult::Verified(
                features.to_image_registration(verified.registration),
            );
        }
    }
    // At close zoom the class portrait and icon artwork fill much of the
    // image; the unlabeled full detector generates many non-node peaks.
    // Its precision becomes inconclusive even though the rendered graph
    // contains dozens of distinctly separated, clearly visible node rings.
    // Only for a sparse known projection, independently verify one-to-one
    // current pixel rings at two strict gates. A strong contradictory full
    // match above is still decisive; this never accepts the prior alone.
    let expected = world
        .iter()
        .filter(|p| {
            let (x, y) = prior.position(p.x, p.y);
            features.surface.contains(x, y, width, height, 5.0)
        })
        .count();
    let separated = geometry_recovery::typical_spacing(world)
        .is_some_and(|spacing| spacing * prior.scale >= 20.0 * (height / 720.0).clamp(0.75, 1.5));
    if expected >= 25 && separated {
        let work = Pyramid {
            levels: vec![Gray {
                width: features.width,
                height: features.height,
                pixels: features.luma.clone(),
                surface: features.surface,
            }],
        };
        if let Some(verified) = strict_seed_geometry(world, &work, prior) {
            if distinct(prior, verified, width, height) {
                return FullGraphResult::Contradiction;
            }
            return FullGraphResult::Verified(features.to_image_registration(verified));
        }
    }
    FullGraphResult::Inconclusive
}

fn validation_features(image: &RgbImage, pyramid: &Pyramid) -> FeatureImage {
    let (w, h) = image.dimensions();
    let step = w.div_ceil(1900).max(h.div_ceil(1100)).max(1);
    if step.is_power_of_two() {
        if let Some(gray) = pyramid.levels.get(step.trailing_zeros() as usize) {
            return FeatureImage {
                width: gray.width,
                height: gray.height,
                step,
                luma: gray.pixels.clone(),
                surface: gray.surface,
            };
        }
    }
    FeatureImage::new(image).with_surface(pyramid.levels[0].surface)
}

struct PendingGraphCheck {
    receiver: mpsc::Receiver<FullGraphResult>,
    seed: Registration,
    started: Instant,
}

/// A completed check refers to an older rendered frame. Apply the same
/// intervening transform to its independently verified geometry rather
/// than replacing the current projection by stale screen coordinates.
fn propagate_graph_correction(
    seed: Registration,
    verified: Registration,
    current: Registration,
) -> Registration {
    let factor = current.scale / seed.scale;
    Registration {
        scale: verified.scale * factor,
        tx: verified.tx * factor + current.tx - seed.tx * factor,
        ty: verified.ty * factor + current.ty - seed.ty * factor,
        confidence: current.confidence.min(verified.confidence),
    }
}

enum GraphPoll {
    Current(Registration),
    Verified(Registration),
    Retry(Registration),
}

fn poll_graph_check(
    pending: &mut Option<PendingGraphCheck>,
    current: Registration,
) -> Option<GraphPoll> {
    let Some(check) = pending.as_ref() else {
        return Some(GraphPoll::Current(current));
    };
    match check.receiver.try_recv() {
        Ok(FullGraphResult::Verified(verified)) => {
            let corrected = propagate_graph_correction(check.seed, verified, current);
            *pending = None;
            Some(GraphPoll::Verified(corrected))
        }
        Ok(FullGraphResult::Contradiction) => {
            *pending = None;
            None
        }
        Ok(FullGraphResult::Inconclusive) | Err(mpsc::TryRecvError::Disconnected) => {
            *pending = None;
            Some(GraphPoll::Retry(current))
        }
        Err(mpsc::TryRecvError::Empty) if check.started.elapsed() < Duration::from_millis(800) => {
            Some(GraphPoll::Current(current))
        }
        Err(mpsc::TryRecvError::Empty) => {
            *pending = None;
            Some(GraphPoll::Retry(current))
        }
    }
}

/// Bounded current-pixel registration near a previously verified tree.
/// Intended for a background acquisition worker; it does not search the
/// entire public graph or return stale coordinates from the prior.
pub fn recover_tree_registration(
    image: &RgbImage,
    nodes: &[WorldNode],
    prior: &Registration,
) -> Option<Registration> {
    recover_tree_registration_for_game(image, nodes, prior, Game::Poe2)
}

pub fn recover_tree_registration_for_game(
    image: &RgbImage,
    nodes: &[WorldNode],
    prior: &Registration,
    game: Game,
) -> Option<Registration> {
    let surface = surface_for_game(image, game)?;
    recover_on_surface(image, nodes, prior, surface)
}

pub(super) fn recover_on_surface(
    image: &RgbImage,
    nodes: &[WorldNode],
    prior: &Registration,
    surface: TreeSurface,
) -> Option<Registration> {
    if !surface.can_project()
        || nodes.len() < 30
        || nodes.len() > 20_000
        || !prior.scale.is_finite()
        || prior.scale <= 0.0
        || !prior.tx.is_finite()
        || !prior.ty.is_finite()
        || prior.confidence < 0.50
    {
        return None;
    }
    let world = unique_world(nodes);
    let current = Pyramid::new_in(image, surface);
    strict_seed_geometry(&world, &current, *prior)
        .or_else(|| geometry_recovery::recover_geometry(&world, &current, *prior, *prior))
}

/// Incremental pixel registration for a previously globally registered
/// window. Each frame uses sparse patch motion plus independent public
/// geometry evidence. Every forty successful frames, a bounded background
/// check runs the full feature detector without blocking the capture loop.
/// A contradictory check or two inconclusive historical checks invalidate
/// the tracker. Every accepted frame requires current-pixel motion plus
/// absolute graph evidence, or a stricter current-frame graph match when
/// the artwork changes. A failed passive sample clears the displayed
/// projection; at most two missed samples retain a private recovery seed.
/// Leaving the tree or exhausting this budget requires fresh acquisition.
pub struct QuickTracker {
    game: Game,
    previous: Pyramid,
    scratch: Option<Pyramid>,
    world: Vec<Point>,
    registration: Option<Registration>,
    // Private recovery seed only. current() never exposes this after a
    // failed sample. It expires after missed geometry transitions, but
    // not while the still-open screen has an unbounded occlusion.
    last_verified: Option<Registration>,
    missed_frames: u8,
    motion: Registration,
    frames: u32,
    pending: Option<PendingGraphCheck>,
    inconclusive_checks: u8,
}

impl QuickTracker {
    pub fn new(image: &RgbImage, nodes: &[WorldNode], registration: Registration) -> Option<Self> {
        Self::new_for_game(image, nodes, registration, Game::Poe2)
    }

    pub fn new_for_game(
        image: &RgbImage,
        nodes: &[WorldNode],
        registration: Registration,
        game: Game,
    ) -> Option<Self> {
        let surface = surface_for_game(image, game)?;
        Self::on_surface(image, nodes, registration, surface)
    }

    pub(super) fn on_surface(
        image: &RgbImage,
        nodes: &[WorldNode],
        registration: Registration,
        surface: TreeSurface,
    ) -> Option<Self> {
        if !surface.can_project()
            || !registration.scale.is_finite()
            || registration.scale <= 0.0
            || !registration.tx.is_finite()
            || !registration.ty.is_finite()
            || nodes.len() < 15
            || nodes.len() > 20_000
        {
            return None;
        }
        let previous = Pyramid::new_in(image, surface);
        let world = unique_world(nodes);
        if anchors(&world, &previous, registration).len() < 16 {
            return None;
        }
        graph_check(&world, &previous, registration)?;
        Some(Self {
            game: surface.game(),
            previous,
            scratch: None,
            world,
            registration: Some(registration),
            last_verified: Some(registration),
            missed_frames: 0,
            motion: Registration {
                scale: 1.0,
                tx: 0.0,
                ty: 0.0,
                confidence: 1.0,
            },
            frames: 0,
            pending: None,
            inconclusive_checks: 0,
        })
    }

    pub fn current(&self) -> Option<Registration> {
        self.registration
    }

    /// A failed passive-screen sample can be retried against the last
    /// verified pixels for at most two subsequent missed frames. This
    /// does not authorize displaying that older registration.
    pub fn can_retry(&self) -> bool {
        self.last_verified.is_some() && self.missed_frames <= 2
    }

    fn clear_prior(&mut self) {
        self.registration = None;
        self.last_verified = None;
        self.pending = None;
        self.missed_frames = 3;
    }

    pub fn track(&mut self, image: &RgbImage) -> Option<Registration> {
        self.track_with_detection(image).1
    }

    /// Detect the passive screen and track its current projection in one
    /// call. Hosts can use both results without scanning pixels twice.
    pub fn track_with_detection(&mut self, image: &RgbImage) -> (bool, Option<Registration>) {
        let Some(surface) = surface_for_game(image, self.game) else {
            self.clear_prior();
            return (false, None);
        };
        (true, self.track_in(image, surface))
    }

    /// Follow a frame using its already detected, current visible surface.
    pub fn track_in(&mut self, image: &RgbImage, surface: TreeSurface) -> Option<Registration> {
        if !surface.can_project() {
            // The passive screen is still open, but an unbounded
            // occlusion makes its pixels unsafe to track. Retain the
            // last verified camera only as a private recovery seed.
            self.registration = None;
            self.pending = None;
            return None;
        }
        let result = self.track_passive(image, surface);
        if let Some(r) = result {
            self.last_verified = Some(r);
            self.missed_frames = 0;
        } else {
            self.registration = None;
            self.missed_frames = self.missed_frames.saturating_add(1);
            if self.missed_frames > 2 {
                self.clear_prior();
            }
        }
        result
    }

    fn track_passive(&mut self, image: &RgbImage, surface: TreeSurface) -> Option<Registration> {
        // Take the displayed projection up front. A failed transition
        // leaves no public/current registration, but a bounded retry may
        // still use the last verified image as a private search prior.
        let previous_registration = self.registration.take().or(self.last_verified)?;
        let Some(polled) = poll_graph_check(&mut self.pending, previous_registration) else {
            self.clear_prior();
            return None;
        };
        let previous_registration = match polled {
            GraphPoll::Current(r) => r,
            GraphPoll::Verified(r) => {
                self.inconclusive_checks = 0;
                r
            }
            GraphPoll::Retry(r) => {
                self.inconclusive_checks += 1;
                if self.inconclusive_checks > 1 {
                    self.clear_prior();
                    return None;
                }
                self.frames = GRAPH_CHECK_INTERVAL;
                r
            }
        };
        self.last_verified = Some(previous_registration);
        if self.previous.dimensions() != (image.width() as usize, image.height() as usize) {
            self.clear_prior();
            return None;
        }
        let current = if let Some(mut recycled) = self.scratch.take() {
            recycled.overwrite_in(image, surface);
            recycled
        } else {
            Pyramid::new_in(image, surface)
        };
        let anchors = anchors(&self.world, &self.previous, previous_registration);
        let (width, height) = (image.width() as f64, image.height() as f64);
        let solve = |observations: Vec<Observation>| {
            let motion = motion_fit(&observations, anchors.len(), width, height, true, surface)?;
            let candidate = apply_motion(previous_registration, motion);
            let validated = graph_check(&self.world, &current, candidate)?;
            Some((motion, validated))
        };
        // Smooth motion usually permits a tiny full-resolution search around
        // the prior frame's velocity. Use the pyramid only if it cannot be
        // independently validated.
        let local: Vec<_> = anchors
            .iter()
            .filter_map(|&a| match_local(&self.previous, &current, a, self.motion))
            .collect();
        let geometry_seeds = std::cell::RefCell::new(vec![
            apply_motion(previous_registration, self.motion),
            previous_registration,
        ]);
        let recover = |top: usize, prediction: Option<Registration>, search: i32, factor: f64| {
            let pyramid: Vec<_> = anchors
                .iter()
                .filter_map(|&a| {
                    match_pyramid(&self.previous, &current, a, top, prediction, search, factor)
                })
                .collect();
            // Coarse correspondences only propose a transform. Every
            // recovery still re-tracks all anchors and uses the strict
            // motion fit plus independent current-frame graph evidence.
            let hypothesis = motion_fit(&pyramid, anchors.len(), width, height, false, surface)?;
            geometry_seeds
                .borrow_mut()
                .push(apply_motion(previous_registration, hypothesis));
            let guided: Vec<_> = anchors
                .iter()
                .filter_map(|&a| {
                    if (factor - 1.0).abs() > 0.01 {
                        match_local_scaled(&self.previous, &current, a, hypothesis)
                    } else {
                        match_local(&self.previous, &current, a, hypothesis)
                    }
                })
                .collect();
            solve(guided)
        };
        let narrow = (height / 1440.0 * 15.0).ceil().clamp(6.0, 20.0) as i32;
        let wide = (height / 720.0 * 12.0).ceil().clamp(8.0, 24.0) as i32;
        let patch_result = if anchors.len() >= 16 {
            solve(local)
                // During acceleration, search around the last verified motion
                // rather than artificially limiting displacement from zero.
                .or_else(|| recover(NORMAL_TOP, Some(self.motion), narrow, 1.0))
                // A direction reversal or delayed capture can exceed the
                // normal window. The extra coarse level searches farther
                // without sacrificing final full-resolution verification.
                .or_else(|| recover(LEVELS - 1, None, wide, 1.0))
                .or_else(|| {
                    // Large instantaneous zoom changes deform the icon patches.
                    // Try two scale-normalized *proposals* and retain only a
                    // strictly verified, unambiguous current pixel fit.
                    let mut found = None;
                    for hint in [1.24, 0.80] {
                        let prediction = Registration {
                            scale: hint,
                            tx: (1.0 - hint) * width * 0.5,
                            ty: (1.0 - hint) * height * 0.5,
                            confidence: 0.0,
                        };
                        if let Some(candidate) = recover(LEVELS - 1, Some(prediction), wide, hint) {
                            if let Some((_, old)) = found {
                                if distinct(old, candidate.1, width, height) {
                                    return None;
                                }
                            } else {
                                found = Some(candidate);
                            }
                        }
                    }
                    found
                })
        } else {
            None
        };
        let (motion, registration) = if let Some(result) = patch_result {
            result
        } else {
            // During an actual game LOD transition the world centers can
            // stay exact even when texture correlation no longer does.
            // Only current-frame strict graph evidence can recover here;
            // no historical transform is ever published on its own.
            let r =
                verified_seeds(&self.world, &current, &geometry_seeds.borrow()).or_else(|| {
                    // The game can redraw directly at a substantially
                    // different scale (notably .072 -> .117 in a single
                    // wheel sample). A coarse-to-fine pixel correspondence
                    // is only a proposal: the independent current graph
                    // must prove the new camera before displaying it.
                    let texture = || {
                        let seeds: Vec<_> = zoom_recovery::propose(&self.previous, &current)
                            .into_iter()
                            .map(|motion| apply_motion(previous_registration, motion))
                            .collect();
                        verified_seeds(&self.world, &current, &seeds)
                    };
                    let geometry = || {
                        geometry_recovery::camera_geometry(
                            &self.world,
                            &current,
                            previous_registration,
                            self.game,
                        )
                    };
                    if zoom_recovery::has_landmark(&self.previous, &current) {
                        texture().or_else(geometry)
                    } else {
                        geometry().or_else(texture)
                    }
                })?;
            let factor = r.scale / previous_registration.scale;
            self.frames = GRAPH_CHECK_INTERVAL;
            (
                Registration {
                    scale: factor,
                    tx: r.tx - factor * previous_registration.tx,
                    ty: r.ty - factor * previous_registration.ty,
                    confidence: r.confidence,
                },
                r,
            )
        };
        self.frames += 1;
        if self.frames >= GRAPH_CHECK_INTERVAL && self.pending.is_none() {
            let features = validation_features(image, &current);
            let world = self.world.clone();
            let (sender, receiver) = mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("overexile-graph-check".to_owned())
                .spawn(move || {
                    let _ = sender.send(full_graph_check(&world, features, registration));
                })
                .ok()?;
            self.pending = Some(PendingGraphCheck {
                receiver,
                seed: registration,
                started: Instant::now(),
            });
            self.frames = 0;
        }
        self.scratch = Some(std::mem::replace(&mut self.previous, current));
        self.motion = motion;
        self.registration = Some(registration);
        Some(registration)
    }
}

#[cfg(test)]
mod quick_tests {
    use super::*;

    #[test]
    fn delayed_geometry_validation_is_transformed_to_the_current_frame() {
        let seed = Registration {
            scale: 0.20,
            tx: 100.0,
            ty: 50.0,
            confidence: 0.8,
        };
        let verified = Registration {
            scale: 0.201,
            tx: 99.0,
            ty: 51.0,
            confidence: 0.78,
        };
        // A later frame has zoomed by 1.2 and translated (+40,-20).
        let current = Registration {
            scale: 0.24,
            tx: 160.0,
            ty: 40.0,
            confidence: 0.8,
        };
        let corrected = propagate_graph_correction(seed, verified, current);
        assert!((corrected.scale - 0.2412).abs() < 1e-10);
        assert!((corrected.tx - 158.8).abs() < 1e-10);
        assert!((corrected.ty - 41.2).abs() < 1e-10);
        assert_eq!(corrected.confidence, 0.78);
    }

    #[test]
    fn background_graph_failure_clears_registration_and_success_is_not_blocking() {
        let r = Registration {
            scale: 0.2,
            tx: 100.0,
            ty: 80.0,
            confidence: 0.8,
        };
        let (tx, rx) = mpsc::sync_channel(1);
        let mut pending = Some(PendingGraphCheck {
            receiver: rx,
            seed: r,
            started: Instant::now(),
        });
        assert!(poll_graph_check(&mut pending, r).is_some());
        assert!(pending.is_some());
        tx.send(FullGraphResult::Contradiction).unwrap();
        assert!(poll_graph_check(&mut pending, r).is_none());
        assert!(pending.is_none());
    }
    fn synthetic_drag_frame(nodes: &[WorldNode], tx: f64, ty: f64) -> RgbImage {
        use image::Rgb;
        let mut im = RgbImage::from_pixel(1280, 720, Rgb([10, 12, 16]));
        for y in 8..28 {
            for x in 555..725 {
                im.put_pixel(x, y, Rgb([224, 190, 128]));
            }
        }
        for (top, bottom) in [(13, 29), (95, 116)] {
            for y in top..bottom {
                for x in 1118..1272 {
                    im.put_pixel(x, y, Rgb([83, 64, 41]));
                }
            }
        }
        for n in nodes {
            let (x, y) = (n.x + tx, n.y + ty);
            if !tree_area(x, y, 1280.0, 720.0, 12.0) {
                continue;
            }
            let radius = if n.id % 7 == 0 { 7.0 } else { 4.5 };
            let color = [
                80 + (n.id % 43) as u8,
                74 + (n.id % 31) as u8,
                64 + (n.id % 27) as u8,
            ];
            for yy in (y - radius).floor() as i32..=(y + radius).ceil() as i32 {
                for xx in (x - radius).floor() as i32..=(x + radius).ceil() as i32 {
                    let d = (xx as f64 - x).hypot(yy as f64 - y);
                    if d <= radius {
                        let c = if d < radius * 0.45 && (xx + yy + n.id as i32) % 3 == 0 {
                            [color[2], color[0], color[1]]
                        } else if d < radius * 0.45 {
                            [35, 31, 29]
                        } else {
                            color
                        };
                        im.put_pixel(xx as u32, yy as u32, Rgb(c));
                    }
                }
            }
        }
        im
    }

    #[test]
    fn rapid_drag_and_reverse_direction_remain_verified() {
        let mut nodes = Vec::new();
        let mut rng = 71u32;
        for row in 0..9 {
            for col in 0..16 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = 100.0 + f64::from(col) * 65.0 + f64::from(rng % 31);
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let y = 75.0 + f64::from(row) * 64.0 + f64::from(rng % 29);
                nodes.push(WorldNode {
                    id: nodes.len() as u32,
                    x,
                    y,
                    neighbors: Vec::new(),
                });
            }
        }
        let first = synthetic_drag_frame(&nodes, 0.0, 0.0);
        let r = Registration {
            scale: 1.0,
            tx: 0.0,
            ty: 0.0,
            confidence: 0.95,
        };
        let mut tracker = QuickTracker::new(&first, &nodes, r).expect("initial verified frame");
        for (tx, ty) in [
            (87.0, -36.0),
            (174.0, -63.0),
            (-2.0, 45.0),
            (-303.0, 18.0),
            (117.0, 2.0),
        ] {
            let frame = synthetic_drag_frame(&nodes, tx, ty);
            let r = tracker.track(&frame).unwrap_or_else(|| {
                panic!("rapid drag to ({tx}, {ty}) must retain a verified projection")
            });
            assert!(
                (r.scale - 1.0).abs() < 0.002 && (r.tx - tx).abs() < 1.5 && (r.ty - ty).abs() < 1.5,
                "{r:?} expected {tx} {ty}"
            );
        }
    }
    #[test]
    fn one_inconclusive_historical_check_retries_only_after_verified_current_motion() {
        let mut nodes = Vec::new();
        let mut rng = 113u32;
        for row in 0..8 {
            for col in 0..15 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = 120.0 + f64::from(col) * 67.0 + f64::from(rng % 29);
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let y = 90.0 + f64::from(row) * 68.0 + f64::from(rng % 25);
                nodes.push(WorldNode {
                    id: nodes.len() as u32,
                    x,
                    y,
                    neighbors: Vec::new(),
                });
            }
        }
        let frame = synthetic_drag_frame(&nodes, 0.0, 0.0);
        let r = Registration {
            scale: 1.0,
            tx: 0.0,
            ty: 0.0,
            confidence: 0.95,
        };
        let mut tracker = QuickTracker::new(&frame, &nodes, r).unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(FullGraphResult::Inconclusive).unwrap();
        tracker.pending = Some(PendingGraphCheck {
            receiver: rx,
            seed: r,
            started: Instant::now(),
        });
        assert!(
            tracker.track(&frame).is_some(),
            "strong current frame can support one historical inconclusive retry"
        );
        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(FullGraphResult::Inconclusive).unwrap();
        tracker.pending = Some(PendingGraphCheck {
            receiver: rx,
            seed: r,
            started: Instant::now(),
        });
        assert!(
            tracker.track(&frame).is_none(),
            "repeated full-check failure must invalidate"
        );
        assert!(tracker.current().is_none());
    }

    #[test]
    fn recycled_pyramid_is_identical_to_a_fresh_frame() {
        use image::Rgb;
        let a = RgbImage::from_fn(513, 319, |x, y| {
            Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        });
        let b = RgbImage::from_fn(513, 319, |x, y| {
            Rgb([
                ((x * 3 + y) % 256) as u8,
                ((y * 5) % 256) as u8,
                ((x + y * 7) % 256) as u8,
            ])
        });
        let mut reused = Pyramid::new(&a);
        reused.overwrite(&b);
        let fresh = Pyramid::new(&b);
        for (a, b) in reused.levels.iter().zip(&fresh.levels) {
            assert_eq!((a.width, a.height), (b.width, b.height));
            assert_eq!(a.pixels, b.pixels);
        }
    }

    #[test]
    fn abrupt_zoom_preserves_verified_geometry() {
        use image::Rgb;
        let mut nodes = Vec::new();
        let mut rng = 191u32;
        for row in 0..18 {
            for col in 0..32 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = 55.0 + f64::from(col) * 36.0 + f64::from(rng % 19);
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let y = 45.0 + f64::from(row) * 36.0 + f64::from(rng % 17);
                nodes.push(WorldNode {
                    id: nodes.len() as u32,
                    x,
                    y,
                    neighbors: Vec::new(),
                });
            }
        }
        let base = synthetic_drag_frame(&nodes, 0.0, 0.0);
        let initial = Registration {
            scale: 1.0,
            tx: 0.0,
            ty: 0.0,
            confidence: 0.95,
        };
        for (factor, tx, ty) in [
            (1.27, -135.0, -72.5),
            (0.77, 145.0, 85.0),
            (1.62, -400.0, -255.0),
        ] {
            let mut first = base.clone();
            if factor > 1.4 {
                // Model a distinctive broad piece of rendered tree art in
                // addition to tiny, near-periodic icons. At a discontinuous
                // zoom the landmark proposes scale/translation; only the
                // independent node rings can verify it.
                for y in 215..465 {
                    for x in 450..780 {
                        if first.get_pixel(x, y).0 != [10, 12, 16] {
                            continue;
                        }
                        let dx = (f64::from(x) - 615.0) / 160.0;
                        let dy = (f64::from(y) - 330.0) / 115.0;
                        let d = dx * dx + dy * dy;
                        if d < 1.0 {
                            let pattern = (dx * 7.0 + dy * 3.0).sin() * 0.3
                                + (dy * 8.0 - dx * 1.2).cos() * 0.2
                                + 0.5;
                            let v = (25.0 + (70.0 + 95.0 * pattern) * (1.0 - d).sqrt()) as u8;
                            first.put_pixel(x, y, Rgb([v, (u16::from(v) * 3 / 4) as u8, v / 2]));
                        }
                    }
                }
            }
            // Resample only the rendered tree; fixed control pixels do
            // not move with the camera.
            let frame = RgbImage::from_fn(1280, 720, |x, y| {
                if !tree_area(f64::from(x), f64::from(y), 1280.0, 720.0, 0.0) {
                    return *first.get_pixel(x, y);
                }
                let (sx, sy) = ((f64::from(x) - tx) / factor, (f64::from(y) - ty) / factor);
                if !tree_area(sx, sy, 1280.0, 720.0, 1.0) {
                    return Rgb([10, 12, 16]);
                }
                let (ix, iy) = (sx.floor() as u32, sy.floor() as u32);
                let (fx, fy) = (sx - f64::from(ix), sy - f64::from(iy));
                let mut rgb = [0u8; 3];
                for c in 0..3 {
                    let a = f64::from(first.get_pixel(ix, iy).0[c]) * (1.0 - fx)
                        + f64::from(first.get_pixel(ix + 1, iy).0[c]) * fx;
                    let b = f64::from(first.get_pixel(ix, iy + 1).0[c]) * (1.0 - fx)
                        + f64::from(first.get_pixel(ix + 1, iy + 1).0[c]) * fx;
                    rgb[c] = (a * (1.0 - fy) + b * fy).round() as u8;
                }
                Rgb(rgb)
            });
            let mut tracker = QuickTracker::new(&first, &nodes, initial).unwrap();
            let (tree, registration) = tracker.track_with_detection(&frame);
            assert!(tree);
            let r = registration
                .unwrap_or_else(|| panic!("abrupt zoom {factor} must verify current pixels"));
            assert!(
                (r.scale - factor).abs() < 0.003
                    && (r.tx - tx).abs() < 1.5
                    && (r.ty - ty).abs() < 1.5,
                "{r:?} expected {factor} {tx} {ty}"
            );
            if factor > 1.4 {
                let reverse = tracker
                    .track(&first)
                    .expect("reverse large zoom must verify");
                assert!(
                    (reverse.scale - 1.0).abs() < 0.003
                        && reverse.tx.abs() < 1.5
                        && reverse.ty.abs() < 1.5,
                    "large reverse zoom drifted: {reverse:?}"
                );
            }
        }
    }

    #[test]
    fn graph_recovery_uses_current_icons_when_patch_texture_changes() {
        use image::Rgb;
        let mut nodes = Vec::new();
        let mut rng = 771u32;
        for row in 0..18 {
            for col in 0..32 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = 55.0 + f64::from(col) * 36.0 + f64::from(rng % 19);
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let y = 45.0 + f64::from(row) * 36.0 + f64::from(rng % 17);
                nodes.push(WorldNode {
                    id: nodes.len() as u32,
                    x,
                    y,
                    neighbors: Vec::new(),
                });
            }
        }
        let first = synthetic_drag_frame(&nodes, 0.0, 0.0);
        let prior = Registration {
            scale: 1.0,
            tx: 0.0,
            ty: 0.0,
            confidence: 0.95,
        };
        let world = unique_world(&nodes);
        for (factor, tx, ty) in [
            (1.0, 0.0, 0.0),
            (1.18, -80.0, -50.0),
            (1.43, -240.0, -125.0),
            (0.70, 155.0, 90.0),
        ] {
            let mut frame = RgbImage::from_fn(1280, 720, |x, y| {
                if tree_area(f64::from(x), f64::from(y), 1280.0, 720.0, 0.0) {
                    Rgb([10, 12, 16])
                } else {
                    *first.get_pixel(x, y)
                }
            });
            // Different rendered icon size and texture at the new LOD;
            // only the public center geometry is preserved.
            for n in &nodes {
                let (x, y) = (n.x * factor + tx, n.y * factor + ty);
                if !tree_area(x, y, 1280.0, 720.0, 12.0) {
                    continue;
                }
                let radius = if n.id % 9 == 0 { 6.0 } else { 4.0 };
                for yy in (y - radius).floor() as i32..=(y + radius).ceil() as i32 {
                    for xx in (x - radius).floor() as i32..=(x + radius).ceil() as i32 {
                        let d = (xx as f64 - x).hypot(yy as f64 - y);
                        if d <= radius {
                            let rgb = if d > radius * 0.45 {
                                [90, 110, 83]
                            } else {
                                [39, 37, 52]
                            };
                            frame.put_pixel(xx as u32, yy as u32, Rgb(rgb));
                        }
                    }
                }
            }
            let current = Pyramid::new(&frame);
            if factor == 1.0 {
                let seed = Registration {
                    tx: 0.4,
                    ty: -0.6,
                    ..prior
                };
                let verified = strict_seed_geometry(&world, &current, seed)
                    .expect("current graph accepts a nearby camera despite new artwork");
                assert!(verified.tx.abs() < 1.5 && verified.ty.abs() < 1.5);
                assert!(
                    strict_seed_geometry(
                        &world,
                        &current,
                        Registration {
                            tx: 12.0,
                            ty: 10.0,
                            ..prior
                        },
                    )
                    .is_none(),
                    "incorrect camera cannot bypass independent graph validation"
                );
            }
            let r = geometry_recovery::recover_geometry(&world, &current, prior, prior)
                .unwrap_or_else(|| panic!("geometry-only recovery failed at factor {factor}"));
            assert!(
                (r.scale - factor).abs() < 0.004
                    && (r.tx - tx).abs() < 2.0
                    && (r.ty - ty).abs() < 2.0,
                "{r:?}, expected {factor} {tx} {ty}"
            );
        }
    }

    #[test]
    fn transition_sample_never_draws_stale_coordinates_but_next_frame_can_recover() {
        use image::Rgb;
        let mut nodes = Vec::new();
        let mut rng = 881u32;
        for row in 0..13 {
            for col in 0..25 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = 65.0 + f64::from(col) * 45.0 + f64::from(rng % 17);
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let y = 60.0 + f64::from(row) * 46.0 + f64::from(rng % 15);
                nodes.push(WorldNode {
                    id: nodes.len() as u32,
                    x,
                    y,
                    neighbors: Vec::new(),
                });
            }
        }
        let first = synthetic_drag_frame(&nodes, 0.0, 0.0);
        let r = Registration {
            scale: 1.0,
            tx: 0.0,
            ty: 0.0,
            confidence: 0.95,
        };
        let mut tracker = QuickTracker::new(&first, &nodes, r).unwrap();
        let empty = RgbImage::from_fn(1280, 720, |x, y| {
            if tree_area(f64::from(x), f64::from(y), 1280.0, 720.0, 0.0) {
                Rgb([10, 12, 16])
            } else {
                *first.get_pixel(x, y)
            }
        });
        let (tree, missing) = tracker.track_with_detection(&empty);
        assert!(tree && missing.is_none());
        assert!(tracker.current().is_none());
        assert!(tracker.can_retry());
        let moved = synthetic_drag_frame(&nodes, 70.0, -32.0);
        let r2 = tracker
            .track(&moved)
            .expect("verified frame after transient LOD loss");
        assert!(
            (r2.tx - 70.0).abs() < 1.5 && (r2.ty + 32.0).abs() < 1.5,
            "{r2:?}"
        );
        for _ in 0..3 {
            assert!(tracker.track(&empty).is_none());
        }
        assert!(!tracker.can_retry());
        assert!(
            tracker.track(&moved).is_none(),
            "retry budget expired; require new full acquisition"
        );
    }

    #[test]
    #[ignore = "requires private game-window-only P6 PPM recording and public graph: OVEREXILE_VISION_WHEEL_DIR, OVEREXILE_VISION_GRAPH"]
    fn replay_real_wheel_and_max_zoom_hold() {
        fn ppm(file: &std::path::Path) -> RgbImage {
            let data = std::fs::read(file).unwrap();
            let header: Vec<_> = data
                .iter()
                .enumerate()
                .filter_map(|(i, &b)| (b == b'\n').then_some(i))
                .take(3)
                .collect();
            assert_eq!(&data[..header[0]], b"P6");
            assert_eq!(&data[header[1] + 1..header[2]], b"255");
            let mut dims = std::str::from_utf8(&data[header[0] + 1..header[1]])
                .unwrap()
                .split_whitespace();
            let w = dims.next().unwrap().parse().unwrap();
            let h = dims.next().unwrap().parse().unwrap();
            RgbImage::from_raw(w, h, data[header[2] + 1..].to_vec()).unwrap()
        }
        let mut files: Vec<_> =
            std::fs::read_dir(std::env::var("OVEREXILE_VISION_WHEEL_DIR").unwrap())
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|e| e == "ppm"))
                .collect();
        files.sort();
        assert!(files.len() >= 13);
        let graph = crate::build::TreeGraph::from_json(
            &std::fs::read_to_string(std::env::var("OVEREXILE_VISION_GRAPH").unwrap()).unwrap(),
        )
        .unwrap();
        let nodes: Vec<_> = graph
            .nodes
            .values()
            .filter(|n| n.ascendancy.is_none() && n.is_playable())
            .map(|n| WorldNode {
                id: n.id,
                x: n.x,
                y: n.y,
                neighbors: n.neighbors.clone(),
            })
            .collect();
        let first = ppm(&files[0]);
        let initial = register(&first, &nodes, None).expect("initial global registration");
        let mut tracker = QuickTracker::new(&first, &nodes, initial).unwrap();
        let mut cameras = vec![initial];
        for file in &files[1..] {
            let im = ppm(file);
            let started = Instant::now();
            let r = tracker
                .track(&im)
                .unwrap_or_else(|| panic!("actual recorded wheel frame {file:?}"));
            eprintln!("{file:?}: {r:?}, {:?}", started.elapsed());
            cameras.push(r);
        }
        let last = ppm(files.last().unwrap());
        // Reproduce timer-driven validation at a stationary close view.
        // A valid sparse ring match must not be discarded due solely to
        // portrait texture creating unlabeled full-detector false peaks.
        for _ in 0..125 {
            std::thread::sleep(Duration::from_millis(8));
            assert!(
                tracker.track(&last).is_some(),
                "max-zoom stationary check lost"
            );
        }
        for idx in (files.len() - 13..files.len() - 1).rev() {
            let r = tracker
                .track(&ppm(&files[idx]))
                .expect("reverse actual recorded zoom");
            let expected = cameras[idx];
            let (w, h) = (f64::from(last.width()), f64::from(last.height()));
            let (x, y) = r.position(
                (w * 0.5 - expected.tx) / expected.scale,
                (h * 0.5 - expected.ty) / expected.scale,
            );
            assert!(
                (x - w * 0.5).hypot(y - h * 0.5) < 2.0,
                "reverse camera mismatch {r:?} vs {expected:?}"
            );
        }
    }

    #[test]
    #[ignore = "requires OVEREXILE_VISION_IMAGE, OVEREXILE_VISION_GRAPH and OVEREXILE_VISION_RECOVERY_FRAMES"]
    fn replay_real_geometry_recovery() {
        let image = image::open(std::env::var("OVEREXILE_VISION_IMAGE").unwrap())
            .unwrap()
            .into_rgb8();
        let graph = crate::build::TreeGraph::from_json(
            &std::fs::read_to_string(std::env::var("OVEREXILE_VISION_GRAPH").unwrap()).unwrap(),
        )
        .unwrap();
        let nodes: Vec<_> = graph
            .nodes
            .values()
            .filter(|n| n.ascendancy.is_none() && n.is_playable())
            .map(|n| WorldNode {
                id: n.id,
                x: n.x,
                y: n.y,
                neighbors: n.neighbors.clone(),
            })
            .collect();
        let world = unique_world(&nodes);
        let prior = register(&image, &nodes, None).expect("initial registration");
        for file in std::env::var("OVEREXILE_VISION_RECOVERY_FRAMES")
            .unwrap()
            .split(':')
        {
            let frame = image::open(file).unwrap().into_rgb8();
            assert_eq!(frame.dimensions(), image.dimensions());
            let reference = register(&frame, &nodes, None).expect("reference global registration");
            if std::env::var_os("OVEREXILE_GEOMETRY_DEBUG").is_some() {
                let pyramid = Pyramid::new(&frame);
                geometry_recovery::debug_quality(&world, &pyramid, prior, reference);
            }
            let started = Instant::now();
            let r = recover_tree_registration(&frame, &nodes, &prior);
            eprintln!("geometry recovery {file}: {r:?}, {:?}", started.elapsed());
            let r = r.expect("current geometry recovery");
            for (x, y) in [
                (0.0, 0.0),
                (f64::from(frame.width()), f64::from(frame.height())),
            ] {
                let (u, v) = r.position(
                    (x - reference.tx) / reference.scale,
                    (y - reference.ty) / reference.scale,
                );
                assert!(
                    (x - u).hypot(y - v) < 2.0,
                    "recovery vs reference {r:?} / {reference:?}"
                );
            }
        }
    }
}
