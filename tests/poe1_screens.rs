use image::{Rgb, RgbImage};
use overexile::{
    game::Game,
    vision::{
        guide_panels_for, passive_tree_opening_surface, passive_tree_surface_with_panels_for,
        GuidePanels, TreeSurface,
    },
};

fn guide_panels(image: &RgbImage) -> GuidePanels {
    guide_panels_for(image, Game::Poe1)
}

fn passive_tree_surface_with_panels(image: &RgbImage, panels: GuidePanels) -> Option<TreeSurface> {
    passive_tree_surface_with_panels_for(image, panels, Game::Poe1)
}

fn fill(image: &mut RgbImage, [left, top, right, bottom]: [u32; 4], rgb: [u8; 3]) {
    for y in top..bottom {
        for x in left..right {
            image.put_pixel(x, y, Rgb(rgb));
        }
    }
}

fn plaque(image: &mut RgbImage, center: u32) {
    // Engraved title, gold crest, search/close medallions at 720p.
    fill(image, [center - 40, 10, center + 40, 32], [125, 92, 45]);
    fill(image, [center - 73, 36, center + 73, 57], [172, 136, 79]);
    for x in (center - 25..center + 26).step_by(5) {
        fill(image, [x, 42, x + 2, 51], [22, 18, 8]);
    }
    fill(image, [center + 192, 39, center + 204, 51], [134, 55, 14]);
}

fn passive_chrome(image: &mut RgbImage) {
    plaque(image, 640);
    fill(image, [724, 39, 739, 51], [150, 66, 18]);
    fill(image, [749, 39, 816, 52], [5, 6, 6]);
}

#[test]
fn classic_unspent_bronze_and_spent_gold_frames_have_different_allocation_states() {
    use overexile::vision::{scan_nodes_with_edges_in, Allocation, Registration, WorldNode};
    let mut frame = RgbImage::from_pixel(1280, 720, Rgb([8, 13, 17]));
    passive_chrome(&mut frame);
    let reg = Registration {
        scale: 0.145,
        tx: 420.,
        ty: 280.,
        confidence: 1.,
    };
    let nodes = [
        WorldNode {
            id: 1,
            x: 0.,
            y: 0.,
            neighbors: vec![],
        },
        WorldNode {
            id: 2,
            x: 380.,
            y: 0.,
            neighbors: vec![],
        },
    ];
    for (node, rim) in nodes.iter().zip([[142, 98, 65], [235, 191, 123]]) {
        let (cx, cy) = reg.position(node.x, node.y);
        for y in cy as u32 - 12..=cy as u32 + 12 {
            for x in cx as u32 - 12..=cx as u32 + 12 {
                let r = (f64::from(x) - cx).hypot(f64::from(y) - cy);
                let rgb = if r < 4.5 {
                    [87, 112, 131]
                } else if r < 6.0 {
                    [30, 25, 19]
                } else if r < 10.0 {
                    rim
                } else {
                    continue;
                };
                frame.put_pixel(x, y, Rgb(rgb));
            }
        }
    }
    let surface = passive_tree_surface_with_panels(&frame, GuidePanels::default()).unwrap();
    let scan = scan_nodes_with_edges_in(&frame, &nodes, &[], &reg, surface);
    let states: Vec<_> = scan
        .observations
        .iter()
        .map(|o| o.node.allocation)
        .collect();
    assert_eq!(states, [Allocation::Unallocated, Allocation::Allocated]);
}

fn inventory(image: &mut RgbImage) {
    fill(image, [836, 0, 1280, 720], [22, 18, 16]);
    plaque(image, 1058);
    fill(image, [846, 391, 1271, 570], [7, 6, 6]);
    for x in (848..1270).step_by(35) {
        fill(image, [x, 392, x + 2, 568], [61, 49, 33]);
    }
    for y in (392..569).step_by(35) {
        fill(image, [848, y, 1271, y + 2], [61, 49, 33]);
    }
}

fn character(image: &mut RgbImage) {
    fill(image, [0, 0, 444, 720], [23, 21, 19]);
    plaque(image, 222);
    // The three attribute globes sit above the skill hotbar.
    for (x, y, rgb) in [
        (354, 105, [18, 89, 160]),
        (321, 158, [162, 40, 17]),
        (386, 158, [26, 127, 39]),
    ] {
        for row in y - 20..=y + 20 {
            for col in x - 20..=x + 20 {
                let distance = (col as f64 - x as f64).hypot(row as f64 - y as f64);
                if (14.0..=20.0).contains(&distance) {
                    image.put_pixel(col, row, Rgb(rgb));
                }
            }
        }
    }
    for x in [42, 87, 132] {
        fill(image, [x, 239, x + 34, 277], [110, 51, 12]);
    }
    for y in [223, 286, 304, 324, 540] {
        fill(image, [24, y, 420, y + 2], [69, 53, 32]);
    }
}

#[test]
fn first_classic_tree_requires_the_centered_skills_word() {
    let mut image = RgbImage::from_pixel(1280, 720, Rgb([10, 12, 18]));
    passive_chrome(&mut image);
    let opening =
        |im: &RgbImage| passive_tree_opening_surface(im, GuidePanels::default(), Game::Poe1);
    assert!(
        passive_tree_surface_with_panels_for(&image, GuidePanels::default(), Game::Poe1).is_some()
    );
    assert!(opening(&image).is_none());
    let ink = image::load_from_memory(include_bytes!("fixtures/poe1-skills-title-ink.png"))
        .unwrap()
        .to_luma8();
    let ink = image::imageops::resize(&ink, 46, 14, image::imageops::FilterType::Triangle);
    for mirror in [false, true] {
        fill(&mut image, [607, 39, 674, 54], [172, 136, 79]);
        for (x, y, p) in ink.enumerate_pixels() {
            let x = if mirror { ink.width() - 1 - x } else { x };
            let pixel = image.get_pixel_mut(619 + x, 39 + y);
            pixel.0 = pixel
                .0
                .map(|v| (u16::from(v) * u16::from(255 - p[0]) / 255) as u8);
        }
        assert_eq!(opening(&image).is_some(), !mirror);
    }
}

#[test]
fn passive_controls_hud_and_side_panels_bound_the_poe1_canvas() {
    let mut image = RgbImage::from_pixel(1280, 720, Rgb([8, 13, 17]));
    passive_chrome(&mut image);
    let surface = passive_tree_surface_with_panels(&image, GuidePanels::default()).unwrap();
    for (x, y) in [
        (639., 106.),
        (63., 551.),
        (932., 606.),
        (1043., 642.),
        (629., 716.),
    ] {
        assert!(
            !surface.contains(x, y, 1280., 720., 0.),
            "unmasked native UI at {x}, {y}"
        );
        assert!(!surface
            .projection_regions(1280., 720., &[])
            .iter()
            .any(|&[l, t, w, h]| x >= l && y >= t && x < l + w && y < t + h));
    }
    for (x, y) in [(1200., 100.), (642., 205.), (604., 683.)] {
        assert!(
            surface.contains(x, y, 1280., 720., 0.),
            "hidden tree at {x}, {y}"
        );
    }
    inventory(&mut image);
    let panels = guide_panels(&image);
    let surface = passive_tree_surface_with_panels(&image, panels).unwrap();
    assert!(surface.contains(807., 252., 1280., 720., 0.));
    assert!(!surface.contains(851., 252., 1280., 720., 0.));
    fill(&mut image, [562, 34, 717, 59], [8, 13, 17]);
    assert!(passive_tree_surface_with_panels(&image, panels).is_none());
}

#[test]
fn inventory_launcher_clears_the_locks_and_physical_panels_are_independent() {
    let mut image = RgbImage::from_pixel(1280, 720, Rgb([75, 69, 65]));
    character(&mut image);
    inventory(&mut image);
    let both = guide_panels(&image);
    let items = both.inventory.expect("inventory grid on right");
    let skills = both.skills.expect("character sheet on left");
    assert!((items.edge * 1280. - 836.).abs() < 8.);
    assert!((skills.edge * 1280. - 444.).abs() < 8.);
    assert!(items.anchor[0] > items.edge && skills.anchor[0] < skills.edge);
    assert!((0.88..0.89).contains(&items.anchor[1]));
    assert!((0.82..0.90).contains(&skills.anchor[1]));
    fill(&mut image, [0, 0, 444, 720], [75, 69, 65]);
    assert_eq!(guide_panels(&image).skills, None);
    assert!(guide_panels(&image).inventory.is_some());
    // The generic gold side-panel headings occur on other menus too.
    fill(&mut image, [836, 60, 1280, 720], [22, 18, 16]);
    assert_eq!(guide_panels(&image), GuidePanels::default());
}

#[test]
#[ignore = "requires private PoE1 captures in OVEREXILE_POE1_SCREENS"]
fn replay_native_poe1_windows() {
    let directory = std::path::PathBuf::from(std::env::var_os("OVEREXILE_POE1_SCREENS").unwrap());
    let mut tracker = overexile::vision::GuidePanelTracker::default();
    for (name, passive, items, skills) in [
        ("tree", true, false, false),
        ("tree-with-inventory", true, true, false),
        ("inventory", false, true, false),
        ("character-and-inventory", false, true, true),
        ("character", false, false, true),
        ("world", false, false, false),
    ] {
        let img = image::open(directory.join(format!("{name}.png")))
            .unwrap()
            .into_rgb8();
        let image = RgbImage::from_fn(img.width() / 2, img.height() / 2, |x, y| {
            *img.get_pixel(x * 2, y * 2)
        });
        let panels = tracker.detect_for(&image, Game::Poe1);
        let surface = passive_tree_surface_with_panels(&image, panels);
        println!(
            "{name} panels={panels:?}, passive={}, hover={:?}",
            surface.is_some(),
            surface.and_then(|s| s.tooltip_bounds(1280., 720.))
        );
        assert_eq!(
            (
                surface.is_some(),
                panels.inventory.is_some(),
                panels.skills.is_some()
            ),
            (passive, items, skills),
            "{name}"
        );
        if let Some(i) = panels.inventory {
            assert!(
                (i.edge - 0.653).abs() < 0.012 && (i.anchor[1] - 0.883).abs() < 0.012,
                "{name}: {i:?}"
            );
        }
        if let Some(c) = panels.skills {
            assert!(
                (c.edge - 0.347).abs() < 0.012 && (c.anchor[1] - 0.865).abs() < 0.025,
                "{name}: {c:?}"
            );
        }
    }
}

#[test]
fn repeated_horizontal_trim_cannot_stand_in_for_inventory_cells() {
    let mut image = RgbImage::from_pixel(1280, 720, Rgb([20, 18, 16]));
    plaque(&mut image, 1058);
    for y in (392..569).step_by(35) {
        fill(&mut image, [848, y, 1270, y + 2], [61, 49, 33]);
    }
    assert!(guide_panels(&image).inventory.is_none());
}

#[test]
fn a_panned_passive_cluster_cannot_open_or_retain_inventory() {
    let mut tracker = overexile::vision::GuidePanelTracker::default();
    let mut open = RgbImage::from_pixel(1280, 720, Rgb([8, 13, 17]));
    passive_chrome(&mut open);
    inventory(&mut open);
    assert!(tracker.detect_for(&open, Game::Poe1).inventory.is_some());

    for shift in [0, 4, 13, 0] {
        let mut tree = RgbImage::from_pixel(1280, 720, Rgb([8, 13, 17]));
        passive_chrome(&mut tree);
        // Horizontal passive connections and bronze node rims at the apparent
        // backpack pitch can cross several column samples as the camera pans.
        for y in (392..569).step_by(35) {
            fill(&mut tree, [848, y, 1271, y + 2], [61, 49, 33]);
            for x in (882..1245u32).step_by(35) {
                for dy in -8i32..=8 {
                    for dx in -8i32..=8 {
                        if (36..=64).contains(&(dx * dx + dy * dy)) {
                            tree.put_pixel(
                                (x as i32 + shift + dx) as u32,
                                (y as i32 + dy) as u32,
                                Rgb([95, 66, 36]),
                            );
                        }
                    }
                }
            }
        }
        let panels = tracker.detect_for(&tree, Game::Poe1);
        assert!(
            panels.inventory.is_none(),
            "false backpack at pan offset {shift}"
        );
        assert!(passive_tree_surface_with_panels(&tree, panels)
            .unwrap()
            .contains(1080., 505., 1280., 720., 0.));
    }
}

fn replay_hover(
    name: &str,
    expected: &[[f64; 4]],
    panel_state: (bool, bool),
    passive_sample: Option<[f64; 2]>,
) {
    let directory = std::path::PathBuf::from(std::env::var_os("OVEREXILE_POE1_SCREENS").unwrap());
    let full = image::open(directory.join(format!("{name}.png")))
        .unwrap()
        .into_rgb8();
    let runtime_sample = if full.width() >= 1920 && full.height() >= 1000 {
        2
    } else {
        1
    };
    let mut samples = vec![runtime_sample, (full.height() / 540).max(1)];
    samples.dedup();
    for sample in samples {
        let image = RgbImage::from_fn(full.width() / sample, full.height() / sample, |x, y| {
            *full.get_pixel(x * sample, y * sample)
        });
        let panels = guide_panels(&image);
        assert_eq!(
            (panels.inventory.is_some(), panels.skills.is_some()),
            panel_state,
            "{name}"
        );
        let cards = overexile::vision::guide_tooltips_for(&image, panels, Game::Poe1);
        assert_eq!(
            cards.len(),
            expected.len(),
            "{name} at 1/{sample}: {cards:?}"
        );
        for &[l, t, r, b] in expected {
            assert!(
                cards.iter().any(|c| (c.x - l).abs() < 0.015
                    && (c.y - t).abs() < 0.02
                    && (c.x + c.width - r).abs() < 0.015
                    && (c.y + c.height - b).abs() < 0.03),
                "{name} at 1/{sample}: {cards:?}"
            );
        }
        let surface = passive_tree_surface_with_panels(&image, panels);
        match passive_sample {
            Some([x, y]) => assert!(
                surface.is_some_and(|s| s.tooltip_occludes(x, y, 1., 1., 0.)),
                "{name} at 1/{sample}: {surface:?}"
            ),
            None => assert!(surface.is_none(), "{name} at 1/{sample}"),
        }
    }
}

#[test]
#[ignore = "requires game-window captures in OVEREXILE_POE1_SCREENS"]
fn replay_native_poe1_hover_cards() {
    replay_hover("inventory", &[], (true, false), None);
    replay_hover("character-and-inventory", &[], (true, true), None);
    replay_hover(
        "inventory-item-hover",
        &[[0.458, 0.0, 0.691, 0.400]],
        (true, true),
        None,
    );
    replay_hover(
        "character-skill-hover",
        &[[0.0, 0.015, 0.369, 0.329]],
        (true, true),
        None,
    );
}

#[test]
#[ignore = "requires public game-window captures in OVEREXILE_POE1_SCREENS"]
fn replay_poe1_passive_action_bar_and_comparison_cards() {
    // Original full-size captures, saved as the indicated PNGs.
    // https://www.pathofexile.com/forum/view-thread/3345332 (nh9YFMA)
    replay_hover(
        "passive-hover",
        &[[0.631, 0.703, 0.943, 0.823]],
        (false, false),
        Some([0.85, 0.76]),
    );
    // https://www.pathofexile.com/forum/view-thread/3094782 (SI9RoaA)
    replay_hover(
        "action-bar-skill-hover",
        &[[0.565, 0.735, 0.934, 0.944]],
        (true, true),
        None,
    );
    // https://www.pathofexile.com/forum/view-thread/1162760 (BEPBLKs)
    replay_hover(
        "edge-clamped-skill-hover",
        &[[0.677, 0.549, 1.0, 0.884]],
        (false, true),
        None,
    );
    // https://www.pathofexile.com/forum/view-thread/3248747 (3y2ZNUd)
    replay_hover(
        "socketed-gem-item-hover",
        &[[0.263, 0.0, 0.692, 0.656], [0.018, 0.166, 0.253, 0.493]],
        (true, false),
        None,
    );
    // https://note.com/osama/n/n127da3e354cd (Settlers, both panes and an item over the tree).
    replay_hover(
        "tree-inventory-item-hover",
        &[[0.486, 0.0, 0.798, 0.295]],
        (true, true),
        Some([0.56, 0.15]),
    );
}

#[test]
fn a_character_skill_card_masks_only_its_frame_and_keeps_both_launchers() {
    let mut image = RgbImage::from_pixel(1280, 720, Rgb([85, 72, 59]));
    character(&mut image);
    inventory(&mut image);
    fill(&mut image, [0, 12, 473, 237], [113, 91, 69]);
    fill(&mut image, [2, 14, 471, 235], [5, 5, 4]);
    fill(&mut image, [2, 13, 36, 48], [181, 75, 20]);
    fill(&mut image, [0, 48, 473, 50], [111, 86, 55]);
    fill(&mut image, [0, 128, 473, 130], [111, 86, 55]);
    for x in (46..138).step_by(5) {
        fill(&mut image, [x, 26, x + 2, 34], [174, 171, 166]);
    }
    for y in [149, 173, 196, 215] {
        for x in (72..391).step_by(5) {
            fill(&mut image, [x, y, x + 3, y + 6], [106, 114, 204]);
        }
    }
    for sample in [1, 2] {
        let img = RgbImage::from_fn(1280 / sample, 720 / sample, |x, y| {
            *image.get_pixel(x * sample, y * sample)
        });
        let panels = guide_panels(&img);
        assert!(
            panels.inventory.is_some() && panels.skills.is_some(),
            "{panels:?}"
        );
        let cards = overexile::vision::guide_tooltips_for(&img, panels, Game::Poe1);
        assert_eq!(cards.len(), 1, "{cards:?}");
        let rect = cards[0];
        assert!(
            rect.contains(0.001, 0.021) && rect.contains(0.366, 0.325),
            "{rect:?}"
        );
        assert!(!rect.contains(0.4, 0.1) && !rect.contains(0.2, 0.35));
    }
}
