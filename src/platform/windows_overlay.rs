//! Keep the WebView2 compositor attached to the same native surface as the
//! cursor crosses planner controls or the passive screen is hidden and shown.
use anyhow::{Context, Result};
use overexile::overlay::{Rect, Snapshot};
use tao::{
    event_loop::EventLoopWindowTarget,
    platform::windows::{WindowBuilderExtWindows, WindowExtWindows},
    window::{Window, WindowBuilder},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, SetLastError, HWND},
    UI::WindowsAndMessaging::*,
};

pub(crate) fn build<T: 'static>(
    builder: WindowBuilder,
    target: &EventLoopWindowTarget<T>,
) -> Result<Window> {
    // Tao normally registers its HWND class with CS_OWNDC. Win32 forbids
    // layered windows on that class. Configure a class exclusive to our
    // overlay before creating the window that will actually host WebView2.
    let builder = builder
        .with_window_classname("OverExileWebOverlay")
        // A frameless Tao window with a shadow still draws a top border over the game.
        .with_undecorated_shadow(false)
        .with_no_redirection_bitmap(true);
    let template = builder
        .clone()
        .with_visible(false)
        .with_focused(false)
        .build(target)?;
    let hwnd = template.hwnd() as HWND;
    let style = unsafe { GetClassLongW(hwnd, GCL_STYLE) };
    if style & (CS_OWNDC | CS_CLASSDC) != 0 {
        unsafe {
            SetLastError(0);
            if SetClassLongW(hwnd, GCL_STYLE, (style & !(CS_OWNDC | CS_CLASSDC)) as i32) == 0
                && GetLastError() != 0
            {
                return Err(std::io::Error::last_os_error())
                    .context("configure the overlay window class");
            }
        }
    }
    drop(template);
    let window = builder.build(target)?;
    let hwnd = window.hwnd() as HWND;
    set_flag(hwnd, WS_EX_LAYERED | WS_EX_TRANSPARENT, true)?;
    Ok(window)
}

fn set_flag(hwnd: HWND, flag: u32, enabled: bool) -> Result<()> {
    unsafe {
        let original = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let desired = if enabled {
            original | flag
        } else {
            original & !flag
        };
        if desired != original {
            SetLastError(0);
            if SetWindowLongW(hwnd, GWL_EXSTYLE, desired as i32) == 0 && GetLastError() != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
    }
    Ok(())
}

pub(super) fn ignore_cursor(window: &Window, ignore: bool) -> Result<()> {
    set_flag(window.hwnd() as HWND, WS_EX_TRANSPARENT, ignore)
}

pub(super) fn refresh_input_bounds(window: &Window) -> Result<()> {
    // WebView2 can paint the enlarged client while the layered HWND still hit-tests
    // its original extent. Refresh the layer at full alpha after the game resize.
    // WebView2 supplies per-pixel transparency; apply_input controls click-through.
    if unsafe { SetLayeredWindowAttributes(window.hwnd() as HWND, 0, 255, LWA_ALPHA) } == 0 {
        return Err(std::io::Error::last_os_error())
            .context("refresh Windows overlay input bounds");
    }
    Ok(())
}

pub(crate) fn focusable(window: &Window, focusable: bool) -> Result<()> {
    // Tao's general style setter also replaces the layering, visibility and
    // z-order flags. Only touch activation on this manually positioned host.
    set_flag(window.hwnd() as HWND, WS_EX_NOACTIVATE, !focusable)
}

pub(crate) fn browser_visible(view: &wry::WebView, visible: bool) -> wry::Result<()> {
    if visible {
        view.set_background_color((0, 0, 0, 0))?;
    }
    view.set_visible(visible)
}

/// WebView2 may acknowledge a guide layout while its compositor still holds
/// the full planner frame. Clip the HWND before revealing either guide.
#[derive(Default)]
pub(crate) struct GuideClip {
    viewport: Option<([f64; 2], f64)>,
    panels: Vec<Rect>,
    frame: Option<Rect>,
    cutouts: Vec<Rect>,
}

impl GuideClip {
    pub(crate) fn apply(
        &mut self,
        window: &Window,
        guide: Option<&Snapshot>,
        cutouts: &[Rect],
    ) -> Result<()> {
        use windows_sys::Win32::Graphics::Gdi::{
            CombineRgn, CreateRectRgn, DeleteObject, SetRectRgn, SetWindowRgn, RGN_DIFF, RGN_ERROR,
            RGN_OR,
        };

        let hwnd = window.hwnd() as HWND;
        let Some(guide) = guide else {
            if self.viewport.is_some() {
                anyhow::ensure!(
                    unsafe { SetWindowRgn(hwnd, std::ptr::null_mut(), 1) } != 0,
                    "restore the Windows planner window region"
                );
                self.viewport = None;
            }
            return Ok(());
        };
        let [w, h] = guide.viewport.context("missing guide viewport")?;
        let scale = window.scale_factor();
        let panels = guide.visual_rects();
        if self.viewport == Some(([w, h], scale))
            && self.panels == panels
            && self.frame == guide.guide_frame
            && self.cutouts == cutouts
        {
            return Ok(());
        }
        let mut pieces = panels
            .iter()
            .copied()
            .chain(guide.guide_frame)
            .map(|r| (r, RGN_OR))
            .chain(cutouts.iter().copied().map(|r| (r, RGN_DIFF)))
            .filter_map(|(r, op)| r.clipped(w, h).map(|r| (r, op)));
        unsafe {
            let mask = CreateRectRgn(0, 0, 0, 0);
            anyhow::ensure!(!mask.is_null(), "create the Windows guide region");
            let piece = CreateRectRgn(0, 0, 0, 0);
            let valid = !piece.is_null()
                && pieces.all(|(r, op)| {
                    SetRectRgn(
                        piece,
                        (r.x * scale).floor() as i32,
                        (r.y * scale).floor() as i32,
                        ((r.x + r.width) * scale).ceil() as i32,
                        ((r.y + r.height) * scale).ceil() as i32,
                    ) != 0
                        && CombineRgn(mask, mask, piece, op) != RGN_ERROR
                });
            if !piece.is_null() {
                DeleteObject(piece);
            }
            // On success, Windows owns the region until it is replaced.
            if !valid || SetWindowRgn(hwnd, mask, 1) == 0 {
                DeleteObject(mask);
                anyhow::bail!("apply the Windows guide window region");
            }
        }
        self.viewport = Some(([w, h], scale));
        self.panels.clear();
        self.panels.extend_from_slice(panels);
        self.frame = guide.guide_frame;
        self.cutouts.clear();
        self.cutouts.extend_from_slice(cutouts);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{logical_size, GameTarget, NativeSurface};
    use overexile::{
        game::Game,
        overlay::{GuideKind, Mode, Rect, Snapshot, Viewport},
    };
    use std::{
        cell::{Cell, RefCell},
        ptr,
        rc::Rc,
        time::{Duration, Instant},
    };
    use tao::{
        dpi::{PhysicalPosition, PhysicalSize},
        event_loop::{EventLoop, EventLoopBuilder},
        platform::windows::EventLoopBuilderExtWindows,
    };
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{
            GetDC, GetPixel, RedrawWindow, ReleaseDC, RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW,
        },
        UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        },
    };
    use wry::{WebContext, WebViewBuilder};

    fn event_loop() -> EventLoop<()> {
        EventLoopBuilder::new().with_any_thread(true).build()
    }

    #[test]
    fn pointer_and_keyboard_transitions_preserve_the_windows_compositor() {
        let events = event_loop();
        let window = build(
            WindowBuilder::new()
                .with_decorations(false)
                .with_visible(false)
                .with_focused(false)
                .with_transparent(true)
                .with_focusable(false),
            &events,
        )
        .unwrap();
        let hwnd = window.hwnd() as HWND;
        assert!(
            !window.has_undecorated_shadow(),
            "the overlay must have no native frame shadow"
        );
        let style = || unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 };
        assert_eq!(
            unsafe { GetClassLongW(hwnd, GCL_STYLE) } & (CS_CLASSDC | CS_OWNDC),
            0
        );
        let fixed = style() & !(WS_EX_TRANSPARENT | WS_EX_NOACTIVATE);
        assert_ne!(fixed & WS_EX_LAYERED, 0);
        for ignore in [true, false, true, false] {
            ignore_cursor(&window, ignore).unwrap();
            focusable(&window, !ignore).unwrap();
            assert_eq!(style() & WS_EX_TRANSPARENT != 0, ignore);
            assert_eq!(style() & WS_EX_NOACTIVATE != 0, ignore);
            assert_eq!(style() & !(WS_EX_TRANSPARENT | WS_EX_NOACTIVATE), fixed);
            assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
        }
    }

    fn wait_for(mut condition: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if condition() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    #[track_caller]
    fn until(label: &str, condition: impl FnMut() -> bool) {
        assert!(wait_for(condition), "{label}");
    }

    #[test]
    fn guide_reveal_excludes_the_previous_full_planner_frame() {
        use windows_sys::Win32::Graphics::Gdi::{
            CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion,
        };

        let events = event_loop();
        let window = build(
            WindowBuilder::new()
                .with_decorations(false)
                .with_visible(false)
                .with_inner_size(tao::dpi::LogicalSize::new(640, 360)),
            &events,
        )
        .unwrap();
        let hwnd = window.hwnd() as HWND;
        let scale = window.scale_factor();
        let covered = |points: &[(i32, i32)]| {
            let mask = unsafe { CreateRectRgn(0, 0, 0, 0) };
            assert!(!mask.is_null());
            let shaped = unsafe { GetWindowRgn(hwnd, mask) };
            // Windows may supply its own frame region after the custom clip is
            // removed. Compare coverage of client pixels in either case.
            let values: Vec<_> = points
                .iter()
                .map(|&(x, y)| {
                    shaped == 0
                        || unsafe {
                            PtInRegion(
                                mask,
                                (f64::from(x) * scale) as i32,
                                (f64::from(y) * scale) as i32,
                            ) != 0
                        }
                })
                .collect();
            unsafe { DeleteObject(mask) };
            values
        };
        let tree_points = [(16, 16), (624, 16), (320, 180), (16, 344), (624, 344)];
        assert_eq!(covered(&tree_points), [true; 5]);
        let mut clip = GuideClip::default();
        for (kind, x) in [("inventory", 400), ("skills", 100), ("inventory", 400)] {
            let launcher = Rect::from([f64::from(x), 200., 80., 24.]);
            let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
                "mode":"guide", "tree":false, "game_panel":kind, "viewport":[640,360],
                "rects":[launcher], "guide_frame":{"x":200,"y":180,"width":90,"height":80}
            }))
            .unwrap();
            clip.apply(
                &window,
                Some(&snapshot),
                &[Rect::from([228., 207., 22., 20.])],
            )
            .unwrap();
            // Before reveal, Windows must already exclude stale WebView2 pixels
            // outside the new launcher, regardless of when Chromium paints.
            let other_x = if x == 400 { 110 } else { 410 };
            assert_eq!(
                covered(&[
                    (x + 10, 210),
                    (300, 100),
                    (other_x, 210),
                    (215, 215),
                    (240, 215)
                ]),
                [true, false, false, true, false],
                "{kind} must clip the retained full-page surface before reveal"
            );
        }
        clip.apply(&window, None, &[]).unwrap();
        assert_eq!(
            covered(&tree_points),
            [true; 5],
            "the tree must regain the full window"
        );
    }

    fn pixel(x: i32, y: i32) -> u32 {
        unsafe {
            let dc = GetDC(ptr::null_mut());
            let color = GetPixel(dc, x, y);
            ReleaseDC(ptr::null_mut(), dc);
            color
        }
    }

    fn pixels_match(samples: &[(i32, i32, u32)]) -> bool {
        samples.iter().all(|&(x, y, color)| pixel(x, y) == color)
    }

    #[track_caller]
    fn until_pixels(label: &str, samples: &[(i32, i32, u32)]) {
        if wait_for(|| pixels_match(samples)) {
            return;
        }
        for &(x, y, expected) in samples {
            let owner = unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) };
            eprintln!(
                "screen ({x}, {y}) expected {expected:#08x}, saw {:#08x}, root HWND {owner:p}",
                pixel(x, y)
            );
        }
        panic!("{label}");
    }

    fn click_webview_button(
        native: &NativeSurface,
        window: &Window,
        point: POINT,
        regions: &[Rect],
        name: &str,
        clicked: &RefCell<String>,
    ) {
        assert_ne!(unsafe { SetCursorPos(point.x, point.y) }, 0);
        native.apply_input(window, regions);
        until(name, || unsafe {
            GetAncestor(WindowFromPoint(point), GA_ROOT) == window.hwnd() as HWND
        });
        clicked.borrow_mut().clear();
        let mut inputs = [INPUT::default(); 2];
        for (input, flags) in inputs
            .iter_mut()
            .zip([MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP])
        {
            input.r#type = INPUT_MOUSE;
            input.Anonymous.mi.dwFlags = flags;
        }
        assert_eq!(
            unsafe { SendInput(2, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) },
            2
        );
        until(name, || clicked.borrow().as_str() == name);
    }

    #[test]
    fn windows_tree_reopen_keeps_game_pixels_and_planner_controls_visible() {
        // The pixel test presents windows. Only run it on a hosted test desktop
        // or a Windows seat explicitly set aside for this test.
        let hosted = std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
            && std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true");
        if !hosted && std::env::var("OVEREXILE_TEST_WINDOWS_DESKTOP").as_deref() != Ok("1") {
            eprintln!("Set OVEREXILE_TEST_WINDOWS_DESKTOP=1 on an isolated WebView2 desktop for the pixel test.");
            return;
        }
        let events = event_loop();
        let game = WindowBuilder::new()
            .with_decorations(false)
            .with_visible(false)
            .with_inner_size(PhysicalSize::new(512, 362))
            .with_title("Game fixture")
            .with_undecorated_shadow(false)
            .with_background_color((35, 112, 163, 255))
            .build(&events)
            .unwrap();
        let game_hwnd = game.hwnd() as HWND;
        unsafe {
            assert_ne!(
                SetWindowPos(
                    game_hwnd,
                    HWND_TOP,
                    45,
                    50,
                    0,
                    0,
                    SWP_NOSIZE | SWP_SHOWWINDOW
                ),
                0,
                "show the mock game: {}",
                std::io::Error::last_os_error()
            );
            assert_ne!(
                RedrawWindow(
                    game_hwnd,
                    ptr::null(),
                    ptr::null_mut(),
                    RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW
                ),
                0,
                "paint the mock game: {}",
                std::io::Error::last_os_error()
            );
        }
        // Windows controls the actual client origin and can draw its own window
        // border. Put the overlay's entire first row over known game pixels.
        let origin = game.inner_position().unwrap();
        let size = game.inner_size();
        const INSET: u32 = 16;
        let viewport = Viewport {
            x: origin.x + INSET as i32,
            y: origin.y + INSET as i32,
            width: size.width - 2 * INSET,
            height: size.height - 2 * INSET,
        };
        let x = viewport.x + (viewport.width / 2) as i32;
        let y = viewport.y + (viewport.height / 3) as i32;
        let tip_x = viewport.x + (viewport.width / 5) as i32;
        let background = 0x00a37023;
        let tree_pixels = |toolbar| {
            [
                (viewport.x + 24, viewport.y, toolbar),
                (x, viewport.y, toolbar),
                (viewport.x + viewport.width as i32 - 24, viewport.y, toolbar),
                (x, viewport.y + 15, toolbar),
                (x, y, background),
            ]
        };
        eprintln!("Game fixture HWND {game_hwnd:p}, overlay viewport {viewport:?}");
        until_pixels(
            "game fixture is present on the Windows desktop",
            &tree_pixels(background),
        );
        let overlay = build(
            WindowBuilder::new()
                .with_title("Overlay fixture")
                .with_decorations(false)
                .with_focused(false)
                .with_position(PhysicalPosition::new(viewport.x, viewport.y))
                .with_inner_size(PhysicalSize::new(viewport.width / 2, viewport.height / 2))
                .with_transparent(true)
                .with_visible(false),
            &events,
        )
        .unwrap();
        let hwnd = overlay.hwnd() as HWND;
        let native = NativeSurface::new(&overlay).unwrap();
        let target = GameTarget {
            id: game_hwnd as usize as u64,
            game: Game::Poe2,
            viewport,
            focused: true,
        };
        native.follow_game(&overlay, Some(&target));
        let profile = tempfile::tempdir().unwrap();
        let mut context = WebContext::new(Some(profile.path().to_owned()));
        let loaded = Rc::new(Cell::new(false));
        let flag = loaded.clone();
        let clicked = Rc::new(RefCell::new(String::new()));
        let received = clicked.clone();
        let layout = Rc::new(RefCell::new(String::new()));
        let reported = layout.clone();
        let snapshot = Rc::new(RefCell::new(None::<Snapshot>));
        let reported_popup = snapshot.clone();
        // WebView2 serves this offline fixture from an isolated custom-protocol origin.
        let bridge = include_str!("../../assets/bridge.js").replacen(
            "https://app.solvedexile.com",
            "http://oepopup.localhost",
            1,
        );
        let view=WebViewBuilder::new_with_web_context(&mut context)
            .with_transparent(true).with_background_color((0,0,0,0)).with_focused(false)
            .with_initialization_script(&bridge)
            .with_custom_protocol("oepopup".into(), |_, _| {
                wry::http::Response::builder().header("Content-Type", "text/html; charset=utf-8")
                    .body(include_bytes!("../../tests/fixtures/windows-popup.html").as_slice().into()).unwrap()
            })
            .with_html(r#"<style>html,body{background:transparent;margin:0}header{height:14vh;background:#37b44d}aside{position:absolute;left:15%;top:23%;width:17%;height:18%;background:#f04040}button{position:fixed;width:9%;height:8%;padding:0;transform:translate(-50%,-50%)}</style><header id="bar"></header><aside id="tip" hidden></aside>
              <button style="left:95%;top:5%">Close</button><button style="left:95%;top:95%">Allow</button>
              <button style="left:50%;top:95%">Supporter</button><button style="left:5%;top:95%">Discord</button>
              <script>
              window.reportViewport=()=>window.ipc.postMessage("viewport:"+[innerWidth,innerHeight].join("x"));
              window.addEventListener("resize",reportViewport);
              document.onclick=e=>{if(e.isTrusted && e.target.matches('button')) window.ipc.postMessage(e.target.textContent)}</script>"#)
            .with_ipc_handler(move |request| {
                if let Some(viewport) = request.body().strip_prefix("viewport:") {
                    *reported.borrow_mut() = viewport.to_owned();
                } else if request.body().starts_with('{') {
                    if let Ok(message) = serde_json::from_str::<Snapshot>(request.body()) {
                        *reported_popup.borrow_mut() = Some(message);
                    }
                } else {
                    *received.borrow_mut() = request.body().clone();
                }
            })
            .with_on_page_load_handler(move|event,_|{if matches!(event,wry::PageLoadEvent::Finished){flag.set(true)}})
            .build(&overlay).unwrap();
        until("fixture page loaded", || loaded.get());
        browser_visible(&view, true).unwrap();
        native.configure(&overlay, viewport);
        let (width, height) = crate::platform::logical_viewport(&overlay, viewport);
        let expected = format!("{}x{}", width.round(), height.round());
        view.evaluate_script("reportViewport()").unwrap();
        until(
            "WebView2 measures the game viewport before the first gesture",
            || *layout.borrow() == expected,
        );
        assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
        for attempt in 0..3 {
            browser_visible(&view, true).unwrap();
            native.show(&overlay, true);
            native.set_ready(&overlay, true);
            until_pixels(
                "the passive toolbar paints from its first row and the game stays visible",
                &tree_pixels(0x004db437),
            );
            let point = POINT { x, y };
            ignore_cursor(&overlay, true).unwrap();
            until(
                "game receives passive hover",
                || unsafe { WindowFromPoint(point) } == game_hwnd,
            );
            ignore_cursor(&overlay, false).unwrap();
            until(
                "planner accepts interactive selection",
                || unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) } == hwnd,
            );
            view.evaluate_script("document.getElementById('tip').hidden=false")
                .unwrap();
            until_pixels(
                "hover card displays while the open tree stays transparent",
                &[(tip_x, y, 0x004040f0), (x, y, background)],
            );
            view.evaluate_script("document.getElementById('tip').hidden=true")
                .unwrap();
            until_pixels(
                "moving off the passive reveals the game",
                &[(tip_x, y, background)],
            );
            // Real Windows input at the far edges after growing from half size. Exercise the
            // same conditional click-through as the app on this isolated test desktop.
            let (width, height) = logical_size(&overlay);
            for (name, fx, fy) in [
                ("Close", 0.95, 0.05),
                ("Allow", 0.95, 0.95),
                ("Supporter", 0.5, 0.95),
                ("Discord", 0.05, 0.95),
            ] {
                let point = POINT {
                    x: viewport.x + (f64::from(viewport.width) * fx) as i32,
                    y: viewport.y + (f64::from(viewport.height) * fy) as i32,
                };
                let region = Rect::from([
                    width * (fx - 0.045),
                    height * (fy - 0.04),
                    width * 0.09,
                    height * 0.08,
                ]);
                click_webview_button(&native, &overlay, point, &[region], name, &clicked);
            }
            native.set_ready(&overlay, false);
            native.show(&overlay, false);
            until_pixels(
                "closing the tree reveals the game",
                &tree_pixels(background),
            );
            eprintln!("Verified Windows passive hide/show cycle {}", attempt + 1);
        }

        view.load_url("http://oepopup.localhost/poe2").unwrap();
        native.show(&overlay, true);
        native.set_ready(&overlay, true);
        let (width, height) = logical_size(&overlay);
        let at = |fx: f64| POINT {
            x: viewport.x + (f64::from(viewport.width) * fx) as i32,
            y: viewport.y + (f64::from(viewport.height) * 0.89) as i32,
        };
        for (name, fx) in [("Convert", 0.4), ("Dismiss", 0.6)] {
            let owns_button = |s: &Snapshot| {
                s.rects
                    .iter()
                    .any(|r| r.contains(width * fx, height * 0.89))
            };
            until("bridge publishes the visible notification", || {
                snapshot
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| s.tree && s.mode == Mode::Game && owns_button(s))
            });
            let regions = snapshot.borrow().as_ref().unwrap().regions(width, height);
            let gap = at(0.2);
            assert_ne!(unsafe { SetCursorPos(gap.x, gap.y) }, 0);
            native.apply_input(&overlay, &regions);
            until(
                "empty part of the notification shelf reaches PoE",
                || unsafe { WindowFromPoint(gap) == game_hwnd },
            );
            click_webview_button(&native, &overlay, at(fx), &regions, name, &clicked);
            until("dismissed notification releases native input", || {
                snapshot
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| s.mode == Mode::Game && !owns_button(s))
            });
            if name == "Convert" {
                view.evaluate_script("showNotice()").unwrap();
            }
        }
        let mut clip = GuideClip::default();
        for (kind, panel, edge) in [
            (GuideKind::Inventory, "inventory", 0.7),
            (GuideKind::Skills, "skills", 0.3),
            (GuideKind::Inventory, "inventory", 0.7),
        ] {
            native.set_ready(&overlay, false);
            native.show(&overlay, false);
            until_pixels(
                "game is visible before opening the panel",
                &tree_pixels(background),
            );
            // Hold an opaque browser backing through the reveal so a fast CI
            // compositor cannot mask a one-frame flash outside the launcher.
            view.set_background_color((187, 42, 29, 255)).unwrap();
            view.evaluate_script(&format!("window.__overexile.setGamePanel({{kind:'{panel}',anchor:[{edge},0.8],edge:{edge}}})")).unwrap();
            until("bridge measures the requested launcher", || {
                snapshot.borrow().as_ref().is_some_and(|s| {
                    s.mode == Mode::Guide && s.game_panel == Some(kind) && !s.rects.is_empty()
                })
            });
            let current = snapshot.borrow();
            let guide = current.as_ref().unwrap();
            clip.apply(&overlay, Some(guide), &[]).unwrap();
            let launcher = guide.rects[0];
            let scale = overlay.scale_factor();
            let inside_x = viewport.x + ((launcher.x + launcher.width / 2.) * scale) as i32;
            let inside_y = viewport.y + ((launcher.y + launcher.height / 2.) * scale) as i32;
            drop(current);
            native.show(&overlay, true);
            native.set_ready(&overlay, true);
            until("only the guide launcher appears over the game", || {
                assert!(
                    pixels_match(&tree_pixels(background)),
                    "the full planner flashed while revealing {panel}"
                );
                pixel(inside_x, inside_y) != background
            });
        }
        native.set_ready(&overlay, false);
        view.evaluate_script("window.__overexile.setGamePanel(null);window.__overexile.setMode('planner');document.body.style.setProperty('background','#bb2a1d','important')").unwrap();
        until("bridge returns to the full planner", || {
            snapshot
                .borrow()
                .as_ref()
                .is_some_and(|s| s.mode == Mode::Planner && s.game_panel.is_none())
        });
        clip.apply(&overlay, None, &[]).unwrap();
        native.set_ready(&overlay, true);
        until(
            "the planner paints on both sides after closing the guide",
            || {
                [24, viewport.width / 2, viewport.width - 24]
                    .into_iter()
                    .all(|dx| pixel(viewport.x + dx as i32, y) == 0x001d2abb)
            },
        );
    }
}
