use crate::game::Game;
pub mod ascendancy;
mod panels;
mod titles;
pub use panels::{
    guide_panels, guide_panels_for, GemcuttingPanel, GuidePanelPosition, GuidePanelTracker,
    GuidePanels,
};
mod guide_tooltips;
pub use guide_tooltips::{guide_tooltips, guide_tooltips_for};
mod poe1_allocation;
mod poe1_mastery;
mod poe2_weapon_sets;
mod power;
pub use power::register_power_image;
mod quick;
pub use quick::{recover_tree_registration, recover_tree_registration_for_game, QuickTracker};

use image::RgbImage;

#[derive(Clone, Debug)]
pub struct WorldNode {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub neighbors: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Registration {
    pub scale: f64,
    pub tx: f64,
    pub ty: f64,
    pub confidence: f64,
}

impl Registration {
    pub fn position(&self, x: f64, y: f64) -> (f64, f64) {
        (x * self.scale + self.tx, y * self.scale + self.ty)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Allocation {
    Allocated,
    Unallocated,
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct VisibleNode {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub allocation: Allocation,
}

mod hud;
mod screen;
pub use screen::{
    is_passive_tree, passive_tree_opening_surface, passive_tree_surface,
    passive_tree_surface_with_panels, passive_tree_surface_with_panels_for, TreeSurface,
};

#[derive(Clone, Copy, Debug)]
struct Point {
    x: f64,
    y: f64,
}

impl Point {
    fn distance2(self, other: Self) -> f64 {
        (self.x - other.x).powi(2) + (self.y - other.y).powi(2)
    }
}

fn tree_area(x: f64, y: f64, width: f64, height: f64, pad: f64) -> bool {
    TreeSurface::default().contains(x, y, width, height, pad)
}

/// Bounds check for a cached, independently verified node projection.
/// This excludes native fixed controls but does not itself prove icon or
/// allocation evidence in the current frame.
pub fn game_tree_content_position(x: f64, y: f64, width: u32, height: u32) -> bool {
    let unit = (f64::from(height) / 720.0).clamp(0.75, 3.0);
    tree_area(x, y, f64::from(width), f64::from(height), 3.0 * unit)
}

fn registration_area(x: f64, y: f64, width: f64, height: f64, pad: f64, game_ui: bool) -> bool {
    if game_ui {
        tree_area(x, y, width, height, pad)
    } else {
        x >= pad && x < width - pad && y >= pad && y < height - pad
    }
}

const RADII: [i32; 10] = [2, 3, 4, 5, 7, 10, 14, 20, 28, 40];
const DIRECTIONS: [(f64, f64); 8] = [
    (1.0, 0.0),
    (
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    ),
    (0.0, 1.0),
    (
        -std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    ),
    (-1.0, 0.0),
    (
        -std::f64::consts::FRAC_1_SQRT_2,
        -std::f64::consts::FRAC_1_SQRT_2,
    ),
    (0.0, -1.0),
    (
        std::f64::consts::FRAC_1_SQRT_2,
        -std::f64::consts::FRAC_1_SQRT_2,
    ),
];

fn offsets(radius: f64) -> [(i32, i32); 8] {
    DIRECTIONS.map(|(x, y)| ((x * radius).round() as i32, (y * radius).round() as i32))
}

fn radial_score(
    mut sample: impl FnMut(i32, i32) -> i32,
    inner: &[(i32, i32); 8],
    outer: &[(i32, i32); 8],
    radius: f64,
) -> f64 {
    let mut good = 0;
    let mut sum = 0;
    for (&(ix, iy), &(ox, oy)) in inner.iter().zip(outer) {
        let contrast = sample(ix, iy) - sample(ox, oy);
        if contrast > 6 {
            good += 1;
            sum += contrast.min(90);
        }
    }
    // A narrow link alone does not have radial support in five directions.
    if good < if radius >= 10.0 { 6 } else { 5 } {
        return 0.0;
    }
    f64::from(sum * good * good) / 512.0
}

struct FeatureImage {
    width: usize,
    height: usize,
    step: u32,
    luma: Vec<u8>,
    surface: TreeSurface,
}

impl FeatureImage {
    fn new(image: &RgbImage) -> Self {
        Self::new_in(image, true)
    }

    fn new_in(image: &RgbImage, game_ui: bool) -> Self {
        let (w, h) = image.dimensions();
        let step = if game_ui {
            w.div_ceil(1900).max(h.div_ceil(1100)).max(1)
        } else {
            w.div_ceil(2200).max(h.div_ceil(1440)).max(1)
        };
        Self::sample(image, step)
    }

    fn sample(image: &RgbImage, step: u32) -> Self {
        let (w, h) = image.dimensions();
        let (width, height) = ((w / step) as usize, (h / step) as usize);
        let mut luma = vec![0; width * height];
        for y in 0..height {
            for x in 0..width {
                let mut n = 0u32;
                for dy in 0..step {
                    for dx in 0..step {
                        let p = image
                            .get_pixel(x as u32 * step + dx, y as u32 * step + dy)
                            .0;
                        n += u32::from(p[0].max(p[1]).max(p[2]));
                    }
                }
                luma[y * width + x] = (n / (step * step)) as u8;
            }
        }
        Self {
            width,
            height,
            step,
            luma,
            surface: TreeSurface::default(),
        }
    }

    fn with_surface(mut self, surface: TreeSurface) -> Self {
        self.surface = surface;
        self
    }

    fn points(&self) -> Vec<Point> {
        self.points_in(true)
    }

    fn points_in(&self, game_ui: bool) -> Vec<Point> {
        self.points_mode(game_ui, false)
    }

    fn points_mode(&self, game_ui: bool, dense: bool) -> Vec<Point> {
        let radii: &[i32] = if dense {
            &[1, 2, 3, 4, 5, 7, 10, 14]
        } else {
            &RADII
        };
        self.points_at_radii(game_ui, dense, radii)
    }

    fn points_at_radii(&self, game_ui: bool, dense: bool, radii_to_check: &[i32]) -> Vec<Point> {
        let w = self.width;
        let h = self.height;
        let mut scores = vec![0.0f32; w * h];
        let mut radii = vec![0u8; w * h];
        for &rad in radii_to_check {
            let outer_radius = rad as f64 + (rad as f64 * 0.30).max(1.5);
            let pad = outer_radius.ceil() as usize;
            if pad * 2 >= w || pad * 2 >= h {
                continue;
            }
            let (left, right) = if game_ui {
                self.surface.bounds(w as f64)
            } else {
                (0.0, w as f64)
            };
            let first_x = (left.ceil() as usize + pad).min(w);
            let last_x = (right.floor() as usize).saturating_sub(pad).min(w - pad);
            let inner = offsets(rad as f64);
            let outer = offsets(outer_radius);
            for y in pad..h - pad {
                for x in first_x..last_x {
                    let index = y * w + x;
                    // A radial ring may have a dark center, but the area
                    // near it should have some rendered foreground.
                    if self.luma[index] <= 16
                        && self.luma[index - 1] <= 16
                        && self.luma[index + 1] <= 16
                        && rad <= 4
                    {
                        continue;
                    }
                    let response = if dense && rad == 1 {
                        // A tiny anti-aliased icon may have no complete ring at
                        // the sampled resolution. Compare its 3x3 disk to the
                        // surrounding 5x5 perimeter instead.
                        let mut inner = 0u32;
                        let mut outer = 0u32;
                        for dy in -2isize..=2 {
                            for dx in -2isize..=2 {
                                let value = u32::from(
                                    self.luma[(index as isize + dy * w as isize + dx) as usize],
                                );
                                if dx.abs() <= 1 && dy.abs() <= 1 {
                                    inner += value;
                                } else {
                                    outer += value;
                                }
                            }
                        }
                        ((inner as f32 / 9.0 - outer as f32 / 16.0) * 1.3).max(0.0)
                    } else {
                        radial_score(
                            |dx, dy| {
                                i32::from(
                                    self.luma[(index as isize
                                        + dy as isize * w as isize
                                        + dx as isize)
                                        as usize],
                                )
                            },
                            &inner,
                            &outer,
                            rad as f64,
                        ) as f32
                    };
                    if response > scores[index] {
                        scores[index] = response;
                        radii[index] = rad as u8;
                    }
                }
            }
        }

        let mut maxima = Vec::new();
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                let i = y * w + x;
                if scores[i] >= 8.0
                    && if game_ui {
                        self.surface
                            .contains(x as f64, y as f64, w as f64, h as f64, 3.0)
                    } else {
                        registration_area(x as f64, y as f64, w as f64, h as f64, 3.0, false)
                    }
                    && [i - 1, i + 1, i - w, i + w]
                        .iter()
                        .all(|&j| scores[j] <= scores[i])
                {
                    maxima.push(i);
                }
            }
        }
        maxima.sort_unstable_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
        let mut suppressed = vec![false; w * h];
        let mut points = Vec::new();
        for i in maxima {
            if suppressed[i] {
                continue;
            }
            let (x, y) = (i % w, i / w);
            let r = (f64::from(radii[i]) * 0.90)
                .round()
                .max(if dense { 2.0 } else { 4.0 }) as usize;
            // Refine the location at the local maximum, without pulling it
            // towards a neighboring node.
            let mut sx = 0.0;
            let mut sy = 0.0;
            let mut weight = 0.0;
            for yy in y - 1..=y + 1 {
                for xx in x - 1..=x + 1 {
                    let v = f64::from(scores[yy * w + xx]);
                    if v >= 0.65 * f64::from(scores[i]) {
                        sx += xx as f64 * v;
                        sy += yy as f64 * v;
                        weight += v;
                    }
                }
            }
            points.push(Point {
                x: sx / weight,
                y: sy / weight,
            });
            for yy in y.saturating_sub(r)..=(y + r).min(h - 1) {
                let a = yy * w + x.saturating_sub(r);
                let b = yy * w + (x + r).min(w - 1);
                suppressed[a..=b].fill(true);
            }
            if points.len() >= if dense { 5500 } else { 3000 } {
                break;
            }
        }
        points
    }

    fn to_image_registration(&self, mut r: Registration) -> Registration {
        let step = f64::from(self.step);
        r.scale *= step;
        r.tx = r.tx * step + (step - 1.0) / 2.0;
        r.ty = r.ty * step + (step - 1.0) / 2.0;
        r
    }

    fn to_feature_registration(&self, mut r: Registration) -> Registration {
        let step = f64::from(self.step);
        r.scale /= step;
        r.tx = (r.tx - (step - 1.0) / 2.0) / step;
        r.ty = (r.ty - (step - 1.0) / 2.0) / step;
        r
    }
}

// A bounded triangle hash proposes uniform scale/translation hypotheses.
// Orientation is invariant under pan/zoom: match two angle bins and the
// ratio of their lengths. A complete projection/nearest-neighbor check,
// not the triangle votes, ultimately decides whether registration is safe.
const ANGLE_BINS: u8 = 36;
const RATIO_BINS: u8 = 10;
const K_NEIGHBORS: usize = 12;
const SCALE_LOG_STEP: f64 = 0.02955880224154443; // ln(1.03)

#[derive(Clone, Copy)]
struct Vector {
    dx: f64,
    dy: f64,
    len: f64,
    angle: f64,
}

fn nearest_vectors_at<const K: usize>(p: Point, points: &[Point], min_d2: f64) -> Vec<Vector> {
    let mut nearest = [(f64::INFINITY, 0usize); K];
    for (j, &q) in points.iter().enumerate() {
        let d2 = p.distance2(q);
        if d2 < min_d2 || d2 >= nearest[K - 1].0 {
            continue;
        }
        let k = nearest.partition_point(|entry| entry.0 < d2);
        nearest.copy_within(k..K - 1, k + 1);
        nearest[k] = (d2, j);
    }
    nearest
        .iter()
        .take_while(|(d, _)| d.is_finite())
        .map(|&(d2, j)| {
            let dx = points[j].x - p.x;
            let dy = points[j].y - p.y;
            Vector {
                dx,
                dy,
                len: d2.sqrt(),
                angle: dy.atan2(dx).rem_euclid(std::f64::consts::TAU),
            }
        })
        .collect()
}

fn nearest_vectors<const K: usize>(points: &[Point], min_distance: f64) -> Vec<Vec<Vector>> {
    let min_d2 = min_distance * min_distance;
    points
        .iter()
        .map(|&p| nearest_vectors_at::<K>(p, points, min_d2))
        .collect()
}

/// unique_world sorts by x. A point outside this strip cannot be closer
/// than its horizontal distance. Scan in source order to preserve tied neighbors.
fn nearest_world_vectors<const K: usize>(world: &[Point], min_distance: f64) -> Vec<Vec<Vector>> {
    let (Some(first), Some(last)) = (world.first(), world.last()) else {
        return Vec::new();
    };
    let min_d2 = min_distance * min_distance;
    let initial_radius =
        ((last.x - first.x) * (K as f64 / world.len() as f64).sqrt()).max(min_distance);
    world
        .iter()
        .enumerate()
        .map(|(i, &anchor)| {
            let mut radius = initial_radius;
            loop {
                let limit = radius * radius;
                let start = world[..i].partition_point(|p| (p.x - anchor.x).powi(2) > limit);
                let end = i + world[i..].partition_point(|p| (p.x - anchor.x).powi(2) <= limit);
                let neighbors = nearest_vectors_at::<K>(anchor, &world[start..end], min_d2);
                if (start == 0 && end == world.len())
                    || (neighbors.len() == K
                        && neighbors
                            .last()
                            .is_some_and(|v| v.dx.powi(2) + v.dy.powi(2) <= limit))
                {
                    return neighbors;
                }
                radius *= 2.;
            }
        })
        .collect()
}

fn triangle_pairs(vectors: &[Vector]) -> impl Iterator<Item = (Vector, Vector)> + '_ {
    vectors.iter().enumerate().flat_map(move |(i, &a)| {
        vectors[i + 1..].iter().copied().filter_map(move |b| {
            let ratio = a.len / b.len;
            let separation = (a.dx * b.dy - a.dy * b.dx).abs() / (a.len * b.len);
            // Near-collinear or very uneven triangles amplify position noise.
            (ratio > 0.42 && separation > 0.35).then_some((a, b))
        })
    })
}

fn triangle_key(a: Vector, b: Vector) -> usize {
    let angle_bin = |angle: f64| {
        ((angle * f64::from(ANGLE_BINS) / std::f64::consts::TAU).round() as usize)
            % usize::from(ANGLE_BINS)
    };
    let ratio_bin = ((a.len / b.len) * f64::from(RATIO_BINS)).round() as usize;
    (angle_bin(a.angle) * usize::from(ANGLE_BINS) + angle_bin(b.angle))
        * (usize::from(RATIO_BINS) + 1)
        + ratio_bin.min(usize::from(RATIO_BINS))
}

#[derive(Clone, Copy)]
struct Triangle {
    anchor: usize,
    a: Vector,
    b: Vector,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct VoteKey {
    scale: i16,
    tx: i32,
    ty: i32,
}

#[derive(Clone, Copy, Default)]
struct Fit {
    count: u32,
    wx: f64,
    wy: f64,
    px: f64,
    py: f64,
    ww: f64,
    wp: f64,
}

impl Fit {
    fn add(&mut self, world: Point, pixel: Point) {
        self.count += 1;
        self.wx += world.x;
        self.wy += world.y;
        self.px += pixel.x;
        self.py += pixel.y;
        self.ww += world.x * world.x + world.y * world.y;
        self.wp += world.x * pixel.x + world.y * pixel.y;
    }

    fn solve(self) -> Option<Registration> {
        if self.count < 2 {
            return None;
        }
        let count = f64::from(self.count);
        let (wx, wy, px, py) = (
            self.wx / count,
            self.wy / count,
            self.px / count,
            self.py / count,
        );
        let denominator = self.ww - count * (wx * wx + wy * wy);
        if denominator <= 0.0 {
            return None;
        }
        let scale = (self.wp - count * (wx * px + wy * py)) / denominator;
        (scale.is_finite() && scale > 0.0).then_some(Registration {
            scale,
            tx: px - scale * wx,
            ty: py - scale * wy,
            confidence: 0.0,
        })
    }
}

#[derive(Clone, Copy)]
struct Vote {
    fit: Fit,
    last: usize,
}

fn median_nearest(vectors: &[Vec<Vector>]) -> Option<f64> {
    let mut distances: Vec<_> = vectors
        .iter()
        .filter_map(|v| v.first().map(|v| v.len))
        .collect();
    if distances.is_empty() {
        return None;
    }
    distances.sort_unstable_by(f64::total_cmp);
    Some(distances[distances.len() / 2])
}

fn world_neighbors(world: &[Point]) -> Option<(f64, Vec<Vec<Vector>>)> {
    let mut vectors = nearest_world_vectors::<K_NEIGHBORS>(world, 0.001);
    let spacing = median_nearest(&vectors)?;
    let min_d2 = (spacing * 0.26).max(0.001).powi(2);
    // The first pass already found the exact K nearest neighbors. Only an
    // anchor containing a now-excluded neighbor needs to search for a replacement.
    for (&anchor, adjacent) in world.iter().zip(&mut vectors) {
        if adjacent
            .first()
            .is_some_and(|v| v.dx.powi(2) + v.dy.powi(2) < min_d2)
        {
            *adjacent = nearest_vectors_at::<K_NEIGHBORS>(anchor, world, min_d2);
        }
    }
    Some((spacing, vectors))
}

struct TriangleSearch {
    scale: std::ops::RangeInclusive<f64>,
    bucket: f64,
    stride: usize,
    max_matches: usize,
    ratio_tolerance: f64,
    fit_tolerance: f64,
    peaks: usize,
}

fn propose(
    world: &[Point],
    observed: &[Point],
    width: f64,
    height: f64,
    dense: bool,
) -> Option<Vec<Registration>> {
    let (spacing, world_vectors) = world_neighbors(world)?;
    let observed_vectors = nearest_vectors::<K_NEIGHBORS>(observed, if dense { 2.5 } else { 5.0 });
    let t_bucket = if dense { 8.0 } else { 13.0 } * (height / 720.0).clamp(0.65, 1.5);
    let min_scale = if dense { 2.0 } else { 3.5 } / spacing;
    let max_scale = if dense {
        18.0 / spacing
    } else {
        width.max(height) / (spacing * 2.4)
    };
    let stride = if dense {
        observed.len().div_ceil(2300).max(1)
    } else {
        1
    };
    triangle_hypotheses(
        world,
        &world_vectors,
        observed,
        &observed_vectors,
        TriangleSearch {
            scale: min_scale..=max_scale,
            bucket: t_bucket,
            stride,
            max_matches: 240,
            ratio_tolerance: 0.15,
            fit_tolerance: 0.06,
            peaks: 120,
        },
    )
}

fn triangle_hypotheses(
    world: &[Point],
    world_vectors: &[Vec<Vector>],
    observed: &[Point],
    observed_vectors: &[Vec<Vector>],
    search: TriangleSearch,
) -> Option<Vec<Registration>> {
    let mut triangles =
        vec![Vec::new(); usize::from(ANGLE_BINS).pow(2) * (usize::from(RATIO_BINS) + 1)];
    for (anchor, adjacent) in world_vectors.iter().enumerate() {
        for (a, b) in triangle_pairs(adjacent) {
            triangles[triangle_key(a, b)].push(Triangle { anchor, a, b });
        }
    }
    let mut votes = std::collections::HashMap::new();
    for (i, adjacent) in observed_vectors.iter().enumerate().step_by(search.stride) {
        let pixel = observed[i];
        for (a, b) in triangle_pairs(adjacent) {
            let matches = &triangles[triangle_key(a, b)];
            // Very common symmetric triangles carry little identifying
            // information. Skip them to bound the matching work.
            if matches.len() > search.max_matches {
                continue;
            }
            for t in matches {
                let s1 = a.len / t.a.len;
                let s2 = b.len / t.b.len;
                if (s1 / s2 - 1.0).abs() > search.ratio_tolerance {
                    continue;
                }
                // Both vectors must agree on orientation.
                let d1 = (a.dx * t.a.dy - a.dy * t.a.dx).abs() / (a.len * t.a.len);
                let d2 = (b.dx * t.b.dy - b.dy * t.b.dx).abs() / (b.len * t.b.len);
                if d1 > 0.15 || d2 > 0.15 {
                    continue;
                }
                let scale = (a.len + b.len) / (t.a.len + t.b.len);
                if !search.scale.contains(&scale) {
                    continue;
                }
                let world_anchor = world[t.anchor];
                let s_bin = (scale.ln() / SCALE_LOG_STEP).round() as i16;
                for scale_bin in s_bin.saturating_sub(1)..=s_bin.saturating_add(1) {
                    let bin_scale = (f64::from(scale_bin) * SCALE_LOG_STEP).exp();
                    let tx = pixel.x - bin_scale * world_anchor.x;
                    let ty = pixel.y - bin_scale * world_anchor.y;
                    let key = VoteKey {
                        scale: scale_bin,
                        tx: (tx / search.bucket).round() as i32,
                        ty: (ty / search.bucket).round() as i32,
                    };
                    let vote = votes.entry(key).or_insert_with(|| Vote {
                        fit: Fit::default(),
                        last: usize::MAX,
                    });
                    // Multiple neighboring triangles at one observed center
                    // must not inflate the support for a hypothesis.
                    if vote.last != i {
                        vote.fit.add(world_anchor, pixel);
                        vote.last = i;
                    }
                }
            }
        }
        // Fail closed on an unusual/malformed image or geometry instead of
        // growing the accumulator without bound.
        if votes.len() > 2_500_000 {
            return None;
        }
    }

    let mut peaks: Vec<_> = votes
        .into_iter()
        .filter(|(_, v)| v.fit.count >= 4)
        .collect();
    peaks.sort_unstable_by(|a, b| b.1.fit.count.cmp(&a.1.fit.count));
    peaks.truncate(search.peaks);
    Some(
        peaks
            .into_iter()
            .map(|(key, vote)| {
                let scale = (f64::from(key.scale) * SCALE_LOG_STEP).exp();
                let count = f64::from(vote.fit.count);
                let mut fit = Registration {
                    scale,
                    tx: (vote.fit.px - scale * vote.fit.wx) / count,
                    ty: (vote.fit.py - scale * vote.fit.wy) / count,
                    confidence: 0.0,
                };
                if let Some(solved) = vote.fit.solve() {
                    if (solved.scale / scale - 1.0).abs() < search.fit_tolerance {
                        fit = solved;
                    }
                }
                fit
            })
            .collect(),
    )
}

struct PixelGrid<'a> {
    points: &'a [Point],
    cells: Vec<Vec<usize>>,
    width: usize,
    height: usize,
    surface: TreeSurface,
}

impl<'a> PixelGrid<'a> {
    const CELL: f64 = 8.0;

    fn new(points: &'a [Point], width: usize, height: usize) -> Self {
        let w = ((width as f64) / Self::CELL).ceil() as usize + 1;
        let h = ((height as f64) / Self::CELL).ceil() as usize + 1;
        let mut cells = vec![Vec::new(); w * h];
        for (i, &p) in points.iter().enumerate() {
            cells[(p.y / Self::CELL) as usize * w + (p.x / Self::CELL) as usize].push(i);
        }
        Self {
            points,
            cells,
            width: w,
            height: h,
            surface: TreeSurface::default(),
        }
    }

    fn with_surface(mut self, surface: TreeSurface) -> Self {
        self.surface = surface;
        self
    }

    fn nearest(&self, point: Point, radius: f64) -> Option<(usize, f64)> {
        let x0 = ((point.x - radius) / Self::CELL).floor().max(0.0) as usize;
        let x1 = ((point.x + radius) / Self::CELL).floor().max(0.0) as usize;
        let y0 = ((point.y - radius) / Self::CELL).floor().max(0.0) as usize;
        let y1 = ((point.y + radius) / Self::CELL).floor().max(0.0) as usize;
        let mut closest = None;
        let mut best = radius * radius;
        for y in y0..=y1.min(self.height - 1) {
            for x in x0..=x1.min(self.width - 1) {
                for &i in &self.cells[y * self.width + x] {
                    let d2 = point.distance2(self.points[i]);
                    if d2 < best {
                        closest = Some(i);
                        best = d2;
                    }
                }
            }
        }
        closest.map(|i| (i, best))
    }
}

struct Match {
    fit: Fit,
    expected: usize,
    count: usize,
    error: f64,
    span_x: f64,
    span_y: f64,
    cells: usize,
}

fn match_points(
    world: &[Point],
    grid: &PixelGrid<'_>,
    reg: Registration,
    width: f64,
    height: f64,
    radius: f64,
    game_ui: bool,
) -> Match {
    let mut used = vec![None::<(usize, f64)>; grid.points.len()];
    let mut expected = 0usize;
    for (i, &w) in world.iter().enumerate() {
        let (x, y) = reg.position(w.x, w.y);
        if !(if game_ui {
            grid.surface.contains(x, y, width, height, radius + 1.0)
        } else {
            registration_area(x, y, width, height, radius + 1.0, false)
        }) {
            continue;
        }
        expected += 1;
        if let Some((j, d2)) = grid.nearest(Point { x, y }, radius) {
            if used[j].is_none_or(|(_, best)| d2 < best) {
                used[j] = Some((i, d2));
            }
        }
    }
    let mut fit = Fit::default();
    let mut error = 0.0;
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (0.0f64, 0.0f64);
    let mut occupied = [false; 24];
    for (j, pair) in used.into_iter().enumerate() {
        if let Some((i, d2)) = pair {
            let p = grid.points[j];
            fit.add(world[i], p);
            error += d2;
            min_x = min_x.min(p.x);
            min_y = min_y.min(p.y);
            max_x = max_x.max(p.x);
            max_y = max_y.max(p.y);
            let x = ((p.x / width * 6.0) as usize).min(5);
            let y = ((p.y / height * 4.0) as usize).min(3);
            occupied[y * 6 + x] = true;
        }
    }
    let count = fit.count as usize;
    Match {
        fit,
        expected,
        count,
        error: (error / count.max(1) as f64).sqrt(),
        span_x: max_x - min_x,
        span_y: max_y - min_y,
        cells: occupied.iter().filter(|&&b| b).count(),
    }
}

#[derive(Clone, Copy)]
struct Verified {
    registration: Registration,
    score: f64,
    recall: f64,
    precision: f64,
    count: usize,
}

fn verify(
    world: &[Point],
    grid: &PixelGrid<'_>,
    reg: Registration,
    width: f64,
    height: f64,
) -> Option<Verified> {
    verify_in(world, grid, reg, width, height, true)
}
fn verify_in(
    world: &[Point],
    grid: &PixelGrid<'_>,
    mut reg: Registration,
    width: f64,
    height: f64,
    game_ui: bool,
) -> Option<Verified> {
    if !reg.scale.is_finite() || reg.scale <= 0.0 || !reg.tx.is_finite() || !reg.ty.is_finite() {
        return None;
    }
    // Progressively tighten the gate. In each iteration use one observation
    // at most once; a dense, incorrect projection cannot increase support
    // by claiming the same detected node multiple times.
    let unit = (height / 720.0).clamp(0.75, 1.5);
    for tolerance in [8.0, 5.0, 3.2, 2.5] {
        let m = match_points(world, grid, reg, width, height, tolerance * unit, game_ui);
        if m.count < 12 {
            return None;
        }
        let next = m.fit.solve()?;
        if (next.scale / reg.scale - 1.0).abs() > 0.075 {
            return None;
        }
        reg = next;
    }
    let m = match_points(world, grid, reg, width, height, 2.5 * unit, game_ui);
    let recall = m.count as f64 / m.expected.max(1) as f64;
    let precision = m.count as f64 / grid.points.len().max(1) as f64;
    if m.count < 15
        || m.cells < 4
        || m.span_x
            < width
                * 0.17
                * if game_ui {
                    grid.surface.width_fraction()
                } else {
                    1.0
                }
        || m.span_y < height * 0.16
        || recall < 0.38
        || precision < 0.23
    {
        return None;
    }
    reg.confidence =
        (0.50 * recall + 0.35 * precision + 0.15 * (1.0 - m.error / (2.5 * unit))).clamp(0.0, 1.0);
    Some(Verified {
        registration: reg,
        score: m.count as f64 * (0.50 + 0.50 * recall),
        recall,
        precision,
        count: m.count,
    })
}

// For continuity between already verified frames, search a restricted
// pan/zoom neighborhood first. Vote for the offset between nearby projected
// world points and current image features at a few scale hypotheses. The
// full geometric verifier and ambiguity check still decide acceptance.
#[cfg(test)]
fn local_registration(
    world: &[Point],
    grid: &PixelGrid<'_>,
    previous: Registration,
    width: f64,
    height: f64,
) -> Option<Registration> {
    local_registration_in(world, grid, previous, width, height, true)
}
fn local_registration_in(
    world: &[Point],
    grid: &PixelGrid<'_>,
    previous: Registration,
    width: f64,
    height: f64,
    game_ui: bool,
) -> Option<Registration> {
    if !previous.scale.is_finite() || previous.scale <= 0.0 || previous.confidence < 0.58 {
        return None;
    }
    let cx = width * 0.5;
    let cy = height * 0.5;
    let points: Vec<_> = world
        .iter()
        .filter_map(|w| {
            let (x, y) = previous.position(w.x, w.y);
            (x > -width * 0.35 && x < width * 1.35 && y > -height * 0.35 && y < height * 1.35)
                .then_some(Point {
                    x: x - cx,
                    y: y - cy,
                })
        })
        .collect();
    let stride = points.len().div_ceil(300).max(1);
    let shift_x = width * 0.23;
    let shift_y = height * 0.23;
    let step = 8.0 * (height / 720.0).clamp(0.75, 1.5);
    let nx = (2.0 * shift_x / step).ceil() as usize + 1;
    let ny = (2.0 * shift_y / step).ceil() as usize + 1;
    let mut candidates = Vec::new();
    let mut votes = vec![0u32; nx * ny];
    for bin in -11..=11 {
        let factor = (f64::from(bin) * 0.025).exp();
        votes.fill(0);
        for p in points.iter().step_by(stride) {
            let x = cx + p.x * factor;
            let y = cy + p.y * factor;
            for q in grid.points {
                let dy = q.y - y + shift_y;
                if dy < 0.0 || dy >= 2.0 * shift_y {
                    continue;
                }
                let dx = q.x - x + shift_x;
                if dx < 0.0 || dx >= 2.0 * shift_x {
                    continue;
                }
                votes[(dy / step) as usize * nx + (dx / step) as usize] += 1;
            }
        }
        // Accumulate adjacent cells to survive bin boundaries and the
        // small scale quantization error at the viewport edges.
        let mut best = [(0u32, 0usize, 0usize); 3];
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let i = y * nx + x;
                let score = votes[i] + votes[i + 1] + votes[i + nx] + votes[i + nx + 1];
                if score <= best[2].0 {
                    continue;
                }
                if let Some(existing) = best
                    .iter_mut()
                    .find(|e| e.0 > 0 && e.1.abs_diff(x) <= 2 && e.2.abs_diff(y) <= 2)
                {
                    if existing.0 < score {
                        *existing = (score, x, y);
                    }
                } else {
                    best[2] = (score, x, y);
                }
                best.sort_unstable_by_key(|e| std::cmp::Reverse(e.0));
            }
        }
        for (score, x, y) in best {
            if score < 8 {
                continue;
            }
            candidates.push((
                score,
                Registration {
                    scale: previous.scale * factor,
                    tx: cx + (previous.tx - cx) * factor + (x + 1) as f64 * step - shift_x,
                    ty: cy + (previous.ty - cy) * factor + (y + 1) as f64 * step - shift_y,
                    confidence: 0.0,
                },
            ));
        }
    }
    candidates.sort_unstable_by_key(|v| std::cmp::Reverse(v.0));
    let mut verified: Vec<Verified> = Vec::new();
    for (_, seed) in candidates {
        if let Some(v) = verify_in(world, grid, seed, width, height, game_ui) {
            if let Some(existing) = verified
                .iter_mut()
                .find(|e| !distinct(e.registration, v.registration, width, height))
            {
                if existing.score < v.score {
                    *existing = v;
                }
            } else {
                verified.push(v);
            }
        }
    }
    verified.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let best = *verified.first()?;
    if best.recall < 0.60
        || best.precision < 0.36
        || best.count < 30
        || verified
            .get(1)
            .is_some_and(|r| r.score >= 0.87 * best.score)
    {
        return None;
    }
    // Do not accept a distant refinement of a local seed.
    let (wx, wy) = (
        (cx - previous.tx) / previous.scale,
        (cy - previous.ty) / previous.scale,
    );
    let (x, y) = best.registration.position(wx, wy);
    if (x - cx).abs() > shift_x + step
        || (y - cy).abs() > shift_y + step
        || !(0.73..=1.36).contains(&(best.registration.scale / previous.scale))
    {
        return None;
    }
    Some(best.registration)
}

fn distinct(a: Registration, b: Registration, width: f64, height: f64) -> bool {
    let unit = (height / 720.0).clamp(0.75, 1.5);
    let difference = |x: f64, y: f64| {
        let wx = (x - a.tx) / a.scale;
        let wy = (y - a.ty) / a.scale;
        let (bx, by) = b.position(wx, wy);
        (x - bx).hypot(y - by)
    };
    difference(0.0, 0.0) > 5.0 * unit || difference(width, height) > 5.0 * unit
}

fn unique_world(nodes: &[WorldNode]) -> Vec<Point> {
    let mut world: Vec<Point> = nodes
        .iter()
        .filter(|n| n.x.is_finite() && n.y.is_finite())
        .map(|n| Point { x: n.x, y: n.y })
        .collect();
    // Some public graph entries share an exact coordinate and render as one
    // icon. Keep one geometric point rather than counting it repeatedly.
    world.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    world.dedup_by(|a, b| (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01);
    world
}

fn verify_dense_canvas(
    world: &[Point],
    grid: &PixelGrid<'_>,
    seed: Registration,
    width: f64,
    height: f64,
) -> Option<Verified> {
    // At whole-tree zoom, ordinary icons are only a few pixels apart.
    // A tighter final gate is necessary to distinguish neighboring nodes.
    let mut r = seed;
    let unit = (height / 720.0).clamp(0.75, 1.3);
    for tolerance in [4.0, 2.6, 1.8, 1.25] {
        let m = match_points(world, grid, r, width, height, tolerance * unit, false);
        if m.count < 30 {
            return None;
        }
        let next = m.fit.solve()?;
        if (next.scale / r.scale - 1.0).abs() > 0.04 {
            return None;
        }
        r = next;
    }
    let m = match_points(world, grid, r, width, height, 1.25 * unit, false);
    let recall = m.count as f64 / m.expected.max(1) as f64;
    let precision = m.count as f64 / grid.points.len().max(1) as f64;
    if m.count < 70
        || m.cells < 4
        || m.span_x < width * 0.17
        || m.span_y < height * 0.16
        || recall < 0.36
        || precision < 0.32
    {
        return None;
    }
    r.confidence =
        (0.50 * recall + 0.35 * precision + 0.15 * (1.0 - m.error / (1.25 * unit))).clamp(0.0, 1.0);
    Some(Verified {
        registration: r,
        score: m.count as f64 * (0.5 + 0.5 * recall),
        recall,
        precision,
        count: m.count,
    })
}

fn dense_distinct(a: Registration, b: Registration, width: f64, height: f64) -> bool {
    let gate = 2.0 * (height / 720.0).clamp(0.75, 1.3);
    let difference = |x: f64, y: f64| {
        let (u, v) = b.position((x - a.tx) / a.scale, (y - a.ty) / a.scale);
        (x - u).hypot(y - v)
    };
    difference(0.0, 0.0) > gate || difference(width, height) > gate
}

fn register_dense_canvas(
    image: &RgbImage,
    nodes: &[WorldNode],
    previous: Option<&Registration>,
) -> Option<Registration> {
    if nodes.len() < 70 || nodes.len() > 20_000 || image.width() < 320 || image.height() < 220 {
        return None;
    }
    let features = FeatureImage::new_in(image, false);
    let points = features.points_mode(false, true);
    if points.len() < 70 {
        return None;
    }
    let world = unique_world(nodes);
    let (width, height) = (features.width as f64, features.height as f64);
    let grid = PixelGrid::new(&points, features.width, features.height);
    if let Some(old) = previous.map(|r| features.to_feature_registration(*r)) {
        if let Some(v) = verify_dense_canvas(&world, &grid, old, width, height) {
            if v.recall > 0.55
                && v.precision > 0.40
                && v.count >= 100
                && !dense_distinct(old, v.registration, width, height)
            {
                return Some(features.to_image_registration(v.registration));
            }
        }
    }
    let candidates = propose(&world, &points, width, height, true)?;
    let mut results: Vec<Verified> = Vec::new();
    for candidate in candidates {
        if let Some(v) = verify_dense_canvas(&world, &grid, candidate, width, height) {
            if let Some(prior) = results
                .iter_mut()
                .find(|e| !dense_distinct(e.registration, v.registration, width, height))
            {
                if v.score > prior.score {
                    *prior = v;
                }
            } else {
                results.push(v);
            }
        }
    }
    results.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let best = *results.first()?;
    if results
        .get(1)
        .is_some_and(|other| other.score > best.score * 0.82)
    {
        return None;
    }
    Some(features.to_image_registration(best.registration))
}

/// The WebGL planner exposes the screen positions of its hover targets.
/// Verify a single camera against the selected public graph and the actual
/// icon pixels. Scored nodes alone can be too sparse at close zoom.
pub fn register_planner_targets(
    image: &RgbImage,
    nodes: &[WorldNode],
    targets: &[(u32, f64, f64)],
) -> Option<Registration> {
    const MIN: usize = 12;
    if !(MIN..=64).contains(&targets.len()) {
        return None;
    }
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let mut seen = std::collections::HashSet::new();
    let mut matches = Vec::new();
    let mut fit = Fit::default();
    for &(id, x, y) in targets {
        if !seen.insert(id) || !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
            return None;
        }
        // Some site targets (e.g. class starts) have no playable slot.
        if let Some(node) = nodes.iter().find(|n| n.id == id) {
            let pixel = Point { x, y };
            fit.add(
                Point {
                    x: node.x,
                    y: node.y,
                },
                pixel,
            );
            matches.push((node, pixel));
        }
    }
    if matches.len() < MIN {
        return None;
    }
    let mut camera = fit.solve()?;
    // The live 1.0 renderer rounds some orbit positions differently from
    // the export (up to seven world units). Also allow pixel rounding when
    // the browser scales the capture, with a hard cap at close zoom.
    let tolerance = (0.75 + 8.0 * camera.scale).min(4.0);
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0_f64, 0_f64);
    let mut visible = 0;
    for &(node, pixel) in &matches {
        let (x, y) = camera.position(node.x, node.y);
        if (x - pixel.x).hypot(y - pixel.y) > tolerance {
            return None;
        }
        if tree_image_node_visible(image, &camera, node) {
            visible += 1;
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    if visible < MIN
        || visible * 3 < matches.len() * 2
        || right - left < w * 0.15
        || bottom - top < h * 0.15
    {
        return None;
    }
    camera.confidence = visible as f64 / matches.len() as f64;
    Some(camera)
}

/// Register the actual bare planner canvas. It has no game title or fixed
/// HUD; callers must supply only the authenticated site's rendered canvas.
/// This does not affect the stricter passive-screen gate used by register().
pub fn register_tree_image(
    image: &RgbImage,
    nodes: &[WorldNode],
    previous: Option<&Registration>,
) -> Option<Registration> {
    register_geometry(image, nodes, previous, RegistrationView::Planner, || {})
        .or_else(|| register_dense_canvas(image, nodes, previous))
}

/// Register a complete passive-screen capture against the versioned graph.
/// `previous` must be a previously verified projection for these nodes and
/// this window. It is never returned without current-frame validation.
pub fn register(
    image: &RgbImage,
    nodes: &[WorldNode],
    previous: Option<&Registration>,
) -> Option<Registration> {
    register_with_invalidation(image, nodes, previous, || {})
}

/// As register(), with one notification if the previous projection no
/// longer matches confidently. Fire it before the potentially expensive
/// global search so callers can clear stale visual markers promptly.
pub fn register_with_invalidation(
    image: &RgbImage,
    nodes: &[WorldNode],
    previous: Option<&Registration>,
    on_lost: impl FnOnce(),
) -> Option<Registration> {
    register_geometry(
        image,
        nodes,
        previous,
        RegistrationView::Game(Game::Poe2),
        on_lost,
    )
}

pub fn register_for_game(
    image: &RgbImage,
    nodes: &[WorldNode],
    previous: Option<&Registration>,
    game: Game,
) -> Option<Registration> {
    register_geometry(image, nodes, previous, RegistrationView::Game(game), || {})
}

/// Acquire a camera for an already detected passive screen, using this frame's
/// panel and tooltip masks throughout verification and recovery.
pub fn register_passive_snapshot(
    image: &RgbImage,
    nodes: &[WorldNode],
    prior: Option<Registration>,
    surface: TreeSurface,
) -> (Option<Registration>, Option<QuickTracker>) {
    if !surface.can_project() {
        return (None, None);
    }
    if let Some(mut tracker) =
        prior.and_then(|reg| QuickTracker::on_surface(image, nodes, reg, surface))
    {
        if let Some(reg) = tracker.track_in(image, surface) {
            return (Some(reg), Some(tracker));
        }
    }
    let registration = prior
        .as_ref()
        .and_then(|reg| quick::recover_on_surface(image, nodes, reg, surface))
        .or_else(|| {
            register_geometry(
                image,
                nodes,
                prior.as_ref(),
                RegistrationView::Measured(surface),
                || {},
            )
        });
    let tracker = registration.and_then(|reg| QuickTracker::on_surface(image, nodes, reg, surface));
    (registration, tracker)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuideLayout {
    Planner,
    Alternate,
}

/// Compare two official layouts in the same verified game camera. Require
/// both more rendered landmarks and better coverage before using a different
/// revision for the native guide. A view shared by the two layouts cannot vote.
pub fn native_guide_layout(
    image: &RgbImage,
    surface: TreeSurface,
    camera: &Registration,
    planner: &[WorldNode],
    alternate: &[WorldNode],
) -> Option<GuideLayout> {
    if !surface.can_project() || surface.game() != Game::Poe2 {
        return None;
    }
    let features = FeatureImage::new_in(image, true).with_surface(surface);
    let points = features.points_in(true);
    let grid = PixelGrid::new(&points, features.width, features.height).with_surface(surface);
    let (w, h) = (features.width as f64, features.height as f64);
    let reg = features.to_feature_registration(*camera);
    let measure = |nodes: &[WorldNode]| {
        match_points(
            &unique_world(nodes),
            &grid,
            reg,
            w,
            h,
            2.5 * (h / 720.).clamp(0.75, 1.5),
            true,
        )
    };
    let old = measure(planner);
    let new = measure(alternate);
    let better = |a: &Match, b: &Match| {
        let recall = |m: &Match| m.count as f64 / m.expected.max(1) as f64;
        a.count >= 15
            && a.cells >= 4
            && a.span_y >= h * 0.16
            && a.span_x >= w * 0.17 * surface.width_fraction()
            && a.count >= b.count + 6
            && recall(a) >= 0.45
            && recall(a) >= recall(b) + 0.06
    };
    if better(&new, &old) {
        Some(GuideLayout::Alternate)
    } else if better(&old, &new) {
        Some(GuideLayout::Planner)
    } else {
        None
    }
}

fn surface_for_game(image: &RgbImage, game: Game) -> Option<TreeSurface> {
    passive_tree_surface_with_panels_for(image, guide_panels_for(image, game), game)
}

enum RegistrationView {
    Planner,
    Game(Game),
    Measured(TreeSurface),
}

fn register_geometry(
    image: &RgbImage,
    nodes: &[WorldNode],
    previous: Option<&Registration>,
    view: RegistrationView,
    on_lost: impl FnOnce(),
) -> Option<Registration> {
    if nodes.len() < 15 || nodes.len() > 20_000 || image.width() < 320 || image.height() < 220 {
        if previous.is_some() {
            on_lost();
        }
        return None;
    }
    let game_ui = !matches!(view, RegistrationView::Planner);
    let surface = match view {
        RegistrationView::Planner => Some(TreeSurface::default()),
        RegistrationView::Game(game) => surface_for_game(image, game),
        RegistrationView::Measured(surface) => Some(surface),
    };
    let Some(surface) = surface.filter(|s| s.can_project()) else {
        if previous.is_some() {
            on_lost();
        }
        return None;
    };
    let world = unique_world(nodes);
    let features = FeatureImage::new_in(image, game_ui).with_surface(surface);
    match match_features(&features, &world, previous, game_ui, on_lost) {
        FeatureMatch::Found(r) => Some(r),
        FeatureMatch::Insufficient
            if game_ui && features.width >= 640 && features.height >= 440 =>
        {
            // At close zoom each ornate node and its background can
            // produce several radial peaks. At half scale they resolve into
            // one center. Run the same global graph and ambiguity checks, then
            // independently confirm the projected rings on the original image.
            let coarse = FeatureImage::sample(image, features.step * 2).with_surface(surface);
            let FeatureMatch::Found(seed) = match_features(&coarse, &world, None, true, || {})
            else {
                return None;
            };
            quick::confirm_current_geometry(image, surface, &world, seed)
        }
        _ => None,
    }
}

enum FeatureMatch {
    Found(Registration),
    Insufficient,
    Ambiguous,
}

fn match_features(
    features: &FeatureImage,
    world: &[Point],
    previous: Option<&Registration>,
    game_ui: bool,
    on_lost: impl FnOnce(),
) -> FeatureMatch {
    let points = features.points_in(game_ui);
    if points.len() < 15 {
        if previous.is_some() {
            on_lost();
        }
        return FeatureMatch::Insufficient;
    }
    let (width, height) = (features.width as f64, features.height as f64);
    let grid =
        PixelGrid::new(&points, features.width, features.height).with_surface(features.surface);
    let prior = previous.map(|r| features.to_feature_registration(*r));
    let prior_match = prior.and_then(|r| verify_in(world, &grid, r, width, height, game_ui));
    // An already verified, essentially stationary view can be checked
    // against current pixels without another global search. This is not a
    // fallback to stale coordinates: the current frame must match strongly.
    if let (Some(old), Some(current)) = (prior, prior_match) {
        if current.recall > 0.57
            && current.precision > 0.34
            && current.count >= 25
            && !distinct(old, current.registration, width, height)
        {
            return FeatureMatch::Found(features.to_image_registration(current.registration));
        }
    }

    if previous.is_some() {
        on_lost();
    }
    if let Some(old) = prior {
        if let Some(updated) = local_registration_in(world, &grid, old, width, height, game_ui) {
            return FeatureMatch::Found(features.to_image_registration(updated));
        }
    }
    let Some(mut candidates) = propose(world, &points, width, height, false) else {
        return FeatureMatch::Insufficient;
    };
    if let Some(r) = prior_match {
        candidates.push(r.registration);
    }
    let mut verified: Vec<Verified> = Vec::new();
    for reg in candidates {
        if let Some(v) = verify_in(world, &grid, reg, width, height, game_ui) {
            if let Some(existing) = verified
                .iter_mut()
                .find(|e| !distinct(e.registration, v.registration, width, height))
            {
                if existing.score < v.score {
                    *existing = v;
                }
            } else {
                verified.push(v);
            }
        }
    }
    verified.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let Some(best) = verified.first() else {
        return FeatureMatch::Insufficient;
    };
    if let Some(runner) = verified.get(1) {
        if runner.score >= best.score * 0.87 {
            return FeatureMatch::Ambiguous;
        }
    }
    FeatureMatch::Found(features.to_image_registration(best.registration))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkEvidence {
    Bright,
    Dim,
    Unknown,
}

fn sample_rgb(image: &RgbImage, x: f64, y: f64) -> [u8; 3] {
    let x = (x.round() as i64).clamp(0, image.width().saturating_sub(1) as i64);
    let y = (y.round() as i64).clamp(0, image.height().saturating_sub(1) as i64);
    image.get_pixel(x as u32, y as u32).0
}

fn luminance(rgb: [u8; 3]) -> i32 {
    (rgb[0] as i32 * 3 + rgb[1] as i32 * 5 + rgb[2] as i32 * 2) / 10
}

/// Require local rendered icon evidence before sending a user-requested
/// pointer interaction to a projected node on the bare planner canvas.
/// Public exports include some nodes that a particular planner/class does
/// not actually render; geometry alone is not sufficient evidence.
pub fn tree_image_node_visible(image: &RgbImage, reg: &Registration, node: &WorldNode) -> bool {
    if !reg.scale.is_finite() || reg.scale <= 0.0 || !reg.tx.is_finite() || !reg.ty.is_finite() {
        return false;
    }
    let (x, y) = reg.position(node.x, node.y);
    let (w, h) = (image.width() as f64, image.height() as f64);
    if !registration_area(x, y, w, h, 3.0, false) {
        return false;
    }
    // Bound ring radii by the scale of the public node geometry. A distant
    // class portrait or cluster is not evidence for an absent node center.
    let max_radius = (reg.scale * 145.0).ceil().clamp(3.0, 55.0) as i32;
    let min_radius = (reg.scale * 18.0).floor().clamp(2.0, max_radius as f64) as i32;
    // Downscaling a 1440p Node Power canvas can leave a one-pixel ring.
    // Sampling only alternate radii skips some icons entirely.
    for rad in min_radius..=max_radius {
        let radius = f64::from(rad);
        let outer_radius = radius + (radius * 0.30).max(1.5);
        if !registration_area(x, y, w, h, outer_radius + 2.0, false) {
            continue;
        }
        let inner = offsets(radius);
        let outer = offsets(outer_radius);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let sample = |sx: i32, sy: i32| {
                    let rgb = sample_rgb(image, x + f64::from(dx + sx), y + f64::from(dy + sy));
                    i32::from(rgb[0].max(rgb[1]).max(rgb[2]))
                };
                let mut good = 0;
                let mut sum = 0;
                for (&(ix, iy), &(ox, oy)) in inner.iter().zip(&outer) {
                    let difference = sample(ix, iy) - sample(ox, oy);
                    if difference > 6 {
                        good += 1;
                        sum += difference.min(90);
                    }
                }
                if good >= 6 && f64::from(sum * good * good) / 512.0 >= 9.0 {
                    return true;
                }
            }
        }
    }
    false
}

fn icon_radius(
    image: &RgbImage,
    p: Point,
    unit: f64,
    limit: f64,
    surface: TreeSurface,
) -> Option<f64> {
    let mut best = 0.0;
    let mut chosen = None;
    let (w, h) = (image.width() as f64, image.height() as f64);
    for rad in RADII {
        let radius = (rad as f64 * unit).round().max(2.0);
        if radius > limit {
            break;
        }
        let outside = radius + (radius * 0.30).max(1.5 * unit);
        if !surface.contains(p.x, p.y, w, h, outside + 2.0) {
            continue;
        }
        let inner = offsets(radius);
        let outer = offsets(outside);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let score = radial_score(
                    |sx, sy| {
                        let rgb =
                            sample_rgb(image, p.x + f64::from(sx + dx), p.y + f64::from(sy + dy));
                        i32::from(rgb[0].max(rgb[1]).max(rgb[2]))
                    },
                    &inner,
                    &outer,
                    radius,
                );
                if score > best {
                    best = score;
                    chosen = Some(radius);
                }
            }
        }
    }
    if best >= 8.0 {
        chosen
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq)]
struct IconRadii {
    // The strongest local feature can be a bright glyph or inset jewel.
    core: f64,
    // Independently supported outer frame, for dim/neutral proof.
    outer: f64,
}

enum FrameEvidence {
    Allocated,
    Unallocated(f64),
    Available(f64),
    Unknown,
}

const NEUTRAL_RIM_MULTIPLIER: f64 = 1.5;

fn max_scale_aware_icon_radius(scale: f64, unit: f64) -> f64 {
    (scale * 110.0).clamp(3.0 * unit, 45.0 * unit)
}

/// Conservative extent of any pixel used for an icon's allocation proof.
/// The fixed core search may choose a larger radius than the scale-based
/// outer-rim search. The neutral-glyph fallback has the widest footprint.
/// Cached allocations near a newly recognized tooltip must be discarded
/// using the same bound, not merely their centers or their rendered glow.
pub fn allocation_icon_sample_extent(scale: f64, height: u32) -> f64 {
    let unit = (f64::from(height) / 720.0).clamp(0.75, 3.0);
    let core = (f64::from(RADII[RADII.len() - 1]) * unit).round().max(2.0);
    let outer = max_scale_aware_icon_radius(scale, unit).max(core);
    // Include the bounded subpixel recentering and the nearest sampled
    // pixel of an independently supported inactive frame.
    outer * NEUTRAL_RIM_MULTIPLIER + unit
}

const RING_DIRECTIONS: [(f64, f64); 16] = [
    (1.0, 0.0),
    (0.9238795325, 0.3826834324),
    (
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    ),
    (0.3826834324, 0.9238795325),
    (0.0, 1.0),
    (-0.3826834324, 0.9238795325),
    (
        -std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    ),
    (-0.9238795325, 0.3826834324),
    (-1.0, 0.0),
    (-0.9238795325, -0.3826834324),
    (
        -std::f64::consts::FRAC_1_SQRT_2,
        -std::f64::consts::FRAC_1_SQRT_2,
    ),
    (-0.3826834324, -0.9238795325),
    (0.0, -1.0),
    (0.3826834324, -0.9238795325),
    (
        std::f64::consts::FRAC_1_SQRT_2,
        -std::f64::consts::FRAC_1_SQRT_2,
    ),
    (0.9238795325, -0.3826834324),
];

/// Locate the icon's outer rim rather than only its strongest inner glyph.
/// Require broad circular support at scale-aware radii. A crossing link
/// or nearby icon must not enlarge the node's exclusion zone.
fn icon_outer_radius(
    image: &RgbImage,
    p: Point,
    core: f64,
    unit: f64,
    scale: f64,
    separation: f64,
    known_core: bool,
    surface: TreeSurface,
) -> f64 {
    let limit = max_scale_aware_icon_radius(scale, unit)
        .min(if known_core {
            core * 3.5 + unit
        } else {
            f64::INFINITY
        })
        .min(separation * 0.46);
    let step = (unit * 0.5).max(0.5);
    let mut chosen = core;
    let (w, h) = (image.width() as f64, image.height() as f64);
    let mut radius = core + step;
    while radius <= limit {
        let outside = radius + (radius * 0.30).max(1.5 * unit);
        if !surface.contains(p.x, p.y, w, h, outside + 2.0 * unit) {
            break;
        }
        // Fractional centering errors are possible after sampled capture.
        // Keep the allowed offset smaller than the core itself.
        let mut found = false;
        for dy in [-0.5, 0.0, 0.5] {
            for dx in [-0.5, 0.0, 0.5] {
                let (cx, cy) = (p.x + dx * unit, p.y + dy * unit);
                let mut good = 0i32;
                let mut sum = 0i32;
                let lum = |r: f64, ux: f64, uy: f64| {
                    let a = sample_rgb(image, cx + r * ux, cy + r * uy);
                    i32::from(a[0].max(a[1]).max(a[2]))
                };
                for (ux, uy) in RING_DIRECTIONS {
                    let delta = lum(radius, ux, uy) - lum(outside, ux, uy);
                    if delta > 6 {
                        good += 1;
                        sum += delta.min(90);
                    }
                }
                if good >= 11 && f64::from(sum * good * good) / 4096.0 >= 9.0 {
                    found = true;
                    break;
                }
            }
            if found {
                break;
            }
        }
        if found {
            chosen = radius;
        }
        radius += step;
    }
    chosen
}

fn icon_radii(
    image: &RgbImage,
    p: Point,
    unit: f64,
    scale: f64,
    separation: f64,
    surface: TreeSurface,
) -> Option<IconRadii> {
    // The blue light behind a PoE2 cluster can form a stronger circle than
    // its passives. Keep the core search inside the same footprint as the rim.
    let limit = if surface.game() == Game::Poe2 {
        max_scale_aware_icon_radius(scale, unit).min(separation * 0.46)
    } else {
        f64::INFINITY
    };
    if let Some(core) = icon_radius(image, p, unit, limit, surface) {
        Some(IconRadii {
            core,
            outer: icon_outer_radius(image, p, core, unit, scale, separation, true, surface),
        })
    } else if scale / unit >= 0.095 {
        // At close zoom a narrow rendered outer rim can lie between the
        // fixed fast core radii. Recover visibility only with the same
        // stronger, sixteen-direction bounded outer-rim proof.
        let minimum = 1.5 * unit;
        let outer = icon_outer_radius(image, p, minimum, unit, scale, separation, false, surface);
        (outer > minimum).then_some(IconRadii { core: outer, outer })
    } else {
        None
    }
}

// A travel tooltip may sit immediately above the icon. Confirm its exposed
// circular rim using only direction pairs whose actual sampled pixels are
// outside the card. Opposing portions of the rim distinguish it from a link.
fn exposed_tooltip_rim(
    image: &RgbImage,
    p: Point,
    unit: f64,
    limit: f64,
    surface: TreeSurface,
) -> Option<IconRadii> {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    if !surface.contains(p.x, p.y, w, h, 0.)
        || !surface.tooltip_occludes(p.x, p.y, w, h, limit * 1.3 + 2. * unit)
    {
        return None;
    }
    let step = unit * 0.5;
    for i in (4..=(limit / step) as u32).rev() {
        let radius = f64::from(i) * step;
        let beyond = radius + (radius * 0.3).max(1.5 * unit);
        let mut supported = 0u16;
        let mut total_contrast = 0;
        for (index, (dx, dy)) in RING_DIRECTIONS.into_iter().enumerate() {
            let position = |r: f64| ((p.x + dx * r).round(), (p.y + dy * r).round());
            let (x, y) = position(radius);
            let (ox, oy) = position(beyond);
            if !surface.contains(x, y, w, h, 0.) || !surface.contains(ox, oy, w, h, 0.) {
                continue;
            }
            let value = |x, y| i32::from(*sample_rgb(image, x, y).iter().max().unwrap());
            let contrast = value(x, y) - value(ox, oy);
            if contrast > 6 {
                supported |= 1 << index;
                total_contrast += contrast.min(90);
            }
        }
        if supported.count_ones() >= 8
            && (supported & supported.rotate_left(8)).count_ones() >= 4
            && total_contrast >= 160
        {
            return Some(IconRadii {
                core: radius,
                outer: radius,
            });
        }
    }
    None
}

fn warm_rim_pixel(rgb: [u8; 3]) -> bool {
    let [r, g, b] = rgb.map(i32::from);
    r >= 92 && g >= 66 && r - g >= 9 && g - b >= 9 && r - b >= 30
}

fn gold_rim_pixel(rgb: [u8; 3]) -> bool {
    let [r, g, b] = rgb.map(i32::from);
    // With a point to spend, available nodes pulse copper. Their red-to-green
    // drop exceeds their green-to-blue drop even when the rim brightens.
    warm_rim_pixel(rgb) && g - b >= r - g
}

fn copper_rim_pixel(rgb: [u8; 3]) -> bool {
    let [r, g, b] = rgb.map(i32::from);
    let green_to_blue = g - b;
    r >= 50
        && r - b >= 24
        && green_to_blue >= 8
        && (green_to_blue + 3..=3 * green_to_blue).contains(&(r - g))
}

/// A bright annular glyph can sit inside an inactive bronze border.
/// Require actual enclosing-rim evidence for this veto: an unrelated
/// blue jewel radius or the dark exterior of an ornate active frame
/// must not be treated as a muted border.
fn inactive_enclosing_frame(
    image: &RgbImage,
    center: Point,
    outer: f64,
    unit: f64,
    surface: TreeSurface,
) -> bool {
    let beyond = outer + (outer * 0.25).max(1.5 * unit);
    if !surface.contains(
        center.x,
        center.y,
        f64::from(image.width()),
        f64::from(image.height()),
        beyond + unit,
    ) {
        // An inner glyph alone cannot resolve an obscured outer frame.
        return true;
    }
    let width = (outer * 0.13).max(0.75 * unit);
    let mut muted = 0;
    let mut gold = 0;
    for (ux, uy) in RING_DIRECTIONS {
        let sample = |r: f64| sample_rgb(image, center.x + ux * r, center.y + uy * r);
        let outside = luminance(sample(beyond));
        let rim = [outer - width, outer - width * 0.5, outer];
        gold += usize::from(rim.into_iter().any(|r| warm_rim_pixel(sample(r))));
        muted += usize::from(rim.into_iter().any(|r| {
            let rgb = sample(r);
            let [red, green, blue] = rgb.map(i32::from);
            (40..=95).contains(&red)
                && green >= 30
                && red >= green - 2
                && green >= blue
                && red - blue >= 10
                && !warm_rim_pixel(rgb)
                && luminance(rgb) - outside >= 6
        }));
    }
    muted >= 12 && gold <= 3
}

/// Positive allocation evidence from the rendered metallic node frame,
/// independent of its incident paths. A short path may have no measurable
/// corridor between two large icons, and a jewel can allocate a node
/// without lighting any of its connections.
fn allocated_icon_frame(
    image: &RgbImage,
    p: Point,
    radii: IconRadii,
    unit: f64,
    scale: f64,
    separation: f64,
    surface: TreeSurface,
) -> bool {
    // Use the public geometry scale and local node spacing, not the
    // strongest inner glyph radius. All sampled pixels stay in this
    // node's neighborhood, away from an adjacent active rim.
    let minimum = (scale * 27.).max(2. * unit);
    let maximum = (scale * 115.).min(45. * unit).min(separation * 0.45);
    let step = (0.45 * unit).max(scale * 3.);
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let support = |center: Point| {
        let mut best = 0;
        let mut radius = minimum;
        while radius <= maximum {
            let tolerance = (0.95 * unit).max(radius * 0.12);
            let low = (radius - tolerance).max(minimum - 0.2 * unit);
            let high = (radius + tolerance).min(maximum);
            if !surface.contains(center.x, center.y, w, h, high + unit) {
                break;
            }
            let mut count = 0;
            let mut inner = 0;
            let mut quadrants = [0; 4];
            for (i, (ux, uy)) in RING_DIRECTIONS.into_iter().enumerate() {
                let sample = |r: f64| sample_rgb(image, center.x + ux * r, center.y + uy * r);
                // The frame has relief/shading and direct sampled pixels
                // may land on either half of a thin rim. Require support
                // across a narrow common annulus, not the whole icon disk.
                if [
                    radius,
                    low,
                    high,
                    (radius + low) * 0.5,
                    (radius + high) * 0.5,
                ]
                .into_iter()
                .any(|r| gold_rim_pixel(sample(r)))
                {
                    count += 1;
                    quadrants[i / 4] += 1;
                }
                inner += usize::from(warm_rim_pixel(sample(radius * 0.56)));
                // Most inactive icons have no gold support at this radius.
                // Stop once even a recovery candidate is impossible.
                if inner > 7 || count + 15 - i < 8 {
                    break;
                }
            }
            if inner <= 7 {
                if count >= 12 && quadrants.iter().all(|&n| n >= 2) {
                    // A gold pattern well inside an independently
                    // supported muted metal border is an emblem, not
                    // an allocated frame. Keep looking for an actual
                    // allocated outer border instead.
                    if radii.outer - high < (1.2 * unit).max(radii.outer * 0.16)
                        || !inactive_enclosing_frame(image, center, radii.outer, unit, surface)
                    {
                        return 16;
                    }
                }
                best = best.max(count.min(11));
            }
            radius += step;
        }
        best
    };
    let best = support(p);
    if best == 16 {
        return true;
    }
    if best < 8 {
        return false;
    }
    // Registration and direct downsampling can move a one-pixel metal
    // rim across a sampling boundary. Only retry a promising frame, and
    // keep the recentering much smaller than the node radius.
    let centered = |dx, dy| {
        support(Point {
            x: p.x + dx * unit,
            y: p.y + dy * unit,
        }) == 16
    };
    for dy in [-0.45, 0., 0.45] {
        for dx in [-0.45, 0., 0.45] {
            if (dx != 0. || dy != 0.) && centered(dx, dy) {
                return true;
            }
        }
    }
    // On a tiny rim a capture-phase offset can put the last required gold
    // sector just over half a pixel away. Keep the full annular proof.
    best == 11
        && radii.outer <= 5. * unit
        && [(-0.6, 0.), (0., -0.6), (0.6, 0.), (0., 0.6)]
            .into_iter()
            .any(|(dx, dy)| centered(dx, dy))
}

/// An unspent PoE2 passive has a muted metal rim, or a pulsing copper
/// rim when a point is available. Both enclose a distinct inset emblem.
fn inactive_icon_frame(
    image: &RgbImage,
    p: Point,
    radii: IconRadii,
    unit: f64,
    scale: f64,
    separation: f64,
    surface: TreeSurface,
    has_neighbor: bool,
) -> Option<FrameEvidence> {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let minimum = (radii.outer - 0.75 * unit)
        .max(2.25 * unit)
        .max(scale * 31.);
    let maximum = (radii.outer + 1.5 * unit)
        .min(max_scale_aware_icon_radius(scale, unit))
        .min(separation * 0.46);
    let step = (0.35 * unit).max(scale * 2.);
    let candidate = |center: Point, radius: f64| {
        let beyond = radius + (1.25 * unit).max(radius * 0.24);
        let reach = beyond.max(radius * 1.5);
        if !surface.contains(center.x, center.y, w, h, reach)
            || surface.tooltip_occludes(center.x, center.y, w, h, radii.outer * 1.5)
        {
            return None;
        }
        // Require a real inset emblem, not a dim blob in the background.
        // Inspect the entire core, not only the brightest/least saturated
        // pixel on the radial feature. Vivid activated emblems and glows
        // remain unknown without their own positive allocation evidence.
        let core = radius * 0.78;
        let mut glyph = false;
        let mut distinct_glyph = false;
        for y in (center.y - core).ceil() as u32..=(center.y + core).floor() as u32 {
            for x in (center.x - core).ceil() as u32..=(center.x + core).floor() as u32 {
                if (f64::from(x) - center.x).powi(2) + (f64::from(y) - center.y).powi(2)
                    > core * core
                {
                    continue;
                }
                let rgb = image.get_pixel(x, y).0;
                let high = rgb[0].max(rgb[1]).max(rgb[2]);
                let low = rgb[0].min(rgb[1]).min(rgb[2]);
                if high > 215 || high - low > 120 {
                    return None;
                }
                glyph |= high >= 105;
                distinct_glyph |= high >= 105 && !copper_rim_pixel(rgb);
            }
        }
        if !glyph {
            return None;
        }
        let allow_copper = has_neighbor && distinct_glyph;
        let mut dim = 0u16;
        let mut copper = 0u16;
        let mut gold = 0;
        let mut bright = 0;
        let low = (radius * 0.62).max(radius - 1.1 * unit);
        let high = radius + 0.55 * unit;
        for (i, (ux, uy)) in RING_DIRECTIONS.into_iter().enumerate() {
            let sample = |r| sample_rgb(image, center.x + ux * r, center.y + uy * r);
            let outside = luminance(sample(beyond));
            let mut supported = false;
            let mut hot = false;
            let mut vivid = false;
            let mut copper_rim = false;
            let mut gold_rim = false;
            for j in 0..=6 {
                let rgb = sample(low + (high - low) * f64::from(j) / 6.);
                let [r, g, b] = rgb.map(i32::from);
                let hi = r.max(g).max(b);
                let spread = hi - r.min(g).min(b);
                let contrast = luminance(rgb) - outside;
                if allow_copper {
                    copper_rim |= copper_rim_pixel(rgb) && contrast >= 5;
                    gold_rim |= gold_rim_pixel(rgb);
                }
                hot |= warm_rim_pixel(rgb);
                vivid |= hi >= 120 && (spread >= 50 || luminance(rgb) > 115);
                // At far zoom the thin bronze rim antialiases to grey,
                // especially around a blue emblem. Require contrast
                // against the exterior, not an exact brown hue.
                supported |= (32..=108).contains(&hi)
                    && spread <= 45
                    && r >= g - 8
                    && g >= b - 7
                    && r >= b - 9
                    && !warm_rim_pixel(rgb)
                    && contrast >= 5;
            }
            // A darker band inside an active gold frame is not
            // independent dim proof. Check the adjacent outer pixels too.
            for r in [radius + unit, beyond] {
                let rgb = sample(r);
                hot |= warm_rim_pixel(rgb);
                vivid |= possible_active_pixel(rgb);
                gold_rim |= allow_copper && gold_rim_pixel(rgb);
            }
            if supported {
                dim |= 1 << i;
            }
            if copper_rim && !gold_rim {
                copper |= 1 << i;
            }
            gold += usize::from(hot);
            bright += usize::from(vivid);
            let remaining = (15 - i) as u32;
            if (gold > 2 || bright > 3 || dim.count_ones() + remaining < 12)
                && (!allow_copper || copper.count_ones() + remaining < 12)
            {
                return None;
            }
        }
        let encloses_glyph = |sectors: u16| {
            sectors.count_ones() >= 12
                && [0, 4, 8, 12]
                    .into_iter()
                    .all(|shift| (sectors & (0xf << shift)).count_ones() >= 2)
        };
        if encloses_glyph(copper) {
            Some(FrameEvidence::Available(radius))
        } else if gold <= 2 && bright <= 3 && encloses_glyph(dim) {
            Some(FrameEvidence::Unallocated(radius))
        } else {
            None
        }
    };
    // Search close to the independently measured outer rim. A few
    // subpixel variants account for direct 2x capture of a thin frame.
    let fit = |center: Point| {
        let mut radius = minimum;
        while radius <= maximum + 0.001 {
            if let Some(frame) = candidate(center, radius) {
                return Some(frame);
            }
            radius += step;
        }
        None
    };
    fit(p).or_else(|| {
        for (dx, dy) in [(-0.4, 0.), (0.4, 0.), (0., -0.4), (0., 0.4)] {
            if let Some(frame) = fit(Point {
                x: p.x + dx * unit,
                y: p.y + dy * unit,
            }) {
                return Some(frame);
            }
        }
        None
    })
}

// A bright isolated icon (for example a jewel-enabled allocation or a
// planner/search highlight) without a confirmed allocated frame is not
// proven unallocated merely because its links look dim. Require a muted
// rendered icon as additional evidence.
fn icon_is_muted(image: &RgbImage, p: Point, radius: f64, surface: TreeSurface) -> bool {
    let occluded = |reach| {
        surface.tooltip_occludes(
            p.x,
            p.y,
            f64::from(image.width()),
            f64::from(image.height()),
            reach,
        )
    };
    if occluded(radius) {
        return false;
    }
    let r = radius.ceil().max(2.0);
    let stride = (r / 8.0).ceil().max(1.0) as usize;
    // Test actual integer pixel centers against the continuous registered
    // icon center. Rounding the center first shifts the entire disk/rim
    // by a pixel when the camera crosses a half-pixel boundary.
    let bounds = |rad: f64| {
        (
            ((p.x - rad).ceil() as i32).max(0)
                ..=((p.x + rad).floor() as i32).min(image.width() as i32 - 1),
            ((p.y - rad).ceil() as i32).max(0)
                ..=((p.y + rad).floor() as i32).min(image.height() as i32 - 1),
        )
    };
    let (xs, ys) = bounds(radius);
    let mut total = 0usize;
    let mut bright = 0usize;
    let mut intensity = 0usize;
    for y in ys.step_by(stride) {
        for x in xs.clone().step_by(stride) {
            if (f64::from(x) - p.x).powi(2) + (f64::from(y) - p.y).powi(2) > radius * radius {
                continue;
            }
            let rgb = image.get_pixel(x as u32, y as u32).0;
            let value = usize::from(rgb[0].max(rgb[1]).max(rgb[2]));
            let low = usize::from(rgb[0].min(rgb[1]).min(rgb[2]));
            // Even a small vivid allocated/search/jewel glow must not be
            // diluted by a larger dark disk.
            if value >= 145 && value - low >= 55 {
                return false;
            }
            total += 1;
            bright += (value >= 150) as usize;
            intensity += value;
        }
    }
    if total > 0 && bright * 8 <= total && intensity <= 112 * total {
        return true;
    }

    // The generic Attribute glyph is an intrinsically bright, neutral
    // white plus on an otherwise muted frame. The strongest radial feature
    // often measures the glyph, not the outer icon edge (especially after
    // half-resolution capture). Admit only neutral brightness confined to
    // that core, with independent dark-rim evidence. A bright colored core,
    // gold/white rim, or large neutral glow remains ambiguous.
    let outer = radius * NEUTRAL_RIM_MULTIPLIER;
    // The enlarged neutral-rim proof extends beyond the independently
    // verified ring samples. A dark tooltip body cannot supply that proof.
    if occluded(outer) {
        return false;
    }
    let stride = (outer / 8.0).ceil().max(1.0) as usize;
    let (xs, ys) = bounds(outer);
    let (mut total, mut bright, mut intensity, mut rim_count, mut rim_sum) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    for y in ys.step_by(stride) {
        for x in xs.clone().step_by(stride) {
            let distance = (f64::from(x) - p.x).powi(2) + (f64::from(y) - p.y).powi(2);
            if distance > outer * outer {
                continue;
            }
            let rgb = image.get_pixel(x as u32, y as u32).0;
            let hi = usize::from(rgb[0].max(rgb[1]).max(rgb[2]));
            let lo = usize::from(rgb[0].min(rgb[1]).min(rgb[2]));
            if hi >= 125 && hi - lo >= 50 {
                return false;
            }
            if hi >= 150 {
                if hi - lo > 30 || distance > (radius * 0.97).powi(2) {
                    return false;
                }
                bright += 1;
            }
            if distance >= (radius * 0.92).powi(2) {
                if hi >= 150 || (hi >= 140 && hi - lo >= 35) {
                    return false;
                }
                rim_count += 1;
                rim_sum += hi;
            }
            total += 1;
            intensity += hi;
        }
    }
    total > 0
        && rim_count >= 4
        && bright > 0
        && bright * 5 <= total
        && intensity <= 112 * total
        && rim_sum <= 92 * rim_count
}

/// On a generic PoE2 attribute slot the unchosen glyph is a neutral plus.
/// Its four arms survive effects crossing the rim or the incident paths.
fn unchosen_attribute_glyph(
    image: &RgbImage,
    p: Point,
    scale: f64,
    separation: f64,
    surface: TreeSurface,
) -> bool {
    let arm = (18. * scale).round().max(1.);
    let reach = (arm + 1.5) * std::f64::consts::SQRT_2;
    if reach > separation * 0.46
        || !surface.contains(
            p.x,
            p.y,
            f64::from(image.width()),
            f64::from(image.height()),
            reach,
        )
    {
        return false;
    }
    let spread = |rgb: [u8; 3]| rgb[0].max(rgb[1]).max(rgb[2]) - rgb[0].min(rgb[1]).min(rgb[2]);
    // Registration and direct half-resolution capture can place the glyph
    // center on an adjacent pixel. Keep the entire sample within this slot.
    for dy in [-1., 0., 1.] {
        for dx in [-1., 0., 1.] {
            let sample = |x, y| sample_rgb(image, p.x.round() + dx + x, p.y.round() + dy + y);
            let center = sample(0., 0.);
            if !(115..=225).contains(&luminance(center)) || spread(center) > 28 {
                continue;
            }
            let arms = [
                sample(-arm, 0.),
                sample(arm, 0.),
                sample(0., -arm),
                sample(0., arm),
            ];
            let corners = [
                sample(-arm, -arm),
                sample(arm, -arm),
                sample(-arm, arm),
                sample(arm, arm),
            ];
            if arms.iter().any(|&c| spread(c) > 30 || luminance(c) < 75)
                || corners.iter().any(|&c| spread(c) > 60)
            {
                continue;
            }
            let [left, right, top, bottom] = arms.map(luminance);
            let shade = corners.map(luminance);
            // Both strokes must stand out from the diagonal background.
            // A bright disk, a single blue stripe, and chosen colored
            // stat glyphs cannot supply this cross.
            let weaker_axis = f64::from((left + right).min(top + bottom)) / 2.;
            let background = f64::from(shade.iter().sum::<i32>()) / 4.;
            if weaker_axis >= background + 17.
                && left.min(right).min(top).min(bottom) >= shade.into_iter().min().unwrap() + 15
            {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Copy)]
struct LinkCenter {
    point: Point,
    shared_orbit: bool,
}

impl From<Point> for LinkCenter {
    fn from(point: Point) -> Self {
        Self {
            point,
            shared_orbit: false,
        }
    }
}

#[derive(Clone, Copy)]
enum LinkPath {
    Line {
        p: Point,
        dx: f64,
        dy: f64,
        length: f64,
    },
    Arc {
        center: Point,
        radius: f64,
        angle: f64,
        turn: f64,
        length: f64,
    },
}

impl LinkPath {
    fn new(p: Point, q: Point, center: Option<LinkCenter>) -> Option<Self> {
        if let Some(c) = center {
            let arc = crate::geometry::CircularArc::new(
                (p.x, p.y),
                (q.x, q.y),
                (c.point.x, c.point.y),
                c.shared_orbit,
            )?;
            // Explicit near-semicircles still lack a reliable side for
            // allocation evidence. Shared-orbit halves have a resolved
            // direction, identical to the renderer's geometry.
            if arc.radius < 2.0 || (!c.shared_orbit && arc.near_half_turn()) {
                return None;
            }
            Some(Self::Arc {
                center: c.point,
                radius: arc.radius,
                angle: arc.angle,
                turn: arc.turn,
                length: arc.radius * arc.turn.abs(),
            })
        } else {
            let length = p.distance2(q).sqrt();
            if !length.is_finite() || length < 2.0 {
                return None;
            }
            Some(Self::Line {
                p,
                dx: (q.x - p.x) / length,
                dy: (q.y - p.y) / length,
                length,
            })
        }
    }
    fn length(self) -> f64 {
        match self {
            Self::Line { length, .. } | Self::Arc { length, .. } => length,
        }
    }
    fn sample(self, distance: f64) -> (Point, Point) {
        match self {
            Self::Line { p, dx, dy, .. } => (
                Point {
                    x: p.x + dx * distance,
                    y: p.y + dy * distance,
                },
                Point { x: -dy, y: dx },
            ),
            Self::Arc {
                center,
                radius,
                angle,
                turn,
                length,
            } => {
                let theta = angle + turn * (distance / length);
                let (sin, cos) = theta.sin_cos();
                (
                    Point {
                        x: center.x + cos * radius,
                        y: center.y + sin * radius,
                    },
                    Point { x: cos, y: sin },
                )
            }
        }
    }

    fn touches_tooltip(self, surface: TreeSurface, width: f64, height: f64, pad: f64) -> bool {
        self.section_touches_tooltip(surface, width, height, pad, 0., self.length())
    }

    fn section_touches_tooltip(
        self,
        surface: TreeSurface,
        width: f64,
        height: f64,
        pad: f64,
        start: f64,
        end: f64,
    ) -> bool {
        if surface.tooltip_bounds(width, height).is_none() {
            return false;
        }
        // Check each arc chord with a conservative bound on its sagitta.
        // Straight links need one segment; arcs need only enough samples
        // to bound their deviation from a chord to about one pixel.
        let (count, margin) = match self {
            Self::Line { .. } => (1, pad),
            Self::Arc { radius, .. } => {
                let length = end - start;
                let tolerance = (height / 720.0).max(0.75);
                let count = (length / (8.0 * radius * tolerance).sqrt())
                    .ceil()
                    .clamp(1.0, 128.0) as usize;
                let sagitta_bound = (length / count as f64).powi(2) / (8.0 * radius);
                (count, pad + sagitta_bound)
            }
        };
        let (mut prev, _) = self.sample(start);
        for i in 1..=count {
            let (next, _) = self.sample(start + (end - start) * i as f64 / count as f64);
            if surface.tooltip_intersects_segment(
                (prev.x, prev.y),
                (next.x, next.y),
                width,
                height,
                margin,
            ) {
                return true;
            }
            prev = next;
        }
        false
    }
}

/// Test the exact public edge geometry against transient tooltip occlusion.
/// The allocation cache uses this on mask transitions, including edges
/// whose endpoint icons are both outside the visible tooltip.
pub fn edge_touches_tooltip(
    surface: TreeSurface,
    a: (f64, f64),
    b: (f64, f64),
    center: Option<(f64, f64)>,
    shared_orbit: bool,
    size: (u32, u32),
    pad: f64,
) -> bool {
    let point = |(x, y)| Point { x, y };
    LinkPath::new(
        point(a),
        point(b),
        center.map(|c| LinkCenter {
            point: point(c),
            shared_orbit,
        }),
    )
    .is_some_and(|path| {
        path.length() <= 0.8 * f64::from(size.1)
            && path.touches_tooltip(surface, f64::from(size.0), f64::from(size.1), pad)
    })
}

fn possible_active_pixel(rgb: [u8; 3]) -> bool {
    let high = rgb[0].max(rgb[1]).max(rgb[2]);
    let low = rgb[0].min(rgb[1]).min(rgb[2]);
    // Red/green/blue weapon-set or other saturated effects are not
    // established dim links even if their weighted luminance is low.
    luminance(rgb) > 110 || (high >= 125 && high - low >= 55)
}

/// Check the exposed part of a path just beyond a verified icon rim
/// for a contradictory active or weapon-set stroke.
fn incident_prefix_clear(
    image: &RgbImage,
    p: Point,
    q: Point,
    center: Option<LinkCenter>,
    outer: f64,
    unit: f64,
    surface: TreeSurface,
) -> bool {
    let Some(path) = LinkPath::new(p, q, center) else {
        return false;
    };
    let mut d = outer + 2.0 * unit;
    let end = (d + 14.0 * unit).min(path.length());
    while d < end {
        let (point, normal) = path.sample(d);
        if surface.tooltip_occludes(
            point.x,
            point.y,
            image.width() as f64,
            image.height() as f64,
            3.5 * unit,
        ) {
            return false;
        }
        if !surface.contains(
            point.x,
            point.y,
            image.width() as f64,
            image.height() as f64,
            2.7 * unit,
        ) {
            break;
        }
        for step in -5..=5 {
            let offset = f64::from(step) * 0.30 * unit;
            let rgb = sample_rgb(
                image,
                point.x + normal.x * offset,
                point.y + normal.y * offset,
            );
            if possible_active_pixel(rgb) {
                return false;
            }
        }
        d += 0.85 * unit;
    }
    true
}

fn interior_dim_link(
    image: &RgbImage,
    path: LinkPath,
    radius_p: f64,
    radius_q: f64,
    unit: f64,
    surface: TreeSurface,
) -> bool {
    // The radial detector may lock onto an icon's bright inner artwork
    // rather than its actual outer edge. For *dim* proof, exclude a larger
    // normalized endpoint region: an allocated neighboring jewel's rim
    // does not make the intervening long brown connection active.
    let trim = |radius: f64| radius * 1.65 + 1.5 * unit;
    let start = trim(radius_p);
    let end = path.length() - trim(radius_q);
    if end - start < (3.2 * unit).max(3.5) {
        return false;
    }
    let count = (((end - start) / (0.85 * unit)).ceil() as usize + 1).clamp(5, 100);
    let mut dim = 0usize;
    let mut gap = 0usize;
    let mut longest_gap = 0usize;
    for i in 0..count {
        let distance = start + (end - start) * i as f64 / (count - 1) as f64;
        let (point, normal) = path.sample(distance);
        if !surface.contains(
            point.x,
            point.y,
            image.width() as f64,
            image.height() as f64,
            4.0 * unit,
        ) {
            return false;
        }
        let sample = |offset: f64| {
            sample_rgb(
                image,
                point.x + normal.x * offset,
                point.y + normal.y * offset,
            )
        };
        let mut supported = false;
        // A thin antialiased curve may straddle pixels after direct 2x
        // capture sampling. Traverse the entire narrow perpendicular
        // band densely enough that subpixel camera rounding cannot skip
        // the dim line. The same band vetoes every possible active color;
        // stronger dim coverage does not weaken that veto.
        for step in -5..=5 {
            let offset = f64::from(step) * 0.30 * unit;
            let rgb = sample(offset);
            if possible_active_pixel(rgb) {
                return false;
            }
            let intensity = luminance(rgb);
            let flank =
                luminance(sample(offset - 2.6 * unit)).max(luminance(sample(offset + 2.6 * unit)));
            let [r, g, b] = rgb.map(i32::from);
            let contrast = intensity - flank;
            if (24..=105).contains(&intensity)
                && r >= g - 3
                && r >= b + 6
                && contrast >= 8
                && ((intensity >= 27 && r >= b + 9) || contrast >= 12)
            {
                supported = true;
            }
        }
        if supported {
            dim += 1;
            gap = 0;
        } else {
            gap += 1;
            longest_gap = longest_gap.max(gap);
        }
    }
    // Require sustained evidence, not an isolated crossing or two dim
    // fragments on an otherwise missing/obscured connection.
    dim * 100 >= count * 80 && longest_gap <= (count / 10).max(3)
}

fn link_evidence(
    image: &RgbImage,
    p: Point,
    q: Point,
    center: Option<LinkCenter>,
    radius_p: IconRadii,
    radius_q: IconRadii,
    unit: f64,
    surface: TreeSurface,
    hover: bool,
) -> LinkEvidence {
    let Some(path) = LinkPath::new(p, q, center) else {
        return LinkEvidence::Unknown;
    };
    let length = path.length();
    let margin = unit.max(1.5);
    let start = radius_p.core + margin;
    let end = length - radius_q.core - margin;
    // A hover can sit immediately outside the card. Test the whole pixel
    // corridor between its exposed rims, including the rounded flank samples.
    let (from, to, pad) = if hover {
        (start, end, 2.6 * unit + 0.5)
    } else {
        (0., length, 5. * unit)
    };
    if !length.is_finite()
        || end - start < (3.2 * unit).max(3.5)
        || length > 0.8 * image.height() as f64
        || path.section_touches_tooltip(
            surface,
            f64::from(image.width()),
            f64::from(image.height()),
            pad,
            from,
            to,
        )
    {
        return LinkEvidence::Unknown;
    }
    let count = (((end - start) / unit).ceil() as usize + 1).clamp(5, 80);
    let mut bright = 0;
    let mut dim = 0;
    let mut possible_bright = 0;
    // At distant zoom the native guide paints cyan rails across the metal.
    // Under those rails even a spent path can have a subdued gold center.
    let mut guided_gold = 0;
    let mut paired_rails = 0;
    let mut gap = 0;
    let mut longest_gap = 0;
    for i in 0..count {
        let distance = start + (end - start) * i as f64 / (count - 1) as f64;
        let (point, normal) = path.sample(distance);
        if !surface.contains(
            point.x,
            point.y,
            image.width() as f64,
            image.height() as f64,
            if hover { pad } else { 2.7 * unit },
        ) {
            return LinkEvidence::Unknown;
        }
        let sample = |offset: f64| {
            sample_rgb(
                image,
                point.x + normal.x * offset,
                point.y + normal.y * offset,
            )
        };
        let center = [-0.85, 0.0, 0.85]
            .into_iter()
            .map(|v| sample(v * unit))
            .max_by_key(|&rgb| luminance(rgb))
            .unwrap();
        let flank = luminance(sample(2.6 * unit)).max(luminance(sample(-2.6 * unit)));
        let intensity = luminance(center);
        let [r, g, b] = center.map(i32::from);
        // Gold active links (with white hot centers); red/green weapon-set
        // effects without independently confirmed link colors remain unknown.
        let active = r > 130 && g > 105 && b > 55 && r > b + 18 && r >= g - 8;
        let hot_stroke = active && intensity - flank > 40;
        if hot_stroke {
            gap = 0;
        } else if surface.game() == Game::Poe2 {
            let gold = [-1.5, -0.75, 0., 0.75, 1.5].into_iter().any(|offset| {
                let [r, g, b] = sample(offset * unit).map(i32::from);
                r >= 74 && g >= 58 && r >= g + 3 && g >= b + 10
            });
            let rail = |side: f64| {
                [1., 1.5, 2., 2.5].into_iter().any(|offset| {
                    let [r, g, b] = sample(side * offset * unit).map(i32::from);
                    g - r >= 24 && b - r >= 32 && b >= 59
                })
            };
            let left = gold && rail(-1.);
            let right = gold && rail(1.);
            if left || right {
                guided_gold += 1;
                paired_rails += usize::from(left && right);
                gap = 0;
            } else {
                gap += 1;
                longest_gap = longest_gap.max(gap);
            }
        }
        if possible_active_pixel(center) {
            possible_bright += 1;
        }
        if hot_stroke {
            bright += 1;
        } else if (27..=105).contains(&intensity)
            && r >= g - 3
            && r > b + 8
            && intensity - flank >= 8
        {
            dim += 1;
        }
    }
    if bright * 5 >= count * 4
        || (count >= 12
            && (guided_gold + bright) * 5 >= count * 4
            && paired_rails * 5 >= count
            && longest_gap <= (count / 8).max(2))
    {
        LinkEvidence::Bright
    } else if (dim * 5 >= count * 4 && possible_bright == 0)
        || interior_dim_link(image, path, radius_p.core, radius_q.core, unit, surface)
        || ((radius_p.outer > radius_p.core || radius_q.outer > radius_q.core)
            // Do not trim away most of a short link to evade a colored
            // segment. The long middle corridor must remain visible.
            && length - (radius_p.outer+radius_q.outer)*1.65-3.0*unit >=
                (length*0.40).max(8.0*unit)
            && interior_dim_link(image,path,radius_p.outer,radius_q.outer,unit,surface))
    {
        LinkEvidence::Dim
    } else {
        LinkEvidence::Unknown
    }
}

fn frame_link_bands(scale: f64, unit: f64) -> (f64, f64) {
    // Rendered connection strokes can be offset slightly from the
    // center-to-center geometry, and become wider at close zoom.
    (
        (scale * 23.).clamp(2.2 * unit, 5.5 * unit),
        (scale * 35.).clamp(2.2 * unit, 9. * unit),
    )
}

/// Largest perpendicular sampling footprint of a connection. Share this
/// bound with tooltip-transition invalidation in the allocation cache.
pub fn allocation_link_sample_extent(scale: f64, height: u32) -> f64 {
    let unit = (f64::from(height) / 720.0).clamp(0.75, 3.);
    let (band, flank) = frame_link_bands(scale, unit);
    (band + flank + unit).max(5. * unit)
}

fn hot_link_pixel(rgb: [u8; 3], shade: i32) -> bool {
    let [r, g, b] = rgb.map(i32::from);
    r >= 160 - shade
        && g >= 125 - shade
        && b >= 65 - shade / 2
        && r >= g - 8
        && r - b >= 18
        && luminance(rgb) >= 145 - shade
}

/// In a lit cluster the edge of the blue light and the edge of the inset
/// glyph can both look like circular rims. Once an allocation is verified,
/// measure the metal itself to locate the ends of a short connecting stroke.
fn allocated_metal_extent(
    image: &RgbImage,
    p: Point,
    scale: f64,
    separation: f64,
    unit: f64,
    surface: TreeSurface,
) -> Option<[IconRadii; 2]> {
    let limit = max_scale_aware_icon_radius(scale, unit).min(separation * 0.46);
    let step = (0.5 * unit).max(scale * 3.);
    let mut r = (scale * 27.).max(2. * unit);
    let mut outer = None;
    let mut antialiased = None;
    let mut previous = 0;
    let surrounds = |mask: u16| {
        mask.count_ones() >= 8 && (0..4).all(|quadrant| mask & (0xf << (quadrant * 4)) != 0)
    };
    while r <= limit {
        if !surface.contains(
            p.x,
            p.y,
            image.width() as f64,
            image.height() as f64,
            r + unit,
        ) {
            break;
        }
        let mut ring = 0u16;
        for (i, (dx, dy)) in RING_DIRECTIONS.iter().enumerate() {
            if warm_rim_pixel(sample_rgb(image, p.x + r * dx, p.y + r * dy)) {
                ring |= 1 << i;
            }
        }
        if surrounds(ring) {
            outer = Some(r);
        } else if surrounds(ring | previous) {
            // A subpixel rim may fall on alternating sides of two adjacent radii.
            antialiased = Some(r);
        }
        previous = ring;
        r += step;
    }
    // A sampled ring ends between the last supported radius and the next
    // one. Either boundary can clip the whole stroke in a three-pixel gap.
    outer.or(antialiased).map(|radius| {
        [radius, (radius + step).min(limit)].map(|outer| IconRadii {
            core: outer - step,
            outer,
        })
    })
}

/// A blue cluster effect can turn the entire gold stroke white. Sample the
/// red channel across the stroke: it still peaks on the path when the blue
/// channel saturates. A second parallel ray can brighten the far shoulder,
/// so look for the local valley on each side of the same center pixel.
fn glow_ridge_support(
    image: &RgbImage,
    samples: &[(Point, Point)],
    bias: f64,
    flank: f64,
    unit: f64,
) -> bool {
    let mut bilateral = 0;
    let mut supported = 0;
    let mut blue = 0;
    let mut gap = 0;
    let mut longest_gap = 0;
    for &(p, normal) in samples {
        let sample = |d: f64| sample_rgb(image, p.x + normal.x * d, p.y + normal.y * d);
        let mut strong = false;
        let mut ridge = false;
        let mut cool = false;
        for jitter in [-0.45, 0., 0.45] {
            let d = bias + jitter * unit;
            let [r, g, b] = sample(d).map(i32::from);
            let warm = r >= 130 && g >= 100 && b >= 50 && r >= g - 8 && r - b >= 18;
            let pale = r >= 140 && g >= 140 && b >= 150 && r + 85 >= b;
            if !warm && !pale {
                continue;
            }
            let near = [sample(d - 0.52 * flank), sample(d + 0.52 * flank)];
            let valley = |sign: f64, near| {
                [
                    near,
                    sample(d + sign * 0.75 * flank),
                    sample(d + sign * flank),
                ]
                .into_iter()
                .min_by_key(|rgb| rgb[0])
                .unwrap()
            };
            let sides = [valley(-1., near[0]), valley(1., near[1])];
            let blue_flank = sides
                .iter()
                .any(|v| i32::from(v[2]) - i32::from(v[0]) >= 35);
            let [left, right] = sides.map(|v| r - i32::from(v[0]));
            let washed_out = pale && blue_flank && r >= 202;
            if (warm || blue_flank)
                && left.max(right) >= 60
                && (left.min(right) >= 16 || washed_out)
            {
                ridge = true;
                cool |= blue_flank;
                // A broad white patch can darken at both distant shoulders.
                // A narrow stroke also falls off within half a flank width.
                strong |= left.min(right) >= 35 && near.iter().any(|v| r - i32::from(v[0]) >= 35);
            }
        }
        if ridge {
            supported += 1;
            bilateral += usize::from(strong);
            blue += usize::from(cool);
            gap = 0;
        } else {
            gap += 1;
            longest_gap = longest_gap.max(gap);
        }
    }
    let count = samples.len();
    blue * 4 >= count
        && supported * 4 >= count * 3
        && bilateral * 5 >= count * 3
        && longest_gap <= (count / 5).max(2)
}

/// In a short gap even a diagonal crossing can supply several bright
/// longitudinal samples. Examine the actual distinct hot pixels around
/// that gap, outside both icon disks, to reject a transverse stroke.
fn short_link_axis_support(
    image: &RgbImage,
    path: LinkPath,
    radii: (IconRadii, IconRadii),
    interval: (f64, f64),
    bias: f64,
    flank: f64,
    unit: f64,
    surface: TreeSurface,
    shade: i32,
) -> bool {
    let (start, end) = interval;
    let (middle, normal) = path.sample((start + end) * 0.5);
    let tangent = Point {
        x: normal.y,
        y: -normal.x,
    };
    let a = path.sample(0.).0;
    let b = path.sample(path.length()).0;
    let half = (end - start) * 0.5 + 0.5 * unit;
    let side = flank + 0.75 * unit;
    let extent = half.hypot(bias.abs() + side);
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let mut min_along = f64::INFINITY;
    let mut max_along = f64::NEG_INFINITY;
    let mut min_across = f64::INFINITY;
    let mut max_across = f64::NEG_INFINITY;
    let inside = |point: Point, center: Point, radii: IconRadii| {
        point.distance2(center) < (radii.outer - 0.25 * unit).max(radii.core).powi(2)
    };
    for y in (middle.y - extent).floor() as i32..=(middle.y + extent).ceil() as i32 {
        for x in (middle.x - extent).floor() as i32..=(middle.x + extent).ceil() as i32 {
            let point = Point {
                x: f64::from(x),
                y: f64::from(y),
            };
            let dx = point.x - middle.x;
            let dy = point.y - middle.y;
            let along = dx * tangent.x + dy * tangent.y;
            let across = dx * normal.x + dy * normal.y;
            if along.abs() > half
                || (across - bias).abs() > side
                || inside(point, a, radii.0)
                || inside(point, b, radii.1)
            {
                continue;
            }
            if !surface.contains(point.x, point.y, w, h, 0.) {
                return false;
            }
            if hot_link_pixel(sample_rgb(image, point.x, point.y), shade) {
                min_along = min_along.min(along);
                max_along = max_along.max(along);
                min_across = min_across.min(across);
                max_across = max_across.max(across);
            }
        }
    }
    let longitudinal = max_along - min_along;
    let transverse = max_across - min_across;
    // The gap must demonstrate a longitudinal stroke, not a nearly
    // square cluster of only two or three aliased crossing pixels.
    longitudinal >= 0.9 * unit && transverse <= longitudinal * 0.72 + 0.15 * unit
}

/// Recover a genuinely lit connection between two already verified
/// allocated frames. This does not establish either endpoint's allocation:
/// a narrow corridor between large rims may otherwise be inconclusive.
fn bright_link_between_allocated_frames(
    image: &RgbImage,
    path: LinkPath,
    radii: (IconRadii, IconRadii),
    scale: f64,
    unit: f64,
    surface: TreeSurface,
    green_metal: bool,
) -> bool {
    let length = path.length();
    let (a, b) = radii;
    // Exclude the actual outer metal frames instead of their inner glyphs.
    // Allow a fraction of a sampled pixel of rim-location uncertainty,
    // but never start inside the independently detected icon core.
    let trim = |r: IconRadii| (r.outer - 0.25 * unit).max(r.core + 0.2 * unit);
    let start = trim(a);
    let end = length - trim(b);
    let corridor = end - start;
    let short = corridor <= 5. * unit;
    let (band, flank) = frame_link_bands(scale, unit);
    let band = band.min(length * 0.24);
    let reach = band + flank + unit;
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    if corridor < 1.8 * unit || length > h * 0.8 || path.touches_tooltip(surface, w, h, reach) {
        return false;
    }
    let poe2 = surface.game() == Game::Poe2;
    // Converging paths and the edges of the icon can contaminate the first
    // sampled pixels. Keep the short-gap checks intact when space is tight.
    let inset = if poe2 {
        ((corridor - 5. * unit) * 0.5).clamp(0., 1.5 * unit)
    } else {
        0.
    };
    let (start, end) = (start + inset, end - inset);
    let corridor = end - start;
    let count = ((corridor / (0.5 * unit)).ceil() as usize + 1).clamp(4, 100);
    let step = corridor / (count - 1) as f64;
    let samples: Vec<_> = (0..count)
        .map(|i| path.sample(start + i as f64 * step))
        .collect();
    if samples
        .iter()
        .any(|(p, _)| !surface.contains(p.x, p.y, w, h, reach))
    {
        return false;
    }
    if !short && green_metal && poe2_weapon_sets::green_stroke(image, &samples, unit) {
        return true;
    }
    // Search a single narrow, consistent offset along the exact public
    // line/arc. Choosing a different bright crossing at every station
    // would let unrelated gold decorations imitate a connection.
    let offsets = (band / (0.45 * unit)).ceil() as i32;
    for offset in -offsets..=offsets {
        let bias = band * f64::from(offset) / f64::from(offsets.max(1));
        let mut hits = 0usize;
        let mut first_station = None;
        let mut last_station = None;
        let mut largest_gap = 0usize;
        let mut first_pixel = None;
        let mut distinct_pixels = false;
        for (station, &(p, normal)) in samples.iter().enumerate() {
            let sample = |d: f64| sample_rgb(image, p.x + d * normal.x, p.y + d * normal.y);
            let pixel = [-0.4, 0., 0.4].into_iter().find_map(|jitter| {
                let d = bias + jitter * unit;
                let rgb = sample(d);
                let side = luminance(sample(d - flank)).max(luminance(sample(d + flank)));
                (hot_link_pixel(rgb, 0) && luminance(rgb) - side >= 48).then(|| {
                    (
                        (p.x + d * normal.x).round() as i32,
                        (p.y + d * normal.y).round() as i32,
                    )
                })
            });
            if let Some(pixel) = pixel {
                hits += 1;
                first_station.get_or_insert(station);
                if let Some(last) = last_station {
                    largest_gap = largest_gap.max(station - last - 1);
                }
                last_station = Some(station);
                if let Some(first) = first_pixel {
                    distinct_pixels |= first != pixel;
                } else {
                    first_pixel = Some(pixel);
                }
            }
        }
        // An isolated downsampled dark pixel can interrupt a real
        // connection. Require broad overall coverage and bounded interior
        // gaps rather than an unrealistically uninterrupted hot core.
        // A very short exposed corridor still needs distinct, separated
        // hot pixels, not repeated samples of the same frame pixel.
        let required = if short { 50 } else { 80 };
        let gap_limit = if short { 1 } else { (count / 10).max(2) };
        // The stroke still needs a hot core. Its antialiased edge can
        // establish the direction when only a few distinct pixels are visible.
        let axis = |shade| {
            short_link_axis_support(
                image,
                path,
                radii,
                (start, end),
                bias,
                flank,
                unit,
                surface,
                shade,
            )
        };
        if distinct_pixels
            && hits * 100 >= count * required
            && largest_gap <= gap_limit
            && first_station
                .zip(last_station)
                .is_some_and(|(first, last)| (last - first) as f64 * step >= 1.0 * unit)
            && (!short || axis(0) || (poe2 && axis(12)))
        {
            return true;
        }
    }
    // The weaker color cue is only credible close to the registered path
    // and over a long enough visible stretch to distinguish a crossing.
    poe2 && !short
        && (-offsets..=offsets).any(|offset| {
            let bias = band * f64::from(offset) / f64::from(offsets.max(1));
            bias.abs() <= 1.5 * unit && glow_ridge_support(image, &samples, bias, flank, unit)
        })
}

/// Public passive-tree edge geometry. A center specifies a circular arc.
#[derive(Clone, Copy, Debug)]
pub struct WorldEdge {
    pub from: u32,
    pub to: u32,
    pub center: Option<(f64, f64)>,
    pub shared_orbit: bool,
}

impl From<&crate::build::TreeEdge> for WorldEdge {
    fn from(edge: &crate::build::TreeEdge) -> Self {
        Self {
            from: edge.from,
            to: edge.to,
            center: edge.center,
            shared_orbit: edge.shared_orbit,
        }
    }
}

/// Current-frame evidence for a verified projected node. A partial dim
/// observation cannot establish a new unallocated node. It can only
/// corroborate continuity of an already-confirmed state when zoom/pan
/// crops genuinely hidden neighbors from the viewport.
#[derive(Clone, Copy, Debug)]
pub struct AllocationObservation {
    pub node: VisibleNode,
    pub partial_dim: bool,
}

/// Separately verified node and connection states. Two independently
/// allocated nodes need not have an active edge between them.
#[derive(Default)]
pub struct AllocationScan {
    pub observations: Vec<AllocationObservation>,
    pub links: std::collections::HashMap<(u32, u32), LinkEvidence>,
}

/// Compare the verified projection against rendered icons and its exact
/// public straight/arc connections. Unsupported edges remain unknown.
pub fn observe_nodes_with_edges(
    image: &RgbImage,
    nodes: &[WorldNode],
    edges: &[WorldEdge],
    registration: &Registration,
) -> Vec<AllocationObservation> {
    let Some(surface) = passive_tree_surface(image) else {
        return Vec::new();
    };
    observe_nodes_with_edges_in(image, nodes, edges, registration, surface)
}

/// Reuse the surface identified by the capture thread for this exact frame.
pub fn observe_nodes_with_edges_in(
    image: &RgbImage,
    nodes: &[WorldNode],
    edges: &[WorldEdge],
    registration: &Registration,
    surface: TreeSurface,
) -> Vec<AllocationObservation> {
    scan_nodes_with_edges_in(image, nodes, edges, registration, surface).observations
}

/// Reuse a verified current-frame surface and retain exact edge evidence
/// for Actual mode's path comparison.
pub fn scan_nodes_with_edges_in(
    image: &RgbImage,
    nodes: &[WorldNode],
    edges: &[WorldEdge],
    registration: &Registration,
    surface: TreeSurface,
) -> AllocationScan {
    scan_tree_allocations(image, nodes, edges, registration, surface, None)
}

/// In the classic tree mastery edges describe unlock requirements. Their
/// decorated buttons show whether a point was spent independently of these edges.
pub fn scan_tree_allocations(
    image: &RgbImage,
    nodes: &[WorldNode],
    edges: &[WorldEdge],
    registration: &Registration,
    surface: TreeSurface,
    graph: Option<&crate::build::TreeGraph>,
) -> AllocationScan {
    scan_allocations(image, nodes, edges, registration, surface, graph, None)
}

/// Read the PoE2 passive under a native tooltip from this capture. Only the
/// selected icon and the icons at the ends of its incident paths need sampling.
pub fn poe2_tooltip_node(
    image: &RgbImage,
    nodes: &[WorldNode],
    edges: &[WorldEdge],
    reg: &Registration,
    surface: TreeSurface,
    pointer: [f64; 2],
) -> Option<VisibleNode> {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let (x, y) = (pointer[0] * w, pointer[1] * h);
    if surface.game() != Game::Poe2 {
        return None;
    }
    surface.tooltip_bounds_near(x, y, w, h)?;
    let mut nearest = None;
    let mut first = f64::INFINITY;
    let mut second = f64::INFINITY;
    for node in nodes {
        let (cx, cy) = reg.position(node.x, node.y);
        let distance = (cx - x).powi(2) + (cy - y).powi(2);
        if distance < first {
            second = first;
            first = distance;
            nearest = Some(node);
        } else {
            second = second.min(distance);
        }
    }
    let unit = (h / 720.).clamp(0.75, 3.);
    let distance = first.sqrt();
    if distance > max_scale_aware_icon_radius(reg.scale, unit) + 0.5 * unit
        || second.sqrt() - distance <= 1.5 * unit
    {
        return None;
    }
    scan_allocations(
        image,
        nodes,
        edges,
        reg,
        surface,
        None,
        Some((nearest?, distance)),
    )
    .observations
    .first()
    .map(|o| o.node)
}

fn scan_allocations(
    image: &RgbImage,
    nodes: &[WorldNode],
    edges: &[WorldEdge],
    registration: &Registration,
    surface: TreeSurface,
    graph: Option<&crate::build::TreeGraph>,
    hover: Option<(&WorldNode, f64)>,
) -> AllocationScan {
    use std::collections::{HashMap, HashSet};
    if !surface.can_project()
        || !registration.scale.is_finite()
        || registration.scale <= 0.0
        || !registration.tx.is_finite()
        || !registration.ty.is_finite()
    {
        return AllocationScan::default();
    }
    let unit = (image.height() as f64 / 720.0).clamp(0.75, 3.0);
    let (width, height) = (image.width() as f64, image.height() as f64);
    let positions: HashMap<_, _> = nodes
        .iter()
        .filter_map(|node| {
            let (x, y) = registration.position(node.x, node.y);
            (x.is_finite() && y.is_finite()).then_some((node.id, Point { x, y }))
        })
        .collect();
    let mut projected: Vec<_> = positions
        .iter()
        .filter_map(|(&id, &p)| {
            surface
                .contains(p.x, p.y, width, height, 3.0 * unit)
                .then_some((id, p))
        })
        .collect();
    projected.sort_unstable_by(|a, b| a.1.x.total_cmp(&b.1.x));
    let mut ambiguous = HashSet::new();
    for (i, &(id, p)) in projected.iter().enumerate() {
        for &(other, q) in &projected[i + 1..] {
            if q.x - p.x > 1.5 * unit {
                break;
            }
            if p.distance2(q) <= (1.5 * unit).powi(2) {
                ambiguous.insert(id);
                ambiguous.insert(other);
            }
        }
    }
    let mut icons = HashMap::new();
    for node in nodes {
        if hover.is_some_and(|(hit, _)| hit.id != node.id && !hit.neighbors.contains(&node.id)) {
            continue;
        }
        if ambiguous.contains(&node.id) {
            continue;
        }
        let Some(&p) = positions.get(&node.id) else {
            continue;
        };
        let hit = hover.filter(|(hit, _)| hit.id == node.id);
        let pad = if hit.is_some() { 0. } else { 3. * unit };
        if surface.contains(p.x, p.y, width, height, pad) {
            // Restrict any outer-rim candidate to this node's local
            // projected neighborhood, including unrelated nearby nodes.
            let reach = (registration.scale * 110.0).clamp(3.0 * unit, 45.0 * unit) * 2.2;
            let left = projected.partition_point(|&(_, other)| other.x < p.x - reach);
            let separation = projected[left..]
                .iter()
                .take_while(|&&(_, other)| other.x <= p.x + reach)
                .filter(|&&(id, _)| id != node.id)
                .map(|&(_, other)| p.distance2(other))
                .min_by(f64::total_cmp)
                .unwrap_or(f64::INFINITY)
                .sqrt();
            let radius = icon_radii(image, p, unit, registration.scale, separation, surface)
                .filter(|r| hit.is_none_or(|(_, d)| d <= r.outer + 0.5 * unit))
                .or_else(|| {
                    let (_, distance) = hit?;
                    let limit = max_scale_aware_icon_radius(registration.scale, unit)
                        .min(separation * 0.46);
                    exposed_tooltip_rim(image, p, unit, limit, surface)
                        .filter(|r| distance <= r.outer + 0.5 * unit)
                });
            if let Some(radius) = radius {
                icons.insert(node.id, (p, radius, separation));
            }
        }
    }

    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let mut geometry = HashMap::new();
    let mut ambiguous_edges = HashSet::new();
    for edge in edges {
        if hover.is_some_and(|(hit, _)| edge.from != hit.id && edge.to != hit.id) {
            continue;
        }
        if edge.from == edge.to {
            continue;
        }
        let k = key(edge.from, edge.to);
        let center = edge.center.map(|(x, y)| {
            let (x, y) = registration.position(x, y);
            LinkCenter {
                point: Point { x, y },
                shared_orbit: edge.shared_orbit,
            }
        });
        if geometry.insert(k, center).is_some() {
            ambiguous_edges.insert(k);
        }
    }
    let mut links = HashMap::new();
    let mut weapon_sets = poe2_weapon_sets::WeaponSetScan::default();
    let mut result = Vec::new();
    let classic_surface = surface.game() == Game::Poe1;
    let classic = graph.filter(|g| classic_surface && g.game == Game::Poe1);
    let poe2 = graph.filter(|g| !classic_surface && g.game == Game::Poe2);
    let mastery = |id: &u32| classic.is_some_and(|g| g.nodes.get(id).is_some_and(|n| n.is_mastery));
    for node in nodes {
        if hover.is_some_and(|(hit, _)| hit.id != node.id) {
            continue;
        }
        let Some(&(p, r, separation)) = icons.get(&node.id) else {
            continue;
        };
        if mastery(&node.id) {
            result.push(AllocationObservation {
                node: VisibleNode {
                    id: node.id,
                    x: p.x,
                    y: p.y,
                    allocation: poe1_mastery::allocation(
                        image,
                        p,
                        registration.scale,
                        separation,
                        surface,
                    ),
                },
                partial_dim: false,
            });
            continue;
        }
        let mut any_bright = false;
        let mut all_dim = true;
        let mut observed_edge = false;
        let mut visible_dim = 0usize;
        let mut cropped = 0usize;
        let mut unresolved = false;
        for &id in &node.neighbors {
            if id == node.id || mastery(&id) {
                continue;
            }
            let k = key(node.id, id);
            let evidence = if let Some(&(q, s, separation_q)) = icons.get(&id) {
                if ambiguous_edges.contains(&k) {
                    LinkEvidence::Unknown
                } else {
                    // TreeGraph already resolves both public explicit arcs
                    // and default shared orbits. Do not guess a curve from
                    // pixel colors for a remaining straight connection.
                    let center = geometry.get(&k).copied().flatten();
                    *links.entry(k).or_insert_with(|| {
                        let state = link_evidence(
                            image,
                            p,
                            q,
                            center,
                            r,
                            s,
                            unit,
                            surface,
                            hover.is_some(),
                        );
                        if classic_surface || state == LinkEvidence::Bright {
                            return state;
                        }
                        weapon_sets.connection(
                            image,
                            registration.scale,
                            unit,
                            surface,
                            [(node.id, p, separation), (id, q, separation_q)],
                            center,
                            state,
                        )
                    })
                }
            } else {
                // Missing evidence in the playable canvas is not a
                // cropped endpoint. Only an actual public position
                // outside the unpadded content/HUD mask qualifies.
                if !ambiguous_edges.contains(&k)
                    && positions.get(&id).is_some_and(|q| {
                        !surface.contains(q.x, q.y, width, height, 0.0)
                            && !surface.tooltip_occludes(q.x, q.y, width, height, 0.0)
                            && incident_prefix_clear(
                                image,
                                p,
                                *q,
                                geometry.get(&k).copied().flatten(),
                                r.outer,
                                unit,
                                surface,
                            )
                    })
                {
                    cropped += 1;
                } else {
                    unresolved = true;
                }
                LinkEvidence::Unknown
            };
            if icons.contains_key(&id) {
                match evidence {
                    LinkEvidence::Dim => visible_dim += 1,
                    LinkEvidence::Unknown => unresolved = true,
                    LinkEvidence::Bright => {}
                }
            }
            observed_edge = true;
            any_bright |= evidence == LinkEvidence::Bright;
            all_dim &= evidence == LinkEvidence::Dim;
        }
        let partial_candidate = cropped > 0 && visible_dim > 0 && !unresolved && !any_bright;
        let muted = !any_bright
            && (all_dim || partial_candidate)
            && icon_is_muted(image, p, r.outer, surface);
        let frame = if any_bright || weapon_sets.allocated.contains(&node.id) {
            FrameEvidence::Allocated
        } else if classic_surface {
            poe1_allocation::frame(
                image,
                p,
                registration.scale,
                separation,
                surface,
                classic.and_then(|g| g.nodes.get(&node.id)),
            )
        } else if allocated_icon_frame(image, p, r, unit, registration.scale, separation, surface) {
            FrameEvidence::Allocated
        } else if observed_edge && all_dim && muted {
            FrameEvidence::Unknown
        } else {
            inactive_icon_frame(
                image,
                p,
                r,
                unit,
                registration.scale,
                separation,
                surface,
                observed_edge,
            )
            .unwrap_or(FrameEvidence::Unknown)
        };
        let inactive_frame = match frame {
            FrameEvidence::Unallocated(radius) | FrameEvidence::Available(radius) => {
                node.neighbors.iter().all(|&id| {
                    if mastery(&id) {
                        return true;
                    }
                    let k = key(node.id, id);
                    let dim_link = links.get(&k) == Some(&LinkEvidence::Dim);
                    if classic_surface && dim_link {
                        return true;
                    }
                    if id == node.id || ambiguous.contains(&id) || ambiguous_edges.contains(&k) {
                        return false;
                    }
                    let Some(&q) = positions.get(&id) else {
                        // Class starts and mastery labels are not in
                        // the playable-node world. The frame itself
                        // can still provide independent evidence.
                        return true;
                    };
                    let Some(path) = LinkPath::new(p, q, geometry.get(&k).copied().flatten())
                    else {
                        return false;
                    };
                    // Check the exposed incident prefix for a
                    // contradictory lit/weapon-set connection.
                    // A short gap need not contain a full dim link.
                    let start = radius.max(r.outer) + unit;
                    // With two known rims, the exposed gap may lie
                    // entirely on the far side of the midpoint.
                    let end = icons.get(&id).map_or(path.length() * 0.5, |(_, other, _)| {
                        path.length() - other.outer - unit
                    });
                    let (band, _) = frame_link_bands(registration.scale, unit);
                    let offsets = (band / (0.5 * unit)).ceil() as i32;
                    let mut d = start;
                    while d <= end {
                        let (point, normal) = path.sample(d);
                        if surface.tooltip_occludes(point.x, point.y, width, height, band + unit) {
                            return false;
                        }
                        if !surface.contains(point.x, point.y, width, height, band + unit) {
                            break;
                        }
                        if (-offsets..=offsets).any(|offset| {
                            let offset = band * f64::from(offset) / f64::from(offsets.max(1));
                            let rgb = sample_rgb(
                                image,
                                point.x + normal.x * offset,
                                point.y + normal.y * offset,
                            );
                            // At far zoom the copper pulse can spill one sampled
                            // pixel past its measured rim onto a verified dim path.
                            let rim_pixel = matches!(frame, FrameEvidence::Available(_))
                                && dim_link
                                && d <= start + unit
                                && copper_rim_pixel(rgb);
                            possible_active_pixel(rgb) && !rim_pixel
                        }) {
                            return false;
                        }
                        d += 0.75 * unit;
                    }
                    true
                })
            }
            _ => false,
        };
        let unchosen_attribute = || {
            let slot = poe2.and_then(|g| g.nodes.get(&node.id));
            if visible_dim == 0
                || !slot.is_some_and(|n| n.is_generic_attribute)
                || !unchosen_attribute_glyph(image, p, registration.scale, separation, surface)
            {
                return false;
            }
            node.neighbors.iter().all(|id| {
                let pair = key(node.id, *id);
                if ambiguous_edges.contains(&pair) || ambiguous.contains(id) {
                    return false;
                }
                if links.get(&pair) == Some(&LinkEvidence::Dim) {
                    return true;
                }
                let Some(&q) = positions.get(id) else {
                    return true; // A class start has no playable icon.
                };
                let center = geometry.get(&pair).copied().flatten();
                // A jewel radius can cross one end. A weapon-set stroke
                // follows the path out of both rims.
                incident_prefix_clear(image, p, q, center, r.outer, unit, surface)
                    || icons.get(id).is_some_and(|(_, other, _)| {
                        incident_prefix_clear(image, q, p, center, other.outer, unit, surface)
                    })
            })
        };
        let allocation = if matches!(frame, FrameEvidence::Allocated) {
            Allocation::Allocated
        } else if (observed_edge && all_dim && muted) || inactive_frame || unchosen_attribute() {
            Allocation::Unallocated
        } else {
            Allocation::Unknown
        };
        result.push(AllocationObservation {
            node: VisibleNode {
                id: node.id,
                x: p.x,
                y: p.y,
                allocation,
            },
            partial_dim: allocation == Allocation::Unknown && partial_candidate && muted,
        });
    }
    let allocated: HashSet<_> = result
        .iter()
        .filter(|n| n.node.allocation == Allocation::Allocated)
        .map(|n| n.node.id)
        .collect();
    let mut metal_extents = HashMap::new();
    let mut metal_extent = |id| {
        *metal_extents.entry(id).or_insert_with(|| {
            let (p, original, separation) = icons[&id];
            allocated_metal_extent(image, p, registration.scale, separation, unit, surface)
                .unwrap_or([original; 2])
        })
    };
    for (key, evidence) in &mut links {
        if *evidence != LinkEvidence::Unknown
            || !allocated.contains(&key.0)
            || !allocated.contains(&key.1)
        {
            continue;
        }
        let Some(&(p, a, _)) = icons.get(&key.0) else {
            continue;
        };
        let Some(&(q, b, _)) = icons.get(&key.1) else {
            continue;
        };
        let Some(path) = LinkPath::new(p, q, geometry.get(key).copied().flatten()) else {
            continue;
        };
        let green_metal = !classic_surface && weapon_sets.has_green_metal(*key);
        let lit = |radii| {
            bright_link_between_allocated_frames(
                image,
                path,
                radii,
                registration.scale,
                unit,
                surface,
                green_metal,
            )
        };
        if lit((a, b))
            || (!classic_surface && {
                let a_limits = metal_extent(key.0);
                let b_limits = metal_extent(key.1);
                a_limits.iter().any(|&left| {
                    b_limits
                        .iter()
                        .any(|&right| (left, right) != (a, b) && lit((left, right)))
                })
            })
        {
            *evidence = LinkEvidence::Bright;
        }
    }
    AllocationScan {
        observations: result,
        links,
    }
}

/// Strict allocation classifications, without continuity-only evidence.
pub fn visible_nodes_with_edges(
    image: &RgbImage,
    nodes: &[WorldNode],
    edges: &[WorldEdge],
    registration: &Registration,
) -> Vec<VisibleNode> {
    observe_nodes_with_edges(image, nodes, edges, registration)
        .into_iter()
        .map(|o| o.node)
        .collect()
}

/// Straight-link evidence when arc geometry is unavailable.
pub fn visible_nodes(
    image: &RgbImage,
    nodes: &[WorldNode],
    registration: &Registration,
) -> Vec<VisibleNode> {
    visible_nodes_with_edges(image, nodes, &[], registration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn filtered_neighbors_match_a_full_search_including_close_pairs_and_ties() {
        let mut world: Vec<_> = (0..28)
            .map(|i| Point {
                x: f64::from(i % 7) * 100.,
                y: f64::from(i / 7) * 100.,
            })
            .collect();
        world.push(Point { x: 1., y: 0. });
        world.sort_by(|a, b| a.x.total_cmp(&b.x));
        let (spacing, filtered) = world_neighbors(&world).unwrap();
        assert_eq!(spacing, 100.);
        let full = nearest_vectors::<K_NEIGHBORS>(&world, spacing * 0.26);
        let offsets =
            |adjacent: &[Vector]| adjacent.iter().map(|v| (v.dx, v.dy)).collect::<Vec<_>>();
        for (actual, expected) in filtered.iter().zip(&full) {
            assert_eq!(offsets(actual), offsets(expected));
        }
        assert!(world_neighbors(&world[..1]).is_none());
    }

    #[test]
    fn sorted_world_lookup_returns_exact_neighbors_for_sparse_and_vertical_clusters() {
        let mut world: Vec<_> = (0..220)
            .map(|i| Point {
                x: f64::from(i % 11),
                y: f64::from((i * 97) % 221) * 400.,
            })
            .collect();
        world.push(Point { x: 1_000., y: 5. });
        world.sort_by(|a, b| a.x.total_cmp(&b.x));
        for points in [&world[..1], &world[..20], &world[..]] {
            for min in [0.001, 200., 50_000.] {
                let exact = nearest_vectors::<24>(points, min);
                let from_strip = nearest_world_vectors::<24>(points, min);
                for (a, b) in exact.iter().zip(&from_strip) {
                    assert!(a
                        .iter()
                        .map(|v| (v.dx, v.dy))
                        .eq(b.iter().map(|v| (v.dx, v.dy))));
                }
            }
        }
    }

    fn scene(width: u32, height: u32) -> RgbImage {
        let mut im = RgbImage::from_pixel(width, height, Rgb([10, 12, 16]));
        let height = height as f64;
        let left = width as f64 / 2.0 - 0.118 * height;
        let right = width as f64 / 2.0 + 0.118 * height;
        for y in (height * 0.01) as u32..(height * 0.039) as u32 {
            for x in left as u32..right as u32 {
                let color = if y as f64 > height * 0.022 && x % 13 < 2 {
                    [86, 61, 30]
                } else {
                    [224, 190, 128]
                };
                im.put_pixel(x, y, Rgb(color));
            }
        }
        // Two bronze point-count bars separated by the darker weapon rows
        // distinguish the passive screen from other dark game interfaces.
        let w = width as f64;
        for (top, bottom) in [(0.018, 0.040), (0.131, 0.161)] {
            for y in (height * top) as u32..(height * bottom) as u32 {
                for x in (w - 0.225 * height) as u32..(w - 0.01 * height) as u32 {
                    im.put_pixel(x, y, Rgb([83, 64, 41]));
                }
            }
        }
        im
    }

    fn paint_circle(im: &mut RgbImage, x: f64, y: f64, radius: f64, rgb: [u8; 3]) {
        let (w, h) = (im.width() as i64, im.height() as i64);
        for i in (x - radius - 1.0) as i64..=(x + radius + 1.0) as i64 {
            for j in (y - radius - 1.0) as i64..=(y + radius + 1.0) as i64 {
                if i < 0 || j < 0 || i >= w || j >= h {
                    continue;
                }
                let d = (i as f64 - x).hypot(j as f64 - y);
                if d <= radius {
                    let color = if d < radius * 0.55 {
                        [rgb[0] / 2, rgb[1] / 2, rgb[2] / 2]
                    } else {
                        rgb
                    };
                    im.put_pixel(i as u32, j as u32, Rgb(color));
                }
            }
        }
    }

    fn paint_link(im: &mut RgbImage, a: (f64, f64), b: (f64, f64), color: [u8; 3]) {
        let len = (a.0 - b.0).hypot(a.1 - b.1);
        for i in 0..=(len * 2.0).ceil() as u32 {
            let f = i as f64 / (len * 2.0).ceil();
            let x = (a.0 + f * (b.0 - a.0)).round() as i64;
            let y = (a.1 + f * (b.1 - a.1)).round() as i64;
            if x >= 0 && y >= 0 && x < im.width() as i64 && y < im.height() as i64 {
                im.put_pixel(x as u32, y as u32, Rgb(color));
            }
        }
    }

    fn graph() -> Vec<WorldNode> {
        let mut nodes = Vec::new();
        let mut rng = 439u32;
        for row in 0..8 {
            for col in 0..10 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = col as f64 * 320.0 + (rng % 150) as f64;
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let y = row as f64 * 290.0 + (rng % 130) as f64;
                let id = (row * 10 + col) as u32;
                let mut neighbors = Vec::new();
                if col > 0 {
                    neighbors.push(id - 1);
                }
                if col < 9 {
                    neighbors.push(id + 1);
                }
                nodes.push(WorldNode {
                    id,
                    x,
                    y,
                    neighbors,
                });
            }
        }
        nodes
    }

    fn render(nodes: &[WorldNode], scale: f64, tx: f64, ty: f64, outliers: bool) -> RgbImage {
        let mut im = scene(820, 550);
        for n in nodes {
            let p = (n.x * scale + tx, n.y * scale + ty);
            if !n.neighbors.is_empty() && n.id % 8 != 2 {
                for m in nodes.iter().filter(|v| n.neighbors.contains(&v.id)) {
                    paint_link(
                        &mut im,
                        p,
                        (m.x * scale + tx, m.y * scale + ty),
                        [51, 42, 32],
                    );
                }
            }
        }
        for n in nodes {
            if n.id % 13 == 3 {
                continue;
            } // Occluded.
            let p = (n.x * scale + tx, n.y * scale + ty);
            paint_circle(
                &mut im,
                p.0,
                p.1,
                if n.id % 7 == 3 { 6.0 } else { 3.7 },
                [87, 77, 67],
            );
        }
        if outliers {
            for i in 0..30 {
                paint_circle(
                    &mut im,
                    40.0 + ((i * 157) % 730) as f64,
                    40.0 + ((i * 97) % 430) as f64,
                    4.0,
                    [113, 106, 97],
                );
            }
        }
        im
    }

    #[test]
    fn recognizes_passive_header_with_dark_tree_backdrop() {
        assert!(is_passive_tree(&scene(1280, 720)));
    }

    // Abstract tooltip geometry, based on rendered header/body boundaries.
    // No native game textures are needed to exercise allocation occlusion.
    fn paint_native_tooltip(im: &mut RgbImage, left: u32, top: u32, w: u32, h: u32) {
        let unit = f64::from(im.height()) / 720.0;
        let header = (38.0 * unit).round() as u32;
        let scale = |n: f64| (n * unit).round() as u32;
        for y in top..top + h {
            for x in left..left + w {
                let dy = y - top;
                let dx = x - left;
                let color = if dy == 0
                    || dy == header
                    || dx == 0 && dy < header
                    || dx == w - 1 && dy < header
                {
                    [86, 81, 59]
                } else if dy == scale(4.0) {
                    [206, 194, 161]
                } else if dy < header {
                    [20, 19, 15]
                } else if (scale(18.0)..header + scale(55.0)).contains(&dy)
                    && dy > header
                    && dy % scale(13.0).max(1) < scale(5.0)
                    && x % scale(9.0).max(1) < scale(3.0)
                    && dx > scale(4.0)
                    && dx < w - scale(4.0)
                {
                    [125, 125, 246]
                } else {
                    [1, 1, 2]
                };
                im.put_pixel(x, y, Rgb(color));
            }
        }
    }

    #[test]
    fn poe2_tooltip_uses_current_exposed_rims_at_the_native_hit_point() {
        let mut image = scene(1280, 720);
        let reg = Registration {
            scale: 0.072,
            tx: 500.,
            ty: 340.,
            confidence: 1.,
        };
        let surface = TreeSurface::default()
            .with_tooltip_fractions([440. / 1280., 210. / 720., 640. / 1280., 320. / 720.])
            .unwrap();
        let mut world = Vec::new();
        for (index, (cx, radius)) in [(500., 5.), (550., 7.5)].into_iter().enumerate() {
            world.push(WorldNode {
                id: index as u32 + 1,
                x: (cx - reg.tx) / reg.scale,
                y: 0.,
                neighbors: vec![2 - index as u32],
            });
            paint_passive_frame(
                &mut image,
                (cx, 340.),
                radius,
                [135, 108, 60],
                [112, 138, 216],
            );
        }
        paint_link(&mut image, (506., 340.), (542., 340.), [225, 184, 123]);
        let hover =
            |x: f64, scene: &RgbImage, camera: &Registration, surface, world: &[WorldNode]| {
                poe2_tooltip_node(scene, world, &[], camera, surface, [x / 1280., 340. / 720.])
                    .map(|n| (n.id, n.allocation))
            };
        assert!(surface.tooltip_occludes(
            500.,
            340.,
            1280.,
            720.,
            allocation_icon_sample_extent(reg.scale, 720)
        ));
        for (x, id) in [(504.8, 1), (557., 2)] {
            assert_eq!(
                hover(x, &image, &reg, surface, &world),
                Some((id, Allocation::Allocated))
            );
        }
        assert_eq!(
            hover(559., &image, &reg, surface, &world),
            None,
            "outside the ring"
        );
        assert_eq!(
            hover(500., &image, &reg, TreeSurface::default(), &world),
            None
        );
        let covered = surface
            .with_tooltip_fractions([0.3, 0.25, 0.45, 0.5])
            .unwrap();
        assert_eq!(hover(500., &image, &reg, covered, &world), None);
        let moved = Registration {
            tx: reg.tx + 20.,
            ..reg
        };
        assert_eq!(
            hover(520., &image, &moved, surface, &world),
            None,
            "no rim in this camera"
        );
        let mut tied = world.clone();
        tied.push(WorldNode {
            id: 3,
            ..world[0].clone()
        });
        assert_eq!(hover(501., &image, &reg, surface, &tied), None);
    }

    #[test]
    fn muted_inset_attribute_tooltip_ends_at_the_edge_above_its_node() {
        let (left, top, right, bottom) = (492, 253, 660, 348);
        let mut image = scene(1280, 720);
        for y in top..bottom {
            for x in left..right {
                let rgb = if y == top {
                    [95, 92, 78]
                } else if y == top + 26 && (left + 18..right - 18).contains(&x) {
                    [59, 59, 53]
                } else if y <= top + 28 {
                    [19, 17, 13]
                } else {
                    [2, 2, 3]
                };
                image.put_pixel(x, y, Rgb(rgb));
            }
        }
        let bare_panel = passive_tree_surface(&image).unwrap();
        assert!(
            bare_panel.tooltip_bounds(1280., 720.).is_none(),
            "metal and a dark rectangle alone"
        );
        for line in [300, 314, 335] {
            for y in line..line + 5 {
                for x in left + 35..right - 35 {
                    if x % 5 < 2 {
                        image.put_pixel(x, y, Rgb([120, 116, 191]));
                    }
                }
            }
        }
        // A nearby tree ornament continues the vertical edge down past the card.
        for y in bottom..bottom + 16 {
            image.put_pixel(right - 1, y, Rgb([2, 2, 4]));
            image.put_pixel(right, y, Rgb([23, 24, 29]));
        }
        // Half-resolution sampling can keep a neutral outer line and a narrower
        // gold inset, with the actual body extending to the outer line.
        for x in left..right {
            image.put_pixel(x, top, Rgb([95, 93, 89]));
            if (left + 19..right - 19).contains(&x) {
                image.put_pixel(x, top + 1, Rgb([46, 42, 30]));
            }
        }
        let surface = passive_tree_surface(&image).unwrap();
        let [l, t, r, b] = surface
            .tooltip_bounds(1280., 720.)
            .expect("native attribute tooltip");
        assert!(l <= f64::from(left) && t <= f64::from(top) && r >= f64::from(right));
        assert!(
            (b - f64::from(bottom)).abs() <= 1.,
            "first exposed row is {bottom}, got {b}"
        );
        assert!(!surface.contains(575., 345., 1280., 720., 0.));
        assert!(surface.contains(575., 352., 1280., 720., 0.));

        let reg = Registration {
            scale: 0.09,
            tx: 575.,
            ty: 352.,
            confidence: 1.,
        };
        let nodes = [
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 500.,
                y: 700.,
                neighbors: vec![1],
            },
        ];
        let other = reg.position(nodes[1].x, nodes[1].y);
        paint_link(&mut image, (575., 352.), other, [225, 184, 123]);
        paint_passive_frame(&mut image, other, 5., [135, 108, 60], [112, 138, 216]);
        let read = |image: &RgbImage| {
            poe2_tooltip_node(
                image,
                &nodes,
                &[],
                &reg,
                surface,
                [575. / 1280., 352. / 720.],
            )
            .map(|n| (n.id, n.allocation))
        };
        assert_eq!(
            read(&image),
            None,
            "one exposed link cannot identify a node"
        );
        paint_passive_frame(
            &mut image,
            (575., 352.),
            4.5,
            [135, 108, 60],
            [112, 138, 216],
        );
        assert_eq!(
            read(&image),
            Some((1, Allocation::Allocated)),
            "visible rim and lit incident path"
        );
    }

    #[test]
    fn tooltip_frame_cannot_supply_allocated_link_or_icon_evidence() {
        let mut im = scene(1280, 720);
        paint_native_tooltip(&mut im, 330, 245, 350, 126);
        // Two circular ornaments lying on the bright horizontal plaque rim
        // mimic a projected pair of small icons with an allocated link.
        paint_circle(&mut im, 470.0, 249.0, 4.0, [180, 158, 114]);
        paint_circle(&mut im, 515.0, 249.0, 4.0, [180, 158, 114]);
        // An unrelated pair of actual allocated nodes remains visible.
        paint_link(&mut im, (735., 380.), (795., 380.), [220, 184, 124]);
        paint_circle(&mut im, 735., 380., 4., [85, 72, 60]);
        paint_circle(&mut im, 795., 380., 4., [85, 72, 60]);
        let nodes = [
            WorldNode {
                id: 1,
                x: 470.,
                y: 249.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 515.,
                y: 249.,
                neighbors: vec![1],
            },
            WorldNode {
                id: 3,
                x: 735.,
                y: 380.,
                neighbors: vec![4],
            },
            WorldNode {
                id: 4,
                x: 795.,
                y: 380.,
                neighbors: vec![3],
            },
        ];
        let reg = Registration {
            scale: 1.0,
            tx: 0.,
            ty: 0.,
            confidence: 1.0,
        };
        let visible = visible_nodes(&im, &nodes, &reg);
        assert_eq!(
            visible
                .iter()
                .map(|n| (n.id, n.allocation))
                .collect::<Vec<_>>(),
            vec![(3, Allocation::Allocated), (4, Allocation::Allocated)]
        );
    }

    #[test]
    fn tooltip_mask_tracks_rendered_ui_scale_and_exposed_side_windows() {
        for (width, height) in [(960, 540), (1280, 720), (2560, 1440)] {
            let mut im = scene(width, height);
            let scale = |p: f64| (p * f64::from(height) / 720.0).round() as u32;
            let (left, top, w, h) = (scale(500.), scale(220.), scale(280.), scale(159.));
            paint_native_tooltip(&mut im, left, top, w, h);
            let surface = passive_tree_surface(&im).expect("passive tree remains open");
            let bounds = surface
                .tooltip_bounds(f64::from(width), f64::from(height))
                .expect("both tooltip borders and dark body are visible");
            for (actual, expected) in bounds.into_iter().zip([left, top, left + w, top + h]) {
                assert!(
                    (actual - f64::from(expected)).abs() <= f64::from(scale(7.)),
                    "unexpected tooltip bounds: {bounds:?}"
                );
            }
            assert!(!surface.content_position(
                f64::from(left + w / 2),
                f64::from(top + h / 2),
                width,
                height
            ));
            assert!(surface.content_position(
                f64::from(left + w + scale(45.)),
                f64::from(top + h / 2),
                width,
                height
            ));
        }
        let mut im = scene(1280, 720);
        paint_side_window(&mut im, true);
        paint_side_window(&mut im, false);
        paint_native_tooltip(&mut im, 490, 245, 285, 126);
        let surface = passive_tree_surface(&im).unwrap();
        assert!(surface.tooltip_bounds(1280., 720.).is_some());
        assert!(surface.bounds(1280.).0 > 440. && surface.bounds(1280.).1 < 840.);
    }

    #[test]
    fn top_edge_tooltip_covering_passive_heading_preserves_tree_and_mask() {
        let mut im = scene(1280, 720);
        // A native tooltip clamped to the top edge can obscure almost
        // the entire title. Only the gold plaque's right end survives.
        paint_native_tooltip(&mut im, 508, 0, 178, 100);
        let surface = passive_tree_surface(&im).expect("tooltip does not close the passive tree");
        let bounds = surface
            .tooltip_bounds(1280., 720.)
            .expect("the obscuring tooltip must also mask projected marks");
        for (actual, expected) in bounds.into_iter().zip([508., 0., 686., 100.]) {
            assert!(
                (actual - expected).abs() <= 7.,
                "unexpected top-edge tooltip bounds: {bounds:?}"
            );
        }
        assert!(!surface.content_position(600., 80., 1280, 720));
        assert!(surface.content_position(700., 80., 1280, 720));
    }

    #[test]
    fn top_edge_tooltip_with_only_an_inset_lower_rim_preserves_tree() {
        let mut im = scene(1280, 720);
        paint_native_tooltip(&mut im, 508, 0, 178, 100);
        // Direct half-resolution sampling can miss the thin outer
        // bottom rim while preserving a narrower interior border.
        for x in 508..686 {
            im.put_pixel(x, 38, Rgb([20, 19, 15]));
        }
        for x in 537..657 {
            im.put_pixel(x, 33, Rgb([86, 81, 59]));
        }
        let surface = passive_tree_surface(&im).expect("the partially covered title stays valid");
        let bounds = surface
            .tooltip_bounds(1280., 720.)
            .expect("the inset rim must not prevent masking");
        for (actual, expected) in bounds.into_iter().zip([508., 0., 686., 100.]) {
            assert!(
                (actual - expected).abs() <= 7.,
                "unexpected inset-rim tooltip bounds: {bounds:?}"
            );
        }
    }

    fn paint_remaining_passive_landmarks(im: &mut RgbImage) {
        // The passive screen's independent Build Planner shortcut and
        // centered header's close control remain outside this tooltip.
        // These are synthetic landmarks, not game artwork.
        for y in 12..29 {
            for x in 9..18 {
                im.put_pixel(x, y, Rgb([40, 156, 184]));
            }
        }
        for y in 12..29 {
            for x in 803..820 {
                let color = if (x as i32 - 811).abs() + (y as i32 - 20).abs() <= 7 {
                    [140, 40, 18]
                } else {
                    [164, 122, 65]
                };
                im.put_pixel(x, y, Rgb(color));
            }
        }
    }

    #[test]
    fn fully_covered_passive_heading_uses_the_remaining_native_controls() {
        let mut im = scene(1280, 720);
        paint_remaining_passive_landmarks(&mut im);
        paint_native_tooltip(&mut im, 544, 0, 256, 126);
        let surface =
            passive_tree_surface(&im).expect("a verified tooltip may completely hide the heading");
        let bounds = surface
            .tooltip_bounds(1280., 720.)
            .expect("tooltip remains masked");
        for (actual, expected) in bounds.into_iter().zip([544., 0., 800., 126.]) {
            assert!(
                (actual - expected).abs() <= 7.,
                "unexpected full-title tooltip bounds: {bounds:?}"
            );
        }
        assert!(surface.content_position(850., 150., 1280, 720));
        assert!(!surface.content_position(650., 90., 1280, 720));
    }

    #[test]
    fn wide_tooltip_can_cover_the_close_control_when_point_bars_and_shortcut_remain() {
        let mut im = scene(1280, 720);
        paint_remaining_passive_landmarks(&mut im);
        paint_native_tooltip(&mut im, 495, 0, 370, 126);
        let surface =
            passive_tree_surface(&im).expect("remaining passive controls establish the tree");
        assert!(surface.tooltip_occludes(811., 20., 1280., 720., 0.));
        assert!(surface.content_position(900., 150., 1280, 720));
    }

    #[test]
    fn full_heading_tooltip_preserves_exposed_tree_with_native_side_windows() {
        for (left, right) in [(true, false), (false, true), (true, true)] {
            let mut im = scene(1280, 720);
            paint_remaining_passive_landmarks(&mut im);
            if left {
                paint_side_window(&mut im, true);
            }
            if right {
                paint_side_window(&mut im, false);
            }
            paint_native_tooltip(&mut im, 544, 0, 256, 126);
            let surface =
                passive_tree_surface(&im).expect("tooltip and side windows do not close tree");
            let (l, r) = surface.bounds(1280.);
            assert_eq!(l > 400., left);
            assert_eq!(r < 880., right);
            assert!(surface.tooltip_bounds(1280., 720.).is_some());
            assert!(surface.content_position(640., 220., 1280, 720));
        }
    }

    #[test]
    fn completely_hidden_heading_requires_independent_visible_landmarks() {
        let mut im = scene(1280, 720);
        paint_native_tooltip(&mut im, 544, 0, 256, 126);
        // Point bars and a generic tooltip alone do not prove the tree.
        assert!(!is_passive_tree(&im));
        paint_remaining_passive_landmarks(&mut im);
        // Removing the point bars also removes the independent proof.
        for y in 0..180 {
            for x in 1110..1280 {
                im.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        assert!(!is_passive_tree(&im));
        // A real tooltip elsewhere cannot explain a missing heading.
        let mut unrelated = scene(1280, 720);
        paint_remaining_passive_landmarks(&mut unrelated);
        for y in 0..35 {
            for x in 550..730 {
                unrelated.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        paint_native_tooltip(&mut unrelated, 500, 200, 280, 126);
        assert!(!is_passive_tree(&unrelated));
    }

    #[test]
    fn a_red_patch_alone_is_not_the_passive_close_control() {
        let mut im = scene(1280, 720);
        paint_side_window(&mut im, true);
        paint_side_window(&mut im, false);
        paint_native_tooltip(&mut im, 544, 0, 256, 126);
        for y in 11..30 {
            for x in 803..821 {
                im.put_pixel(x, y, Rgb([140, 40, 18]));
            }
        }
        // Neither side panel nor red-orange pixels alone establish the
        // header once the passive title is completely covered.
        assert!(!is_passive_tree(&im));
    }

    // Abstract color regions for the two native passive control groups.
    // No game textures or artwork are used in these fixtures.
    fn paint_side_control_badge(im: &mut RgbImage) {
        paint_circle(im, 18., 20., 18., [70, 61, 49]);
        paint_circle(im, 18., 20., 13., [30, 65, 76]);
        for (x, y) in [(12, 15), (24, 15), (18, 25)] {
            for yy in y - 3..=y + 3 {
                for xx in x - 3..=x + 3 {
                    im.put_pixel(xx, yy, Rgb([53, 170, 196]));
                }
            }
        }
    }

    fn paint_side_control_stack(im: &mut RgbImage) {
        // The existing synthetic point bars flank a red and a green
        // weapon-set label in the two separate dark rows.
        for (top, color) in [(44, [150, 55, 22]), (70, [50, 116, 31])] {
            for y in top..top + 10 {
                for x in 1143..1148 {
                    im.put_pixel(x, y, Rgb(color));
                }
            }
        }
    }

    fn hide_passive_title(im: &mut RgbImage) {
        // An arbitrary top-level occlusion with no recognizable pair
        // of tooltip rims. It cannot authenticate a tooltip boundary.
        for y in 0..116 {
            for x in 480..850 {
                im.put_pixel(x, y, Rgb([1, 1, 2]));
            }
        }
    }

    fn paint_title_ink(im: &mut RgbImage, ink: &image::GrayImage) {
        use image::imageops::{resize, FilterType};
        // The fixture contains only the silhouetted letters. Give every title
        // the same centered gold plate and surrounding frame at half scale.
        let ink = resize(ink, ink.width().div_ceil(2), 12, FilterType::Triangle);
        let left = (im.width() - ink.width()).div_ceil(2);
        for y in 8..29 {
            for x in 560..720 {
                im.put_pixel(x, y, Rgb([224, 190, 128]));
            }
        }
        for (x, y, p) in ink.enumerate_pixels() {
            let paper = im.get_pixel_mut(left + x, 15 + y);
            paper.0 = paper
                .0
                .map(|v| (u16::from(v) * u16::from(255 - p[0]) / 255) as u8);
        }
    }

    fn passive_title_ink() -> image::GrayImage {
        image::load_from_memory(include_bytes!("../tests/fixtures/passive-title-ink.png"))
            .unwrap()
            .into_luma8()
    }

    fn paint_native_search(im: &mut RgbImage, top: u32) {
        // Dark input inside a bronze frame, with a magnifier and clear button.
        for y in 0..35 {
            for x in 1127..1270 {
                let frame = !(1130..1267).contains(&x) || !(4..30).contains(&y);
                im.put_pixel(
                    x,
                    top + y,
                    Rgb(if frame { [85, 69, 46] } else { [8, 8, 7] }),
                );
            }
        }
        for x in [1139., 1258.] {
            paint_circle(im, x, f64::from(top) + 18., 5., [135, 119, 89]);
        }
    }

    #[test]
    fn skill_points_with_weapon_sets_and_no_ascendancy_counter_expose_the_tree() {
        let mut im = scene(1280, 720);
        for y in 89..125 {
            for x in 1110..1280 {
                im.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        paint_side_control_stack(&mut im);
        paint_native_search(&mut im, 95);
        let surface = passive_tree_surface(&im).expect("skill points, weapon sets and search");
        assert!(surface.can_project());
        assert!(!surface.contains(1230., 113., 1280., 720., 0.));
        assert!(surface.contains(1230., 152., 1280., 720., 0.));

        // A search field at this height is insufficient if the rows above
        // it are obscured by an unrecognized popup.
        for y in 36..86 {
            for x in 1110..1280 {
                im.put_pixel(x, y, Rgb([2, 2, 2]));
            }
        }
        assert!(passive_tree_surface(&im).is_none_or(|s| !s.can_project()));
    }

    #[test]
    fn compact_skill_points_and_search_open_the_starter_passive_tree() {
        let mut im = scene(1280, 720);
        // This layout has one Skill Points counter, followed directly by Search.
        for y in 89..125 {
            for x in 1110..1280 {
                im.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        paint_native_search(&mut im, 42);
        paint_side_control_badge(&mut im);
        let surface = passive_tree_surface(&im).expect("starter tree without weapon-set rows");
        assert!(surface.can_project());
        assert!(
            !surface.contains(1230., 61., 1280., 720., 0.),
            "search input"
        );
        assert!(
            surface.contains(1230., 111., 1280., 720., 0.),
            "tree below compact search"
        );

        paint_native_tooltip(&mut im, 475, 0, 370, 126);
        let surface =
            passive_tree_surface(&im).expect("compact controls with title behind a tooltip");
        assert!(surface.can_project());
        assert!(surface.tooltip_occludes(640., 26., 1280., 720., 0.));

        hide_passive_title(&mut im);
        for y in 0..60 {
            for x in 0..55 {
                im.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        assert!(
            passive_tree_surface(&im).is_none(),
            "a counter and search alone are ambiguous"
        );
    }

    #[test]
    fn wider_passive_skills_lettering_keeps_the_planner_when_controls_are_covered() {
        let ink = image::load_from_memory(include_bytes!(
            "../tests/fixtures/passive-title-wide-ink.png"
        ))
        .unwrap()
        .into_luma8();
        let im = RgbImage::from_fn(2560, 1440, |x, y| {
            let letter = (1185..1375).contains(&x)
                && (30..54).contains(&y)
                && ink.get_pixel(x - 1185, y - 30)[0] != 0;
            if letter {
                Rgb([22, 18, 12])
            } else if (1110..1450).contains(&x) && (14..58).contains(&y) {
                Rgb([224, 190, 128])
            } else {
                Rgb([10, 12, 16])
            }
        });
        for dy in 0..2 {
            for dx in 0..2 {
                let half =
                    RgbImage::from_fn(1280, 720, |x, y| *im.get_pixel(2 * x + dx, 2 * y + dy));
                let surface = passive_tree_surface(&half)
                    .expect("the visible heading identifies Passive Skills");
                assert!(
                    !surface.can_project(),
                    "unknown obstruction still hides native marks"
                );
            }
        }
    }

    #[test]
    fn new_passive_tree_requires_the_letters_even_with_all_other_controls_present() {
        use crate::game::Game;
        let mut im = scene(1280, 720);
        let opening =
            |im: &RgbImage| passive_tree_opening_surface(im, GuidePanels::default(), Game::Poe2);
        assert!(passive_tree_surface(&im).is_some());
        assert!(
            opening(&im).is_none(),
            "a gold header with stripes cannot open the planner"
        );
        let ink = passive_title_ink();
        paint_title_ink(&mut im, &ink);
        assert!(opening(&im).is_some());
        paint_title_ink(&mut im, &image::imageops::flip_horizontal(&ink));
        assert!(passive_tree_surface(&im).is_some());
        assert!(
            opening(&im).is_none(),
            "identical colors and text width with the wrong lettering"
        );

        paint_side_control_stack(&mut im);
        paint_side_control_badge(&mut im);
        hide_passive_title(&mut im);
        assert!(
            passive_tree_surface(&im).is_some(),
            "retain the previously confirmed tree"
        );
        assert!(
            opening(&im).is_none(),
            "occluded controls cannot establish a fresh opening"
        );
    }

    #[test]
    fn refund_passives_opens_the_poe2_planner_only_with_the_complete_title() {
        let ink = image::load_from_memory(include_bytes!(
            "../tests/fixtures/refund-passives-title-ink.png"
        ))
        .unwrap()
        .into_luma8();
        let mut im = scene(1280, 720);
        let opening = |im: &RgbImage| {
            passive_tree_opening_surface(im, GuidePanels::default(), crate::game::Game::Poe2)
        };
        paint_title_ink(&mut im, &ink);
        assert!(opening(&im)
            .expect("Refund Passives opens the tree")
            .can_project());
        assert!(passive_tree_surface(&im).unwrap().can_project());

        let reversed = image::imageops::flip_horizontal(&ink);
        paint_title_ink(&mut im, &reversed);
        assert!(opening(&im).is_none(), "wrong lettering on the same plaque");
        for keep_refund in [true, false] {
            let one_word = image::GrayImage::from_fn(ink.width(), ink.height(), |x, y| {
                if (x < ink.width() / 2) == keep_refund {
                    *ink.get_pixel(x, y)
                } else {
                    image::Luma([0])
                }
            });
            paint_title_ink(&mut im, &one_word);
            assert!(opening(&im).is_none(), "one word cannot open the planner");
        }
    }

    #[test]
    fn passive_title_keeps_the_exposed_tree_when_a_card_covers_the_weapon_sets() {
        let mut im = scene(1280, 720);
        paint_title_ink(&mut im, &passive_title_ink());
        paint_native_tooltip(&mut im, 965, 3, 306, 170);
        let surface =
            passive_tree_surface(&im).expect("the centered Passive Skills title is clear");
        assert!(surface.can_project());
        let bounds = surface.tooltip_bounds(1280., 720.).expect("mask the card");
        for (actual, expected) in bounds.into_iter().zip([965., 3., 1271., 173.]) {
            assert!((actual - expected).abs() <= 7., "card bounds {bounds:?}");
        }
        assert!(!surface.content_position(995., 130., 1280, 720));
        assert!(surface.content_position(938., 130., 1280, 720));
    }

    #[test]
    fn passive_title_preserves_only_the_ui_for_unexplained_weapon_set_occlusion() {
        let mut im = scene(1280, 720);
        paint_title_ink(&mut im, &passive_title_ink());
        for y in 0..180 {
            for x in 925..1280 {
                im.put_pixel(x, y, Rgb([2, 2, 3]));
            }
        }
        for other_card in [false, true] {
            if other_card {
                paint_native_tooltip(&mut im, 400, 230, 240, 125);
            }
            let surface =
                passive_tree_surface(&im).expect("the Passive Skills title remains clear");
            assert_eq!(surface.tooltip_bounds(1280., 720.).is_some(), other_card);
            assert!(!surface.can_project());
            assert!(surface.projection_regions(1280., 720., &[]).is_empty());
        }
    }

    #[test]
    fn other_gold_titles_are_closed_when_the_weapon_sets_are_hidden() {
        let mut im = scene(1280, 720);
        paint_remaining_passive_landmarks(&mut im);
        paint_native_tooltip(&mut im, 965, 3, 306, 170);
        assert!(!is_passive_tree(&im), "a gold plate and close button alone");
        let words =
            image::load_from_memory(include_bytes!("../tests/fixtures/panel-title-glyphs.png"))
                .unwrap()
                .into_luma8();
        for row in 0..4 {
            let word = image::imageops::crop_imm(&words, 0, row * 25, 180, 25).to_image();
            paint_title_ink(&mut im, &word);
            assert!(!is_passive_tree(&im), "other native panel title {row}");
        }
    }

    #[test]
    fn complete_weapon_set_controls_keep_the_tree_open_with_both_other_landmarks_hidden() {
        let mut im = scene(1280, 720);
        paint_side_control_stack(&mut im);
        hide_passive_title(&mut im);
        paint_native_search(&mut im, 126);
        let surface =
            passive_tree_surface(&im).expect("both Weapon Set labels, point bars and search");
        assert!(
            !surface.can_project(),
            "the title obstruction has unknown bounds"
        );
        // Resampling the small II softens its bright green strokes into olive.
        for y in 70..80 {
            for x in 1143..1148 {
                im.put_pixel(x, y, Rgb([63, 71, 18]));
            }
        }
        assert!(is_passive_tree(&im), "resampled Weapon Set II lettering");
    }

    #[test]
    fn side_controls_identify_the_tree_even_without_a_recognizable_title_or_tooltip() {
        let mut im = scene(1280, 720);
        paint_side_control_badge(&mut im);
        paint_side_control_stack(&mut im);
        hide_passive_title(&mut im);
        let surface = passive_tree_surface(&im)
            .expect("left and right native passive controls are independently visible");
        assert!(
            !surface.can_project(),
            "unknown canvas occlusion cannot authenticate native highlights"
        );
        assert!(surface.projection_regions(1280., 720., &[]).is_empty());
    }

    #[test]
    fn distinctive_side_controls_remain_authoritative_when_the_center_is_obscured() {
        let mut im = scene(1280, 720);
        paint_side_control_badge(&mut im);
        paint_side_control_stack(&mut im);
        // Even the color of the center cannot override positive proof
        // from the native passive control groups on both sides.
        for y in 0..600 {
            for x in 215..1040 {
                im.put_pixel(x, y, Rgb([140, 125, 115]));
            }
        }
        assert!(is_passive_tree(&im));
    }

    #[test]
    fn a_partial_tooltip_mask_does_not_authorize_other_unexplained_title_occlusion() {
        let mut im = scene(1280, 720);
        paint_side_control_badge(&mut im);
        paint_side_control_stack(&mut im);
        // An additional, unknown obstruction has removed the entire
        // heading. A narrower recognizable tooltip only masks part of it.
        hide_passive_title(&mut im);
        // Restore the normal dark canvas adjacent to the real tooltip
        // so that its vertical body edges remain independently visible.
        for y in 38..116 {
            for x in 480..850 {
                im.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        paint_native_tooltip(&mut im, 575, 0, 120, 126);
        let surface =
            passive_tree_surface(&im).expect("side controls still prove the tree is open");
        assert!(
            surface.tooltip_bounds(1280., 720.).is_some(),
            "the narrower tooltip has a verified mask"
        );
        assert!(
            !surface.can_project(),
            "a partial mask cannot explain the entire missing heading"
        );
    }

    #[test]
    fn title_independent_visibility_requires_distinctive_side_controls() {
        let mut im = scene(1280, 720);
        paint_side_control_stack(&mut im);
        hide_passive_title(&mut im);
        assert!(!is_passive_tree(&im), "generic bronze rows are not enough");
        // A generic cyan patch is not the left native badge.
        for y in 10..30 {
            for x in 8..28 {
                im.put_pixel(x, y, Rgb([53, 170, 196]));
            }
        }
        assert!(
            !is_passive_tree(&im),
            "unrelated cyan artwork is not a passive control"
        );
        paint_side_control_badge(&mut im);
        for y in 0..180 {
            for x in 1110..1280 {
                im.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        assert!(
            !is_passive_tree(&im),
            "one badge alone cannot establish the tree"
        );
    }

    #[test]
    fn side_control_visibility_with_one_native_side_window() {
        for (left, right) in [(true, false), (false, true), (true, true)] {
            let mut im = scene(1280, 720);
            paint_side_control_badge(&mut im);
            paint_side_control_stack(&mut im);
            if left {
                paint_side_window(&mut im, true);
            }
            if right {
                paint_side_window(&mut im, false);
            }
            hide_passive_title(&mut im);
            let surface = passive_tree_surface(&im);
            if left && right {
                assert!(
                    surface.is_none(),
                    "two generic side windows alone cannot establish passive screen identity"
                );
            } else {
                let surface =
                    surface.expect("remaining distinctive passive controls identify the tree");
                assert!(!surface.can_project());
                let (l, r) = surface.bounds(1280.);
                assert_eq!(l > 400., left);
                assert_eq!(r < 880., right);
            }
        }
    }

    #[test]
    fn side_only_visibility_keeps_the_tracker_seed_without_publishing_occluded_pixels() {
        let nodes = graph();
        let mut clear = scene(1280, 720);
        paint_side_control_badge(&mut clear);
        paint_side_control_stack(&mut clear);
        let initial = Registration {
            scale: 0.23,
            tx: 180.,
            ty: 140.,
            confidence: 1.,
        };
        for n in &nodes {
            let (x, y) = initial.position(n.x, n.y);
            paint_circle(&mut clear, x, y, 4.0, [125, 108, 80]);
        }
        let mut tracker = QuickTracker::new(&clear, &nodes, initial).expect("verified clear frame");
        let mut obscured = clear.clone();
        hide_passive_title(&mut obscured);
        let surface = passive_tree_surface(&obscured).expect("side controls identify the screen");
        assert!(!surface.can_project());
        assert!(register(&obscured, &nodes, Some(&initial)).is_none());
        assert!(
            scan_nodes_with_edges_in(&obscured, &nodes, &[], &initial, surface)
                .observations
                .is_empty()
        );
        for _ in 0..5 {
            assert_eq!(tracker.track_with_detection(&obscured).0, true);
            assert!(tracker.current().is_none());
            assert!(
                tracker.can_retry(),
                "the title-covering obstruction is not a closed tree"
            );
        }
        let restored = tracker
            .track(&clear)
            .expect("current clear pixels verify the retained camera seed");
        assert!((restored.tx - initial.tx).abs() < 2. && (restored.ty - initial.ty).abs() < 2.);
    }

    #[test]
    #[ignore = "requires OVEREXILE_SIDE_CONTROL_IMAGE"]
    fn real_side_controls_do_not_depend_on_the_center_heading() {
        let raw = image::open(std::env::var("OVEREXILE_SIDE_CONTROL_IMAGE").unwrap())
            .unwrap()
            .into_rgb8();
        assert_eq!(raw.dimensions(), (2560, 1440));
        for dy in 0..2 {
            for dx in 0..2 {
                let clear =
                    RgbImage::from_fn(1280, 720, |x, y| *raw.get_pixel(2 * x + dx, 2 * y + dy));
                let surface = passive_tree_surface(&clear).unwrap();
                assert!(surface.can_project());
                assert!(
                    surface.tooltip_bounds(1280., 720.).is_none(),
                    "the weapon-set rows are not a tooltip at sampling phase ({dx}, {dy})"
                );
                let mut obscured = clear.clone();
                hide_passive_title(&mut obscured);
                let surface = passive_tree_surface(&obscured)
                    .unwrap_or_else(|| panic!("side controls missed at phase {dx},{dy}"));
                assert!(
                    !surface.can_project(),
                    "no recognizable tooltip mask; keep only the web UI"
                );
                for y in 0..60 {
                    for x in 0..55 {
                        obscured.put_pixel(x, y, Rgb([1, 1, 2]));
                    }
                }
                let surface = passive_tree_surface(&obscured)
                    .expect("the complete Weapon Set controls identify the tree on their own");
                assert!(!surface.can_project());
                for y in 38..86 {
                    for x in 1135..1155 {
                        obscured.put_pixel(x, y, Rgb([1, 1, 2]));
                    }
                }
                assert!(
                    !is_passive_tree(&obscured),
                    "generic right rows and a search field"
                );
            }
        }
    }

    #[test]
    fn tooltip_does_not_replace_unobscured_passive_screen_evidence() {
        let mut missing_title = scene(1280, 720);
        // Leave no actual gold plaque outside the tooltip.
        for y in 0..35 {
            for x in 550..730 {
                missing_title.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        paint_native_tooltip(&mut missing_title, 508, 0, 178, 100);
        assert!(!is_passive_tree(&missing_title));

        let mut missing_counters = scene(1280, 720);
        for y in 0..180 {
            for x in 1110..1280 {
                missing_counters.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        paint_native_tooltip(&mut missing_counters, 508, 0, 178, 100);
        assert!(!is_passive_tree(&missing_counters));
    }

    // Replay only the player's private raw screenshot. The four phases
    // match live direct half-resolution sampling without rounding or
    // blending the native UI pixels.
    #[test]
    #[ignore = "requires OVEREXILE_TOP_TOOLTIP_IMAGE"]
    fn top_tooltip_capture_keeps_passive_controls_visible() {
        let raw = image::open(std::env::var("OVEREXILE_TOP_TOOLTIP_IMAGE").unwrap())
            .unwrap()
            .into_rgb8();
        assert_eq!(raw.dimensions(), (2560, 1440));
        let expected: [f64; 4] = std::env::var("OVEREXILE_TOP_TOOLTIP_BOUNDS")
            .map(|raw| {
                raw.split(',')
                    .map(|v| v.parse().unwrap())
                    .collect::<Vec<_>>()
                    .try_into()
                    .unwrap()
            })
            .unwrap_or([508., 0., 686., 100.]);
        for dy in 0..2 {
            for dx in 0..2 {
                let sampled =
                    RgbImage::from_fn(1280, 720, |x, y| *raw.get_pixel(2 * x + dx, 2 * y + dy));
                let surface = passive_tree_surface(&sampled)
                    .unwrap_or_else(|| panic!("tooltip closes tree on sampling phase ({dx},{dy})"));
                let bounds = surface
                    .tooltip_bounds(1280., 720.)
                    .unwrap_or_else(|| panic!("tooltip is unmasked on sampling phase ({dx},{dy})"));
                for (actual, expected) in bounds.into_iter().zip(expected) {
                    assert!(
                        (actual - expected).abs() <= 8.,
                        "phase ({dx},{dy}) bounds {bounds:?}"
                    );
                }
                let middle = (
                    (expected[0] + expected[2]) * 0.5,
                    (expected[1] + expected[3]) * 0.5,
                );
                assert!(!surface.content_position(middle.0, middle.1, 1280, 720));
                assert!(surface.content_position(expected[2] + 20., middle.1, 1280, 720));
            }
        }
        // Optional matching clear capture checks that scanning the new
        // top rows does not mistake fixed native plaques for a tooltip.
        if let Ok(file) = std::env::var("OVEREXILE_TOP_TOOLTIP_CLEAR") {
            let clear = image::open(file).unwrap().into_rgb8();
            assert_eq!(clear.dimensions(), (2560, 1440));
            for dy in 0..2 {
                for dx in 0..2 {
                    let sampled = RgbImage::from_fn(1280, 720, |x, y| {
                        *clear.get_pixel(2 * x + dx, 2 * y + dy)
                    });
                    let surface = passive_tree_surface(&sampled).expect("visible passive tree");
                    assert!(
                        surface.tooltip_bounds(1280., 720.).is_none(),
                        "fixed native controls are not a tooltip on phase ({dx},{dy})"
                    );
                }
            }
        }
    }

    #[test]
    fn tooltip_hidden_neighbor_cannot_corroborate_old_inactive_allocation() {
        let mut im = scene(1280, 720);
        // The tooltip conceals one endpoint; another dim edge is completely
        // visible. Hover occlusion is not a cropped offscreen endpoint.
        paint_link(&mut im, (300., 330.), (350., 330.), [55, 48, 37]);
        paint_link(&mut im, (350., 330.), (500., 330.), [55, 48, 37]);
        paint_circle(&mut im, 300., 330., 5., [75, 65, 53]);
        paint_circle(&mut im, 350., 330., 5., [75, 65, 53]);
        paint_native_tooltip(&mut im, 430, 245, 300, 126);
        let nodes = [
            WorldNode {
                id: 1,
                x: 350.,
                y: 330.,
                neighbors: vec![2, 3],
            },
            WorldNode {
                id: 2,
                x: 300.,
                y: 330.,
                neighbors: vec![1],
            },
            WorldNode {
                id: 3,
                x: 500.,
                y: 330.,
                neighbors: vec![1],
            },
        ];
        let reg = Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        };
        let observed = observe_nodes_with_edges(&im, &nodes, &[], &reg);
        let n = observed.iter().find(|n| n.node.id == 1).unwrap();
        assert_eq!(n.node.allocation, Allocation::Unknown);
        assert!(
            !n.partial_dim,
            "a tooltip is not proof of a cropped dim neighbor"
        );
    }

    #[test]
    fn long_parallel_allocated_paths_do_not_mask_the_tree() {
        let mut im = scene(1280, 720);
        for y in [245., 283.] {
            // The same geometric separation and gold lines as a tooltip,
            // without its dark plaque body and vertical opacity edges.
            paint_link(&mut im, (330., y), (680., y), [220, 184, 124]);
            paint_circle(&mut im, 330., y, 4., [85, 72, 60]);
            paint_circle(&mut im, 680., y, 4., [85, 72, 60]);
        }
        let surface = passive_tree_surface(&im).unwrap();
        assert!(surface.tooltip_bounds(1280., 720.).is_none());
        assert!(surface.content_position(500., 270., 1280, 720));
    }

    // Synthetic framed side windows: the native passive heading stays at
    // the screen center, but the inventory covers the two point counters.
    // These rectangles describe the observed layout, not game artwork.
    fn paint_side_window(im: &mut RgbImage, left: bool) {
        let (w, h) = im.dimensions();
        let extent = (f64::from(h) * 0.615).round() as u32;
        let start = if left { 0 } else { w - extent };
        let end = start + extent;
        for y in 0..h {
            for x in start..end {
                im.put_pixel(x, y, Rgb([21, 17, 13]));
            }
        }
        let center = start + extent / 2;
        let half = (f64::from(h) * 0.108).round() as u32;
        for y in (h as f64 * 0.05) as u32..(h as f64 * 0.08) as u32 {
            for x in center - half..center + half {
                im.put_pixel(x, y, Rgb([222, 188, 125]));
            }
        }
        let border = if left { end - 5 } else { start };
        for y in 0..h {
            im.put_pixel(border, y, Rgb([65, 50, 32]));
        }
    }

    #[test]
    fn inventory_evidence_preserves_an_open_passive_tree_when_sampling_misses_its_frame() {
        let mut image = scene(1280, 720);
        paint_side_window(&mut image, false);
        let edge = 1280 - (720.0_f64 * 0.615).round() as u32;
        for y in 0..720 {
            image.put_pixel(edge, y, Rgb([21, 17, 13]));
        }
        for y in 10..23 {
            for x in 10..23 {
                image.put_pixel(x, y, Rgb([64, 172, 201]));
            }
        }
        let panels = GuidePanels {
            gemcutting: None,
            inventory: Some(GuidePanelPosition {
                anchor: [0.67, 0.54],
                edge: f64::from(edge) / 1280.,
            }),
            skills: None,
        };
        assert!(passive_tree_surface_with_panels(&image, GuidePanels::default()).is_none());
        assert!(passive_tree_surface_with_panels(&image, panels).is_some());
        for x in 520..760 {
            for y in 0..35 {
                image.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        assert!(passive_tree_surface_with_panels(&image, panels).is_none());
    }

    #[test]
    fn passive_tree_remains_visible_with_inventory_character_or_both() {
        for (left, right) in [(false, true), (true, false), (true, true)] {
            let mut im = scene(1280, 720);
            // Native tree shortcut icon, visible unless Character covers it.
            for y in 10..23 {
                for x in 10..23 {
                    im.put_pixel(x, y, Rgb([64, 172, 201]));
                }
            }
            if left {
                paint_side_window(&mut im, true);
            }
            if right {
                paint_side_window(&mut im, false);
            }
            assert!(is_passive_tree(&im), "left={left}, right={right}");
            // Opening the same windows during gameplay must not show the
            // overlay when the centered passive heading is absent.
            for y in 0..35 {
                for x in 520..760 {
                    im.put_pixel(x, y, Rgb([10, 12, 16]));
                }
            }
            assert!(!is_passive_tree(&im), "side windows without passive title");
        }
    }

    #[test]
    fn native_side_windows_are_not_tree_node_evidence() {
        let mut im = scene(1280, 720);
        paint_side_window(&mut im, true);
        paint_side_window(&mut im, false);
        // Round item artwork at projected graph locations is not a
        // rendered passive node. Only the center icon is on the tree.
        for (x, y) in [(200.0, 310.0), (640.0, 310.0), (1090.0, 310.0)] {
            paint_circle(&mut im, x, y, 5.0, [150, 119, 80]);
        }
        let nodes = [
            WorldNode {
                id: 1,
                x: 200.0,
                y: 310.0,
                neighbors: vec![],
            },
            WorldNode {
                id: 2,
                x: 640.0,
                y: 310.0,
                neighbors: vec![],
            },
            WorldNode {
                id: 3,
                x: 1090.0,
                y: 310.0,
                neighbors: vec![],
            },
        ];
        let reg = Registration {
            scale: 1.0,
            tx: 0.0,
            ty: 0.0,
            confidence: 1.0,
        };
        let visible = visible_nodes(&im, &nodes, &reg);
        assert_eq!(visible.iter().map(|n| n.id).collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn tracking_uses_the_exposed_tree_when_both_native_windows_are_open() {
        let nodes = graph();
        let render_frame = |tx: f64, ty: f64, panels: bool| {
            let mut im = scene(1280, 720);
            for node in &nodes {
                paint_circle(
                    &mut im,
                    node.x * 0.32 + tx,
                    node.y * 0.32 + ty,
                    4.0 + f64::from(node.id % 3),
                    [140, 112, 76],
                );
            }
            if panels {
                paint_side_window(&mut im, true);
                paint_side_window(&mut im, false);
            }
            im
        };
        let full = render_frame(150.0, 20.0, false);
        let initial = Registration {
            scale: 0.32,
            tx: 150.0,
            ty: 20.0,
            confidence: 1.0,
        };
        let mut tracker = QuickTracker::new(&full, &nodes, initial).expect("initial tree");
        for (tx, ty, panels) in [
            (150., 20., true),
            (156., 24., true),
            (161., 28., true),
            (161., 28., false),
        ] {
            let frame = render_frame(tx, ty, panels);
            let (tree, tracked) = tracker.track_with_detection(&frame);
            assert!(tree, "native side windows must not close the tree");
            let r = tracked.expect("current exposed geometry");
            assert!(
                (r.scale - 0.32).abs() < 0.004
                    && (r.tx - tx).abs() < 3.0
                    && (r.ty - ty).abs() < 3.0,
                "{r:?}"
            );
            if panels {
                let surface = passive_tree_surface(&frame).unwrap();
                let (a, b) = surface.bounds(1280.0);
                assert!(
                    a >= 440.0 && a < 460.0 && b > 820.0 && b <= 838.0,
                    "{a}..{b}"
                );
            }
        }
    }

    #[test]
    fn rejects_menu_header_without_tree_backdrop_and_dark_screen_without_header() {
        let mut im = RgbImage::from_pixel(820, 550, Rgb([10, 12, 16]));
        assert!(!is_passive_tree(&im));
        im = scene(820, 550);
        for y in 45..550 {
            for x in 0..820 {
                im.put_pixel(x, y, Rgb([104, 63, 42]));
            }
        }
        assert!(!is_passive_tree(&im));
    }

    #[test]
    fn native_guide_layout_requires_a_visible_advantage_in_either_direction() {
        let old = graph();
        let mut new = old.clone();
        for node in new.iter_mut().step_by(3) {
            node.x += 80.;
            node.y += 65.;
        }
        let camera = Registration {
            scale: 0.19,
            tx: 65.,
            ty: 76.,
            confidence: 1.,
        };
        for (layout, expected) in [(&old, GuideLayout::Planner), (&new, GuideLayout::Alternate)] {
            let frame = render(layout, camera.scale, camera.tx, camera.ty, false);
            let surface = passive_tree_surface(&frame).unwrap();
            assert_eq!(
                native_guide_layout(&frame, surface, &camera, &old, &new),
                Some(expected)
            );
            assert_eq!(
                native_guide_layout(&frame, surface, &camera, layout, layout),
                None
            );
        }
    }

    #[test]
    fn native_guide_rails_need_a_continuous_spent_core() {
        let mut image = RgbImage::from_pixel(400, 300, Rgb([9, 13, 17]));
        let p = Point { x: 100., y: 125. };
        let q = Point { x: 200., y: 125. };
        let radius = IconRadii {
            core: 5.,
            outer: 5.,
        };
        let evidence = |im: &RgbImage| {
            link_evidence(
                im,
                p,
                q,
                None,
                radius,
                radius,
                1.,
                TreeSurface::default(),
                false,
            )
        };
        for x in 100..=200 {
            for y in [123, 127] {
                image.put_pixel(x, y, Rgb([24, 93, 122]));
            }
            image.put_pixel(x, 125, Rgb([47, 36, 26]));
        }
        assert_ne!(
            evidence(&image),
            LinkEvidence::Bright,
            "cyan can also surround an upcoming path"
        );
        for x in 100..151 {
            image.put_pixel(x, 125, Rgb([101, 89, 60]));
        }
        assert_ne!(
            evidence(&image),
            LinkEvidence::Bright,
            "half a gold path is insufficient"
        );
        for x in 151..=200 {
            image.put_pixel(x, 125, Rgb([101, 89, 60]));
        }
        assert_eq!(evidence(&image), LinkEvidence::Bright);
        for x in 100..=200 {
            image.put_pixel(x, 123, Rgb([9, 13, 17]));
        }
        assert_ne!(
            evidence(&image),
            LinkEvidence::Bright,
            "one cyan border can come from adjacent artwork"
        );
    }

    #[test]
    fn poe2_close_zoom_recovers_the_camera_among_extra_icon_details() {
        let nodes = graph();
        let mut image = scene(820, 550);
        // Small bright details compete with ring centers at capture resolution.
        for i in 0..500 {
            let x = 30. + f64::from(i * 157 % 750);
            let y = 60. + f64::from(i * 97 % 440);
            paint_circle(&mut image, x, y, 2.3, [84, 72, 60]);
        }
        for node in &nodes {
            let x = node.x * 0.19 + 65.;
            let y = node.y * 0.19 + 76.;
            paint_circle(&mut image, x, y, 8., [130, 110, 93]);
        }
        let reg = register(&image, &nodes, None).expect("verified PoE2 camera");
        for node in &nodes {
            let (x, y) = reg.position(node.x, node.y);
            assert!((x - node.x * 0.19 - 65.).hypot(y - node.y * 0.19 - 76.) < 1.);
        }
    }

    #[test]
    fn registers_pan_zoom_and_missing_and_extraneous_features() {
        let nodes = graph();
        let first = render(&nodes, 0.19, 65.0, 76.0, true);
        let r = register(&first, &nodes, None).expect("unambiguous registration");
        assert!((r.scale - 0.19).abs() < 0.003, "{r:?}");
        assert!(
            (r.tx - 65.0).abs() < 4.0 && (r.ty - 76.0).abs() < 4.0,
            "{r:?}"
        );
        let pan = render(&nodes, 0.244, -140.0, -76.0, true);
        let r2 = register(&pan, &nodes, Some(&r)).expect("pan/zoom re-registration");
        assert!((r2.scale - 0.244).abs() < 0.004, "{r2:?}");
        assert!(
            (r2.tx + 140.0).abs() < 5.0 && (r2.ty + 76.0).abs() < 5.0,
            "{r2:?}"
        );
        assert!(register(
            &RgbImage::from_pixel(820, 550, Rgb([9, 10, 15])),
            &nodes,
            Some(&r2)
        )
        .is_none());
    }

    #[test]
    fn invalidates_stale_markers_before_global_reregistration() {
        use std::cell::Cell;
        let nodes = graph();
        let first = render(&nodes, 0.19, 65.0, 76.0, false);
        let r = register(&first, &nodes, None).unwrap();
        let calls = Cell::new(0);
        let stationary =
            register_with_invalidation(&first, &nodes, Some(&r), || calls.set(calls.get() + 1))
                .unwrap();
        assert_eq!(calls.get(), 0);
        let pan = render(&nodes, 0.244, -140.0, -76.0, true);
        let next = register_with_invalidation(&pan, &nodes, Some(&stationary), || {
            calls.set(calls.get() + 1)
        })
        .unwrap();
        assert_eq!(
            calls.get(),
            1,
            "a stale projection must be invalidated before searching"
        );
        assert!((next.scale - 0.244).abs() < 0.004);
        let closed = RgbImage::from_pixel(820, 550, Rgb([9, 10, 15]));
        assert!(
            register_with_invalidation(&closed, &nodes, Some(&next), || calls.set(calls.get() + 1))
                .is_none()
        );
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn locally_tracks_moderate_pan_and_zoom_without_global_search() {
        let nodes = graph();
        let r = Registration {
            scale: 0.19,
            tx: 65.0,
            ty: 76.0,
            confidence: 0.95,
        };
        let im = render(&nodes, 0.216, 34.0, 44.0, true);
        let features = FeatureImage::new(&im);
        let points = features.points();
        let grid = PixelGrid::new(&points, features.width, features.height);
        let local = local_registration(
            &unique_world(&nodes),
            &grid,
            features.to_feature_registration(r),
            features.width as f64,
            features.height as f64,
        )
        .expect("a nearby projection should not require a global match");
        let local = features.to_image_registration(local);
        assert!((local.scale - 0.216).abs() < 0.004, "{local:?}");
        assert!(
            (local.tx - 34.0).abs() < 4.0 && (local.ty - 44.0).abs() < 4.0,
            "{local:?}"
        );
    }

    fn sparse_power_scene(nodes: &[WorldNode], scale: f64, tx: f64, ty: f64) -> RgbImage {
        let mut image = RgbImage::from_pixel(820, 550, Rgb([8, 9, 17]));
        // Muted underlying geometry, but only a sparse subset carries power.
        for n in nodes {
            let (x, y) = (n.x * scale + tx, n.y * scale + ty);
            paint_circle(&mut image, x, y, 2.0, [32, 32, 32]);
            if n.id % 7 < 3 {
                paint_circle(
                    &mut image,
                    x,
                    y,
                    2.7,
                    if n.id % 5 == 0 {
                        [238, 126, 100]
                    } else {
                        [209, 26, 20]
                    },
                );
            }
        }
        // Green text and neutral best-node rings must not become red dots.
        for i in 0..15 {
            let x = 35.0 + ((i * 173) % 740) as f64;
            let y = 30.0 + ((i * 89) % 470) as f64;
            paint_circle(&mut image, x, y, 4.0, [185, 185, 185]);
            paint_link(
                &mut image,
                (x - 5.0, y - 10.0),
                (x + 9.0, y - 10.0),
                [0, 235, 84],
            );
        }
        image
    }

    #[test]
    fn sparse_power_dots_register_and_follow_changed_canvas_camera() {
        let nodes = graph();
        let a = sparse_power_scene(&nodes, 0.19, 65.0, 76.0);
        let r = register_power_image(&a, &nodes, None)
            .expect("sparse power subset should identify the full graph");
        assert!(
            (r.scale - 0.19).abs() < 0.002
                && (r.tx - 65.0).abs() < 2.0
                && (r.ty - 76.0).abs() < 2.0,
            "{r:?}"
        );
        let b = sparse_power_scene(&nodes, 0.215, 39.0, 52.0);
        let r2 = register_power_image(&b, &nodes, Some(&r)).expect("changed power camera");
        assert!(
            (r2.scale - 0.215).abs() < 0.002
                && (r2.tx - 39.0).abs() < 2.0
                && (r2.ty - 52.0).abs() < 2.0,
            "{r2:?}"
        );
    }

    #[test]
    fn sparse_power_accepts_cyan_and_mixed_palettes_without_matching_text() {
        let nodes = graph();
        for mixed in [false, true] {
            let mut im = sparse_power_scene(&nodes, 0.19, 65.0, 76.0);
            for (x, y, p) in im.enumerate_pixels_mut() {
                let [r, g, b] = p.0;
                if r > 100
                    && r > g.saturating_add(35)
                    && r > b.saturating_add(35)
                    && (!mixed || (x / 90 + y / 80) % 2 == 0)
                {
                    *p = Rgb([36, 197, 239]);
                }
            }
            // Colored label strokes and glyph-like outlines are outliers,
            // not node centers, even when the label uses the dot hue.
            for i in 0..12 {
                let x = 32.0 + ((i * 181) % 745) as f64;
                let y = 23.0 + ((i * 103) % 480) as f64;
                paint_link(&mut im, (x, y), (x, y + 8.0), [36, 210, 245]);
                paint_link(&mut im, (x + 4.0, y), (x + 4.0, y + 8.0), [36, 210, 245]);
                paint_link(&mut im, (x, y), (x + 4.0, y), [36, 210, 245]);
            }
            let r = register_power_image(&im, &nodes, None)
                .expect("blue/cyan and mixed power palettes");
            assert!(
                (r.scale - 0.19).abs() < 0.002
                    && (r.tx - 65.0).abs() < 2.0
                    && (r.ty - 76.0).abs() < 2.0,
                "{r:?}"
            );
        }
    }

    #[test]
    fn sparse_power_dots_reject_ambiguous_copied_geometry() {
        let nodes = graph();
        let im = sparse_power_scene(&nodes, 0.19, 65.0, 76.0);
        let mut repeated = nodes.clone();
        repeated.extend(nodes.into_iter().map(|mut n| {
            n.id += 500;
            n.x += 12000.0;
            n
        }));
        assert!(register_power_image(&im, &repeated, None).is_none());
        assert!(register_power_image(
            &RgbImage::from_pixel(820, 550, Rgb([8, 9, 17])),
            &repeated,
            None
        )
        .is_none());
    }

    #[test]
    fn cached_marker_projection_omits_native_controls() {
        assert!(game_tree_content_position(530.0, 310.0, 1280, 720));
        assert!(!game_tree_content_position(640.0, 20.0, 1280, 720));
        assert!(!game_tree_content_position(1230.0, 90.0, 1280, 720));
        assert!(!game_tree_content_position(60.0, 680.0, 1280, 720));
        assert!(!game_tree_content_position(-2.0, 300.0, 1280, 720));
    }

    #[test]
    fn upper_right_controls_follow_the_weapon_rows_and_visible_search_frame() {
        let (w, h) = (1280, 720);
        for scale in [0.8, 1.2] {
            for (search, refund) in [(true, false), (false, false), (true, true)] {
                let mut image = scene(w, h);
                for y in 0..250 {
                    for x in w - 260..w {
                        image.put_pixel(x, y, Rgb([10, 12, 16]));
                    }
                }
                let mut panel = |top: f64, bottom: f64, inset: f64, rgb| {
                    for y in (top * scale) as u32..(bottom * scale) as u32 {
                        for x in w - (inset * scale) as u32..w {
                            image.put_pixel(x, y, Rgb(rgb));
                        }
                    }
                };
                panel(7., 34., 168., [81, 64, 41]);
                panel(42., 58., 163., [4, 4, 4]);
                panel(69., 85., 163., [4, 4, 4]);
                panel(91., 118., 168., [81, 64, 41]);
                if refund {
                    panel(124., 148., 168., [81, 64, 41]);
                    panel(150., 203., 163., [49, 45, 40]);
                    panel(160., 177., 159., [4, 4, 4]);
                    panel(187., 195., 159., [4, 4, 4]);
                } else if search {
                    panel(124., 178., 163., [49, 45, 40]);
                }
                let surface = passive_tree_surface(&image).expect("visible scaled controls");
                let regions = surface.projection_regions(w.into(), h.into(), &[]);
                for (inward, down, visible) in [
                    (174., 48., true),
                    (153., 48., false),
                    (65., 150., !search),
                    (65., 193., !refund),
                    (65., 209., true),
                ] {
                    let (x, y) = (f64::from(w) - inward * scale, down * scale);
                    assert_eq!(surface.contains(x, y, w.into(), h.into(), 0.), visible);
                    assert_eq!(
                        regions
                            .iter()
                            .any(|&[l, t, rw, rh]| x >= l && x < l + rw && y >= t && y < t + rh),
                        visible,
                        "scaled upper-right control at ({x}, {y}), search={search}, refund={refund}"
                    );
                }
            }
        }
    }

    #[test]
    fn upper_right_hud_clips_each_control_at_its_own_edge() {
        for (w, h) in [(1280., 720.), (2560., 1440.), (3440., 1440.)] {
            let surface = TreeSurface::default();
            let regions = surface.projection_regions(w, h, &[]);
            for (inward, down, visible) in [
                (194., 18., true),
                (181., 18., false), // information button
                (170., 50., true),
                (159., 50., false), // weapon-set rows
                (174., 105., true),
                (163., 105., false), // ascendancy points
                (169., 149., true),
                (158., 149., false), // search frame
                (70., 182., true),
                (70., 175., false), // lower edge of search
            ] {
                let x = w - inward * h / 720.;
                let y = down * h / 720.;
                assert_eq!(
                    regions
                        .iter()
                        .any(|&[l, t, rw, rh]| x >= l && x < l + rw && y >= t && y < t + rh),
                    visible,
                    "control at ({x},{y}) in {w}×{h}"
                );
                assert_eq!(surface.contains(x, y, w, h, 0.), visible);
            }
        }
    }

    #[test]
    fn resource_hud_leaves_labels_and_space_around_the_frames_exposed() {
        for (w, h) in [(1280., 720.), (1920., 1080.), (3440., 1440.)] {
            let surface = TreeSurface::default();
            let regions = surface.projection_regions(w, h, &[]);
            let unit = h / 720.;
            // Measured on the 720-high mouse-and-keyboard HUD. Coordinates
            // run inward from either side and upward from the bottom.
            for (inward, up, visible) in [
                (80., 161., true),  // Life/Shield and Mana/Spirit text
                (125., 142., true), // outside the round shoulder
                (230., 104., true), // just above the flask/skill bars
                (355., 78., true),  // beside the carved ends of the bars
                (80., 140., false), // top of the globe frame
                (134., 112., false),
                (230., 96., false), // solid bar
                (343., 66., false), // bar ornament
            ] {
                let y = h - up * unit;
                for x in [inward * unit, w - inward * unit] {
                    let drawn = regions
                        .iter()
                        .any(|&[l, t, rw, rh]| x >= l && x < l + rw && y >= t && y < t + rh);
                    assert_eq!(drawn, visible, "draw at ({x}, {y}) in {w}×{h}");
                    assert_eq!(
                        surface.contains(x, y, w, h, 0.),
                        visible,
                        "sample at ({x}, {y})"
                    );
                }
            }
            assert!(
                !surface.contains(230. * unit, h - 104. * unit, w, h, 8. * unit),
                "a sample that also covers the metal rail cannot verify an allocation"
            );
        }
    }

    #[test]
    fn resource_hud_follows_scaled_inset_action_bars() {
        let (w, h) = (1800, 720);
        for (scale, inset) in [(0.8, 230.), (1.2, 108.)] {
            let mut image = scene(w, h);
            let rail = h - (100. * scale) as u32;
            for y in rail..rail + (8. * scale) as u32 {
                for x in (inset + 147. * scale) as u32..(inset + 315. * scale) as u32 {
                    let color = if y == rail {
                        [143, 124, 110]
                    } else {
                        [64, 54, 48]
                    };
                    image.put_pixel(x, y, Rgb(color));
                    image.put_pixel(w - 1 - x, y, Rgb(color));
                }
            }
            let surface = passive_tree_surface(&image).expect("visible passive tree");
            let regions = surface.projection_regions(w.into(), h.into(), &[]);
            for inward in [inset + 230. * scale, f64::from(w) - inset - 230. * scale] {
                for (y, visible) in [(f64::from(rail) - 4., true), (f64::from(rail) + 3., false)] {
                    assert_eq!(
                        regions.iter().any(|&[l, t, rw, rh]| inward >= l
                            && inward < l + rw
                            && y >= t
                            && y < t + rh),
                        visible,
                        "scaled bar at ({inward},{y})"
                    );
                    assert_eq!(surface.contains(inward, y, w.into(), h.into(), 0.), visible);
                }
            }
            assert!(
                surface.contains(20., 650., w.into(), h.into(), 0.),
                "the margin outside an inset globe is visible tree"
            );
        }
    }

    #[test]
    fn bottom_center_clips_to_the_visible_experience_bar() {
        for (w, h, top) in [(1280, 720, 709), (1600, 900, 883), (2560, 1440, 1417)] {
            let mut image = scene(w, h);
            let middle = f64::from(w) / 2.;
            let exposed = |surface: TreeSurface, x: f64, y: f64| {
                surface
                    .projection_regions(w.into(), h.into(), &[])
                    .iter()
                    .any(|&[l, t, rw, rh]| x >= l && x < l + rw && y >= t && y < t + rh)
            };
            // A thin passive connection alone is not the HUD frame.
            for x in w / 3..w * 2 / 3 {
                image.put_pixel(x, top, Rgb([104, 96, 86]));
            }
            let bare = passive_tree_surface(&image).unwrap();
            assert!(!exposed(bare, middle, f64::from(top - 4)));
            for y in top + 1..h {
                for x in w / 3..w * 2 / 3 {
                    image.put_pixel(x, y, Rgb([61, 55, 47]));
                }
            }
            let surface = passive_tree_surface(&image).unwrap();
            assert!(
                exposed(surface, middle, f64::from(top - 2)),
                "{w}x{h} loses visible tree"
            );
            assert!(surface.contains(middle, f64::from(top - 2), w.into(), h.into(), 0.));
            assert!(
                !exposed(surface, middle, top.into()),
                "the experience bar must stay clear"
            );
            assert!(!surface.contains(middle, top.into(), w.into(), h.into(), 0.));
            assert!(
                !exposed(surface, f64::from(h) * 0.51, f64::from(top - 2)),
                "the new strip must not cover a corner HUD ornament"
            );
        }
    }

    #[test]
    fn bare_canvas_click_requires_a_rendered_node_at_the_projected_center() {
        let mut im = RgbImage::from_pixel(820, 550, Rgb([8, 9, 17]));
        let reg = Registration {
            scale: 0.1,
            tx: 0.0,
            ty: 0.0,
            confidence: 0.9,
        };
        let present = WorldNode {
            id: 1,
            x: 7600.0,
            y: 600.0,
            neighbors: vec![],
        };
        let absent = WorldNode {
            id: 2,
            x: 7200.0,
            y: 600.0,
            neighbors: vec![],
        };
        let outside = WorldNode {
            id: 3,
            x: 8500.0,
            y: 600.0,
            neighbors: vec![],
        };
        paint_circle(&mut im, 760.0, 60.0, 4.0, [100, 85, 70]);
        // The planner has no game HUD: top-right canvas nodes are valid.
        assert!(tree_image_node_visible(&im, &reg, &present));
        assert!(!tree_image_node_visible(&im, &reg, &absent));
        assert!(!tree_image_node_visible(&im, &reg, &outside));
        paint_link(&mut im, (700.0, 60.0), (748.0, 60.0), [65, 56, 44]);
        assert!(
            !tree_image_node_visible(&im, &reg, &absent),
            "a bare link is not a node"
        );
    }

    #[test]
    fn planner_detects_thin_rings_after_downscaling_a_power_frame() {
        let bg = [8, 9, 17];
        let mut image = RgbImage::from_pixel(120, 120, Rgb(bg));
        let reg = Registration {
            scale: 0.225,
            tx: 60.,
            ty: 60.,
            confidence: 1.,
        };
        let node = WorldNode {
            id: 1,
            x: 0.,
            y: 0.,
            neighbors: vec![],
        };
        paint_circle(&mut image, 60., 60., 9.3, [34, 31, 27]);
        paint_circle(&mut image, 60., 60., 8.4, bg);
        assert!(tree_image_node_visible(&image, &reg, &node));
    }

    #[test]
    fn planner_feature_resolution_keeps_1920_canvas_pixels() {
        let image = RgbImage::from_pixel(1920, 1080, Rgb([8, 9, 17]));
        let site = FeatureImage::new_in(&image, false);
        assert_eq!((site.width, site.height, site.step), (1920, 1080, 1));
        // The game path retains its existing bounded sampling policy.
        let game = FeatureImage::new_in(&image, true);
        assert_eq!((game.width, game.height, game.step), (960, 540, 2));
    }

    #[test]
    fn zoomed_out_dense_planner_retains_tiny_nodes_and_registers() {
        let mut im = RgbImage::from_pixel(820, 550, Rgb([8, 9, 17]));
        let mut nodes = Vec::new();
        let mut rng = 149u32;
        for row in 0..43 {
            for col in 0..64 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = (col as f64 - 31.5) * 185.0 + (rng % 70) as f64;
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                let y = (row as f64 - 21.0) * 185.0 + (rng % 70) as f64;
                if (x / 6100.0).powi(2) + (y / 4000.0).powi(2) > 1.0 {
                    continue;
                }
                let id = nodes.len() as u32;
                nodes.push(WorldNode {
                    id,
                    x,
                    y,
                    neighbors: Vec::new(),
                });
                paint_circle(
                    &mut im,
                    x * 0.026 + 377.0,
                    y * 0.026 + 289.0,
                    if id % 17 == 0 { 2.5 } else { 1.36 },
                    [82, 73, 62],
                );
            }
        }
        for (x, y) in [(100.0, 90.0), (670.0, 140.0), (620.0, 480.0)] {
            paint_circle(&mut im, x, y, 27.0, [100, 80, 60]);
        }
        let r = register_tree_image(&im, &nodes, None)
            .expect("dense bare planner must register visible small nodes");
        assert!(
            (r.scale - 0.026).abs() < 0.0005
                && (r.tx - 377.0).abs() < 1.5
                && (r.ty - 289.0).abs() < 1.5,
            "{r:?}"
        );
    }

    #[test]
    fn planner_targets_require_distinct_graph_matches_and_visible_icons() {
        let nodes = graph();
        let image = render(&nodes, 0.19, 65.0, 76.0, false);
        let targets: Vec<_> = nodes
            .iter()
            .take(48)
            .map(|n| (n.id, 0.19 * n.x + 65., 0.19 * n.y + 76.))
            .collect();
        let r = register_planner_targets(&image, &nodes, &targets).unwrap();
        assert!((r.scale - 0.19).abs() < 1e-6);
        assert!((r.tx - 65.).abs() < 1e-6 && (r.ty - 76.).abs() < 1e-6);
        assert!(register_planner_targets(&image, &nodes, &[targets[1]; 48]).is_none());
        assert!(register_planner_targets(&image, &nodes, &targets[..8]).is_none());
        let blank = RgbImage::new(820, 550);
        assert!(register_planner_targets(&blank, &nodes, &targets).is_none());
        let mut stale = targets;
        stale[7].1 += 1.4;
        assert!(register_planner_targets(&image, &nodes, &stale).is_some());
        stale[7].1 += 32.;
        assert!(register_planner_targets(&image, &nodes, &stale).is_none());
    }

    #[test]
    fn bare_planner_canvas_registers_without_weakening_game_detection() {
        let nodes = graph();
        let mut image = render(&nodes, 0.19, 65.0, 76.0, false);
        // A planner canvas has no native title or point-counter controls.
        for y in 0..145 {
            for x in 690..820 {
                image.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        for y in 0..35 {
            for x in 330..490 {
                image.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        assert!(!is_passive_tree(&image));
        assert!(register(&image, &nodes, None).is_none());
        let r = register_tree_image(&image, &nodes, None).expect("bare canvas geometry");
        assert!(
            (r.scale - 0.19).abs() < 0.003
                && (r.tx - 65.0).abs() < 3.0
                && (r.ty - 76.0).abs() < 3.0,
            "{r:?}"
        );
    }

    #[test]
    fn quick_tracker_follows_a_pan_zoom_sequence_without_drift() {
        let nodes = graph();
        let initial = render(&nodes, 0.19, 65.0, 76.0, false);
        let registration = register(&initial, &nodes, None).unwrap();
        let mut tracker = QuickTracker::new(&initial, &nodes, registration)
            .expect("tracker initialized from verified geometry");
        for (scale, tx, ty) in [
            (0.19, 89.0, 64.0),
            (0.20, 73.0, 57.0),
            (0.212, 56.0, 49.0),
            (0.212, 33.0, 66.0),
            (0.203, 48.0, 76.0),
            (0.19, 65.0, 76.0),
        ] {
            let frame = render(&nodes, scale, tx, ty, false);
            let r = tracker.track(&frame).expect("incremental tracking");
            assert!(
                (r.scale - scale).abs() < 0.002
                    && (r.tx - tx).abs() < 2.0
                    && (r.ty - ty).abs() < 2.0,
                "{r:?}, expected {scale} {tx} {ty}"
            );
        }
    }

    #[test]
    fn quick_tracker_fails_closed_on_lost_tree_or_unrelated_pixels() {
        let nodes = graph();
        let initial = render(&nodes, 0.19, 65.0, 76.0, false);
        let registration = register(&initial, &nodes, None).unwrap();
        let mut tracker = QuickTracker::new(&initial, &nodes, registration).unwrap();
        let lost = RgbImage::from_pixel(820, 550, Rgb([10, 12, 16]));
        assert!(tracker.track(&lost).is_none());
        assert!(tracker.current().is_none());
        assert!(
            tracker.track(&initial).is_none(),
            "lost tracker cannot return former coordinates"
        );
        let mut tracker = QuickTracker::new(&initial, &nodes, registration).unwrap();
        assert!(
            tracker.track(&scene(820, 550)).is_none(),
            "unrelated dark screen with controls cannot prove motion"
        );
        assert!(tracker.current().is_none());
    }

    #[test]
    fn refuses_identical_geometric_matches() {
        let nodes = graph();
        let im = render(&nodes, 0.19, 65.0, 76.0, false);
        let mut repeated = nodes.clone();
        repeated.extend(nodes.into_iter().map(|mut n| {
            n.id += 500;
            n.x += 12000.0;
            n
        }));
        assert!(register(&im, &repeated, None).is_none());
    }

    #[test]
    fn reports_only_supported_visible_allocation_states() {
        let mut nodes = vec![
            WorldNode {
                id: 1,
                x: 0.0,
                y: 0.0,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 62.0,
                y: 0.0,
                neighbors: vec![1],
            },
            WorldNode {
                id: 3,
                x: 130.0,
                y: 100.0,
                neighbors: vec![4],
            },
            WorldNode {
                id: 4,
                x: 190.0,
                y: 100.0,
                neighbors: vec![3],
            },
            WorldNode {
                id: 5,
                x: 100.0,
                y: 190.0,
                neighbors: vec![6],
            },
            WorldNode {
                id: 6,
                x: 180.0,
                y: 190.0,
                neighbors: vec![5],
            },
            WorldNode {
                id: 7,
                x: 50.0,
                y: 1200.0,
                neighbors: vec![],
            },
        ];
        let mut im = scene(700, 500);
        let r = Registration {
            scale: 1.0,
            tx: 100.0,
            ty: 100.0,
            confidence: 0.99,
        };
        paint_link(&mut im, (100.0, 100.0), (162.0, 100.0), [220, 184, 124]);
        paint_link(&mut im, (230.0, 200.0), (290.0, 200.0), [55, 47, 35]);
        for n in &nodes {
            if n.id != 7 {
                paint_circle(&mut im, n.x + 100.0, n.y + 100.0, 4.0, [85, 72, 60]);
            }
        }
        let evidence = visible_nodes(&im, &nodes, &r);
        let status = |id| evidence.iter().find(|v| v.id == id).map(|v| v.allocation);
        assert_eq!(status(1), Some(Allocation::Allocated));
        assert_eq!(status(2), Some(Allocation::Allocated));
        assert_eq!(status(3), Some(Allocation::Unallocated));
        assert_eq!(status(4), Some(Allocation::Unallocated));
        assert_eq!(status(5), Some(Allocation::Unknown));
        assert_eq!(status(7), None);
        // Obscured/off-screen adjacent nodes cannot establish non-allocation.
        nodes[2].neighbors.push(7);
        let evidence = visible_nodes(&im, &nodes, &r);
        assert_eq!(
            evidence.iter().find(|v| v.id == 3).unwrap().allocation,
            Allocation::Unknown
        );
    }

    #[test]
    fn rejects_unrelated_dark_gold_plaque_without_passive_controls() {
        let mut im = scene(820, 550);
        for y in 0..150 {
            for x in 690..820 {
                im.put_pixel(x, y, Rgb([10, 12, 16]));
            }
        }
        assert!(!is_passive_tree(&im));
    }

    #[test]
    fn does_not_treat_identical_positions_or_self_links_as_verified() {
        let nodes = vec![
            WorldNode {
                id: 1,
                x: 0.0,
                y: 0.0,
                neighbors: vec![1],
            },
            WorldNode {
                id: 2,
                x: 70.0,
                y: 0.0,
                neighbors: vec![4],
            },
            WorldNode {
                id: 3,
                x: 70.0,
                y: 0.0,
                neighbors: vec![4],
            },
            WorldNode {
                id: 4,
                x: 130.0,
                y: 0.0,
                neighbors: vec![2, 3],
            },
        ];
        let mut im = scene(700, 500);
        let r = Registration {
            scale: 1.0,
            tx: 100.0,
            ty: 100.0,
            confidence: 0.99,
        };
        paint_link(&mut im, (170.0, 100.0), (230.0, 100.0), [220, 184, 124]);
        for n in &nodes {
            paint_circle(&mut im, n.x + 100.0, n.y + 100.0, 4.0, [85, 72, 60]);
        }
        let visible = visible_nodes(&im, &nodes, &r);
        assert_eq!(
            visible.iter().find(|n| n.id == 1).unwrap().allocation,
            Allocation::Unknown
        );
        assert!(visible.iter().all(|n| n.id != 2 && n.id != 3));
        assert_eq!(
            visible.iter().find(|n| n.id == 4).unwrap().allocation,
            Allocation::Unknown
        );
    }

    #[test]
    fn partial_dim_is_only_continuity_evidence_for_genuinely_cropped_endpoints() {
        let mut nodes = vec![
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2, 3],
            },
            WorldNode {
                id: 2,
                x: 85.,
                y: 0.,
                neighbors: vec![1],
            },
            WorldNode {
                id: 3,
                x: -450.,
                y: 0.,
                neighbors: vec![1],
            },
        ];
        let r = Registration {
            scale: 1.,
            tx: 300.,
            ty: 260.,
            confidence: 0.99,
        };
        let mut im = scene(900, 600);
        paint_link(&mut im, (300., 260.), (385., 260.), [55, 48, 37]);
        paint_circle(&mut im, 300., 260., 5., [75, 65, 53]);
        paint_circle(&mut im, 385., 260., 5., [75, 65, 53]);
        let observation = |im: &RgbImage, nodes: &[WorldNode]| {
            observe_nodes_with_edges(im, nodes, &[], &r)
                .into_iter()
                .find(|n| n.node.id == 1)
                .unwrap()
        };
        let evidence = observation(&im, &nodes);
        assert_eq!(evidence.node.allocation, Allocation::Unknown);
        assert!(
            evidence.partial_dim,
            "visible dim edge can corroborate prior state when other endpoint is cropped"
        );
        // Move the unrendered neighbor inside the canvas. This is unknown
        // evidence, not a cropped endpoint.
        nodes[2].x = -80.;
        assert!(!observation(&im, &nodes).partial_dim);
        // Missing graph identity must not be mistaken for outside view.
        nodes[2].x = -450.;
        nodes[0].neighbors.push(99);
        assert!(!observation(&im, &nodes).partial_dim);
        nodes[0].neighbors.pop();
        let mut cropped_active = im.clone();
        paint_link(
            &mut cropped_active,
            (270., 260.),
            (288., 260.),
            [225, 185, 125],
        );
        assert!(
            !observation(&cropped_active, &nodes).partial_dim,
            "visible active prefix toward cropped endpoint contradicts held dim state"
        );
        let mut no_link = scene(900, 600);
        paint_circle(&mut no_link, 300., 260., 5., [75, 65, 53]);
        paint_circle(&mut no_link, 385., 260., 5., [75, 65, 53]);
        assert!(
            !observation(&no_link, &nodes).partial_dim,
            "visible unsupported edge is not partial proof"
        );
        // Vividly bright isolated icon or active edge remains decisive.
        let mut vivid = im.clone();
        paint_circle(&mut vivid, 300., 260., 5., [160, 80, 230]);
        assert!(!observation(&vivid, &nodes).partial_dim);
        paint_link(&mut im, (300., 260.), (385., 260.), [225, 185, 125]);
        let active = observation(&im, &nodes);
        assert_eq!(active.node.allocation, Allocation::Allocated);
        assert!(!active.partial_dim);
    }

    #[test]
    fn enlarged_neutral_glyph_and_inset_jewel_keep_dim_proof_through_zoom_levels() {
        let nodes = vec![
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2, 3, 4],
            },
            WorldNode {
                id: 2,
                x: 0.,
                y: 1000.,
                neighbors: vec![1, 5],
            },
            WorldNode {
                id: 3,
                x: -280.,
                y: -270.,
                neighbors: vec![1],
            },
            WorldNode {
                id: 4,
                x: 310.,
                y: 25.,
                neighbors: vec![1],
            },
            WorldNode {
                id: 5,
                x: 800.,
                y: 1000.,
                neighbors: vec![2],
            },
        ];
        for scale in [0.117, 0.162, 0.207, 0.252] {
            let r = Registration {
                scale,
                tx: 520.2,
                ty: 250.4,
                confidence: 0.99,
            };
            let mut half = scene(1280, 720);
            let p = |i: usize| r.position(nodes[i].x, nodes[i].y);
            for i in [1, 2, 3] {
                paint_link(&mut half, p(0), p(i), [55, 48, 37]);
            }
            paint_link(&mut half, p(1), p(4), [225, 185, 125]);
            let (x, y) = p(0);
            let outer = 42. * scale;
            paint_circle(&mut half, x, y, outer, [68, 61, 49]);
            paint_circle(&mut half, x, y, outer * 0.76, [33, 30, 26]);
            // The neutral travel plus expands with camera zoom. Its
            // bright core is not an allocated colored jewel/glow.
            let glyph = 24. * scale;
            for yy in (y - glyph).floor() as i32..=(y + glyph).ceil() as i32 {
                for xx in (x - glyph).floor() as i32..=(x + glyph).ceil() as i32 {
                    let dx = (f64::from(xx) - x).abs();
                    let dy = (f64::from(yy) - y).abs();
                    if (dx <= glyph && dy <= (7. * scale).max(0.55))
                        || (dy <= glyph && dx <= (7. * scale).max(0.55))
                    {
                        half.put_pixel(xx as u32, yy as u32, Rgb([180, 174, 168]));
                    }
                }
            }
            let (x, y) = p(1);
            paint_circle(&mut half, x, y, 61. * scale, [164, 138, 90]);
            paint_circle(&mut half, x, y, 46. * scale, [33, 28, 32]);
            paint_circle(&mut half, x, y, 24. * scale, [198, 155, 244]);
            for i in [2, 3, 4] {
                let (x, y) = p(i);
                paint_circle(&mut half, x, y, 40. * scale, [78, 68, 56]);
            }
            let full =
                image::imageops::resize(&half, 2560, 1440, image::imageops::FilterType::Nearest);
            for (image, step) in [(&half, 1.), (&full, 2.)] {
                let projected = Registration {
                    scale: r.scale * step,
                    tx: r.tx * step,
                    ty: r.ty * step,
                    ..r
                };
                let observed = visible_nodes(image, &nodes, &projected);
                let state = |id| observed.iter().find(|n| n.id == id).map(|n| n.allocation);
                assert_eq!(
                    state(1),
                    Some(Allocation::Unallocated),
                    "zoom {scale}, sample {step}"
                );
                assert_eq!(
                    state(2),
                    Some(Allocation::Allocated),
                    "jewel at zoom {scale}, sample {step}"
                );
            }
        }
    }

    #[test]
    fn neutral_attribute_core_and_dim_link_to_bright_jewel_are_unallocated_at_both_scales() {
        let nodes = vec![
            WorldNode {
                id: 1,
                x: 0.0,
                y: 0.0,
                neighbors: vec![2, 3, 4],
            },
            WorldNode {
                id: 2,
                x: 0.0,
                y: 170.0,
                neighbors: vec![1, 5],
            },
            WorldNode {
                id: 3,
                x: 40.0,
                y: 4.0,
                neighbors: vec![1],
            },
            WorldNode {
                id: 4,
                x: -40.0,
                y: -45.0,
                neighbors: vec![1],
            },
            WorldNode {
                id: 5,
                x: 120.0,
                y: 170.0,
                neighbors: vec![2],
            },
        ];
        let mut full = scene(2560, 1440);
        let origin = (770.0, 630.0);
        // Long muted connection ends at a large, bright allocated socket.
        paint_link(&mut full, origin, (770.0, 800.0), [55, 48, 37]);
        paint_link(&mut full, origin, (810.0, 634.0), [55, 48, 37]);
        paint_link(
            &mut full,
            (origin.0, origin.1 + 1.0),
            (810.0, 635.0),
            [40, 35, 28],
        );
        paint_link(&mut full, (770.0, 800.0), (890.0, 800.0), [230, 190, 130]);
        // A narrow curved muted connection, with a tiny crossing and
        // alternating antialias brightness as in sampled game pixels.
        let endpoint = Point { x: 730.0, y: 585.0 };
        let center = Point {
            x: 780.0,
            y: 580.8333333333,
        };
        let path = LinkPath::new(
            Point {
                x: origin.0,
                y: origin.1,
            },
            endpoint,
            Some(center.into()),
        )
        .unwrap();
        for i in 0..=(path.length() * 3.0).ceil() as u32 {
            let distance = path.length() * f64::from(i) / (path.length() * 3.0).ceil();
            let (p, _) = path.sample(distance);
            let color = if i % 11 < 2 {
                [32, 29, 22]
            } else {
                [55, 48, 37]
            };
            let (x, y) = (p.x.round() as u32, p.y.round() as u32);
            for dy in -1i32..=1 {
                for dx in -1i32..=1 {
                    let c = if dx == 0 && dy == 0 {
                        color
                    } else {
                        [35, 31, 25]
                    };
                    let (xx, yy) = ((x as i32 + dx) as u32, (y as i32 + dy) as u32);
                    if full.get_pixel(xx, yy).0[0] < c[0] {
                        full.put_pixel(xx, yy, Rgb(c));
                    }
                }
            }
        }
        // Attribute icons have a naturally bright, desaturated plus glyph
        // on a muted frame; that is not an allocated glow.
        paint_circle(&mut full, origin.0, origin.1, 6.0, [69, 61, 48]);
        for x in -3i32..=3 {
            for y in -3i32..=3 {
                if (x == 0 || y == 0) && x * x + y * y <= 9 {
                    full.put_pixel((770 + x) as u32, (630 + y) as u32, Rgb([171, 169, 158]));
                }
            }
        }
        paint_circle(&mut full, 770.0, 800.0, 9.0, [170, 143, 92]);
        paint_circle(&mut full, 770.0, 800.0, 4.0, [175, 148, 240]);
        paint_circle(&mut full, 810.0, 634.0, 5.0, [85, 73, 60]);
        paint_circle(&mut full, 730.0, 585.0, 5.0, [85, 73, 60]);
        paint_circle(&mut full, 890.0, 800.0, 5.0, [190, 145, 95]);
        let edges = [WorldEdge {
            from: 1,
            to: 4,
            center: Some((10.0, -49.1666666667)),
            shared_orbit: false,
        }];
        for sample in [1u32, 2] {
            let image = if sample == 1 {
                full.clone()
            } else {
                RgbImage::from_fn(1280, 720, |x, y| *full.get_pixel(x * 2, y * 2))
            };
            let s = f64::from(sample);
            let reg = Registration {
                scale: 1.0 / s,
                tx: origin.0 / s,
                ty: origin.1 / s,
                confidence: 0.99,
            };
            let visible = visible_nodes_with_edges(&image, &nodes, &edges, &reg);
            let state = |id| visible.iter().find(|n| n.id == id).map(|n| n.allocation);
            assert_eq!(
                state(1),
                Some(Allocation::Unallocated),
                "sample={sample}, {visible:?}"
            );
            assert_eq!(
                state(2),
                Some(Allocation::Allocated),
                "bright jewel must remain allocated"
            );
        }
    }

    #[test]
    fn muted_attribute_glyph_stays_muted_at_fractional_pixel_boundary() {
        let mut image = RgbImage::from_pixel(32, 32, Rgb([16, 12, 9]));
        for (x, y) in [(15, 15), (15, 16), (15, 17), (14, 16), (16, 16)] {
            image.put_pixel(x, y, Rgb([170, 165, 160]));
        }
        // The rendered neutral plus sits slightly below its fractional
        // center. Rounding all samples to a different pixel center used
        // to move part of this normal glyph into the alleged bright rim.
        for y in [15.45, 15.65] {
            assert!(
                icon_is_muted(&image, Point { x: 15., y }, 2., TreeSurface::default()),
                "muted glyph changed state at y={y}"
            );
        }
        image.put_pixel(15, 17, Rgb([200, 80, 30]));
        assert!(!icon_is_muted(
            &image,
            Point { x: 15., y: 15.45 },
            2.,
            TreeSurface::default()
        ));
    }

    #[test]
    fn neutral_glyph_fallback_cannot_read_tooltip_just_beyond_icon_rim() {
        let mut im = scene(1280, 720);
        let p = (600., 300.);
        let q = (740., 300.);
        paint_link(&mut im, p, q, [55, 48, 37]);
        paint_circle(&mut im, p.0, p.1, 14., [90, 80, 68]);
        // Broad dim circular frame and a neutral plus glyph. The glyph is
        // too bright for ordinary mute proof, but a clear exterior rim
        // can distinguish it from a real allocation at this larger zoom.
        for y in -10i32..=10 {
            for x in -10i32..=10 {
                if x.abs() <= 2 || y.abs() <= 2 {
                    im.put_pixel((600 + x) as u32, (300 + y) as u32, Rgb([180, 174, 168]));
                }
            }
        }
        paint_circle(&mut im, q.0, q.1, 14., [85, 75, 63]);
        let nodes = [
            WorldNode {
                id: 1,
                x: p.0,
                y: p.1,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: q.0,
                y: q.1,
                neighbors: vec![1],
            },
        ];
        let reg = Registration {
            scale: 1.,
            tx: 0.,
            ty: 0.,
            confidence: 1.,
        };
        let state = |image: &RgbImage, surface: TreeSurface, id| {
            observe_nodes_with_edges_in(image, &nodes, &[], &reg, surface)
                .into_iter()
                .find(|n| n.node.id == id)
                .map(|n| n.node.allocation)
        };
        assert_eq!(
            state(&im, TreeSurface::default(), 1),
            Some(Allocation::Unallocated)
        );
        // The tooltip body stops 20.5 px away from the icon: ordinary
        // 14px ring measurements and the outgoing link do not intersect
        // it, but the larger 21px neutral-rim disk does.
        let surface = TreeSurface::default()
            .with_tooltip_fractions([420. / 1280., 220. / 720., 579.5 / 1280., 380. / 720.])
            .unwrap();
        for y in 220..380 {
            for x in 420..580 {
                im.put_pixel(x, y, Rgb([1, 1, 2]));
            }
        }
        assert_eq!(state(&im, surface, 1), Some(Allocation::Unknown));
        assert_eq!(state(&im, surface, 2), Some(Allocation::Unallocated));
        // Ordinary muted artwork needs only the smaller, exposed disk.
        // Do not lose proven missing nodes merely because neutral-glyph
        // evidence would need a larger footprint at this zoom.
        paint_circle(&mut im, p.0, p.1, 14., [90, 80, 68]);
        assert_eq!(state(&im, surface, 1), Some(Allocation::Unallocated));
    }

    #[test]
    fn thin_sampled_arc_stays_dim_across_subpixel_motion() {
        let p = Point {
            x: 200.53,
            y: 175.145,
        };
        let q = Point {
            x: 224.99,
            y: 199.155,
        };
        let c = Point {
            x: 234.246,
            y: 165.26,
        };
        let LinkPath::Arc {
            radius,
            angle,
            turn,
            ..
        } = LinkPath::new(p, q, Some(c.into())).unwrap()
        else {
            unreachable!()
        };
        let mut im = scene(640, 480);
        let background = [10., 12., 16.];
        let foreground = [60., 51., 39.];
        // A sub-pixel-wide anti-aliased curve, not a solid wide test line.
        for y in 160..210u32 {
            for x in 180..240u32 {
                let dx = f64::from(x) - c.x;
                let dy = f64::from(y) - c.y;
                let delta = (dy.atan2(dx) - angle + std::f64::consts::PI)
                    .rem_euclid(std::f64::consts::TAU)
                    - std::f64::consts::PI;
                if !(0.0..=1.0).contains(&(delta / turn)) {
                    continue;
                }
                let alpha = (0.79 - (dx.hypot(dy) - radius).abs()).clamp(0., 1.);
                im.put_pixel(
                    x,
                    y,
                    Rgb(std::array::from_fn(|i| {
                        (background[i] + (foreground[i] - background[i]) * alpha).round() as u8
                    })),
                );
            }
        }
        for dx in [-0.2, 0., 0.2] {
            for dy in [-0.2, 0., 0.2] {
                let shifted = |p: Point| Point {
                    x: p.x + dx,
                    y: p.y + dy,
                };
                let path = LinkPath::new(shifted(p), shifted(q), Some(shifted(c).into())).unwrap();
                assert!(
                    interior_dim_link(&im, path, 2., 2., 1., TreeSurface::default()),
                    "thin connection lost at ({dx}, {dy})"
                );
            }
        }
        // Possible active coloration in the same corridor is still a veto.
        let path = LinkPath::new(p, q, Some(c.into())).unwrap();
        let (mid, _) = path.sample(path.length() * 0.5);
        im.put_pixel(
            mid.x.round() as u32,
            mid.y.round() as u32,
            Rgb([165, 40, 30]),
        );
        assert!(!interior_dim_link(
            &im,
            path,
            2.,
            2.,
            1.,
            TreeSurface::default()
        ));
    }

    #[test]
    fn native_weapon_metal_confirms_spent_icons_after_the_guide_is_removed() {
        let camera = Registration {
            scale: 0.075,
            tx: 350.,
            ty: 300.,
            confidence: 1.,
        };
        let nodes: Vec<_> = (0..3)
            .map(|id| WorldNode {
                id,
                x: f64::from(id) * 400.,
                y: 0.,
                neighbors: (0..3).filter(|n| id.abs_diff(*n) == 1).collect(),
            })
            .collect();
        for metal in [[44, 46, 22], [104, 64, 41]] {
            let mut im = scene(1100, 720);
            for n in &nodes {
                let (x, y) = camera.position(n.x, n.y);
                paint_circle(&mut im, x, y, 4.5, metal);
                paint_circle(
                    &mut im,
                    x,
                    y,
                    2.75,
                    if n.id == 2 {
                        [60, 54, 50]
                    } else {
                        [189, 185, 142]
                    },
                );
            }
            let scan =
                scan_tree_allocations(&im, &nodes, &[], &camera, TreeSurface::default(), None);
            assert_eq!(scan.observations.len(), 3);
            for o in scan.observations {
                assert_eq!(
                    o.node.allocation == Allocation::Allocated,
                    o.node.id != 2,
                    "metal {metal:?} node {}",
                    o.node.id
                );
            }
            assert_ne!(scan.links.get(&(0, 1)), Some(&LinkEvidence::Bright));
        }
    }

    #[test]
    fn poe2_spent_weapon_path_starts_at_a_shared_attribute_under_the_guide() {
        let camera = Registration {
            scale: 0.135,
            tx: 350.,
            ty: 300.,
            confidence: 1.,
        };
        let nodes: Vec<_> = (0..4)
            .map(|id: u32| WorldNode {
                id,
                x: f64::from(id) * 400.,
                y: 0.,
                neighbors: (0..4).filter(|n| id.abs_diff(*n) == 1).collect(),
            })
            .collect();
        let mut image = scene(900, 720);
        // A cyan guide enters the green branch. Its far end has a green
        // guide outline around a genuinely unspent connection.
        for y in [297., 303.] {
            paint_link(&mut image, (350., y), (404., y), [17, 91, 108]);
            paint_link(&mut image, (458., y), (512., y), [62, 113, 34]);
        }
        paint_link(&mut image, (404., 300.), (458., 300.), [90, 106, 65]);
        paint_link(&mut image, (458., 300.), (512., 300.), [47, 40, 27]);
        paint_link(&mut image, (350., 300.), (404., 300.), [19, 54, 33]);
        for (x, rim, glyph) in [
            (350., [135, 108, 60], [112, 138, 216]),
            (404., [62, 68, 31], [48, 44, 63]),
            (458., [62, 68, 31], [104, 144, 230]),
            (512., [62, 113, 34], [48, 44, 63]),
        ] {
            paint_passive_frame(&mut image, (x, 300.), 5.8, rim, glyph);
        }
        // The same narrow lightning glyph covers less than 30% of each
        // core. Only the first has native green metal inside its outline.
        for x in [404., 512.] {
            for y in 298..=302 {
                let y = f64::from(y);
                paint_link(&mut image, (x - 1., y), (x + 2., y), [104, 144, 230]);
            }
        }
        for gap in [0., 3., 21.] {
            if gap > 0. {
                paint_link(
                    &mut image,
                    (377. - gap, 300.),
                    (377. + gap, 300.),
                    [47, 40, 27],
                );
            }
            let scan =
                scan_tree_allocations(&image, &nodes, &[], &camera, TreeSurface::default(), None);
            let state = |id| {
                scan.observations
                    .iter()
                    .find(|o| o.node.id == id)
                    .unwrap()
                    .node
                    .allocation
            };
            for id in 0..3 {
                assert_eq!(state(id), Allocation::Allocated, "node {id}");
            }
            assert_ne!(state(3), Allocation::Allocated);
            let lit = |edge| scan.links.get(&edge) == Some(&LinkEvidence::Bright);
            assert!(!lit((2, 3)), "the remaining branch needs its anchor");
            assert_eq!(lit((0, 1)), gap == 0., "shared entry, gap {gap}");
            assert!(
                lit((1, 2)),
                "the spent branch remains lit without its guide"
            );
        }
    }

    #[test]
    fn spent_weapon_set_branches_have_lit_icons_inside_the_guide_outlines() {
        let camera = Registration {
            scale: 0.075,
            tx: 350.,
            ty: 300.,
            confidence: 1.,
        };
        let nodes: Vec<_> = (0..3)
            .map(|i| WorldNode {
                id: i,
                x: f64::from(i) * 300.,
                y: 0.,
                neighbors: (0..3).filter(|j| i.abs_diff(*j) == 1).collect(),
            })
            .collect();
        for (rail, core) in [
            ([171, 27, 28], [133, 79, 51]),
            ([58, 113, 30], [57, 82, 24]),
        ] {
            for spent in [false, true] {
                let mut im = scene(1100, 720);
                for dy in -1..=1 {
                    paint_link(
                        &mut im,
                        (350., 300. + f64::from(dy)),
                        (395., 300. + f64::from(dy)),
                        if dy != 0 {
                            rail
                        } else if spent {
                            core
                        } else {
                            [39, 33, 25]
                        },
                    );
                }
                for n in &nodes {
                    let (x, y) = camera.position(n.x, n.y);
                    paint_circle(&mut im, x, y, 4.5, rail);
                    paint_circle(
                        &mut im,
                        x,
                        y,
                        3.,
                        if spent { [154, 154, 108] } else { [65, 55, 47] },
                    );
                }
                let scan =
                    scan_tree_allocations(&im, &nodes, &[], &camera, TreeSurface::default(), None);
                assert_eq!(scan.observations.len(), 3);
                for o in scan.observations {
                    assert_eq!(
                        o.node.allocation == Allocation::Allocated,
                        spent,
                        "rail {rail:?} node {}",
                        o.node.id
                    );
                }
            }
        }
    }

    #[test]
    fn vivid_weapon_set_link_and_bright_neutral_ring_do_not_prove_unallocated() {
        let nodes = vec![
            WorldNode {
                id: 1,
                x: 0.0,
                y: 0.0,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 100.0,
                y: 0.0,
                neighbors: vec![1],
            },
            WorldNode {
                id: 3,
                x: 0.0,
                y: 100.0,
                neighbors: vec![4],
            },
            WorldNode {
                id: 4,
                x: 100.0,
                y: 100.0,
                neighbors: vec![3],
            },
        ];
        let mut image = scene(900, 600);
        let r = Registration {
            scale: 1.0,
            tx: 200.0,
            ty: 200.0,
            confidence: 0.99,
        };
        paint_link(&mut image, (200.0, 200.0), (300.0, 200.0), [150, 35, 22]);
        paint_link(&mut image, (200.0, 300.0), (300.0, 300.0), [55, 47, 35]);
        for n in &nodes {
            paint_circle(
                &mut image,
                n.x + 200.0,
                n.y + 200.0,
                4.0,
                if n.id == 3 {
                    [195, 195, 195]
                } else {
                    [85, 72, 60]
                },
            );
        }
        let visible = visible_nodes(&image, &nodes, &r);
        assert_eq!(
            visible.iter().find(|n| n.id == 1).unwrap().allocation,
            Allocation::Unknown,
            "vivid red link is not dim evidence"
        );
        assert_eq!(
            visible.iter().find(|n| n.id == 3).unwrap().allocation,
            Allocation::Unknown,
            "neutral bright outer ring remains ambiguous"
        );
    }

    #[test]
    fn dim_links_do_not_prove_bright_isolated_node_unallocated() {
        let nodes = vec![
            WorldNode {
                id: 1,
                x: 0.0,
                y: 0.0,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 70.0,
                y: 0.0,
                neighbors: vec![1],
            },
        ];
        let mut im = scene(700, 500);
        let r = Registration {
            scale: 1.0,
            tx: 100.0,
            ty: 100.0,
            confidence: 0.99,
        };
        paint_link(&mut im, (100.0, 100.0), (170.0, 100.0), [55, 47, 35]);
        paint_circle(&mut im, 100.0, 100.0, 5.0, [175, 185, 250]);
        paint_circle(&mut im, 170.0, 100.0, 4.0, [85, 72, 60]);
        let visible = visible_nodes(&im, &nodes, &r);
        assert_eq!(
            visible.iter().find(|n| n.id == 1).unwrap().allocation,
            Allocation::Unknown
        );
        assert_eq!(
            visible.iter().find(|n| n.id == 2).unwrap().allocation,
            Allocation::Unallocated
        );
    }

    // Abstract colored emblems and metallic frames, not game artwork.
    // Draw at full resolution so every direct downsampling phase exercises
    // different antialias/rim pixels.
    fn paint_passive_frame(
        image: &mut RgbImage,
        p: (f64, f64),
        radius: f64,
        rim: [u8; 3],
        glyph: [u8; 3],
    ) {
        let (x, y) = p;
        for yy in (y - radius - 1.).floor() as i32..=(y + radius + 1.).ceil() as i32 {
            for xx in (x - radius - 1.).floor() as i32..=(x + radius + 1.).ceil() as i32 {
                let d = (f64::from(xx) - x).hypot(f64::from(yy) - y) / radius;
                let color = if d <= 0.55 {
                    glyph
                } else if d <= 0.66 {
                    [30, 28, 25]
                } else if d <= 1. {
                    // Thick inner and outer rim shading, with small
                    // circular variations. No perfect single-radius ring.
                    let shade = if d < 0.79 || (xx + yy) % 7 < 2 {
                        0.84
                    } else {
                        1.
                    };
                    rim.map(|v| (f64::from(v) * shade) as u8)
                } else {
                    continue;
                };
                image.put_pixel(xx as u32, yy as u32, Rgb(color));
            }
        }
    }

    #[test]
    fn inactive_metal_frames_prove_missing_nodes_without_measurable_links() {
        let nodes = [
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2, 99],
            },
            WorldNode {
                id: 2,
                x: 164.,
                y: 0.,
                neighbors: vec![1],
            },
            WorldNode {
                id: 3,
                x: 400.,
                y: 0.,
                neighbors: vec![],
            },
            WorldNode {
                id: 4,
                x: 640.,
                y: 0.,
                neighbors: vec![],
            },
        ];
        for scale in [0.072, 0.117, 0.162, 0.207, 0.252] {
            let reg = Registration {
                scale: scale * 2.,
                tx: 1000.4,
                ty: 360.8,
                confidence: 0.99,
            };
            let mut full = scene(2560, 1440);
            let p = |i: usize| reg.position(nodes[i].x, nodes[i].y);
            // The dim connection is almost entirely hidden by the two
            // adjoining icons. The other endpoint of node 1 is a class
            // start, which cannot supply playable-node evidence.
            paint_link(&mut full, p(0), p(1), [55, 47, 35]);
            paint_passive_frame(
                &mut full,
                p(0),
                45. * reg.scale,
                [75, 66, 55],
                [111, 145, 177],
            );
            paint_passive_frame(
                &mut full,
                p(1),
                74. * reg.scale,
                [76, 67, 56],
                [177, 150, 164],
            );
            // A jewel allocation without a lit link remains allocated.
            paint_passive_frame(
                &mut full,
                p(2),
                45. * reg.scale,
                [135, 108, 60],
                [170, 160, 218],
            );
            // No separately supported metal frame: an arbitrary bright
            // circular effect cannot be called a missing passive.
            paint_circle(&mut full, p(3).0, p(3).1, 45. * reg.scale, [175, 185, 250]);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let sampled =
                    RgbImage::from_fn(1280, 720, |x, y| *full.get_pixel(x * 2 + dx, y * 2 + dy));
                let sampled_reg = Registration {
                    scale,
                    tx: (reg.tx - f64::from(dx)) / 2.,
                    ty: (reg.ty - f64::from(dy)) / 2.,
                    ..reg
                };
                for (image, r) in [(&full, reg), (&sampled, sampled_reg)] {
                    let scan = scan_nodes_with_edges_in(
                        image,
                        &nodes,
                        &[],
                        &r,
                        passive_tree_surface(image).unwrap(),
                    );
                    let state = |id| {
                        scan.observations
                            .iter()
                            .find(|n| n.node.id == id)
                            .map(|n| n.node.allocation)
                    };
                    for id in [1, 2] {
                        assert_eq!(
                            state(id),
                            Some(Allocation::Unallocated),
                            "missing node {id}, zoom {scale}, phase ({dx},{dy}), width {}",
                            image.width()
                        );
                    }
                    assert_eq!(state(3), Some(Allocation::Allocated));
                    assert_ne!(state(4), Some(Allocation::Unallocated));
                }
            }
        }
    }

    #[test]
    fn poe2_jewel_radius_crossing_a_path_preserves_an_unchosen_attribute() {
        let graph = crate::build::TreeGraph::from_json(r#"{"tree":"Default","nodes":{
            "1":{"id":"travel","name":"Attribute","isGenericAttribute":true,"x":0,"y":0,"out":[2,3]},
            "2":{"id":"west","name":"West","x":-500,"y":0},
            "3":{"id":"east","name":"East","x":500,"y":0}
        }}"#).unwrap();
        let world: Vec<_> = graph
            .nodes
            .values()
            .map(|n| WorldNode {
                id: n.id,
                x: n.x,
                y: n.y,
                neighbors: n.neighbors.clone(),
            })
            .collect();
        let edges: Vec<_> = graph.edges.iter().map(WorldEdge::from).collect();
        let reg = Registration {
            scale: 0.12,
            tx: 450.,
            ty: 240.,
            confidence: 1.,
        };
        let mut image = scene(1280, 720);
        paint_link(&mut image, (390., 240.), (510., 240.), [56, 48, 37]);
        paint_link(&mut image, (473., 224.), (490., 255.), [128, 170, 245]);
        for x in [390., 450., 510.] {
            paint_passive_frame(&mut image, (x, 240.), 6., [83, 70, 55], [45, 42, 39]);
        }
        let state = |im: &RgbImage| {
            scan_tree_allocations(
                im,
                &world,
                &edges,
                &reg,
                TreeSurface::default(),
                Some(&graph),
            )
            .observations
            .into_iter()
            .find(|o| o.node.id == 1)
            .unwrap()
            .node
            .allocation
        };
        // A spent travel passive has a colored attribute glyph. The neutral
        // plus is still visible on an unspent passive behind the jewel radius.
        for (glyph, expected) in [
            ([170, 168, 159], Allocation::Unallocated),
            ([90, 70, 220], Allocation::Unknown),
        ] {
            paint_link(&mut image, (447., 240.), (453., 240.), glyph);
            paint_link(&mut image, (450., 237.), (450., 243.), glyph);
            assert_eq!(state(&image), expected);
            if expected == Allocation::Unallocated {
                let mut weapon_set = image.clone();
                paint_link(&mut weapon_set, (457., 240.), (503., 240.), [70, 105, 245]);
                assert_ne!(state(&weapon_set), Allocation::Unallocated);
            }
        }
        paint_link(&mut image, (450., 240.), (510., 240.), [230, 190, 130]);
        assert_eq!(state(&image), Allocation::Allocated);
    }

    #[test]
    fn inactive_frame_does_not_override_a_short_weapon_set_path() {
        let reg = Registration {
            scale: 0.162,
            tx: 450.,
            ty: 240.,
            confidence: 1.,
        };
        let nodes = [
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 25. / reg.scale,
                y: 0.,
                neighbors: vec![1],
            },
        ];
        let mut image = scene(1280, 720);
        paint_link(&mut image, (450., 240.), (475., 240.), [55, 48, 37]);
        paint_passive_frame(&mut image, (450., 240.), 12., [75, 66, 55], [111, 145, 177]);
        paint_passive_frame(&mut image, (475., 240.), 7., [75, 66, 55], [111, 145, 177]);
        let state = |image: &RgbImage| {
            scan_nodes_with_edges_in(image, &nodes, &[], &reg, TreeSurface::default())
                .observations
                .into_iter()
                .find(|n| n.node.id == 1)
                .unwrap()
                .node
                .allocation
        };
        assert_eq!(state(&image), Allocation::Unallocated);
        // The larger icon occupies over half the center-to-center gap.
        // A red weapon-set path in the remaining exposed corridor is
        // contradictory evidence even when it cannot prove allocation.
        for offset in [0., 2.] {
            let mut active = image.clone();
            paint_link(
                &mut active,
                (463., 240. + offset),
                (467., 240. + offset),
                [185, 40, 30],
            );
            assert_ne!(
                state(&active),
                Allocation::Unallocated,
                "weapon-set path offset {offset}"
            );
        }
    }

    #[test]
    fn poe2_available_node_pulse_never_proves_an_allocation() {
        let nodes = [WorldNode {
            id: 1,
            x: 0.,
            y: 0.,
            neighbors: vec![],
        }];
        for scale in [0.072, 0.162] {
            let reg = Registration {
                scale,
                tx: 400.4,
                ty: 300.2,
                confidence: 1.,
            };
            // A spendable point pulses copper around the unallocated icon.
            // The same size gold frame can be a real jewel-granted allocation.
            for (rim, allocated) in [
                ([103, 75, 53], false),
                ([132, 77, 39], false),
                ([148, 90, 48], false),
                ([125, 102, 65], true),
            ] {
                let mut image = scene(1280, 720);
                paint_passive_frame(
                    &mut image,
                    (reg.tx, reg.ty),
                    53. * scale,
                    rim,
                    [92, 118, 87],
                );
                let observed = visible_nodes(&image, &nodes, &reg);
                assert_eq!(
                    observed.len(),
                    1,
                    "unrecognized icon at {scale} with {rim:?}"
                );
                assert_eq!(
                    observed[0].allocation == Allocation::Allocated,
                    allocated,
                    "rim {rim:?} at scale {scale}"
                );
            }
        }
    }

    #[test]
    fn poe2_available_passive_stays_unallocated_through_its_copper_pulse() {
        let nodes = [
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 300.,
                y: 0.,
                neighbors: vec![1],
            },
        ];
        for scale in [0.072, 0.162] {
            let reg = Registration {
                scale,
                tx: 450.3,
                ty: 240.2,
                confidence: 1.,
            };
            let p = reg.position(0., 0.);
            let q = reg.position(300., 0.);
            let passive = |rim, glyph, link| {
                let mut image = scene(1280, 720);
                paint_link(&mut image, p, q, link);
                paint_passive_frame(&mut image, p, 53. * scale, rim, glyph);
                paint_passive_frame(&mut image, q, 53. * scale, [144, 124, 81], [85, 72, 62]);
                image
            };
            let state = |image: &RgbImage| {
                let scan =
                    scan_nodes_with_edges_in(image, &nodes, &[], &reg, TreeSurface::default());
                scan.observations
                    .iter()
                    .find(|o| o.node.id == 1)
                    .unwrap()
                    .node
                    .allocation
            };
            let dim = [60, 48, 34];
            let spell = [120, 148, 165];
            for copper in [[85, 55, 35], [132, 77, 39], [152, 91, 49]] {
                assert_eq!(
                    state(&passive(copper, spell, dim)),
                    Allocation::Unallocated,
                    "scale {scale}, rim {copper:?}"
                );
            }
            assert_eq!(
                state(&passive([144, 124, 81], spell, dim)),
                Allocation::Allocated
            );
            let copper = [152, 91, 49];
            assert_ne!(
                state(&passive(copper, [30, 120, 249], dim)),
                Allocation::Unallocated
            );
            assert_ne!(
                state(&passive(copper, spell, [185, 40, 30])),
                Allocation::Unallocated
            );
            let mut weapon_set = passive(copper, spell, dim);
            let mid = (p.0 + q.0) * 0.5;
            let y = p.1 + (23. * scale).clamp(2.2, 5.5);
            paint_link(&mut weapon_set, (mid - 1., y), (mid + 1., y), [185, 40, 30]);
            assert_ne!(
                state(&weapon_set),
                Allocation::Unallocated,
                "offset weapon-set stroke at scale {scale}"
            );
        }
    }

    #[test]
    fn recognizes_allocated_frames_without_bright_connecting_links() {
        let nodes = vec![
            // Small and notable with a very short exposed connection.
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 165.,
                y: 0.,
                neighbors: vec![1],
            },
            // Keystone with a dim connection, and its unallocated neighbor.
            WorldNode {
                id: 3,
                x: 440.,
                y: 0.,
                neighbors: vec![4],
            },
            WorldNode {
                id: 4,
                x: 440.,
                y: 320.,
                neighbors: vec![3],
            },
            // Two isolated jewel-enabled allocations: their graph edge
            // is present, but the game has not lit that connecting path.
            WorldNode {
                id: 5,
                x: 0.,
                y: 460.,
                neighbors: vec![6],
            },
            WorldNode {
                id: 6,
                x: 300.,
                y: 460.,
                neighbors: vec![5],
            },
            WorldNode {
                id: 7,
                x: 650.,
                y: 460.,
                neighbors: vec![],
            },
        ];
        for scale in [0.072, 0.117, 0.162, 0.207, 0.252] {
            let reg = Registration {
                scale: scale * 2.,
                tx: 1000.4,
                ty: 360.8,
                confidence: 0.99,
            };
            let mut full = scene(2560, 1440);
            let p = |i: usize| reg.position(nodes[i].x, nodes[i].y);
            paint_link(&mut full, p(0), p(1), [225, 184, 123]);
            paint_link(&mut full, p(2), p(3), [55, 47, 35]);
            paint_link(&mut full, p(4), p(5), [55, 47, 35]);
            for (i, radius) in [43., 73., 109., 43., 73., 73., 73.].into_iter().enumerate() {
                let rim = if i == 3 { [75, 65, 51] } else { [135, 108, 60] };
                paint_passive_frame(&mut full, p(i), radius * reg.scale, rim, [112, 138, 216]);
            }
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let sampled =
                    RgbImage::from_fn(1280, 720, |x, y| *full.get_pixel(x * 2 + dx, y * 2 + dy));
                let sampled_reg = Registration {
                    scale,
                    tx: (reg.tx - f64::from(dx)) / 2.,
                    ty: (reg.ty - f64::from(dy)) / 2.,
                    ..reg
                };
                for (image, r) in [(&full, reg), (&sampled, sampled_reg)] {
                    let scan = scan_nodes_with_edges_in(
                        image,
                        &nodes,
                        &[],
                        &r,
                        passive_tree_surface(image).unwrap(),
                    );
                    let state = |id| {
                        scan.observations
                            .iter()
                            .find(|n| n.node.id == id)
                            .map(|n| n.node.allocation)
                    };
                    for id in [1, 2, 3, 5, 6, 7] {
                        assert_eq!(
                            state(id),
                            Some(Allocation::Allocated),
                            "node {id}, zoom {scale}, phase ({dx},{dy}), image width {}",
                            image.width()
                        );
                    }
                    assert_ne!(
                        state(4),
                        Some(Allocation::Allocated),
                        "a bright glyph and a dim connection are not allocation"
                    );
                    assert_ne!(
                        scan.links.get(&(5, 6)),
                        Some(&LinkEvidence::Bright),
                        "independently allocated frames do not prove their link was lit"
                    );
                }
            }
        }
    }

    #[test]
    fn cluster_glow_cannot_enlarge_a_passive_into_its_neighbor() {
        let mut image = scene(1280, 720);
        let center = Point { x: 400., y: 300. };
        paint_circle(&mut image, center.x, center.y, 14.8, [52, 122, 240]);
        paint_passive_frame(
            &mut image,
            (center.x, center.y),
            4.,
            [163, 136, 91],
            [110, 105, 194],
        );
        let radii = icon_radii(&image, center, 1., 0.072, 13., TreeSurface::default()).unwrap();
        assert!(
            radii.core <= 6. && radii.outer <= 6.,
            "core {} and outer {}",
            radii.core,
            radii.outer
        );
    }

    #[test]
    fn allocated_connection_remains_visible_through_blue_node_glow() {
        let nodes = [(1, 0., 2), (2, 240., 1)].map(|(id, x, neighbor)| WorldNode {
            id,
            x,
            y: 0.,
            neighbors: vec![neighbor],
        });
        let reg = Registration {
            scale: 0.15,
            tx: 400.,
            ty: 300.,
            confidence: 1.,
        };
        for (lit, glow_start, glare) in [
            (false, 418, false),
            (true, 418, false),
            (false, 400, false),
            (true, 400, false),
            (false, 400, true),
        ] {
            let mut image = scene(1280, 720);
            for x in 400..=436 {
                let glow = x >= glow_start;
                for y in 295..=305 {
                    // The animated blue background and a white ray beside the
                    // connection are present even when the path is unlit.
                    let ray = (x as i32 - 423 - (y as i32 - 300)).abs() <= 1;
                    let parallel_ray = glow_start == 400 && y == 305;
                    let broad_glare = glare && (296..=304).contains(&y);
                    let color = if glow && (ray || parallel_ray || broad_glare) {
                        [220, 245, 255]
                    } else if glow {
                        [54, 116, 205]
                    } else {
                        [18, 20, 25]
                    };
                    image.put_pixel(x, y, Rgb(color));
                }
                if lit {
                    image.put_pixel(
                        x,
                        300,
                        Rgb(if glow {
                            [240, 247, 253]
                        } else {
                            [236, 201, 149]
                        }),
                    );
                }
            }
            for node in &nodes {
                paint_passive_frame(
                    &mut image,
                    reg.position(node.x, node.y),
                    5.,
                    [135, 108, 60],
                    [90, 90, 170],
                );
            }
            let scan =
                scan_tree_allocations(&image, &nodes, &[], &reg, TreeSurface::default(), None);
            assert!(
                scan.observations.len() == 2
                    && scan
                        .observations
                        .iter()
                        .all(|o| o.node.allocation == Allocation::Allocated)
            );
            assert_eq!(
                scan.links.get(&(1, 2)) == Some(&LinkEvidence::Bright),
                lit,
                "lit {lit}, glow starts at {glow_start}, glare {glare}"
            );
        }
    }

    #[test]
    fn short_offset_connection_requires_a_real_bright_corridor() {
        let p = Point { x: 400.4, y: 300.2 };
        let q = Point { x: 412.4, y: 300.2 };
        let path = LinkPath::new(p, q, None).unwrap();
        let radii = (
            IconRadii {
                core: 2.,
                outer: 5.,
            },
            IconRadii {
                core: 2.,
                outer: 3.5,
            },
        );
        let mut image = scene(1280, 720);
        paint_link(&mut image, (p.x, p.y), (q.x, q.y), [55, 47, 35]);
        paint_passive_frame(&mut image, (p.x, p.y), 5., [135, 108, 60], [112, 138, 216]);
        paint_passive_frame(&mut image, (q.x, q.y), 3.5, [135, 108, 60], [112, 138, 216]);
        let check = |image: &RgbImage| {
            bright_link_between_allocated_frames(
                image,
                path,
                radii,
                0.072,
                1.,
                TreeSurface::default(),
                false,
            )
        };
        assert!(!check(&image), "inactive corridor remains inactive");
        let mut crossing = image.clone();
        paint_link(&mut crossing, (407., 288.), (407., 312.), [235, 205, 165]);
        assert!(
            !check(&crossing),
            "a perpendicular crossing is not an allocated path"
        );
        let mut lit = image;
        paint_link(&mut lit, (405., 301.7), (409., 301.7), [235, 205, 165]);
        assert!(
            check(&lit),
            "a short, slightly offset warm-white connection is valid evidence"
        );
    }

    #[test]
    fn diagonal_crossings_do_not_light_a_short_independent_connection() {
        let reg = Registration {
            scale: 0.072,
            tx: 400.4,
            ty: 300.2,
            confidence: 0.99,
        };
        let nodes = [
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 10.3 / reg.scale,
                y: 0.,
                neighbors: vec![1],
            },
        ];
        let a = reg.position(nodes[0].x, nodes[0].y);
        let b = reg.position(nodes[1].x, nodes[1].y);
        for (angle, center_x) in [
            (45f64, 405.8),
            (50., 405.8),
            (60., 405.8),
            (70., 405.8),
            (90., 405.8),
            (45., 405.3),
        ] {
            let mut image = scene(1280, 720);
            paint_link(&mut image, a, b, [55, 47, 35]);
            let (sin, cos) = angle.to_radians().sin_cos();
            let center = (center_x, 300.2);
            paint_link(
                &mut image,
                (center.0 - 15. * cos, center.1 - 15. * sin),
                (center.0 + 15. * cos, center.1 + 15. * sin),
                [235, 205, 165],
            );
            paint_passive_frame(&mut image, a, 5., [135, 108, 60], [112, 138, 216]);
            paint_passive_frame(&mut image, b, 3.5, [135, 108, 60], [112, 138, 216]);
            let scan = scan_nodes_with_edges_in(&image, &nodes, &[], &reg, TreeSurface::default());
            assert!(
                scan.observations
                    .iter()
                    .all(|n| n.node.allocation == Allocation::Allocated)
                    && scan.observations.len() == 2,
                "the two independent gold frames remain allocated"
            );
            assert_ne!(
                scan.links.get(&(1, 2)),
                Some(&LinkEvidence::Bright),
                "an unrelated crossing at {angle} degrees is not the native connection"
            );
        }
    }

    #[test]
    fn bright_glyphs_and_incomplete_gold_shapes_are_not_allocated_frames() {
        let nodes: Vec<_> = (0..6)
            .map(|i| WorldNode {
                id: i + 1,
                x: f64::from(i % 3) * 320.,
                y: f64::from(i / 3) * 320.,
                neighbors: vec![],
            })
            .collect();
        let reg = Registration {
            scale: 0.162,
            tx: 450.,
            ty: 240.,
            confidence: 0.99,
        };
        let mut image = scene(1280, 720);
        let p = |i: usize| reg.position(nodes[i].x, nodes[i].y);
        let radius = 73. * reg.scale;
        paint_passive_frame(&mut image, p(0), radius, [72, 63, 52], [237, 185, 68]);
        paint_passive_frame(&mut image, p(1), radius, [180, 183, 190], [150, 160, 235]);
        paint_passive_frame(&mut image, p(2), radius, [80, 150, 220], [220, 190, 70]);
        // A filled gold emblem is not a separately supported gold frame.
        paint_circle(&mut image, p(3).0, p(3).1, radius, [210, 165, 75]);
        paint_passive_frame(&mut image, p(4), radius, [72, 63, 52], [110, 145, 230]);
        // One decorative gold arc cannot establish circular support.
        for i in 0..200 {
            let angle = f64::from(i) * std::f64::consts::PI / 200.;
            image.put_pixel(
                (p(4).0 + radius * angle.cos()).round() as u32,
                (p(4).1 + radius * angle.sin()).round() as u32,
                Rgb([220, 180, 100]),
            );
        }
        paint_passive_frame(&mut image, p(5), radius, [135, 108, 60], [112, 138, 216]);
        let surface = TreeSurface::default()
            .with_tooltip_fractions([
                (p(5).0 + 2.) / 1280.,
                (p(5).1 - 30.) / 720.,
                (p(5).0 + 140.) / 1280.,
                (p(5).1 + 30.) / 720.,
            ])
            .unwrap();
        let observed = observe_nodes_with_edges_in(&image, &nodes, &[], &reg, surface);
        assert!(
            observed
                .iter()
                .all(|n| n.node.allocation != Allocation::Allocated),
            "only complete, unobscured gold frames can prove isolated allocations: {observed:?}"
        );
    }

    #[test]
    fn gold_annular_glyph_inside_an_inactive_metal_frame_is_not_allocated() {
        let nodes = [
            WorldNode {
                id: 1,
                x: 0.,
                y: 0.,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 320.,
                y: 0.,
                neighbors: vec![1],
            },
        ];
        let reg = Registration {
            scale: 0.207,
            tx: 450.,
            ty: 300.,
            confidence: 0.99,
        };
        let mut image = scene(1280, 720);
        let a = reg.position(0., 0.);
        let b = reg.position(320., 0.);
        paint_link(&mut image, a, b, [55, 47, 35]);
        let radius = 73. * reg.scale;
        for (i, (x, y)) in [a, b].into_iter().enumerate() {
            for yy in (y - radius).floor() as u32..=(y + radius).ceil() as u32 {
                for xx in (x - radius).floor() as u32..=(x + radius).ceil() as u32 {
                    let d = (f64::from(xx) - x).hypot(f64::from(yy) - y) / radius;
                    if d <= 1. {
                        let color = if i == 0 && (0.39..=0.53).contains(&d) {
                            [202, 160, 75]
                        } else if d >= 0.66 {
                            [72, 63, 52]
                        } else {
                            [30, 28, 25]
                        };
                        image.put_pixel(xx, yy, Rgb(color));
                    }
                }
            }
        }
        let visible = visible_nodes(&image, &nodes, &reg);
        assert_ne!(
            visible.iter().find(|n| n.id == 1).map(|n| n.allocation),
            Some(Allocation::Allocated),
            "an annular gold glyph is not its enclosing metal frame"
        );
    }

    #[test]
    fn classifies_known_curved_link_using_public_arc_center() {
        let nodes = vec![
            WorldNode {
                id: 1,
                x: 60.0,
                y: 0.0,
                neighbors: vec![2],
            },
            WorldNode {
                id: 2,
                x: 0.0,
                y: 60.0,
                neighbors: vec![1],
            },
        ];
        let mut im = scene(700, 500);
        let r = Registration {
            scale: 1.0,
            tx: 150.0,
            ty: 150.0,
            confidence: 0.99,
        };
        for i in 0..=400 {
            let angle = i as f64 * std::f64::consts::FRAC_PI_2 / 400.0;
            let x = (150.0 + 60.0 * angle.cos()).round() as u32;
            let y = (150.0 + 60.0 * angle.sin()).round() as u32;
            im.put_pixel(x, y, Rgb([220, 184, 124]));
        }
        paint_circle(&mut im, 210.0, 150.0, 4.0, [85, 72, 60]);
        paint_circle(&mut im, 150.0, 210.0, 4.0, [85, 72, 60]);
        let edges = [WorldEdge {
            from: 1,
            to: 2,
            center: Some((0.0, 0.0)),
            shared_orbit: false,
        }];
        let visible = visible_nodes_with_edges(&im, &nodes, &edges, &r);
        assert_eq!(visible.len(), 2);
        assert!(
            visible
                .iter()
                .all(|n| n.allocation == Allocation::Allocated),
            "{visible:?}"
        );
        // The chord has no allocated link evidence; do not infer an arc
        // from a rendered glow without graph geometry.
        assert!(visible_nodes(&im, &nodes, &r)
            .iter()
            .all(|n| n.allocation == Allocation::Unknown));
    }

    #[test]
    fn implicit_group_orbit_is_used_for_allocation_evidence() {
        let graph = crate::build::TreeGraph::from_json(
            r#"{
          "tree":"Default","groups":{"5":{"x":0,"y":0}},
          "nodes":{
            "1":{"id":"one","name":"One","x":60,"y":0,"group":5,"orbit":2},
            "2":{"id":"two","name":"Two","x":0,"y":60,"group":5,"orbit":2}
          },"edges":[{"from":1,"to":2}]
        }"#,
        )
        .unwrap();
        let nodes: Vec<_> = graph
            .nodes
            .values()
            .map(|n| WorldNode {
                id: n.id,
                x: n.x,
                y: n.y,
                neighbors: n.neighbors.clone(),
            })
            .collect();
        let edges: Vec<_> = graph.edges.iter().map(WorldEdge::from).collect();
        let mut im = scene(700, 500);
        let reg = Registration {
            scale: 1.,
            tx: 150.,
            ty: 150.,
            confidence: 1.,
        };
        for i in 0..=400 {
            let angle = f64::from(i) * std::f64::consts::FRAC_PI_2 / 400.;
            im.put_pixel(
                (150. + 60. * angle.cos()).round() as u32,
                (150. + 60. * angle.sin()).round() as u32,
                Rgb([220, 184, 124]),
            );
        }
        paint_circle(&mut im, 210., 150., 4., [85, 72, 60]);
        paint_circle(&mut im, 150., 210., 4., [85, 72, 60]);
        let scan = scan_nodes_with_edges_in(&im, &nodes, &edges, &reg, TreeSurface::default());
        assert_eq!(scan.links.get(&(1, 2)), Some(&LinkEvidence::Bright));
        assert!(scan
            .observations
            .iter()
            .all(|n| n.node.allocation == Allocation::Allocated));
    }

    // Replay a private captured tooltip frame at the same direct 2x
    // sampling as the desktop loop. No game artwork or account data in git.
    #[test]
    #[ignore = "requires OVEREXILE_TOOLTIP_IMAGE and OVEREXILE_VISION_GRAPH"]
    fn tooltip_border_is_not_allocated_in_captured_game_frame() {
        let image = image::open(std::env::var("OVEREXILE_TOOLTIP_IMAGE").unwrap())
            .unwrap()
            .into_rgb8();
        let data = crate::build::TreeGraph::from_json(
            &std::fs::read_to_string(std::env::var("OVEREXILE_VISION_GRAPH").unwrap()).unwrap(),
        )
        .unwrap();
        let world: Vec<_> = data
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
        let edges: Vec<_> = data.edges.iter().map(WorldEdge::from).collect();
        let sample = if image.width() >= 1920 && image.height() >= 1000 {
            2
        } else {
            1
        };
        let sampled = |dx, dy| {
            RgbImage::from_fn(image.width() / sample, image.height() / sample, |x, y| {
                *image.get_pixel(x * sample + dx, y * sample + dy)
            })
        };
        let reg = register(&sampled(0, 0), &world, None).expect("actual frame registration");
        eprintln!("Tooltip frame registration: {reg:?}");
        // Cover each direct-sampling phase. The rim is only one to two
        // pixels thick at the sampled resolution.
        for dy in 0..sample {
            for dx in 0..sample {
                let sampled = sampled(dx, dy);
                let surface = passive_tree_surface(&sampled).unwrap();
                let (w, h) = (f64::from(sampled.width()), f64::from(sampled.height()));
                let bounds = surface.tooltip_bounds(w, h).expect("tooltip detected");
                let expected = [
                    506. * w / 1280.,
                    245. * h / 720.,
                    856. * w / 1280.,
                    372. * h / 720.,
                ];
                for (actual, expected) in bounds.into_iter().zip(expected) {
                    assert!(
                        (actual - expected).abs() <= 10. * h / 720.,
                        "unexpected captured bounds {bounds:?}"
                    );
                }
                let corrected = Registration {
                    tx: reg.tx - f64::from(dx) / f64::from(sample),
                    ty: reg.ty - f64::from(dy) / f64::from(sample),
                    ..reg
                };
                let visible = visible_nodes_with_edges(&sampled, &world, &edges, &corrected);
                let false_allocations: Vec<_> = visible
                    .iter()
                    .filter(|n| {
                        n.allocation == Allocation::Allocated
                            && (expected[0]..expected[2]).contains(&n.x)
                            && (expected[1]..expected[3]).contains(&n.y)
                    })
                    .collect();
                let allocated = visible
                    .iter()
                    .filter(|n| n.allocation == Allocation::Allocated)
                    .count();
                assert!(allocated >= 25, "unrelated true allocations remain visible");
                eprintln!(
                    "Sample phase ({dx},{dy}): {bounds:?}, {allocated} allocated outside tooltip"
                );
                assert!(
                    false_allocations.is_empty(),
                    "tooltip frame cannot establish allocated paths: {false_allocations:?}"
                );
                if dx == 0 && dy == 0 {
                    let started = std::time::Instant::now();
                    for _ in 0..100 {
                        std::hint::black_box(passive_tree_surface(std::hint::black_box(&sampled)));
                    }
                    eprintln!(
                        "Tooltip-present full surface detection: {:.3} ms/frame",
                        started.elapsed().as_secs_f64() * 10.
                    );
                }
            }
        }
        // Optional private no-tooltip captures protect actual passive
        // controls and side-window frames from false masks.
        if let Ok(files) = std::env::var("OVEREXILE_TOOLTIP_NEGATIVES") {
            for file in files.split(':') {
                let image = image::open(file).unwrap().into_rgb8();
                let started = std::time::Instant::now();
                for _ in 0..100 {
                    let surface = passive_tree_surface(std::hint::black_box(&image))
                        .expect("visible tree without tooltip");
                    assert!(
                        surface
                            .tooltip_bounds(f64::from(image.width()), f64::from(image.height()))
                            .is_none(),
                        "false tooltip mask in {file}"
                    );
                }
                eprintln!(
                    "Tooltip-free full surface detection: {:.3} ms/frame",
                    started.elapsed().as_secs_f64() * 10.
                );
            }
        }
    }

    #[test]
    #[ignore = "requires OVEREXILE_VISION_IMAGE, OVEREXILE_VISION_GRAPH and OVEREXILE_VISION_NODE"]
    fn inspect_real_allocation_node() {
        let image = image::open(std::env::var("OVEREXILE_VISION_IMAGE").unwrap())
            .unwrap()
            .into_rgb8();
        let data = crate::build::TreeGraph::from_json(
            &std::fs::read_to_string(std::env::var("OVEREXILE_VISION_GRAPH").unwrap()).unwrap(),
        )
        .unwrap();
        let nodes: Vec<_> = data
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
        let edges: Vec<_> = data.edges.iter().map(WorldEdge::from).collect();
        let id: u32 = std::env::var("OVEREXILE_VISION_NODE")
            .unwrap()
            .parse()
            .unwrap();
        let reg = register(&image, &nodes, None).expect("actual frame registration");
        if std::env::var_os("OVEREXILE_DEBUG_ALLOCATION_EVIDENCE").is_some() {
            let node = nodes.iter().find(|n| n.id == id).unwrap();
            let unit = (image.height() as f64 / 720.0).clamp(0.75, 3.0);
            let point = |r: Registration, n: &WorldNode| {
                let (x, y) = r.position(n.x, n.y);
                Point { x, y }
            };
            for dy in [0., -0.2, 0.2, -0.4, 0.4] {
                let r = Registration {
                    ty: reg.ty + dy,
                    ..reg
                };
                let p = point(r, node);
                let separation = |p: Point, id: u32| {
                    nodes
                        .iter()
                        .filter(|n| n.id != id)
                        .map(|n| p.distance2(point(r, n)))
                        .min_by(f64::total_cmp)
                        .unwrap_or(f64::INFINITY)
                        .sqrt()
                };
                let radius = icon_radii(
                    &image,
                    p,
                    unit,
                    r.scale,
                    separation(p, id),
                    TreeSurface::default(),
                )
                .unwrap();
                let mut values = Vec::new();
                for neighbor in &node.neighbors {
                    let Some(other) = nodes.iter().find(|n| n.id == *neighbor) else {
                        continue;
                    };
                    let q = point(r, other);
                    let Some(rr) = icon_radii(
                        &image,
                        q,
                        unit,
                        r.scale,
                        separation(q, *neighbor),
                        TreeSurface::default(),
                    ) else {
                        eprintln!(
                            "neighbor {neighbor}: ({:.2},{:.2}) outside/obscured",
                            q.x, q.y
                        );
                        continue;
                    };
                    let center = edges
                        .iter()
                        .find(|e| {
                            (e.from == id && e.to == *neighbor)
                                || (e.to == id && e.from == *neighbor)
                        })
                        .and_then(|e| {
                            e.center.map(|(x, y)| {
                                let (x, y) = r.position(x, y);
                                LinkCenter {
                                    point: Point { x, y },
                                    shared_orbit: e.shared_orbit,
                                }
                            })
                        });
                    values.push((
                        *neighbor,
                        (rr.core, rr.outer),
                        link_evidence(
                            &image,
                            p,
                            q,
                            center,
                            radius,
                            rr,
                            unit,
                            TreeSurface::default(),
                            false,
                        ),
                    ));
                }
                eprintln!(
                    "dy={dy:.1}: center=({:.3},{:.3}) radius={:.1}/{:.1} muted={} links={values:?}",
                    p.x,
                    p.y,
                    radius.core,
                    radius.outer,
                    icon_is_muted(&image, p, radius.outer, TreeSurface::default())
                );
            }
        }
        let visible = visible_nodes_with_edges(&image, &nodes, &edges, &reg);
        let n = visible.iter().find(|n| n.id == id).unwrap();
        eprintln!(
            "actual node {id}: ({:.3},{:.3}), {:?}",
            n.x, n.y, n.allocation
        );
        let expected = if std::env::var_os("OVEREXILE_VISION_EXPECT_ALLOCATED").is_some() {
            Allocation::Allocated
        } else {
            Allocation::Unallocated
        };
        assert_eq!(n.allocation, expected, "expected visible allocation state");
        if std::env::var_os("OVEREXILE_VISION_SUBPIXEL_SWEEP").is_some() {
            // The motion tracker has fractional-pixel accuracy. A thin
            // inactive connection must stay inactive across its rounding
            // boundary rather than blink on every slight fit variation.
            for dy in [-0.2, 0., 0.2] {
                for dx in [-0.2, 0., 0.2] {
                    let shifted = Registration {
                        tx: reg.tx + dx,
                        ty: reg.ty + dy,
                        ..reg
                    };
                    let current = visible_nodes_with_edges(&image, &nodes, &edges, &shifted);
                    assert_eq!(
                        current.iter().find(|n| n.id == id).map(|n| n.allocation),
                        Some(expected),
                        "missing node flickered at subpixel shift ({dx}, {dy})"
                    );
                }
            }
        }
        // Optional private fixture checks also protect the known adjacent
        // allocated parent and the originally matched build. Screenshots
        // and user-specific build IDs remain outside the source tree.
        if let Ok(neighbor) = std::env::var("OVEREXILE_VISION_EXPECT_ALLOCATED_NEIGHBOR") {
            let neighbor: u32 = neighbor.parse().unwrap();
            assert_eq!(
                visible
                    .iter()
                    .find(|n| n.id == neighbor)
                    .map(|n| n.allocation),
                Some(Allocation::Allocated)
            );
        }
        if let Ok(path) = std::env::var("OVEREXILE_VISION_ORIGINAL_PLAN") {
            let originals: std::collections::HashSet<u32> =
                serde_json::from_reader(std::fs::File::open(path).unwrap()).unwrap();
            let false_missing: Vec<_> = visible
                .iter()
                .filter(|n| originals.contains(&n.id) && n.allocation == Allocation::Unallocated)
                .map(|n| n.id)
                .collect();
            assert!(
                false_missing.is_empty(),
                "originally matched planned nodes falsely marked missing: {false_missing:?}"
            );
        }
    }

    // Private full-resolution replay for visibly allocated nodes, including
    // jewel-enabled passives without an active connecting path. Keep the
    // screenshot and the player's allocation list outside the repository.
    #[test]
    #[ignore = "requires OVEREXILE_ALLOCATED_FRAME, OVEREXILE_VISION_GRAPH and OVEREXILE_EXPECT_ALLOCATED_NODES"]
    fn replay_allocated_frames_in_real_game_frame() {
        let full = image::open(std::env::var("OVEREXILE_ALLOCATED_FRAME").unwrap())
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
        let edges: Vec<_> = graph.edges.iter().map(WorldEdge::from).collect();
        let read_ids = |key| {
            std::env::var(key).map(|value| {
                value
                    .split(',')
                    .map(|id| id.trim().parse::<u32>().unwrap())
                    .collect::<std::collections::HashSet<_>>()
            })
        };
        let expected = read_ids("OVEREXILE_EXPECT_ALLOCATED_NODES").unwrap();
        let allowed = read_ids("OVEREXILE_ALLOWED_ALLOCATED_NODES").ok();
        let expected_missing = read_ids("OVEREXILE_EXPECT_UNALLOCATED_NODES").unwrap_or_default();
        let read_links = |name| {
            std::env::var(name).map_or_else(
                |_| Vec::new(),
                |value| {
                    value
                        .split(',')
                        .map(|pair| {
                            let (a, b) = pair.split_once('-').unwrap();
                            let a: u32 = a.parse().unwrap();
                            let b: u32 = b.parse().unwrap();
                            (a.min(b), a.max(b))
                        })
                        .collect::<Vec<_>>()
                },
            )
        };
        let expected_links = read_links("OVEREXILE_EXPECT_LIT_LINKS");
        let inactive_links = read_links("OVEREXILE_EXPECT_UNLIT_LINKS");
        let sample = if full.width() >= 1920 && full.height() >= 1000 {
            2
        } else {
            1
        };
        let sampled = |dx, dy| {
            RgbImage::from_fn(full.width() / sample, full.height() / sample, |x, y| {
                *full.get_pixel(x * sample + dx, y * sample + dy)
            })
        };
        let reg = register(&sampled(0, 0), &nodes, None).expect("real allocation frame");
        let mut missing = Vec::new();
        let mut false_allocated = Vec::new();
        let mut wrong_links = Vec::new();
        let mut undetected_missing = Vec::new();
        for dy in 0..sample {
            for dx in 0..sample {
                let image = sampled(dx, dy);
                let surface = passive_tree_surface(&image).expect("passive tree");
                for (ox, oy) in [(0., 0.), (0.35, 0.), (-0.35, 0.), (0., 0.35), (0., -0.35)] {
                    let corrected = Registration {
                        tx: reg.tx - f64::from(dx) / f64::from(sample) + ox,
                        ty: reg.ty - f64::from(dy) / f64::from(sample) + oy,
                        ..reg
                    };
                    let start = std::time::Instant::now();
                    let scan =
                        scan_nodes_with_edges_in(&image, &nodes, &edges, &corrected, surface);
                    let allocated: std::collections::HashSet<_> = scan
                        .observations
                        .iter()
                        .filter(|n| n.node.allocation == Allocation::Allocated)
                        .map(|n| n.node.id)
                        .collect();
                    let missed: Vec<_> = expected.difference(&allocated).copied().collect();
                    let unexpected = allowed
                        .as_ref()
                        .map_or_else(Vec::new, |ids| allocated.difference(ids).copied().collect());
                    eprintln!(
                        "phase ({dx},{dy}), shift ({ox},{oy}): {} allocated, missing {missed:?}, unexpected {unexpected:?}, {:?}",
                        allocated.len(),
                        start.elapsed()
                    );
                    if !missed.is_empty() {
                        missing.push(((dx, dy, ox, oy), missed));
                    }
                    if !unexpected.is_empty() {
                        false_allocated.push(((dx, dy, ox, oy), unexpected));
                    }
                    for &id in &expected_missing {
                        let state = scan
                            .observations
                            .iter()
                            .find(|n| n.node.id == id)
                            .map(|n| n.node.allocation);
                        if state != Some(Allocation::Unallocated) {
                            undetected_missing.push(((dx, dy, ox, oy), id, state));
                        }
                    }
                    for &key in &expected_links {
                        if scan.links.get(&key) != Some(&LinkEvidence::Bright) {
                            if std::env::var_os("OVEREXILE_DEBUG_ALLOCATION_EVIDENCE").is_some() {
                                let unit = (f64::from(image.height()) / 720.).clamp(0.75, 3.);
                                let p = |id| {
                                    let n = nodes.iter().find(|n| n.id == id).unwrap();
                                    let (x, y) = corrected.position(n.x, n.y);
                                    Point { x, y }
                                };
                                let radii = |id| {
                                    let point = p(id);
                                    let separation = nodes
                                        .iter()
                                        .filter(|n| n.id != id)
                                        .map(|n| point.distance2(p(n.id)))
                                        .min_by(f64::total_cmp)
                                        .unwrap_or(f64::INFINITY)
                                        .sqrt();
                                    icon_radii(
                                        &image,
                                        point,
                                        unit,
                                        corrected.scale,
                                        separation,
                                        surface,
                                    )
                                    .map(|r| (r.core, r.outer))
                                };
                                eprintln!("link {key:?} phase ({dx},{dy}), shift ({ox},{oy}), radii {:?} {:?}",
                                    radii(key.0), radii(key.1));
                            }
                            wrong_links.push((
                                (dx, dy, ox, oy),
                                key,
                                scan.links.get(&key).copied(),
                            ));
                        }
                    }
                    for &key in &inactive_links {
                        if scan.links.get(&key) == Some(&LinkEvidence::Bright) {
                            wrong_links.push(((dx, dy, ox, oy), key, Some(LinkEvidence::Bright)));
                        }
                    }
                }
            }
        }
        assert!(
            false_allocated.is_empty(),
            "unexpected allocations: {false_allocated:?}"
        );
        assert!(
            missing.is_empty(),
            "visible allocated frames missed: {missing:?}"
        );
        assert!(
            wrong_links.is_empty(),
            "visible connection proof disagreed: {wrong_links:?}"
        );
        assert!(
            undetected_missing.is_empty(),
            "visible inactive frames missed: {undetected_missing:?}"
        );
    }

    // Opt-in validation on the player's own rendered screenshot and the
    // matching pinned public graph. This keeps game artwork out of the repo.
    #[test]
    #[ignore = "requires OVEREXILE_VISION_IMAGE and OVEREXILE_VISION_GRAPH"]
    fn register_real_game_frame() {
        let image_file = std::env::var("OVEREXILE_VISION_IMAGE").unwrap();
        let graph_file = std::env::var("OVEREXILE_VISION_GRAPH").unwrap();
        let data =
            crate::build::TreeGraph::from_json(&std::fs::read_to_string(graph_file).unwrap())
                .unwrap();
        let nodes: Vec<_> = data
            .nodes
            .values()
            .filter(|n| n.ascendancy.is_none() && n.is_playable())
            .map(|node| WorldNode {
                id: node.id,
                x: node.x,
                y: node.y,
                neighbors: node.neighbors.clone(),
            })
            .collect();
        let edges: Vec<_> = data.edges.iter().map(WorldEdge::from).collect();
        if let Ok(negative) = std::env::var("OVEREXILE_VISION_NEGATIVE") {
            let frame = image::open(negative).unwrap().into_rgb8();
            assert!(
                !is_passive_tree(&frame),
                "gameplay frame must not trigger overlay"
            );
            assert!(register(&frame, &nodes, None).is_none());
        }
        if let Ok(planner) = std::env::var("OVEREXILE_VISION_PLANNER") {
            let canvas = image::open(planner).unwrap().into_rgb8();
            let start = std::time::Instant::now();
            let r =
                register_tree_image(&canvas, &nodes, None).expect("real planner canvas alignment");
            eprintln!("planner registration: {r:?} time {:?}", start.elapsed());
            if let Ok(path) = std::env::var("OVEREXILE_VISION_PLANNER_MARKERS") {
                let markers: Vec<_> = nodes
                    .iter()
                    .filter_map(|n| {
                        let (x, y) = r.position(n.x, n.y);
                        registration_area(
                            x,
                            y,
                            canvas.width() as f64,
                            canvas.height() as f64,
                            2.0,
                            false,
                        )
                        .then_some(serde_json::json!({"id":n.id,"x":x,"y":y,"rendered":tree_image_node_visible(&canvas,&r,n)}))
                    })
                    .collect();
                std::fs::write(path, serde_json::to_vec(&markers).unwrap()).unwrap();
            }
        }
        if let Ok(power) = std::env::var("OVEREXILE_VISION_POWER") {
            let power = image::open(power).unwrap().into_rgb8();
            let start = std::time::Instant::now();
            let registration = register_power_image(&power, &nodes, None)
                .expect("real sparse Node power registration");
            eprintln!("power registration {registration:?}, {:?}", start.elapsed());
            if let Ok(sequence) = std::env::var("OVEREXILE_VISION_POWER_PAN") {
                let mut previous = registration;
                for file in sequence.split(':') {
                    let frame = image::open(file).unwrap().into_rgb8();
                    let started = std::time::Instant::now();
                    previous = register_power_image(&frame, &nodes, Some(&previous))
                        .expect("power camera motion");
                    eprintln!(
                        "power camera motion {file}: {previous:?}, {:?}",
                        started.elapsed()
                    );
                }
            }
            if let Ok(off) = std::env::var("OVEREXILE_VISION_POWER_OFF") {
                let off = image::open(off).unwrap().into_rgb8();
                let ordinary = register_tree_image(&off, &nodes, None)
                    .expect("ordinary canvas at same camera");
                eprintln!("same-camera ordinary registration {ordinary:?}");
                for (x, y) in [
                    (0.0, 0.0),
                    (f64::from(power.width()), f64::from(power.height())),
                ] {
                    let (px, py) = registration.position(
                        (x - ordinary.tx) / ordinary.scale,
                        (y - ordinary.ty) / ordinary.scale,
                    );
                    assert!(
                        (px - x).hypot(py - y) < 2.5,
                        "power and ordinary canvas disagree"
                    );
                }
                let prior = std::time::Instant::now();
                let r2 = register_power_image(&power, &nodes, Some(&ordinary))
                    .expect("power registration from ordinary prior");
                eprintln!("power prior registration {r2:?}, {:?}", prior.elapsed());
            }
        }
        let image = image::open(image_file).unwrap().into_rgb8();
        let started = std::time::Instant::now();
        assert!(is_passive_tree(&image), "passive tree detection");
        let r = register(&image, &nodes, None).expect("reliable real registration");
        eprintln!("real registration: {r:?}, time: {:?}", started.elapsed());
        let prev = std::time::Instant::now();
        let next = register(&image, &nodes, Some(&r)).expect("reliable subsequent registration");
        eprintln!(
            "subsequent registration: {next:?}, time: {:?}",
            prev.elapsed()
        );
        if let Ok(pan) = std::env::var("OVEREXILE_VISION_PAN") {
            let pan = image::open(pan).unwrap().into_rgb8();
            let started = std::time::Instant::now();
            let moved = register(&pan, &nodes, Some(&r)).expect("pan registration");
            eprintln!("pan registration: {moved:?}, time: {:?}", started.elapsed());
        }
        if let Ok(sequence) = std::env::var("OVEREXILE_VISION_QUICK") {
            let start = std::time::Instant::now();
            let mut tracker =
                QuickTracker::new(&image, &nodes, r).expect("quick tracker initialized");
            eprintln!("quick tracker initialized in {:?}", start.elapsed());
            for file in sequence.split(':') {
                let frame = image::open(file).unwrap().into_rgb8();
                let start = std::time::Instant::now();
                let tracked = tracker.track(&frame);
                eprintln!(
                    "quick tracker {}: {:?} time {:?}",
                    file,
                    tracked,
                    start.elapsed()
                );
                assert!(tracked.is_some(), "quick tracker failed for {file}");
            }
        }
        let compare_started = std::time::Instant::now();
        let visible = visible_nodes_with_edges(&image, &nodes, &edges, &r);
        eprintln!("visible comparison took {:?}", compare_started.elapsed());
        let allocated = visible
            .iter()
            .filter(|n| n.allocation == Allocation::Allocated)
            .count();
        let unallocated = visible
            .iter()
            .filter(|n| n.allocation == Allocation::Unallocated)
            .count();
        eprintln!(
            "{} visible; {} allocated; {} unallocated",
            visible.len(),
            allocated,
            unallocated
        );
        assert!(visible.len() > 15);
        if let Ok(path) = std::env::var("OVEREXILE_VISION_MARKERS") {
            let markers: Vec<_> = visible.iter().map(|n| serde_json::json!({"id": n.id, "x": n.x, "y": n.y, "allocation": format!("{:?}", n.allocation)})).collect();
            std::fs::write(path, serde_json::to_vec(&markers).unwrap()).unwrap();
        }
    }
}
