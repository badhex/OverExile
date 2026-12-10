//! Opt-in replays of game-only captures. Player images stay outside the repository.
use image::{imageops, RgbImage};
use overexile::{
    build::TreeGraph,
    game::Game,
    vision::{self, WorldNode},
};

fn graph_and_world() -> (TreeGraph, Vec<WorldNode>) {
    let json = std::fs::read_to_string(std::env::var("OVEREXILE_POE1_TREE").unwrap()).unwrap();
    let graph = TreeGraph::from_pinned_json_for(Game::Poe1, &json).unwrap();
    let world = graph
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
    (graph, world)
}

fn capture(variable: &str) -> RgbImage {
    image::open(std::env::var_os(variable).unwrap())
        .unwrap()
        .into_rgb8()
}

#[test]
#[ignore = "requires OVEREXILE_POE1_TREE and OVEREXILE_POE1_CLOSE capture"]
fn classic_bronze_passives_do_not_become_off_build_allocations() {
    use vision::Allocation::{Allocated, Unallocated};
    let (graph, world) = graph_and_world();
    let raw = capture("OVEREXILE_POE1_CLOSE");
    let frame = RgbImage::from_fn(raw.width() / 2, raw.height() / 2, |x, y| {
        *raw.get_pixel(2 * x, 2 * y)
    });
    let reg = vision::register_for_game(&frame, &world, None, Game::Poe1).unwrap();
    let reg = vision::QuickTracker::new_for_game(&frame, &world, reg, Game::Poe1)
        .unwrap()
        .track(&frame)
        .unwrap();
    let surface = vision::passive_tree_surface_with_panels_for(
        &frame,
        vision::guide_panels_for(&frame, Game::Poe1),
        Game::Poe1,
    )
    .unwrap();
    let edges = graph
        .edges
        .iter()
        .map(vision::WorldEdge::from)
        .collect::<Vec<_>>();
    let scan = vision::scan_tree_allocations(&frame, &world, &edges, &reg, surface, Some(&graph));
    let state = |id| {
        scan.observations
            .iter()
            .find(|n| n.node.id == id)
            .expect("visible passive")
            .node
            .allocation
    };
    // Identified on the native tree before replay: the bronze keystones,
    // notables, and engraved mastery have no lit path or activated icon.
    for id in [
        12926, 23540, 56116, 12244, 24334, 28878, 5289, 52157, 6507, 53615,
    ] {
        assert_ne!(state(id), Allocated, "{} is unspent", graph.nodes[&id].name);
    }
    for id in [28878, 5289] {
        assert_eq!(
            state(id),
            Unallocated,
            "{} has an intact bronze frame",
            graph.nodes[&id].name
        );
    }
    for id in [63976, 55485, 6799, 6230, 16775, 12382] {
        assert_eq!(
            state(id),
            Allocated,
            "{} is visibly active",
            graph.nodes[&id].name
        );
    }
}

#[test]
#[ignore = "requires OVEREXILE_POE1_TREE and OVEREXILE_POE1_PASSIVES capture"]
fn aligns_classic_tree_and_follows_the_current_frame() {
    let (graph, world) = graph_and_world();
    let frame = capture("OVEREXILE_POE1_PASSIVES");
    let frame = imageops::resize(
        &frame,
        frame.width() / 2,
        frame.height() / 2,
        imageops::FilterType::Triangle,
    );
    let reg = vision::register_for_game(&frame, &world, None, Game::Poe1)
        .expect("align the PoE1 passive tree at game capture resolution");
    let mut tracker =
        vision::QuickTracker::new_for_game(&frame, &world, reg, Game::Poe1).expect("seed tracking");
    assert!(tracker.track(&frame).is_some());
    let surface = vision::passive_tree_surface_with_panels_for(
        &frame,
        vision::guide_panels_for(&frame, Game::Poe1),
        Game::Poe1,
    )
    .unwrap();
    let edges = graph
        .edges
        .iter()
        .map(vision::WorldEdge::from)
        .collect::<Vec<_>>();
    let nodes = vision::observe_nodes_with_edges_in(&frame, &world, &edges, &reg, surface);
    let allocated = nodes
        .iter()
        .filter(|n| n.node.allocation == vision::Allocation::Allocated)
        .count();
    let unallocated = nodes
        .iter()
        .filter(|n| n.node.allocation == vision::Allocation::Unallocated)
        .count();
    assert!(
        allocated > 0 && unallocated > 0,
        "expected both node states, saw {allocated} allocated and {unallocated} unallocated"
    );
}

#[test]
#[ignore = "requires OVEREXILE_POE1_TREE, OVEREXILE_POE1_CLOSE and OVEREXILE_POE1_MASTERY captures"]
fn acquires_the_closer_view_and_keeps_the_same_camera_under_a_mastery_tooltip() {
    let (_, world) = graph_and_world();
    let sample = |key| {
        let f = capture(key);
        // Match the native capture's 2x pixel stride exactly.
        RgbImage::from_fn(f.width() / 2, f.height() / 2, |x, y| {
            *f.get_pixel(2 * x, 2 * y)
        })
    };
    let clean = sample("OVEREXILE_POE1_CLOSE");
    let hovered = sample("OVEREXILE_POE1_MASTERY");
    let fit = vision::register_for_game(&clean, &world, None, Game::Poe1)
        .expect("acquire the clean close zoom");
    let hover = vision::register_for_game(&hovered, &world, None, Game::Poe1)
        .expect("acquire while hovering a mastery");
    let mut tracker = vision::QuickTracker::new_for_game(&clean, &world, fit, Game::Poe1)
        .expect("seed from the closer zoom");
    let tracked = tracker
        .track(&hovered)
        .expect("track across a mastery hover");
    for other in [hover, tracked] {
        assert!(
            (fit.scale / other.scale - 1.).abs() < 0.008
                && (fit.tx - other.tx).abs() < 2.
                && (fit.ty - other.ty).abs() < 2.,
            "stationary camera changed from {fit:?} to {other:?}"
        );
    }
}

#[test]
#[ignore = "requires OVEREXILE_POE1_TREE and overlapping OVEREXILE_POE1_WIDE and OVEREXILE_POE1_CLOSE captures"]
fn follows_the_classic_double_zoom_step_in_both_directions() {
    let (_, world) = graph_and_world();
    let sample = |key| {
        let full = capture(key);
        RgbImage::from_fn(full.width() / 2, full.height() / 2, |x, y| {
            *full.get_pixel(2 * x, 2 * y)
        })
    };
    let wide = sample("OVEREXILE_POE1_WIDE");
    let close = sample("OVEREXILE_POE1_CLOSE");
    let acquire = |frame| vision::register_for_game(frame, &world, None, Game::Poe1).unwrap();
    let (far_fit, near_fit) = (acquire(&wide), acquire(&close));
    assert!((1.97..2.03).contains(&(near_fit.scale / far_fit.scale)));
    let mut tracker =
        vision::QuickTracker::new_for_game(&wide, &world, far_fit, Game::Poe1).unwrap();
    for (image, expected) in [(&close, near_fit), (&wide, far_fit)] {
        let moved = tracker
            .track(image)
            .expect("verify the new zoom immediately");
        assert!((moved.scale / expected.scale - 1.).abs() < 0.003);
        assert!((moved.tx - expected.tx).hypot(moved.ty - expected.ty) < 2.);
    }
}
