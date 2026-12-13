//! Desktop-only window tracking/capture and native input-region adapters.
use image::RgbImage;
pub use overexile::game::GameWindow;
use overexile::{
    game::Game,
    overlay::{Rect, Viewport},
};
use std::cell::Cell;
use tao::window::Window;
pub(crate) mod tree_shortcut;

#[derive(Clone, Debug)]
pub struct GameTarget {
    pub id: u64,
    pub game: Game,
    pub viewport: Viewport,
    pub focused: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReleaseActivity {
    pub(crate) tree_action: Option<tree_shortcut::TreeAction>,
    pub(crate) guide_actions: [Option<tree_shortcut::TreeAction>; 2],
    pub(crate) last_guide: Option<usize>,
    pub released: bool,
    /// A game-owned key release can close or reopen a panel regardless of the last frame.
    pub key_released: bool,
    /// A manual vertical wheel step or smooth-scroll delta.
    pub wheel: bool,
    /// Includes a drag that started and ended between polls.
    pub drag_started: bool,
    pub dragging: bool,
    /// Keep a brief visit to a panning edge even if the pointer has already left.
    pub entered_pan_edge: bool,
    pub at_pan_edge: bool,
    /// A release batched before reaching the edge cannot restore the path.
    pub edge_blocks_refresh: bool,
}

impl ReleaseActivity {
    fn observe_pan_edge(&mut self, inside: bool) {
        if inside && !self.at_pan_edge {
            self.entered_pan_edge = true;
            self.edge_blocks_refresh = true;
        }
        self.at_pan_edge = inside;
    }

    fn record_release(&mut self) {
        self.released = true;
        self.edge_blocks_refresh = false;
    }

    fn record_wheel(&mut self) {
        self.wheel = true;
        self.edge_blocks_refresh = false;
    }
}

/// The inner strip along all four sides of the game window, in screen coordinates.
pub(crate) fn at_pan_edge(view: Viewport, x: f64, y: f64) -> bool {
    let (x, y) = (x - f64::from(view.x), y - f64::from(view.y));
    let (width, height) = (f64::from(view.width), f64::from(view.height));
    let margin = width.min(height) * 0.01;
    (0. ..width).contains(&x)
        && (0. ..height).contains(&y)
        && (x < margin || x >= width - margin || y < margin || y >= height - margin)
}

impl GameTarget {
    pub fn window(&self) -> GameWindow {
        GameWindow {
            id: self.id,
            game: self.game,
        }
    }
}

#[derive(Default)]
struct TargetTracker {
    previous: Cell<Option<GameWindow>>,
}

impl TargetTracker {
    /// Candidates arrive front to back. Keep following the same game when an
    /// overlay or another application takes focus, while that game is eligible.
    fn select(
        &self,
        candidates: impl Iterator<Item = anyhow::Result<GameTarget>>,
    ) -> anyhow::Result<Option<GameTarget>> {
        let mut selected = None;
        for candidate in candidates {
            let target = candidate?;
            if target.focused {
                selected = Some(target);
                break;
            }
            if selected.is_none() || self.previous.get() == Some(target.window()) {
                selected = Some(target);
            }
        }
        self.previous.set(selected.as_ref().map(GameTarget::window));
        Ok(selected)
    }
}

pub struct GameFrame {
    pub target: GameTarget,
    pub image: RgbImage,
}

// Average each physical 2×2 block so thin gold cores and cyan borders survive
// capture at either pixel alignment. An odd final row or column repeats its edge.
fn average_half<P: image::Pixel<Subpixel = u8> + 'static>(
    source: &image::ImageBuffer<P, Vec<u8>>,
) -> RgbImage {
    let (w, h) = source.dimensions();
    RgbImage::from_fn(w.div_ceil(2), h.div_ceil(2), |x, y| {
        let (x, y) = (x * 2, y * 2);
        let (right, below) = ((x + 1).min(w - 1), (y + 1).min(h - 1));
        let block = [
            source.get_pixel(x, y),
            source.get_pixel(right, y),
            source.get_pixel(x, below),
            source.get_pixel(right, below),
        ]
        .map(|pixel| pixel.to_rgb().0);
        image::Rgb([0, 1, 2].map(|channel| {
            let sum: u16 = block.iter().map(|pixel| u16::from(pixel[channel])).sum();
            ((sum + 2) / 4) as u8
        }))
    })
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(any(test, target_os = "windows", target_os = "macos"))]
mod portable;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub use portable::*;

impl Capture {
    pub fn following(previous: Option<GameWindow>) -> anyhow::Result<Self> {
        let capture = Self::new()?;
        capture.tracker.previous.set(previous);
        Ok(capture)
    }
}

pub fn logical_size(window: &Window) -> (f64, f64) {
    let size = window.inner_size();
    let scale = window.scale_factor().max(0.5);
    (size.width as f64 / scale, size.height as f64 / scale)
}

// CoreGraphics target bounds are in points. X11 and Win32 report client pixels.
pub fn logical_viewport(window: &Window, viewport: Viewport) -> (f64, f64) {
    let scale = if cfg!(target_os = "macos") {
        1.0
    } else {
        window.scale_factor()
    };
    (
        f64::from(viewport.width) / scale,
        f64::from(viewport.height) / scale,
    )
}

#[allow(dead_code)]
pub fn cursor_in_regions(window: &Window, regions: &[Rect]) -> bool {
    let Ok(cursor) = window.cursor_position() else {
        return false;
    };
    let Ok(origin) = window.inner_position() else {
        return false;
    };
    let scale = window.scale_factor().max(0.5);
    let x = (cursor.x - origin.x as f64) / scale;
    let y = (cursor.y - origin.y as f64) / scale;
    regions.iter().any(|r| r.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panning_covers_the_full_game_perimeter_on_an_offset_display() {
        let view = Viewport {
            x: -1920,
            y: 120,
            width: 1920,
            height: 1080,
        };
        for x in -1920..0 {
            for y in [120., 130., 1190., 1199.] {
                assert!(
                    at_pan_edge(view, f64::from(x), y),
                    "horizontal edge at {x}, {y}"
                );
            }
        }
        for y in 120..1200 {
            for x in [-1920., -1910., -10., -1.] {
                assert!(
                    at_pan_edge(view, x, f64::from(y)),
                    "vertical edge at {x}, {y}"
                );
            }
        }
        for (x, y) in [
            (-1909., 131.),
            (-11., 1189.),
            (-1921., 660.),
            (0., 660.),
            (-960., 119.),
            (-960., 1200.),
            (-900., 600.),
        ] {
            assert!(!at_pan_edge(view, x, y));
        }
    }

    #[test]
    fn half_size_guide_capture_preserves_one_pixel_lines_and_odd_edges() {
        for line_y in [0, 1] {
            let frame = image::RgbaImage::from_fn(3, 3, |x, y| {
                image::Rgba([
                    if y == line_y { 200 } else { 0 },
                    if x == 2 { 100 } else { 0 },
                    9,
                    0,
                ])
            });
            let small = average_half(&frame);
            assert_eq!(small.dimensions(), (2, 2));
            assert_eq!(small.get_pixel(0, 0).0, [100, 0, 9]);
            assert_eq!(small.get_pixel(1, 0).0, [100, 100, 9]);
            assert_eq!(small.get_pixel(1, 1).0, [0, 100, 9]);
        }
    }

    #[test]
    fn retains_the_last_game_only_while_its_window_and_identity_are_present() {
        let tracker = TargetTracker::default();
        let observe = |windows: &[(u64, Game, bool)]| {
            let candidates = windows.iter().map(|&(id, game, focused)| {
                Ok(GameTarget {
                    id,
                    game,
                    focused,
                    viewport: Viewport {
                        x: 0,
                        y: 0,
                        width: 2560,
                        height: 1440,
                    },
                })
            });
            tracker.select(candidates).unwrap().map(|t| (t.id, t.game))
        };
        let one = (10, Game::Poe1, false);
        let two = (20, Game::Poe2, false);
        assert_eq!(
            observe(&[two, (10, Game::Poe1, true)]),
            Some((10, Game::Poe1))
        );
        assert_eq!(observe(&[two, one]), Some((10, Game::Poe1)));
        assert_eq!(
            observe(&[two, (10, Game::Poe2, false)]),
            Some((20, Game::Poe2))
        );
        assert_eq!(observe(&[]), None);
        assert_eq!(observe(&[one, two]), Some((10, Game::Poe1)));
    }
}
