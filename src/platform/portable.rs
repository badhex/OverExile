//! Windows and macOS use their native desktop window/capture APIs through XCap.
//! Position the transparent overlay relative to the captured game window.
#[cfg(any(target_os = "windows", target_os = "macos"))]
use super::{cursor_in_regions, Game, GameFrame, GameTarget, ReleaseActivity, TargetTracker};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use anyhow::{Context, Result};
use image::{DynamicImage, Rgb, RgbImage, RgbaImage};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use overexile::overlay::{Rect, Viewport};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::cell::Cell;
#[cfg(target_os = "windows")]
use tao::dpi::{PhysicalPosition, PhysicalSize};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use tao::window::Window;

#[cfg(target_os = "macos")]
#[path = "release_macos.rs"]
mod release;
#[cfg(target_os = "windows")]
#[path = "release_windows.rs"]
mod release;
#[cfg(target_os = "windows")]
#[path = "windows_overlay.rs"]
pub(crate) mod windows_overlay;

#[cfg(any(target_os = "windows", target_os = "macos"))]
#[derive(Clone, Copy, Default)]
struct GameInput {
    activity: ReleaseActivity,
    pan_view: Option<Viewport>,
    buttons: u32,
    keys: [u64; 4],
    mouse_down_at: [f64; 2],
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl GameInput {
    fn watch_pan_corners(&mut self, view: Option<Viewport>) {
        if self.pan_view != view {
            self.pan_view = view;
            self.activity.entered_pan_corner = false;
            self.activity.in_pan_corner = false;
            self.activity.corner_blocks_refresh = false;
        }
    }

    fn key(&mut self, code: u32, down: bool) -> bool {
        let Some(word) = self.keys.get_mut((code / 64) as usize) else {
            return false;
        };
        let mask = 1u64 << (code % 64);
        let first_down = down && *word & mask == 0;
        if down {
            *word |= mask;
        } else {
            if *word & mask != 0 {
                self.activity.record_release();
                self.activity.key_released = true;
            }
            *word &= !mask;
        }
        first_down
    }

    fn press(&mut self, buttons: u32, point: [f64; 2]) {
        self.buttons |= buttons;
        self.mouse_down_at = point;
    }

    fn moved(&mut self, point: [f64; 2], relative_motion: bool) {
        if self.buttons != 0
            && !self.activity.dragging
            && (relative_motion || point != self.mouse_down_at)
        {
            self.activity.drag_started = true;
            self.activity.dragging = true;
        }
    }

    fn clear_buttons(&mut self, buttons: u32) {
        self.buttons &= !buttons;
        if self.buttons == 0 {
            self.activity.dragging = false;
        }
    }

    fn release_buttons(&mut self, buttons: u32, targets_game: bool) {
        let owned = self.buttons & buttons != 0;
        let was_dragging = self.activity.dragging;
        self.clear_buttons(buttons);
        // The game keeps ownership of a drag until the last held button is up,
        // even if that up lands beyond its window.
        if owned && (targets_game || (was_dragging && !self.activity.dragging)) {
            self.activity.record_release();
        }
    }

    fn take_activity(&mut self) -> ReleaseActivity {
        let current = std::mem::take(&mut self.activity);
        self.activity.dragging = current.dragging;
        self.activity.in_pan_corner = current.in_pan_corner;
        current
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub struct ReleaseInput {
    armed: Option<(u64, super::tree_shortcut::Bindings, release::Monitor)>,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl ReleaseInput {
    pub fn new() -> Result<Self> {
        Ok(Self { armed: None })
    }

    pub fn poll(
        &mut self,
        game_window: Option<u64>,
        binding: super::tree_shortcut::Bindings,
        pan_view: Option<Viewport>,
    ) -> Result<ReleaseActivity> {
        if self.armed.as_ref().map(|(id, b, _)| (*id, *b)) != game_window.map(|id| (id, binding)) {
            self.armed = None;
            if let Some(id) = game_window {
                self.armed = Some((id, binding, release::Monitor::new(id, binding)?));
            }
        }
        match &self.armed {
            Some((_, _, monitor)) => monitor.take_activity(pan_view),
            None => Ok(ReleaseActivity::default()),
        }
    }
}

fn sampled_image(image: RgbaImage, sample: u32) -> RgbImage {
    let sample = sample.clamp(1, 4);
    if sample == 1 {
        return DynamicImage::ImageRgba8(image).into_rgb8();
    }
    // The Linux decoder (and XRender fast path) sample 0, s, 2*s, …,
    // not the centers of resize bins. Keep this coordinate convention
    // and retain the last sample when a source dimension is odd.
    RgbImage::from_fn(
        image.width().div_ceil(sample),
        image.height().div_ceil(sample),
        |x, y| {
            let [r, g, b, _] = image.get_pixel(x * sample, y * sample).0;
            Rgb([r, g, b])
        },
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
pub struct Capture {
    pub(super) tracker: TargetTracker,
}
#[cfg(any(target_os = "windows", target_os = "macos"))]
impl Capture {
    pub fn new() -> Result<Self> {
        Ok(Self {
            tracker: TargetTracker::default(),
        })
    }
    pub fn target(&self) -> Result<Option<GameTarget>> {
        let candidates = xcap::Window::all()?.into_iter().filter_map(|window| {
            let game = Game::from_window_title(&window.title().ok()?)?;
            if window.is_minimized().ok()? {
                return None;
            }
            let width = window.width().ok()?;
            let height = window.height().ok()?;
            if !(640..=8192).contains(&width) || !(400..=8192).contains(&height) {
                return None;
            }
            Some(Ok(GameTarget {
                id: u64::from(window.id().ok()?),
                game,
                viewport: Viewport {
                    x: window.x().ok()?,
                    y: window.y().ok()?,
                    width,
                    height,
                },
                focused: window.is_focused().unwrap_or(false),
            }))
        });
        self.tracker.select(candidates)
    }
    pub fn pointer_in_game(&self, target: &GameTarget) -> Option<[f64; 2]> {
        #[cfg(target_os = "windows")]
        let (x, y) = {
            use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
            let mut point = POINT::default();
            // Read the screen cursor in the same coordinates as the captured window.
            if unsafe { GetCursorPos(&mut point) } == 0 {
                return None;
            }
            (f64::from(point.x), f64::from(point.y))
        };
        #[cfg(target_os = "macos")]
        let (x, y) = {
            use core_graphics::{
                event::CGEvent,
                event_source::{CGEventSource, CGEventSourceStateID},
            };
            let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
            let point = CGEvent::new(source).ok()?.location();
            (point.x, point.y)
        };
        let view = target.viewport;
        Some([
            (x - f64::from(view.x)) / f64::from(view.width),
            (y - f64::from(view.y)) / f64::from(view.height),
        ])
    }

    pub fn capture(&self, target: GameTarget) -> Result<GameFrame> {
        self.capture_sampled(target, 1, false)
    }
    pub fn capture_sampled(
        &self,
        target: GameTarget,
        sample: u32,
        average: bool,
    ) -> Result<GameFrame> {
        let window = xcap::Window::all()?
            .into_iter()
            .find(|w| w.id().ok().map(u64::from) == Some(target.id))
            .context("game window closed")?;
        let captured = window.capture_image()?;
        // Convert by buffer rather than assuming XCap's re-exported image version.
        let (w, h) = captured.dimensions();
        let rgba =
            RgbaImage::from_raw(w, h, captured.into_raw()).context("invalid capture buffer")?;
        let image = if average && sample == 2 {
            super::average_half(&rgba)
        } else {
            sampled_image(rgba, sample)
        };
        Ok(GameFrame { target, image })
    }
}
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub struct NativeSurface {
    visibility: Cell<VisibilityGate>,
    game: Cell<Option<u64>>,
    #[cfg(target_os = "macos")]
    game_focused: Cell<bool>,
}
#[cfg(any(target_os = "windows", target_os = "macos"))]
impl NativeSurface {
    pub fn new(window: &Window) -> Result<Self> {
        let surface = Self {
            visibility: Cell::new(VisibilityGate::default()),
            game: Cell::new(None),
            #[cfg(target_os = "macos")]
            game_focused: Cell::new(false),
        };
        surface.ignore_cursor(window, true)?;
        Ok(surface)
    }

    #[cfg(target_os = "windows")]
    fn ignore_cursor(&self, window: &Window, ignore: bool) -> Result<()> {
        windows_overlay::ignore_cursor(window, ignore)
    }

    #[cfg(target_os = "macos")]
    fn ignore_cursor(&self, window: &Window, ignore: bool) -> Result<()> {
        Ok(window.set_ignore_cursor_events(ignore)?)
    }
    pub fn follow_game(&self, window: &Window, target: Option<&GameTarget>) {
        let game = target.map(|target| target.id);
        #[cfg(target_os = "macos")]
        let reorder = {
            let focused = target.is_some_and(|t| t.focused);
            let was_focused = self.game_focused.replace(focused);
            self.game.get() != game || (focused && !was_focused)
        };
        #[cfg(target_os = "windows")]
        let reorder = true;
        self.game.set(game);
        if self.visibility.get().visible() && reorder {
            self.place_above_game(window);
        }
    }

    #[cfg(target_os = "windows")]
    fn place_above_game(&self, window: &Window) {
        use tao::platform::windows::WindowExtWindows;
        use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

        let Some(game) = self.game.get() else { return };
        let game = game as usize as HWND;
        let overlay = window.hwnd() as HWND;
        // XCap's game ID is the native HWND. Change only our own window's
        // Z order and keep it in the ordinary (non-topmost) window band.
        unsafe {
            if IsWindow(game) == 0 {
                return;
            }
            let previous = GetWindow(game, GW_HWNDPREV);
            if previous == overlay && IsWindowVisible(overlay) != 0 {
                return;
            }
            let keep_order = previous == overlay;
            let after = if keep_order
                || previous.is_null()
                || GetWindowLongW(previous, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
            {
                HWND_TOP
            } else {
                previous
            };
            let mut flags =
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
            if keep_order {
                flags |= SWP_NOZORDER;
            }
            SetWindowPos(overlay, after, 0, 0, 0, 0, flags);
        }
    }

    #[cfg(target_os = "macos")]
    fn place_above_game(&self, window: &Window) {
        use objc2_app_kit::NSWindow;
        use tao::platform::macos::WindowExtMacOS;
        if self.game_focused.get() {
            // Reveal at the normal window level while the game is frontmost.
            // This AppKit call preserves the active game and keyboard focus.
            let overlay = unsafe { &*window.ns_window().cast::<NSWindow>() };
            overlay.orderFrontRegardless();
        }
    }
    pub fn configure(&self, window: &Window, viewport: Viewport) {
        #[cfg(target_os = "windows")]
        {
            window.set_outer_position(PhysicalPosition::new(viewport.x, viewport.y));
            window.set_inner_size(PhysicalSize::new(viewport.width, viewport.height));
            if let Err(error) = windows_overlay::refresh_input_bounds(window) {
                eprintln!("{error:#}");
            }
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
        let _ = self.ignore_cursor(window, !interactive);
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
            let _ = self.ignore_cursor(window, true);
            if state.visible() {
                self.place_above_game(window);
            } else {
                #[cfg(target_os = "windows")]
                {
                    use tao::platform::windows::WindowExtWindows;
                    use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
                    unsafe {
                        SetWindowPos(
                            window.hwnd() as HWND,
                            HWND_TOP,
                            0,
                            0,
                            0,
                            0,
                            SWP_HIDEWINDOW
                                | SWP_NOMOVE
                                | SWP_NOSIZE
                                | SWP_NOACTIVATE
                                | SWP_NOZORDER,
                        );
                    }
                }
                #[cfg(target_os = "macos")]
                {
                    use objc2_app_kit::NSWindow;
                    use tao::platform::macos::WindowExtMacOS;
                    unsafe { &*window.ns_window().cast::<NSWindow>() }.orderOut(None);
                }
            }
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
    use image::Rgba;

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn drag_requires_owned_motion_and_last_button_up_ends_it() {
        let mut input = GameInput::default();
        input.key(38, false);
        input.release_buttons(1, true);
        assert!(!input.take_activity().released);
        input.key(38, true);
        input.key(38, true);
        input.key(38, false);
        let key = input.take_activity();
        assert!(key.released && key.key_released);
        input.key(38, false);
        assert_eq!(input.take_activity(), ReleaseActivity::default());
        let at = [10., 20.];
        input.moved(at, true);
        assert!(!input.take_activity().drag_started);
        input.press(1, at);
        input.moved(at, false);
        assert!(!input.take_activity().dragging);
        input.moved([11., 20.], false);
        let started = input.take_activity();
        assert!(started.drag_started && started.dragging);
        assert!(!input.take_activity().drag_started);
        input.press(2, [11., 20.]);
        input.release_buttons(4, false);
        assert!(input.take_activity().dragging);
        input.release_buttons(1, false);
        let partial = input.take_activity();
        assert!(partial.dragging && !partial.released);
        input.release_buttons(2, false);
        let last = input.take_activity();
        assert!(!last.dragging && last.released && !last.key_released);
        input.release_buttons(2, false);
        assert!(!input.take_activity().released);

        input.press(1, at);
        input.moved(at, true);
        input.release_buttons(1, false);
        let completed = input.take_activity();
        assert!(completed.drag_started && !completed.dragging && completed.released);
        assert!(!input.take_activity().drag_started);
    }

    #[test]
    fn samples_exact_source_pixels_and_preserves_odd_edges() {
        let image = RgbaImage::from_fn(5, 3, |x, y| Rgba([x as u8, y as u8, 42, (x * y) as u8]));
        let half = sampled_image(image.clone(), 2);
        assert_eq!(half.dimensions(), (3, 2));
        assert_eq!(
            half.as_raw(),
            &[0, 0, 42, 2, 0, 42, 4, 0, 42, 0, 2, 42, 2, 2, 42, 4, 2, 42]
        );
        let full = DynamicImage::ImageRgba8(image.clone()).into_rgb8();
        assert_eq!(sampled_image(image.clone(), 1), full);
        assert_eq!(sampled_image(image.clone(), 0), full);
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
