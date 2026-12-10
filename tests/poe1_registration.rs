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
