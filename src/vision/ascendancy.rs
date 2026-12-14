//! Recognize an expanded wheel independently of the guide or the ordinary tree's allocations.
use super::*;
use crate::build::{AscendancyWheel, TreeGraph, TreeNode};
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct ObservedWheel {
    pub index: usize,
    pub camera: Registration,
    pub nodes: Vec<VisibleNode>,
    pub lit_edges: BTreeSet<(u32, u32)>,
}

fn radius(node: &TreeNode, scale: f64) -> f64 {
    scale
        * if node.is_notable || node.is_keystone {
            72.
        } else {
            40.
        }
}

// Thin metal rims can fall between two sampled pixels at distant zoom.
fn rgb(image: &RgbImage, x: f64, y: f64) -> [f64; 3] {
    let (ix, iy) = (x as u32, y as u32);
    let (fx, fy) = (x - f64::from(ix), y - f64::from(iy));
    let a = image.get_pixel(ix, iy).0;
    let b = image.get_pixel(ix + 1, iy).0;
    let c = image.get_pixel(ix, iy + 1).0;
    let d = image.get_pixel(ix + 1, iy + 1).0;
    std::array::from_fn(|i| {
        (f64::from(a[i]) * (1. - fx) + f64::from(b[i]) * fx) * (1. - fy)
            + (f64::from(c[i]) * (1. - fx) + f64::from(d[i]) * fx) * fy
    })
}

fn rim(image: &RgbImage, x: f64, y: f64, r: f64, unit: f64) -> Option<Allocation> {
    let mut sectors = [0u8; 4];
    let mut bright = 0;
    let spread = (r * 0.14).max(0.7 * unit);
    for (i, (dx, dy)) in RING_DIRECTIONS.into_iter().enumerate() {
        let pixel = |k| rgb(image, x + dx * k, y + dy * k);
        let [or, _, ob] = pixel(r + (r * 0.38).max(2. * unit));
        let mut metal = false;
        let mut lit = false;
        for k in [r - spread, r, r + spread] {
            let [red, green, blue] = pixel(k);
            let warm = red - blue;
            if red > 58. && red >= green && warm > 9. && (red - or > 10. || warm - (or - ob) > 13.)
            {
                metal = true;
                lit |= red > 128. && green > 99. && warm > 20.;
            }
        }
        sectors[i / 4] += u8::from(metal);
        bright += usize::from(lit);
    }
    let count = sectors.iter().sum::<u8>();
    if count < 9 || sectors.iter().filter(|&&n| n >= 2).count() < 3 {
        return None;
    }
    Some(if bright >= 9 {
        Allocation::Allocated
    } else if bright <= 3 {
        Allocation::Unallocated
    } else {
        Allocation::Unknown
    })
}

fn inspect(
    image: &RgbImage,
    graph: &TreeGraph,
    wheel: &AscendancyWheel,
    camera: Registration,
    surface: TreeSurface,
) -> Option<(f64, Vec<VisibleNode>)> {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let unit = (h / 720.).clamp(0.65, 3.);
    let mut visible = Vec::new();
    let mut sampled = 0;
    let mut notables = 0;
    for id in &wheel.nodes {
        let node = &graph.nodes[id];
        let (x, y) = camera.position(node.x, node.y);
        let r = radius(node, camera.scale);
        let pad = r + (r * 0.38).max(2. * unit) + 2.;
        if r < 1.8
            || x < pad
            || y < pad
            || x >= w - pad
            || y >= h - pad
            || !surface.contains(x, y, w, h, pad)
        {
            continue;
        }
        sampled += 1;
        let Some(state) = rim(image, x, y, r, unit) else {
            continue;
        };
        let allocation = if graph.game == Game::Poe1 {
            match poe1_allocation::frame(
                image,
                Point { x, y },
                camera.scale,
                r * 5.,
                surface,
                Some(node),
            ) {
                FrameEvidence::Allocated => Allocation::Allocated,
                FrameEvidence::Unallocated(_) => Allocation::Unallocated,
                _ => Allocation::Unknown,
            }
        } else {
            state
        };
        visible.push(VisibleNode {
            id: *id,
            x,
            y,
            allocation,
        });
        notables += usize::from(node.is_notable || node.is_keystone);
    }
    let quality = visible.len() as f64 / sampled.max(1) as f64;
    (visible.len() >= 6 && notables >= 2 && quality >= 0.65).then_some((quality, visible))
}

// Inside a portrait the spent connection is a single fine gold stroke. At
// distant zoom a capture phase can miss its bright center on alternating pixels.
fn wheel_link_lit(
    image: &RgbImage,
    path: LinkPath,
    from: f64,
    to: f64,
    unit: f64,
    surface: TreeSurface,
) -> bool {
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let end = path.length() - to - unit;
    let begin = from + unit;
    if end - begin < 3. * unit
        || path.section_touches_tooltip(surface, w, h, 3.5 * unit, begin, end)
    {
        return false;
    }
    let count = ((end - begin) / unit).ceil().clamp(6., 48.) as usize;
    let mut bright = 0;
    for i in 0..count {
        let (p, n) = path.sample(begin + (end - begin) * i as f64 / (count - 1) as f64);
        if !surface.contains(p.x, p.y, w, h, 3.5 * unit) {
            return false;
        }
        let sample =
            |k: f64| sample_rgb(image, p.x + n.x * k * unit, p.y + n.y * k * unit).map(i32::from);
        let flanks = [sample(-3.2), sample(3.2)];
        let gold = [-1.4, -0.7, 0., 0.7, 1.4].into_iter().any(|k| {
            let [r, g, b] = sample(k);
            r > 89
                && g > 78
                && r - b > 29
                && g - b > 15
                && flanks
                    .iter()
                    .all(|&[fr, _, fb]| r - fr > 12 || (r - b) - (fr - fb) > 17)
        });
        bright += usize::from(gold);
    }
    bright * 100 >= count * 71
}

fn lit_edges(
    image: &RgbImage,
    graph: &TreeGraph,
    wheel: &AscendancyWheel,
    camera: Registration,
    surface: TreeSurface,
    visible: &[VisibleNode],
) -> BTreeSet<(u32, u32)> {
    let unit = (f64::from(image.height()) / 720.).clamp(0.75, 3.);
    let points: std::collections::BTreeMap<_, _> = visible
        .iter()
        .filter(|n| n.allocation == Allocation::Allocated)
        .map(|n| (n.id, n))
        .collect();
    wheel
        .edges
        .iter()
        .filter_map(|&index| {
            let e = &graph.edges[index];
            let (a, b) = (points.get(&e.from)?, points.get(&e.to)?);
            let center = e.center.map(|(x, y)| {
                let (x, y) = camera.position(x, y);
                LinkCenter {
                    point: Point { x, y },
                    shared_orbit: e.shared_orbit,
                }
            });
            let radii = |id| {
                let r = radius(&graph.nodes[&id], camera.scale);
                IconRadii { core: r, outer: r }
            };
            let (p, q) = (Point { x: a.x, y: a.y }, Point { x: b.x, y: b.y });
            let (ra, rb) = (radii(a.id), radii(b.id));
            let bright = match graph.game {
                Game::Poe1 => {
                    link_evidence(image, p, q, center, ra, rb, unit, surface, false)
                        == LinkEvidence::Bright
                }
                Game::Poe2 => wheel_link_lit(
                    image,
                    LinkPath::new(p, q, center)?,
                    ra.core,
                    rb.core,
                    unit,
                    surface,
                ),
            };
            bright.then_some((a.id.min(b.id), a.id.max(b.id)))
        })
        .collect()
}

/// Classic can move the whole branch from its published location to the character
/// portrait. Use the registered zoom, vote for a translation with graph landmarks,
/// then require the same metal-rim proof as an exactly positioned branch.
fn classic_cameras(
    image: &RgbImage,
    graph: &TreeGraph,
    main: Registration,
    surface: TreeSurface,
) -> Vec<(usize, Registration)> {
    let near = main.scale * 3000.;
    let (w, h) = (f64::from(image.width()), f64::from(image.height()));
    let nearby = |wheel: &AscendancyWheel| {
        let (x, y) = main.position(wheel.anchor.0, wheel.anchor.1);
        x > -near && x < w + near && y > -near && y < h + near
    };
    if !graph.ascendancy_wheels.iter().any(nearby) {
        return vec![];
    }
    let step = (main.scale * 15.).floor().clamp(1., 6.) as u32;
    let features = FeatureImage::sample(image, step).with_surface(surface);
    let radii =
        [40., 67., 72.].map(|r| (main.scale * r / f64::from(step)).round().clamp(2., 18.) as i32);
    let points: Vec<_> = features
        .points_at_radii(true, false, &radii)
        .into_iter()
        .map(|p| Point {
            x: (p.x + 0.5) * f64::from(step) - 0.5,
            y: (p.y + 0.5) * f64::from(step) - 0.5,
        })
        .collect();
    let tolerance = (main.scale * 17.).clamp(1.8, 8.);
    let grid = PixelGrid::new(&points, image.width() as usize, image.height() as usize);
    let mut candidates = Vec::new();
    for (index, wheel) in graph
        .ascendancy_wheels
        .iter()
        .enumerate()
        .filter(|(_, w)| nearby(w))
    {
        let root = &graph.nodes[&wheel.start];
        let (cx, cy) = main.position(wheel.anchor.0, wheel.anchor.1);
        let landmarks: Vec<_> = wheel
            .nodes
            .iter()
            .map(|id| &graph.nodes[id])
            .filter(|n| n.is_notable)
            .collect();
        let mut best = Vec::new();
        for anchor in landmarks.iter().take(3) {
            let (ax, ay) = (
                (anchor.x - root.x) * main.scale,
                (anchor.y - root.y) * main.scale,
            );
            for feature in points
                .iter()
                .filter(|p| (p.x - cx - ax).abs() < near && (p.y - cy - ay).abs() < near)
            {
                let mut cam = Registration {
                    tx: feature.x - anchor.x * main.scale,
                    ty: feature.y - anchor.y * main.scale,
                    ..main
                };
                // Check independent notables before scoring the entire branch.
                if landmarks
                    .iter()
                    .filter(|n| {
                        let (x, y) = cam.position(n.x, n.y);
                        grid.nearest(Point { x, y }, tolerance).is_some()
                    })
                    .take(4)
                    .count()
                    < 4
                {
                    continue;
                }
                let mut votes = 0;
                let mut sampled = 0;
                let (mut dx, mut dy) = (0., 0.);
                for id in &wheel.nodes {
                    let node = &graph.nodes[id];
                    let (x, y) = cam.position(node.x, node.y);
                    if !surface.contains(x, y, w, h, 3.) {
                        continue;
                    }
                    sampled += 1;
                    if let Some((idx, _)) = grid.nearest(Point { x, y }, tolerance) {
                        dx += points[idx].x - x;
                        dy += points[idx].y - y;
                        votes += 1;
                    }
                }
                if votes < 6 || votes * 100 < sampled * 70 {
                    continue;
                }
                cam.tx += dx / f64::from(votes);
                cam.ty += dy / f64::from(votes);
                if !best.iter().any(|(_, r): &(i32, Registration)| {
                    (r.tx - cam.tx).hypot(r.ty - cam.ty) < tolerance
                }) {
                    best.push((votes, cam));
                }
            }
        }
        best.sort_by_key(|(votes, _)| std::cmp::Reverse(*votes));
        candidates.extend(best.into_iter().take(2).map(|(_, cam)| (index, cam)));
    }
    candidates
}

/// Translation of a previously verified classic wheel relative to the main tree.
#[derive(Clone, Copy)]
pub struct WheelAnchor {
    start: u32,
    offset: (f64, f64),
}

pub fn observe(
    image: &RgbImage,
    graph: &TreeGraph,
    main: Registration,
    surface: TreeSurface,
    previous: &mut Option<WheelAnchor>,
) -> Option<ObservedWheel> {
    let prior = previous.take();
    if !surface.can_project()
        || !main.scale.is_finite()
        || main.scale <= 0.
        || graph.ascendancy_wheels.is_empty()
    {
        return None;
    }
    let mut matches = Vec::new();
    for (index, wheel) in graph.ascendancy_wheels.iter().enumerate() {
        let root = &graph.nodes[&wheel.start];
        let at = main.position(wheel.anchor.0, wheel.anchor.1);
        let translated = Registration {
            tx: at.0 - root.x * main.scale,
            ty: at.1 - root.y * main.scale,
            ..main
        };
        let mut best = None;
        for camera in std::iter::once(translated)
            .chain((graph.game == Game::Poe1).then_some(main))
            .chain(
                prior
                    .filter(|p| graph.game == Game::Poe1 && p.start == wheel.start)
                    .map(|p| Registration {
                        tx: main.tx + p.offset.0 * main.scale,
                        ty: main.ty + p.offset.1 * main.scale,
                        ..main
                    }),
            )
        {
            if let Some((quality, nodes)) = inspect(image, graph, wheel, camera, surface) {
                if best.as_ref().is_none_or(|(q, _, _)| quality > *q) {
                    best = Some((quality, camera, nodes));
                }
            }
        }
        if let Some((quality, camera, nodes)) = best {
            matches.push((quality, index, camera, nodes));
        }
    }
    if matches.is_empty() && graph.game == Game::Poe1 {
        for (index, cam) in classic_cameras(image, graph, main, surface) {
            if let Some((quality, nodes)) =
                inspect(image, graph, &graph.ascendancy_wheels[index], cam, surface)
            {
                matches.push((quality, index, cam, nodes));
            }
        }
    }
    matches.sort_by(|a, b| b.0.total_cmp(&a.0));
    if matches.get(1).is_some_and(|m| matches[0].0 - m.0 < 0.12) {
        return None;
    }
    let (_, index, camera, nodes) = matches.into_iter().next()?;
    let lit_edges = lit_edges(
        image,
        graph,
        &graph.ascendancy_wheels[index],
        camera,
        surface,
        &nodes,
    );
    if graph.game == Game::Poe1 {
        *previous = Some(WheelAnchor {
            start: graph.ascendancy_wheels[index].start,
            offset: (
                (camera.tx - main.tx) / main.scale,
                (camera.ty - main.ty) / main.scale,
            ),
        });
    }
    Some(ObservedWheel {
        index,
        camera,
        nodes,
        lit_edges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    // A small public-format graph with an explicit alternate replacement. All
    // coordinates and pixels are synthetic; private captures are replayed below.
    fn fixture() -> TreeGraph {
        TreeGraph::from_json(include_str!("../../tests/fixtures/ascendancy-wheel.json")).unwrap()
    }

    fn rendered(graph: &TreeGraph, cam: Registration) -> RgbImage {
        let mut image = RgbImage::from_pixel(640, 480, image::Rgb([17, 20, 33]));
        for n in graph.nodes.values() {
            let (cx, cy) = cam.position(n.x, n.y);
            let r = radius(n, cam.scale);
            for y in (cy - r - 2.).max(0.) as u32..=(cy + r + 2.).min(479.) as u32 {
                for x in (cx - r - 2.).max(0.) as u32..=(cx + r + 2.).min(639.) as u32 {
                    let dist = (f64::from(x) - cx).hypot(f64::from(y) - cy);
                    if (dist - r).abs() < (r * 0.16).clamp(0.85, 1.6) {
                        image.put_pixel(
                            x,
                            y,
                            image::Rgb(if n.id <= 12 {
                                [192, 158, 91]
                            } else {
                                [96, 83, 66]
                            }),
                        );
                    }
                }
            }
        }
        image
    }

    #[test]
    fn expanded_wheel_moves_with_the_camera_and_rejects_closed_or_ambiguous_views() {
        let mut graph = fixture();
        let surface = TreeSurface::default();
        for (scale, x, y) in [(0.09, 270., 205.), (0.16, 341., 259.)] {
            let main = Registration {
                scale,
                tx: x,
                ty: y,
                confidence: 1.,
            };
            let camera = Registration {
                tx: x - 15000. * scale,
                ty: y + 20500. * scale,
                ..main
            };
            let image = rendered(&graph, camera);
            let obs = observe(&image, &graph, main, surface, &mut None).unwrap();
            assert_eq!(obs.nodes.len(), 9);
            assert_eq!(
                obs.nodes
                    .iter()
                    .filter(|n| n.allocation == Allocation::Allocated)
                    .count(),
                3
            );
            assert!(
                obs.lit_edges.is_empty(),
                "spent endpoints do not prove a lit path"
            );
            assert!(observe(
                &image,
                &graph,
                Registration {
                    tx: x + 77.,
                    ..main
                },
                surface,
                &mut None
            )
            .is_none());
            graph
                .ascendancy_wheels
                .push(graph.ascendancy_wheels[0].clone());
            assert!(observe(&image, &graph, main, surface, &mut None).is_none());
            graph.ascendancy_wheels.pop();
            assert!(observe(&RgbImage::new(640, 480), &graph, main, surface, &mut None).is_none());
        }
    }

    #[test]
    fn a_shared_wheel_compares_replacement_skills_only_for_the_confirmed_variant() {
        let graph = fixture();
        let wheel = &graph.ascendancy_wheels[0];
        let plan =
            serde_json::from_value(serde_json::json!({"name":"Guide","id":"g","nodes":[210,13],
            "ascendancy":"Alternate wheel","tree_version":graph.tree_version}))
            .unwrap();
        let unidentified = wheel.plan(&plan, &graph, None).unwrap();
        assert!(unidentified.compatible && !unidentified.same_identity);
        assert_eq!(unidentified.selected, BTreeSet::from([12, 13]));
        assert!(!wheel.unique_skill(12) && wheel.unique_skill(13));
        assert!(
            !wheel
                .plan(&plan, &graph, Some("Base wheel"))
                .unwrap()
                .same_identity
        );
        assert!(
            wheel
                .plan(&plan, &graph, Some("Alternate wheel"))
                .unwrap()
                .same_identity
        );
        let nodes = vec![VisibleNode {
            id: 12,
            x: 0.,
            y: 0.,
            allocation: Allocation::Allocated,
        }];
        let diagram = |chosen| {
            serde_json::to_value(
                wheel
                    .observed_diagram(&nodes, &BTreeSet::new(), &graph, chosen)
                    .unwrap(),
            )
            .unwrap()
        };
        let unknown = diagram(None);
        assert!(unknown["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["selected"] == true && n["name"] == ""));
        assert!(unknown["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["observed"] == false));
        assert!(diagram(Some("Alternate wheel"))["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["selected"] == true && n["name"] == "Alternate skill"));
    }

    #[test]
    fn classic_branch_registration_can_find_a_translated_wheel() {
        let mut graph = fixture();
        graph.game = Game::Poe1;
        let main = Registration {
            scale: 0.11,
            tx: 300.,
            ty: 240.,
            confidence: 1.,
        };
        let actual = Registration {
            tx: 365. - 15000. * main.scale,
            ty: 125. + 21000. * main.scale,
            ..main
        };
        let image = rendered(&graph, actual);
        assert!(
            inspect(
                &image,
                &graph,
                &graph.ascendancy_wheels[0],
                actual,
                TreeSurface::default()
            )
            .is_some(),
            "exact classic layout"
        );
        let candidates = classic_cameras(&image, &graph, main, TreeSurface::default());
        assert!(
            candidates
                .iter()
                .any(|(_, c)| (c.tx - actual.tx).hypot(c.ty - actual.ty) < 3.),
            "candidate offsets: {:?}",
            candidates
                .iter()
                .map(|(_, c)| (c.tx - actual.tx, c.ty - actual.ty))
                .collect::<Vec<_>>()
        );
        let obs = observe(&image, &graph, main, TreeSurface::default(), &mut None)
            .expect("translated classic wheel");
        assert!((obs.camera.tx - actual.tx).hypot(obs.camera.ty - actual.ty) < 3.);
    }

    #[test]
    #[ignore = "requires private OVEREXILE_WHEEL_FRAME and OVEREXILE_VISION_GRAPH"]
    fn replay_visible_wheel() {
        let full = image::open(std::env::var("OVEREXILE_WHEEL_FRAME").unwrap())
            .unwrap()
            .into_rgb8();
        let game = if std::env::var_os("OVEREXILE_WHEEL_POE1").is_some() {
            Game::Poe1
        } else {
            Game::Poe2
        };
        let graph = TreeGraph::from_pinned_json_for(
            game,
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
        let expected = std::env::var("OVEREXILE_WHEEL_BRANCH").ok();
        let image = image::RgbImage::from_fn(full.width() / 2, full.height() / 2, |x, y| {
            *full.get_pixel(x * 2, y * 2)
        });
        let surface =
            passive_tree_surface_with_panels_for(&image, GuidePanels::default(), game).unwrap();
        let (reg, _) = register_passive_snapshot(&image, &nodes, None, surface);
        let reg = reg.expect("main tree registration");
        let obs = observe(&image, &graph, reg, surface, &mut None);
        if game == Game::Poe1 && expected.is_some() && obs.is_none() {
            eprintln!("Main camera {reg:?}");
            for (i, cam) in classic_cameras(&image, &graph, reg, surface) {
                let w = &graph.ascendancy_wheels[i];
                eprintln!(
                    "Candidate {} at {:.1}, {:.1}, evidence {:?}",
                    w.branch,
                    cam.tx,
                    cam.ty,
                    inspect(&image, &graph, w, cam, surface).map(|(q, n)| (q, n.len()))
                );
            }
        }
        assert_eq!(
            obs.as_ref()
                .map(|o| graph.ascendancy_wheels[o.index].branch.as_str()),
            expected.as_deref()
        );
        if let Some(obs) = obs {
            let allocated: BTreeSet<_> = obs
                .nodes
                .iter()
                .filter(|n| n.allocation == Allocation::Allocated)
                .map(|n| n.id)
                .collect();
            eprintln!(
                "Identified {} wheel slots, allocated {allocated:?}, lit links {:?}",
                obs.nodes.len(),
                obs.lit_edges
            );
            if let Ok(edges) = std::env::var("OVEREXILE_WHEEL_LIT_EDGES") {
                let expected = edges
                    .split(',')
                    .map(|pair| {
                        let (a, b) = pair.split_once('-').unwrap();
                        let a: u32 = a.parse().unwrap();
                        let b: u32 = b.parse().unwrap();
                        (a.min(b), a.max(b))
                    })
                    .collect();
                assert_eq!(obs.lit_edges, expected);
            }
            if let Ok(ids) = std::env::var("OVEREXILE_WHEEL_ALLOCATED") {
                assert_eq!(
                    allocated,
                    ids.split(',').map(|s| s.parse().unwrap()).collect()
                );
            }
        }
    }
}
