//! Node power is a sparse, colored subset of the actual planner canvas.
//! Its nearly grayscale base is not the ordinary rendered node detector.
use super::*;

struct PowerDots {
    centers: Vec<Point>,
    median_radius: f64,
}

fn marker_pixel(p: &[u8]) -> bool {
    let [r, g, b] = [i32::from(p[0]), i32::from(p[1]), i32::from(p[2])];
    let warm = r >= 65 && r - g >= 25 && r - b >= 25 && r * 5 > g * 6;
    let cool = b >= 65 && b - r >= 25 && b >= g - 25;
    // Green percentage labels are deliberately excluded. Cool cyan/blue
    // marks are used by Defence and coexist with warm DPS in Both.
    warm || cool
}

fn power_dots(image: &RgbImage) -> Option<PowerDots> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    if w < 320 || h < 220 || w > 4096 || h > 4096 {
        return None;
    }
    let mut mask: Vec<bool> = image.as_raw().chunks_exact(3).map(marker_pixel).collect();
    let max_side = ((h as f64 * 0.035).round() as usize).clamp(8, 64);
    let mut centers = Vec::new();
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for index in 0..mask.len() {
        if !mask[index] {
            continue;
        }
        mask[index] = false;
        stack.push(index);
        let (mut count, mut sx, mut sy) = (0usize, 0u64, 0u64);
        let (mut left, mut right, mut top, mut bottom) = (w, 0usize, h, 0usize);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            count += 1;
            sx += x as u64;
            sy += y as u64;
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = yy * w + xx;
                    if mask[j] {
                        mask[j] = false;
                        stack.push(j);
                    }
                }
            }
        }
        let bw = right - left + 1;
        let bh = bottom - top + 1;
        // Compact, saturated node marks, not text, lines, or a large
        // incidental colored illustration.
        if count >= 2
            && bw <= max_side
            && bh <= max_side
            && bw.max(bh) <= 2 * bw.min(bh)
            && count * 100 >= bw * bh * 55
            && left > 0
            && top > 0
            && right < w - 1
            && bottom < h - 1
        {
            centers.push(Point {
                x: sx as f64 / count as f64,
                y: sy as f64 / count as f64,
            });
            sizes.push((count as f64 / std::f64::consts::PI).sqrt());
            if centers.len() > 6000 {
                return None;
            }
        }
    }
    if centers.len() < 12 {
        return None;
    }
    sizes.sort_unstable_by(f64::total_cmp);
    Some(PowerDots {
        centers,
        median_radius: sizes[sizes.len() / 2],
    })
}

/// Estimate a typical world spacing without constructing the triangle
/// index. The prior-registration path remains cheap.
fn world_spacing(world: &[Point]) -> Option<f64> {
    let mut values = Vec::new();
    let stride = world.len().div_ceil(200).max(1);
    for &p in world.iter().step_by(stride) {
        let d = world
            .iter()
            .map(|&q| p.distance2(q))
            .filter(|&d| d > 0.0001 && d.is_finite())
            .min_by(f64::total_cmp)?;
        values.push(d.sqrt());
    }
    if values.is_empty() {
        return None;
    }
    values.sort_unstable_by(f64::total_cmp);
    Some(values[values.len() / 2])
}

fn hypotheses(
    world: &[Point],
    dots: &PowerDots,
    spacing: f64,
    width: f64,
    height: f64,
) -> Option<Vec<Registration>> {
    // Colored dots omit most nodes. Use a wider neighborhood on the dense
    // public graph, while keeping the observed sparse constellation small.
    let world_vectors = nearest_world_vectors::<24>(world, (spacing * 0.23).max(0.001));
    let observed_vectors = nearest_vectors::<10>(&dots.centers, 2.0);
    let unit = (height / 720.0).clamp(0.75, 1.5);
    let bucket = 10.0 * unit;
    let min_scale = (dots.median_radius * 1.25).max(2.7) / spacing;
    // A broad size bound excludes impossible zoom factors but does not
    // require the site's exact mark size or CSS scale.
    let max_scale = (dots.median_radius * 32.0 / spacing).min(width.max(height) / (spacing * 2.0));
    let stride = dots.centers.len().div_ceil(450).max(1);
    triangle_hypotheses(
        world,
        &world_vectors,
        &dots.centers,
        &observed_vectors,
        TriangleSearch {
            scale: min_scale..=max_scale,
            bucket,
            stride,
            max_matches: 650,
            ratio_tolerance: 0.14,
            fit_tolerance: 0.065,
            peaks: 140,
        },
    )
}

#[derive(Clone, Copy)]
struct SparseVerified {
    registration: Registration,
    precision: f64,
    count: usize,
    score: f64,
}

fn verify_sparse(
    world: &[Point],
    grid: &PixelGrid<'_>,
    spacing: f64,
    mut r: Registration,
    width: f64,
    height: f64,
    prior: bool,
) -> Option<SparseVerified> {
    if !r.scale.is_finite() || r.scale <= 0.0 || !r.tx.is_finite() || !r.ty.is_finite() {
        return None;
    }
    let unit = (height / 720.0).clamp(0.75, 1.5);
    let minimum = if prior { 12 } else { 18 };
    if r.scale * spacing < 2.7 {
        return None;
    }
    // Bound tolerance by projected node spacing so an incorrect projection
    // cannot simply match a nearby but different dense node.
    let final_gate = (spacing * r.scale * 0.17).clamp(0.80, 1.6 * unit);
    for gate in [
        (5.0 * unit).max(final_gate * 2.0),
        (3.2 * unit).max(final_gate * 1.5),
        (2.0 * unit).max(final_gate * 1.2),
        final_gate,
    ] {
        let m = match_points(world, grid, r, width, height, gate, false);
        if m.count < minimum {
            return None;
        }
        let next = m.fit.solve()?;
        if (next.scale / r.scale - 1.0).abs() > 0.06 {
            return None;
        }
        r = next;
    }
    let final_gate = (spacing * r.scale * 0.17).clamp(0.80, 1.6 * unit);
    let m = match_points(world, grid, r, width, height, final_gate, false);
    let precision = m.count as f64 / grid.points.len().max(1) as f64;
    if m.count < minimum
        || precision < if prior { 0.78 } else { 0.62 }
        || m.cells < 4
        || m.span_x < width * 0.14
        || m.span_y < height * 0.14
    {
        return None;
    }
    // Unlike ordinary canvas registration, the sparse dot map is not
    // expected to contain every public node. Precision is the relevant
    // measure, supported by independent one-to-one geometric matches.
    r.confidence = (0.78 * precision + 0.22 * (1.0 - m.error / final_gate)).clamp(0.0, 1.0);
    Some(SparseVerified {
        registration: r,
        precision,
        count: m.count,
        score: m.count as f64 * (0.5 + 0.5 * precision),
    })
}

fn power_distinct(a: Registration, b: Registration, width: f64, height: f64) -> bool {
    let gate = 2.0 * (height / 720.0).clamp(0.75, 1.5);
    let delta = |x: f64, y: f64| {
        let (u, v) = b.position((x - a.tx) / a.scale, (y - a.ty) / a.scale);
        (x - u).hypot(y - v)
    };
    delta(0.0, 0.0) > gate || delta(width, height) > gate
}

/// Register the actual site's sparse Node power dots. Use a verified
/// ordinary/power canvas projection as a fast prior if available. The
/// ordinary planner and native game registration paths remain unchanged.
/// Warm DPS and cool Defence dots can coexist. Green percentage labels,
/// thin colored glyphs and neutral rings are not treated as nodes;
/// too few, ambiguous, or poorly aligned colored dots return None.
pub fn register_power_image(
    image: &RgbImage,
    nodes: &[WorldNode],
    previous: Option<&Registration>,
) -> Option<Registration> {
    if nodes.len() < 18 || nodes.len() > 20_000 {
        return None;
    }
    let dots = power_dots(image)?;
    let world = unique_world(nodes);
    let spacing = world_spacing(&world)?;
    let (width, height) = (image.width() as f64, image.height() as f64);
    let grid = PixelGrid::new(
        &dots.centers,
        image.width() as usize,
        image.height() as usize,
    );
    if let Some(old) = previous {
        if let Some(v) = verify_sparse(&world, &grid, spacing, *old, width, height, true) {
            if v.precision >= 0.84
                && v.count >= 12
                && !power_distinct(*old, v.registration, width, height)
            {
                return Some(v.registration);
            }
        }
    }
    let candidates = hypotheses(&world, &dots, spacing, width, height)?;
    let mut verified: Vec<SparseVerified> = Vec::new();
    for candidate in candidates {
        if let Some(v) = verify_sparse(&world, &grid, spacing, candidate, width, height, false) {
            if let Some(existing) = verified
                .iter_mut()
                .find(|e| !power_distinct(e.registration, v.registration, width, height))
            {
                if v.score > existing.score {
                    *existing = v;
                }
            } else {
                verified.push(v);
            }
        }
    }
    verified.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let best = *verified.first()?;
    if verified
        .get(1)
        .is_some_and(|v| v.score >= 0.85 * best.score)
    {
        return None;
    }
    Some(best.registration)
}
