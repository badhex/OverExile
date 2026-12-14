use image::{
    imageops::{crop_imm, resize, FilterType},
    GrayImage, Rgb, RgbImage,
};
use overexile::{
    game::Game,
    vision::{passive_tree_opening_surface, GuidePanelTracker, GuidePanels},
};
use std::sync::LazyLock;

static GLYPHS: LazyLock<GrayImage> = LazyLock::new(|| {
    image::load_from_memory(include_bytes!("fixtures/localized-game-headings.png"))
        .unwrap()
        .to_luma8()
});
const PAPER: [u8; 3] = [222, 186, 118];
fn fill(image: &mut RgbImage, x: u32, y: u32, width: u32, height: u32, color: [u8; 3]) {
    for y in y..y + height {
        for x in x..x + width {
            image.put_pixel(x, y, Rgb(color));
        }
    }
}
fn plaque(image: &mut RgbImage, center: [u32; 2], row: usize, column: u32) {
    let [cx, cy] = center;
    fill(image, cx - 90, cy - 11, 180, 23, PAPER);
    let tile = crop_imm(&*GLYPHS, 400 * column, 55 * row as u32, 400, 55).to_image();
    let ink = resize(&tile, 200, 28, FilterType::Triangle);
    for (x, y, p) in ink.enumerate_pixels().filter(|(_, _, p)| p[0] > 0) {
        let pixel = image.get_pixel_mut(cx + x - 100, cy + y - 14);
        pixel.0 = pixel
            .0
            .map(|c| (u16::from(c) * u16::from(255 - p[0]) / 255) as u8);
    }
}
fn row(game: Game, lang: &str) -> usize {
    include_str!("../assets/game-headers/titles.tsv")
        .lines()
        .skip(1)
        .position(|l| {
            let mut f = l.split('\t');
            f.next() == Some(game.as_str()) && f.next() == Some(lang)
        })
        .unwrap()
}
fn canvas() -> RgbImage {
    RgbImage::from_pixel(1280, 720, Rgb([10, 12, 16]))
}

#[test]
fn presented_panels_admit_their_own_localized_heading_after_each_close() {
    let empty = canvas();
    let mut tracker = GuidePanelTracker::default();
    for game in [Game::Poe1, Game::Poe2] {
        for language in [
            "french",
            "thai",
            "traditional chinese",
            "simplified chinese",
        ] {
            let r = row(game, language);
            let mut wrong = empty.clone();
            plaque(&mut wrong, [1058, 47], r, 3);
            plaque(&mut wrong, [222, 47], r, 2);
            assert_eq!(
                tracker.detect_presented(&wrong, game),
                GuidePanels::default(),
                "swapped panels {game} {language}"
            );
            let mut open = empty.clone();
            plaque(&mut open, [1058, 47], r, 2);
            plaque(&mut open, [222, 47], r, 3);
            let found = tracker.detect_presented(&open, game);
            assert!(
                found.inventory.is_some() && found.skills.is_some(),
                "{game} {language}: {found:?}"
            );
            assert_eq!(
                tracker.detect_presented(&empty, game),
                GuidePanels::default()
            );
            assert_eq!(
                tracker.detect_presented(&wrong, game),
                GuidePanels::default()
            );
        }
    }
}

#[test]
fn regular_and_refund_passive_openings_use_each_games_real_title() {
    for game in [Game::Poe1, Game::Poe2] {
        for language in [
            "german",
            "russian",
            "thai",
            "traditional chinese",
            "simplified chinese",
        ] {
            let r = row(game, language);
            for col in [0, 1, 2] {
                let mut im = canvas();
                let cy = if game == Game::Poe1 {
                    fill(&mut im, 600, 10, 80, 22, [140, 100, 48]);
                    fill(&mut im, 832, 38, 13, 14, [143, 56, 16]);
                    46
                } else {
                    fill(&mut im, 1118, 13, 148, 16, [83, 64, 41]);
                    fill(&mut im, 1118, 94, 148, 22, [83, 64, 41]);
                    21
                };
                plaque(&mut im, [640, cy], r, col);
                assert_eq!(
                    passive_tree_opening_surface(&im, GuidePanels::default(), game).is_some(),
                    col != 2,
                    "{game} {language} column {col}"
                );
            }
        }
    }
}

#[test]
fn gemcutting_admits_long_and_non_latin_captions_inside_the_picker() {
    for language in [
        "french",
        "german",
        "thai",
        "traditional chinese",
        "simplified chinese",
    ] {
        let mut im = canvas();
        let r = row(Game::Poe2, language);
        for x in [403, 877] {
            fill(&mut im, x, 82, 3, 480, [114, 94, 68]);
        }
        fill(&mut im, 861, 50, 9, 9, [124, 37, 24]);
        plaque(&mut im, [640, 42], r, 2);
        let mut tracker = GuidePanelTracker::default();
        assert!(tracker
            .detect_presented(&im, Game::Poe2)
            .gemcutting
            .is_none());
        plaque(&mut im, [640, 42], r, 4);
        assert!(
            tracker
                .detect_presented(&im, Game::Poe2)
                .gemcutting
                .is_some(),
            "{language}"
        );
        assert!(tracker
            .detect_presented(&canvas(), Game::Poe2)
            .gemcutting
            .is_none());
    }
}
