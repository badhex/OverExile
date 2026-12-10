//! Fast current-frame geometry recovery when the game redraws node artwork
//! during a camera/LOD transition. This uses only current rendered pixels
//! plus public world coordinates, never a stale image projection.
use super::*;

pub(super) fn typical_spacing(world: &[Point]) -> Option<f64> {
    let stride = world.len().div_ceil(140).max(1);
    let mut d = Vec::new();
    for &p in world.iter().step_by(stride) {
        let nearest = world
            .iter()
            .map(|&q| p.distance2(q))
            .filter(|&x| x > 0.0001 && x.is_finite())
            .min_by(f64::total_cmp)?;
        d.push(nearest.sqrt());
    }
    if d.is_empty() {
        return None;
    }
    d.sort_unstable_by(f64::total_cmp);
    Some(d[d.len() / 2])
}

struct Ring {
    radius: i32,
    pad: i32,
    inner: [isize; 8],
    outer: [isize; 8],
}

/// A bounded foreground-only ring detector. Unlike global registration it
/// need not search large artwork radii or every dark background pixel.
fn centers(gray: &Gray, spacing: f64, dense: bool) -> Vec<Point> {
    let threshold = if dense { 4096 } else { 5120 };
    let (w, h) = (gray.width, gray.height);
    let expected = (spacing * 0.20).clamp(1.3, 18.0);
    let radii: Vec<_> = [1, 2, 3, 4, 5, 7, 10, 14, 20, 28]
        .into_iter()
        .filter(|&r| f64::from(r) >= expected * 0.38 && f64::from(r) <= expected * 2.9)
        .collect();
    let kernels: Vec<_> = radii
        .into_iter()
        .map(|radius| {
            let r = f64::from(radius);
            let out = r + (r * 0.30).max(1.5);
            let linear = |(x, y): (i32, i32)| y as isize * w as isize + x as isize;
            Ring {
                radius,
                pad: out.ceil() as i32,
                inner: offsets(r).map(linear),
                outer: offsets(out).map(linear),
            }
        })
        .collect();
    let mut scores = vec![0u16; w * h];
    let mut sizes = vec![0u8; w * h];
    if w < 8 || h < 8 {
        return Vec::new();
    }
    let (left, right) = gray.surface.bounds(w as f64);
    let first_x = (left.ceil() as usize + 3).min(w);
    let last_x = (right.floor() as usize).saturating_sub(3).min(w - 3);
    for y in 3..h - 3 {
        for x in first_x..last_x {
            let i = y * w + x;
            let pixels = &gray.pixels;
            // The surrounding passive canvas is almost entirely dark. A
            // candidate needs foreground in its immediate neighborhood.
            if pixels[i]
                .max(pixels[i - 1])
                .max(pixels[i + 1])
                .max(pixels[i - w])
                .max(pixels[i + w])
                .max(pixels[i - 2])
                .max(pixels[i + 2])
                .max(pixels[i - 2 * w])
                .max(pixels[i + 2 * w])
                <= 20
            {
                continue;
            }
            let mut best = 0i32;
            let mut size = 0;
            for ring in &kernels {
                if !gray.supports(x as i32, y as i32, ring.pad) {
                    break;
                }
                let numerator = if ring.radius == 1 {
                    // Small, anti-aliased nodes at a far zoom may not have
                    // a complete sampled rim. Use disk/perimeter contrast.
                    let mut a = 0i32;
                    let mut b = 0i32;
                    for dy in -2isize..=2 {
                        for dx in -2isize..=2 {
                            let v = i32::from(pixels[(i as isize + dy * w as isize + dx) as usize]);
                            if dx.abs() <= 1 && dy.abs() <= 1 {
                                a += v;
                            } else {
                                b += v;
                            }
                        }
                    }
                    ((a * 16 - b * 9) * 4).max(0).min(46080)
                } else {
                    let mut good = 0i32;
                    let mut sum = 0i32;
                    for (&a, &b) in ring.inner.iter().zip(&ring.outer) {
                        let delta = i32::from(pixels[(i as isize + a) as usize])
                            - i32::from(pixels[(i as isize + b) as usize]);
                        if delta > 6 {
                            good += 1;
                            sum += delta.min(90);
                        }
                    }
                    if good < if ring.radius >= 10 { 6 } else { 5 } {
                        0
                    } else {
                        sum * good * good
                    }
                };
                if numerator > best {
                    best = numerator;
                    size = ring.radius;
                }
            }
            if best >= threshold {
                scores[i] = best as u16;
                sizes[i] = size as u8;
            }
        }
    }
    let mut peaks = Vec::new();
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            if u32::from(scores[i]) >= threshold as u32
                && gray
                    .surface
                    .contains(x as f64, y as f64, w as f64, h as f64, 3.0)
                && [i - 1, i + 1, i - w, i + w]
                    .into_iter()
                    .all(|j| scores[j] <= scores[i])
            {
                peaks.push(i);
            }
        }
    }
    peaks.sort_unstable_by(|&a, &b| scores[b].cmp(&scores[a]).then(a.cmp(&b)));
    let mut excluded = vec![false; w * h];
    let mut points = Vec::new();
    let min_sep = if dense {
        (spacing * 0.26).round().clamp(2.0, 3.0) as usize
    } else if spacing >= 8.0 {
        4
    } else {
        (spacing * 0.40).round().clamp(2.0, 4.0) as usize
    };
    for i in peaks {
        if excluded[i] {
            continue;
        }
        let (x, y) = (i % w, i / w);
        let radius = ((f64::from(sizes[i]) * 0.9).round() as usize).max(min_sep);
        let mut sx = 0.0;
        let mut sy = 0.0;
        let mut weight = 0.0;
        for yy in y - 1..=y + 1 {
            for xx in x - 1..=x + 1 {
                let s = f64::from(scores[yy * w + xx]);
                if s >= 0.65 * f64::from(scores[i]) {
                    sx += xx as f64 * s;
                    sy += yy as f64 * s;
                    weight += s;
                }
            }
        }
        points.push(Point {
            x: sx / weight,
            y: sy / weight,
        });
        for yy in y.saturating_sub(radius)..=(y + radius).min(h - 1) {
            excluded[yy * w + x.saturating_sub(radius)..=yy * w + (x + radius).min(w - 1)]
                .fill(true);
        }
        if points.len() >= 2600 {
            break;
        }
    }
    points
}

fn strong(
    world: &[Point],
    grid: &PixelGrid<'_>,
    seed: Registration,
    w: f64,
    h: f64,
) -> Option<Verified> {
    let v = verify(world, grid, seed, w, h)?;
    // The quick geometry path has no previous-image correspondence.
    // Require at least the existing strict local-registration evidence.
    (v.recall >= 0.60 && v.precision >= 0.36 && v.count >= 30).then_some(v)
}

fn wide_local(
    world: &[Point],
    grid: &PixelGrid<'_>,
    prior: Registration,
    prediction: Registration,
    w: f64,
    h: f64,
) -> Option<Registration> {
    let (cx, cy) = (w * 0.5, h * 0.5);
    let nearby: Vec<_> = world
        .iter()
        .filter_map(|p| {
            let (x, y) = prior.position(p.x, p.y);
            (x > -w * 0.45 && x < w * 1.45 && y > -h * 0.45 && y < h * 1.45).then_some(Point {
                x: x - cx,
                y: y - cy,
            })
        })
        .collect();
    let stride = nearby.len().div_ceil(300).max(1);
    let observed_stride = grid.points.len().div_ceil(1500).max(1);
    let (shift_x, shift_y) = (w * 0.42, h * 0.42);
    let step = 9.0 * (h / 720.0).clamp(0.75, 1.5);
    let nx = (2.0 * shift_x / step).ceil() as usize + 1;
    let ny = (2.0 * shift_y / step).ceil() as usize + 1;
    let mut votes = vec![0u16; nx * ny];
    let mut seeds = vec![prediction, prior];
    let mut factors: Vec<_> = (-18..=18).map(|i| (f64::from(i) * 0.035).exp()).collect();
    let predicted = prediction.scale / prior.scale;
    if (0.52..=1.90).contains(&predicted) {
        factors.push(predicted);
    }
    for factor in factors {
        votes.fill(0);
        for p in nearby.iter().step_by(stride) {
            let (x, y) = (cx + p.x * factor, cy + p.y * factor);
            for q in grid.points.iter().step_by(observed_stride) {
                let dy = q.y - y + shift_y;
                if dy < 0.0 || dy >= 2.0 * shift_y {
                    continue;
                }
                let dx = q.x - x + shift_x;
                if dx < 0.0 || dx >= 2.0 * shift_x {
                    continue;
                }
                let i = (dy / step) as usize * nx + (dx / step) as usize;
                votes[i] = votes[i].saturating_add(1);
            }
        }
        let mut best = [(0u32, 0usize, 0usize); 3];
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let i = y * nx + x;
                let score = u32::from(votes[i])
                    + u32::from(votes[i + 1])
                    + u32::from(votes[i + nx])
                    + u32::from(votes[i + nx + 1]);
                if score <= best[2].0 {
                    continue;
                }
                if let Some(old) = best
                    .iter_mut()
                    .find(|p| p.0 > 0 && p.1.abs_diff(x) <= 2 && p.2.abs_diff(y) <= 2)
                {
                    if score > old.0 {
                        *old = (score, x, y);
                    }
                } else {
                    best[2] = (score, x, y);
                }
                best.sort_unstable_by_key(|p| std::cmp::Reverse(p.0));
            }
        }
        for (score, x, y) in best {
            if score < 6 {
                continue;
            }
            seeds.push(Registration {
                scale: prior.scale * factor,
                tx: cx + (prior.tx - cx) * factor + (x + 1) as f64 * step - shift_x,
                ty: cy + (prior.ty - cy) * factor + (y + 1) as f64 * step - shift_y,
                confidence: 0.0,
            });
        }
    }
    // Rank rough seeds on actual one-to-one geometry, not vote density
    // (which otherwise favors an incorrectly tiny scale).
    let unit = (h / 720.0).clamp(0.75, 1.5);
    let mut ranked = Vec::new();
    for seed in seeds {
        let rough = match_points(world, grid, seed, w, h, 8.0 * unit, true);
        if rough.count < 20 {
            continue;
        }
        let Some(r) = rough.fit.solve() else {
            continue;
        };
        if (r.scale / seed.scale - 1.0).abs() > 0.075 {
            continue;
        }
        let m = match_points(world, grid, r, w, h, 4.0 * unit, true);
        let recall = m.count as f64 / m.expected.max(1) as f64;
        let precision = m.count as f64 / grid.points.len().max(1) as f64;
        if recall >= 0.30 && precision >= 0.16 {
            ranked.push((m.count as f64 * (0.5 + 0.5 * recall), r));
        }
    }
    ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    #[cfg(test)]
    if std::env::var_os("OVEREXILE_GEOMETRY_DEBUG").is_some() {
        eprintln!(
            "wide ranked {:?}",
            ranked.iter().take(8).collect::<Vec<_>>()
        );
    }
    let mut selected = Vec::new();
    for (_, r) in ranked {
        if selected.iter().all(|old| distinct(*old, r, w, h)) {
            selected.push(r);
        }
        if selected.len() >= 24 {
            break;
        }
    }
    let mut verified: Vec<Verified> = Vec::new();
    for seed in selected {
        if let Some(v) = strong(world, grid, seed, w, h) {
            if let Some(old) = verified
                .iter_mut()
                .find(|e| !distinct(e.registration, v.registration, w, h))
            {
                if v.score > old.score {
                    *old = v;
                }
            } else {
                verified.push(v);
            }
        }
    }
    verified.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    #[cfg(test)]
    if std::env::var_os("OVEREXILE_GEOMETRY_DEBUG").is_some() {
        eprintln!(
            "wide verified {:?}",
            verified
                .iter()
                .take(4)
                .map(|v| (v.registration, v.recall, v.precision, v.score))
                .collect::<Vec<_>>()
        );
    }
    let best = *verified.first()?;
    if verified
        .get(1)
        .is_some_and(|v| v.score >= best.score * 0.87)
    {
        return None;
    }
    Some(best.registration)
}

pub(super) fn recover_geometry(
    world: &[Point],
    current: &Pyramid,
    prior: Registration,
    prediction: Registration,
) -> Option<Registration> {
    let (fw, fh) = current.dimensions();
    let level = usize::from(fw > 1900 || fh > 1100);
    let gray = &current.levels[level];
    let step = (1u32 << level) as f64;
    let offset = (step - 1.0) * 0.5;
    let to_work = |r: Registration| Registration {
        scale: r.scale / step,
        tx: (r.tx - offset) / step,
        ty: (r.ty - offset) / step,
        confidence: r.confidence,
    };
    let to_screen = |r: Registration| Registration {
        scale: r.scale * step,
        tx: r.tx * step + offset,
        ty: r.ty * step + offset,
        confidence: r.confidence,
    };
    let prior = to_work(prior);
    let prediction = to_work(prediction);
    let spacing = typical_spacing(world)? * prior.scale;
    let (w, h) = (gray.width as f64, gray.height as f64);
    let attempt = |density: f64, dense: bool, allow_wide: bool| -> Option<Registration> {
        let points = centers(gray, spacing * density, dense);
        if points.len() < 30 {
            return None;
        }
        let grid = PixelGrid::new(&points, gray.width, gray.height).with_surface(gray.surface);
        let mut direct: Vec<Verified> = Vec::new();
        for seed in [prediction, prior] {
            if let Some(v) = strong(world, &grid, seed, w, h) {
                if !distinct(seed, v.registration, w, h) {
                    direct.push(v);
                }
            }
        }
        direct.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
        let result = if let Some(best) = direct.first() {
            if direct.get(1).is_some_and(|v| {
                distinct(v.registration, best.registration, w, h) && v.score >= best.score * 0.87
            }) {
                return None;
            }
            Some(best.registration)
        } else {
            // First search the ordinary local zoom range, then the wider
            // bounded camera neighborhood for a large discontinuity. Only
            // the normal detector permits this broad search; the dense
            // retry serves a nearby camera and does not double its cost.
            local_registration_in(world, &grid, prior, w, h, true).or_else(|| {
                allow_wide
                    .then(|| wide_local(world, &grid, prior, prediction, w, h))
                    .flatten()
            })
        }?;
        graph_check(world, current, to_screen(result))
    };
    attempt(1.0, false, true).or_else(|| attempt(0.78, true, false))
}

/// A fast drag can skip several hundred pixels between captures. Wheel
/// steps can also redraw the small-node artwork at a game-specific scale.
/// Vote on translations at the previous scale and the observed wheel step.
/// Every accepted result still requires strict one-to-one current rings.
pub(super) fn camera_geometry(
    world: &[Point],
    current: &Pyramid,
    prior: Registration,
    game: Game,
) -> Option<Registration> {
    let normalized = prior.scale / (current.dimensions().1 as f64 / 720.0);
    let (close_range, step) = match game {
        Game::Poe1 => (0.139..=0.149, 2.0),
        Game::Poe2 => (0.112..=0.122, 1.625),
    };
    let zoom = if (0.068..=0.076).contains(&normalized) {
        Some(step)
    } else if close_range.contains(&normalized) {
        Some(1.0 / step)
    } else {
        None
    };
    let spacing = typical_spacing(world)?;
    let factors = match game {
        Game::Poe1 => [Some(1.0), zoom],
        Game::Poe2 => [zoom, Some(1.0)],
    };
    factors
        .into_iter()
        .flatten()
        .find_map(|factor| translated_geometry(world, current, prior, spacing, factor))
}

fn translated_geometry(
    world: &[Point],
    current: &Pyramid,
    prior: Registration,
    spacing: f64,
    factor: f64,
) -> Option<Registration> {
    let (fw, fh) = current.dimensions();
    let level = usize::from(fw > 1900 || fh > 1100);
    let gray = &current.levels[level];
    let step = (1u32 << level) as f64;
    let offset = (step - 1.0) * 0.5;
    let old = Registration {
        scale: prior.scale / step,
        tx: (prior.tx - offset) / step,
        ty: (prior.ty - offset) / step,
        confidence: prior.confidence,
    };
    let (w, h) = (gray.width as f64, gray.height as f64);
    let unit = (h / 720.0).clamp(0.75, 1.5);
    let pitch = spacing * old.scale * factor;
    let mut points = centers(gray, pitch, false);
    if factor == 1.0 && points.len() < 30 {
        // A wide drag can leave mainly small passives in view. Use the
        // same denser center search as background camera recovery.
        points = centers(gray, pitch * 0.78, true);
    }
    if points.len() < 30 {
        return None;
    }
    let grid = PixelGrid::new(&points, gray.width, gray.height).with_surface(gray.surface);
    let (cx, cy) = (w * 0.5, h * 0.5);
    let nearby: Vec<_> = world
        .iter()
        .filter_map(|p| {
            let (x, y) = old.position(p.x, p.y);
            (x > -w * 0.5 && x < w * 1.5 && y > -h * 0.5 && y < h * 1.5).then_some(Point {
                x: x - cx,
                y: y - cy,
            })
        })
        .collect();
    let stride = nearby.len().div_ceil(360).max(1);
    let observed_stride = points.len().div_ceil(1700).max(1);
    let shift = if factor == 1.0 {
        0.40
    } else {
        (1.0 - factor).abs() * 0.5 + 0.10
    };
    let shift_x = w * shift;
    let shift_y = h * shift;
    let bin = 6.0 * unit;
    let nx = (2.0 * shift_x / bin).ceil() as usize + 1;
    let ny = (2.0 * shift_y / bin).ceil() as usize + 1;
    let mut votes = vec![0u16; nx * ny];
    for p in nearby.iter().step_by(stride) {
        let (x, y) = (cx + p.x * factor, cy + p.y * factor);
        for q in points.iter().step_by(observed_stride) {
            let dy = q.y - y + shift_y;
            if dy < 0.0 || dy >= 2.0 * shift_y {
                continue;
            }
            let dx = q.x - x + shift_x;
            if dx < 0.0 || dx >= 2.0 * shift_x {
                continue;
            }
            let i = (dy / bin) as usize * nx + (dx / bin) as usize;
            votes[i] = votes[i].saturating_add(1);
        }
    }
    let mut peaks = Vec::new();
    for y in 0..ny - 1 {
        for x in 0..nx - 1 {
            let i = y * nx + x;
            let score = u32::from(votes[i])
                + u32::from(votes[i + 1])
                + u32::from(votes[i + nx])
                + u32::from(votes[i + nx + 1]);
            if score >= 8 {
                peaks.push((score, x, y));
            }
        }
    }
    peaks.sort_unstable_by_key(|p| std::cmp::Reverse(p.0));
    let mut selected: Vec<(usize, usize)> = Vec::new();
    let mut seeds = Vec::new();
    for (_, x, y) in peaks {
        if selected
            .iter()
            .any(|&(u, v)| u.abs_diff(x) <= 2 && v.abs_diff(y) <= 2)
        {
            continue;
        }
        selected.push((x, y));
        let seed = Registration {
            scale: old.scale * factor,
            tx: cx + (old.tx - cx) * factor + (x + 1) as f64 * bin - shift_x,
            ty: cy + (old.ty - cy) * factor + (y + 1) as f64 * bin - shift_y,
            confidence: old.confidence,
        };
        let mut candidate = seed;
        let mut valid = true;
        for tolerance in [8.0, 4.5, 2.8] {
            let m = match_points(world, &grid, candidate, w, h, tolerance * unit, true);
            if m.count < 30
                || m.span_x < w * gray.surface.width_fraction() * 0.2
                || m.span_y < h * 0.2
            {
                valid = false;
                break;
            }
            let Some(next) = m.fit.solve() else {
                valid = false;
                break;
            };
            if (next.scale / seed.scale - 1.0).abs() > 0.025 {
                valid = false;
                break;
            }
            candidate = next;
        }
        if valid {
            candidate.confidence = old.confidence;
            seeds.push(Registration {
                scale: candidate.scale * step,
                tx: candidate.tx * step + offset,
                ty: candidate.ty * step + offset,
                confidence: candidate.confidence,
            });
        }
        if selected.len() >= 12 {
            break;
        }
    }
    verified_seeds(world, current, &seeds)
}

#[cfg(test)]
pub(super) fn debug_quality(
    world: &[Point],
    current: &Pyramid,
    prior: Registration,
    reference: Registration,
) {
    let (fw, fh) = current.dimensions();
    let level = usize::from(fw > 1900 || fh > 1100);
    let gray = &current.levels[level];
    let step = (1u32 << level) as f64;
    let offset = (step - 1.0) * 0.5;
    let points = centers(
        gray,
        typical_spacing(world).unwrap() * prior.scale / step,
        false,
    );
    let grid = PixelGrid::new(&points, gray.width, gray.height).with_surface(gray.surface);
    let r = Registration {
        scale: reference.scale / step,
        tx: (reference.tx - offset) / step,
        ty: (reference.ty - offset) / step,
        confidence: reference.confidence,
    };
    let (w, h) = (gray.width as f64, gray.height as f64);
    let m = match_points(world, &grid, r, w, h, 2.5, true);
    eprintln!(
        "quick detector reference points {} matched {}/{} err {} verify {:?}",
        points.len(),
        m.count,
        m.expected,
        m.error,
        verify(world, &grid, r, w, h).map(|v| (v.registration, v.recall, v.precision, v.score))
    );
}
