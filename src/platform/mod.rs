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
