//! Windows and macOS use their native desktop window/capture APIs through XCap.
//! A native transparent topmost window never injects into the target process.
#[cfg(any(target_os = "windows", target_os = "macos"))]
use super::{cursor_in_regions, game_title, GameFrame, GameTarget};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use anyhow::{Context, Result};
use image::RgbImage;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use image::{DynamicImage, RgbaImage};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use overexile::overlay::{Rect, Viewport};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::cell::Cell;
#[cfg(target_os = "windows")]
use tao::dpi::{PhysicalPosition, PhysicalSize};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use tao::window::Window;

fn sampled_image(image: RgbImage, sample: u32) -> RgbImage {
    let sample = sample.clamp(1, 4);
    if sample == 1 {
        return image;
    }
    // The Linux decoder (and XRender fast path) sample 0, s, 2*s, …,
    // not the centers of resize bins. Keep this coordinate convention
    // and retain the last sample when a source dimension is odd.
    RgbImage::from_fn(
        image.width().div_ceil(sample),
        image.height().div_ceil(sample),
        |x, y| *image.get_pixel(x * sample, y * sample),
    )
}

#[derive(Clone, Copy, Default)]
struct VisibilityGate {
    requested: bool,
    ready: bool,
}

impl VisibilityGate {
    fn visible(self) -> bool {
        self.requested && self.ready
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub struct Capture;
#[cfg(any(target_os = "windows", target_os = "macos"))]
impl Capture {
    pub fn new() -> Result<Self> {
        Ok(Self)
    }
    pub fn target(&self) -> Result<Option<GameTarget>> {
        let mut fallback = None;
        for window in xcap::Window::all()? {
            if !game_title(&window.title().unwrap_or_default())
                || window.is_minimized().unwrap_or(true)
            {
                continue;
            }
            let (Ok(x), Ok(y), Ok(width), Ok(height), Ok(id)) = (
                window.x(),
                window.y(),
                window.width(),
                window.height(),
                window.id(),
            ) else {
                continue;
            };
            if !(640..=8192).contains(&width) || !(400..=8192).contains(&height) {
                continue;
            }
            let target = GameTarget {
                id: u64::from(id),
                viewport: Viewport {
                    x,
                    y,
                    width,
                    height,
                },
                focused: window.is_focused().unwrap_or(false),
            };
            if target.focused {
                return Ok(Some(target));
            }
            if fallback.is_none() {
                fallback = Some(target);
            }
        }
        Ok(fallback)
    }
    pub fn capture_sampled(&self, target: GameTarget, sample: u32) -> Result<GameFrame> {
        let mut frame = self.capture(target)?;
        frame.image = sampled_image(frame.image, sample);
        Ok(frame)
    }
    pub fn capture(&self, target: GameTarget) -> Result<GameFrame> {
        let window = xcap::Window::all()?
            .into_iter()
            .find(|w| w.id().ok().map(u64::from) == Some(target.id))
            .context("game window closed")?;
        let captured = window.capture_image()?;
        // Convert by buffer rather than assuming XCap's re-exported image version.
        let (w, h) = captured.dimensions();
        let rgba =
            RgbaImage::from_raw(w, h, captured.into_raw()).context("invalid capture buffer")?;
        let image = DynamicImage::ImageRgba8(rgba).to_rgb8();
        Ok(GameFrame { target, image })
    }
}
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub struct NativeSurface {
    visibility: Cell<VisibilityGate>,
}
#[cfg(any(target_os = "windows", target_os = "macos"))]
impl NativeSurface {
    pub fn new(window: &Window) -> Result<Self> {
        window.set_ignore_cursor_events(true)?;
        Ok(Self {
            visibility: Cell::new(VisibilityGate::default()),
        })
    }
    pub fn configure(&self, window: &Window, viewport: Viewport) {
        #[cfg(target_os = "windows")]
        {
            window.set_outer_position(PhysicalPosition::new(viewport.x, viewport.y));
            window.set_inner_size(PhysicalSize::new(viewport.width, viewport.height));
        }
        #[cfg(target_os = "macos")]
        {
            use tao::dpi::{LogicalPosition, LogicalSize};
            // CoreGraphics returns global points, not Retina backing pixels.
            window.set_outer_position(LogicalPosition::new(viewport.x, viewport.y));
            window.set_inner_size(LogicalSize::new(viewport.width, viewport.height));
        }
    }
    pub fn apply_input(&self, window: &Window, regions: &[Rect]) {
        let interactive = self.visibility.get().visible() && cursor_in_regions(window, regions);
        let _ = window.set_ignore_cursor_events(!interactive);
    }
    pub fn set_ready(&self, window: &Window, ready: bool) {
        let mut state = self.visibility.get();
        state.ready = ready;
        self.update_visibility(window, state);
    }
    pub fn focused(&self, window: &Window) -> bool {
        self.visibility.get().visible() && window.is_focused()
    }
    pub fn show(&self, window: &Window, show: bool) {
        let mut state = self.visibility.get();
        state.requested = show;
        self.update_visibility(window, state);
    }
    fn update_visibility(&self, window: &Window, state: VisibilityGate) {
        if self.visibility.replace(state).visible() != state.visible() {
            // Do not reveal a loading/stale site or enable input until
            // both the game visibility gate and current page layout agree.
            // Leave the WebView running so it can load and measure its
            // configured viewport while the native window remains hidden.
            let _ = window.set_ignore_cursor_events(true);
            #[cfg(target_os = "macos")]
            if state.visible() {
                // Tao makes a shown macOS window key by default. Prevent
                // activation during automatic display; restore eligibility
                // afterwards for explicit panel clicks and search focus.
                window.set_focusable(false);
                window.set_visible(true);
                window.set_focusable(true);
                return;
            }
            window.set_visible(state.visible());
        }
    }
}
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub fn screen_locked() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn samples_exact_source_pixels_and_preserves_odd_edges() {
        let image = RgbImage::from_fn(5, 3, |x, y| Rgb([x as u8, y as u8, 42]));
        let half = sampled_image(image.clone(), 2);
        assert_eq!(half.dimensions(), (3, 2));
        assert_eq!(
            half.as_raw(),
            &[0, 0, 42, 2, 0, 42, 4, 0, 42, 0, 2, 42, 2, 2, 42, 4, 2, 42]
        );
        assert_eq!(sampled_image(image.clone(), 1), image);
        assert_eq!(sampled_image(image, 4).as_raw(), &[0, 0, 42, 4, 0, 42]);
    }

    #[test]
    fn visibility_requires_both_request_and_ready() {
        let mut state = VisibilityGate::default();
        assert!(!state.visible());
        state.requested = true;
        assert!(
            !state.visible(),
            "unready requested overlay must remain hidden"
        );
        state.ready = true;
        assert!(state.visible());
        state.ready = false;
        assert!(
            !state.visible(),
            "readiness loss must hide an existing overlay"
        );
        state.requested = false;
        state.ready = true;
        assert!(!state.visible(), "ready page alone must not show overlay");
    }
}
