//! Propose discontinuous camera zooms from low-resolution rendered pixels.
//! Every proposal remains untrusted until the public graph independently
//! verifies the individual current-frame icon locations.
use super::*;

#[derive(Clone, Copy)]
struct Sample {
    x: i32,
    y: i32,
    value: u8,
}

fn samples(gray: &Gray, spacing: usize) -> Vec<Sample> {
    let (w, h) = (gray.width, gray.height);
    let mut result = Vec::new();
    for y in (2..h.saturating_sub(2)).step_by(spacing.max(1)) {
        for x in (2..w.saturating_sub(2)).step_by(spacing.max(1)) {
            if gray
                .surface
                .contains(x as f64, y as f64, w as f64, h as f64, 1.0)
            {
                result.push(Sample {
                    x: x as i32,
                    y: y as i32,
                    value: gray.pixels[y * w + x],
                });
            }
        }
    }
    result
}

fn mask(gray: &Gray) -> Vec<bool> {
    (0..gray.height)
        .flat_map(|y| {
            (0..gray.width).map(move |x| {
                gray.surface.contains(
                    x as f64,
                    y as f64,
                    gray.width as f64,
                    gray.height as f64,
                    1.0,
                )
            })
        })
        .collect()
}

#[derive(Default)]
struct Correlation {
    count: i64,
    x: i64,
    y: i64,
    xx: i64,
    xy: i64,
    yy: i64,
}

impl Correlation {
    #[inline]
    fn add(&mut self, a: u8, b: u8) {
        let (a, b) = (i64::from(a), i64::from(b));
        self.count += 1;
        self.x += a;
        self.y += b;
        self.xx += a * a;
        self.xy += a * b;
        self.yy += b * b;
    }

    fn score(&self, total: usize) -> f64 {
        let n = self.count;
        if n < 32 || n * 100 < total as i64 * 55 {
            return -1.0;
        }
        let (vx, vy) = (n * self.xx - self.x * self.x, n * self.yy - self.y * self.y);
        let cov = n * self.xy - self.x * self.y;
        if vx < 3 * n * n || vy < 3 * n * n || cov <= 0 {
            return -1.0;
        }
        (cov as f64 / (vx as f64 * vy as f64).sqrt()) * (0.95 + 0.05 * n as f64 / total as f64)
    }
}

/// Map the more detailed screenshot into the wider one. At the coarsest
/// pyramid level, test a bounded set of translations and zoom factors.
/// Always use the overlap of the two game canvas masks, not fixed HUDs.
fn coarse(source: &Gray, target: &Gray) -> Option<Registration> {
    let (w, h) = (source.width, source.height);
    if w < 20 || h < 14 || (w, h) != (target.width, target.height) {
        return None;
    }
    let sample = samples(source, (w * 3 / 80).max(2));
    let visible = mask(target);
    let (cx, cy) = (w as f64 * 0.5, h as f64 * 0.5);
    let center_step = (w / 40).max(1);
    let (wi, hi) = (w as i32, h as i32);
    let mut best = Registration {
        scale: 0.0,
        tx: 0.0,
        ty: 0.0,
        confidence: 0.0,
    };
    for bin in 0..=20 {
        let a = 0.26 + f64::from(bin) * 0.035;
        let offsets: Vec<_> = sample
            .iter()
            .map(|p| {
                (
                    ((f64::from(p.x) - cx) * a).round() as i32,
                    ((f64::from(p.y) - cy) * a).round() as i32,
                    p.value,
                )
            })
            .collect();
        // Leave a small margin for camera movement and offscreen pixels.
        let min_x = (cx * a - w as f64 * 0.12).floor().max(0.0) as i32;
        let max_x = (w as f64 - cx * a + w as f64 * 0.12)
            .ceil()
            .min((w - 1) as f64) as i32;
        let min_y = (cy * a - h as f64 * 0.12).floor().max(0.0) as i32;
        let max_y = (h as f64 - cy * a + h as f64 * 0.12)
            .ceil()
            .min((h - 1) as f64) as i32;
        for y in (min_y..=max_y).step_by(center_step) {
            for x in (min_x..=max_x).step_by(center_step) {
                let mut stats = Correlation::default();
                for &(dx, dy, value) in &offsets {
                    let (u, v) = (x + dx, y + dy);
                    if u < 0 || u >= wi || v < 0 || v >= hi {
                        continue;
                    }
                    let i = v as usize * w + u as usize;
                    if visible[i] {
                        stats.add(value, target.pixels[i]);
                    }
                }
                let score = stats.score(sample.len());
                if score > best.confidence {
                    best = Registration {
                        scale: a,
                        tx: f64::from(x) - a * cx,
                        ty: f64::from(y) - a * cy,
                        confidence: score,
                    };
                }
            }
        }
    }
    (best.confidence >= 0.60).then_some(best)
}

/// Fractional-pixel sampling avoids a flat nearest-neighbor objective
/// while refining the scale/translation jointly at successively finer
/// image pyramid levels.
fn refine_score(
    sample: &[Sample],
    target: &Gray,
    visible: &[bool],
    a: f64,
    tx: f64,
    ty: f64,
) -> f64 {
    let (w, h) = (target.width, target.height);
    let mut stats = Correlation::default();
    for s in sample {
        let x = f64::from(s.x) * a + tx;
        let y = f64::from(s.y) * a + ty;
        if x < 1.0 || y < 1.0 || x >= w as f64 - 2.0 || y >= h as f64 - 2.0 {
            continue;
        }
        let (ix, iy) = (x as usize, y as usize);
        let index = iy * w + ix;
        if !visible[index] || !visible[index + w + 1] {
            continue;
        }
        let (fx, fy) = (x - ix as f64, y - iy as f64);
        let top =
            f64::from(target.pixels[index]) * (1.0 - fx) + f64::from(target.pixels[index + 1]) * fx;
        let bottom = f64::from(target.pixels[index + w]) * (1.0 - fx)
            + f64::from(target.pixels[index + w + 1]) * fx;
        stats.add(s.value, (top * (1.0 - fy) + bottom * fy).round() as u8);
    }
    stats.score(sample.len())
}

fn refine(source: &Pyramid, target: &Pyramid, coarse: Registration) -> Option<Registration> {
    // Convert from the coarsest level to physical image pixel centers.
    let step = (1usize << (LEVELS - 1)) as f64;
    let offset = (step - 1.0) * 0.5;
    let mut best = Registration {
        scale: coarse.scale,
        tx: coarse.tx * step + offset * (1.0 - coarse.scale),
        ty: coarse.ty * step + offset * (1.0 - coarse.scale),
        confidence: coarse.confidence,
    };
    let (w, h) = source.dimensions();
    for (level, scale_step, center_step) in [
        (3, 0.0175, 1.5),
        (2, 0.006, 1.2),
        (1, 0.0025, 1.0),
        (1, 0.001, 0.5),
    ] {
        let src = &source.levels[level];
        let dst = &target.levels[level];
        let sample = samples(src, (src.width / 40).max(2));
        let visible = mask(dst);
        let step = (1usize << level) as f64;
        let offset = (step - 1.0) * 0.5;
        let seed = best;
        best.confidence = -1.0;
        // At the coarsest resolution a two-pixel center quantization can
        // favor a neighboring scale bin. Search a wider band at the first
        // refined level before committing to the fine local steps.
        let scale_range = if level == 3 { 4 } else { 2 };
        for ds in -scale_range..=scale_range {
            let delta = f64::from(ds) * scale_step;
            let a = seed.scale + delta;
            if !(0.23..=0.995).contains(&a) {
                continue;
            }
            for dy in -2..=2 {
                let ty = seed.ty - delta * h as f64 * 0.5 + f64::from(dy) * center_step * step;
                for dx in -2..=2 {
                    let tx = seed.tx - delta * w as f64 * 0.5 + f64::from(dx) * center_step * step;
                    let score = refine_score(
                        &sample,
                        dst,
                        &visible,
                        a,
                        (tx - offset * (1.0 - a)) / step,
                        (ty - offset * (1.0 - a)) / step,
                    );
                    if score > best.confidence {
                        best = Registration {
                            scale: a,
                            tx,
                            ty,
                            confidence: score,
                        };
                    }
                }
            }
        }
        if best.confidence < 0.50 {
            return None;
        }
    }
    (best.confidence >= 0.63).then_some(best)
}

/// Both zoom directions are possible. Return relative motion hypotheses,
/// preserving the independent pixel/graph ambiguity check in the caller.
pub(super) fn propose(previous: &Pyramid, current: &Pyramid) -> Vec<Registration> {
    let mut result = Vec::new();
    for (source, target, invert) in [(current, previous, true), (previous, current, false)] {
        let Some(seed) = coarse(&source.levels[LEVELS - 1], &target.levels[LEVELS - 1]) else {
            continue;
        };
        let Some(r) = refine(source, target, seed) else {
            continue;
        };
        result.push(if invert {
            Registration {
                scale: 1.0 / r.scale,
                tx: -r.tx / r.scale,
                ty: -r.ty / r.scale,
                confidence: r.confidence,
            }
        } else {
            r
        });
    }
    result.sort_unstable_by(|a, b| b.confidence.total_cmp(&a.confidence));
    result
}

/// Large rendered landmarks (class portraits, etc.) make coarse texture
/// correlation especially useful. A dark canvas of tiny LOD-changing
/// icons instead favors the graph-vote proposal. This only orders two
/// independently checked fallbacks; it cannot authorize registration.
pub(super) fn has_landmark(previous: &Pyramid, current: &Pyramid) -> bool {
    [previous, current].into_iter().any(|p| {
        let gray = &p.levels[LEVELS - 1];
        let mut visible = 0usize;
        let mut bright = 0usize;
        for y in 0..gray.height {
            for x in 0..gray.width {
                if gray.surface.contains(
                    x as f64,
                    y as f64,
                    gray.width as f64,
                    gray.height as f64,
                    1.0,
                ) {
                    visible += 1;
                    bright += usize::from(gray.pixels[y * gray.width + x] >= 70);
                }
            }
        }
        visible > 0 && bright * 100 >= visible * 2
    })
}
