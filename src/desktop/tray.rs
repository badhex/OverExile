//! Native tray controls. The desktop controller is the sole owner of the
//! application's lifecycle and update decisions; this module only emits actions.
use anyhow::{Context, Result};
use overexile::locale::Locale;
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem},
    Icon, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Resume,
    Pause,
    ResetOpacity,
    CheckUpdates,
    ToggleAutoUpdate,
    InstallUpdate,
    OpenReleases,
    Quit,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayState {
    pub locale: Locale,
    pub paused: bool,
    pub overlay_status: String,
    pub update_status: String,
    pub auto_update: bool,
    pub auto_supported: bool,
    pub can_check: bool,
    pub can_install: bool,
    /// A verified update is staged, even if a restart is temporarily blocked.
    pub update_ready: bool,
}

/// Owned and polled by the controller thread. On Linux the KSNI backend
/// exports the menu over D-Bus without requiring a GTK event loop.
pub struct Tray {
    icon: TrayIcon,
    menu: TrayMenu,
    #[cfg(target_os = "macos")]
    main_menu: ApplicationMenu,
}

impl Tray {
    pub fn new() -> Result<Self> {
        let menu = TrayMenu::new()?;
        let icon = native_icon(false)?;
        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu.menu.clone()))
            .with_tooltip("OverExile");
        // The SNI title identifies the icon in the notification-area menu.
        #[cfg(target_os = "linux")]
        let builder = builder.with_title("OverExile");
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);
        let icon = builder.build().context("creating the native tray")?;
        #[cfg(target_os = "macos")]
        let main_menu = {
            use tray_icon::menu::accelerator::{Accelerator, Code, Modifiers};
            // Share the native Quit action with the tray so Command+Q
            // follows the normal controller shutdown path.
            menu.quit
                .set_accelerator(Some(Accelerator::new(Modifiers::META, Code::KeyQ)))?;
            let main = ApplicationMenu::new(&menu.quit)?;
            main.menu.init_for_nsapp();
            main
        };
        Ok(Self {
            icon,
            menu,
            #[cfg(target_os = "macos")]
            main_menu,
        })
    }

    pub fn refresh(&mut self, state: &TrayState) {
        let language_changed = self.menu.state.locale != state.locale;
        if self.menu.state.update_ready != state.update_ready
            || (language_changed && state.update_ready)
        {
            self.refresh_ready_indicator(state.update_ready, state.locale);
        }
        #[cfg(target_os = "macos")]
        if language_changed {
            self.main_menu.set_locale(state.locale);
        }
        self.menu.refresh(state);
    }

    fn refresh_ready_indicator(&self, ready: bool, locale: Locale) {
        let icon_result = native_icon(ready).and_then(|icon| {
            #[cfg(target_os = "macos")]
            let result = self.icon.set_icon_templated(Some(icon));
            #[cfg(not(target_os = "macos"))]
            let result = self.icon.set_icon(Some(icon));
            result.context("updating the native tray icon")
        });
        if let Err(error) = icon_result {
            eprintln!("OverExile: {error:#}");
        }
        let tooltip = if ready {
            locale.text("OverExile — update ready")
        } else {
            "OverExile"
        };
        if let Err(error) = self.icon.set_tooltip(Some(tooltip)) {
            eprintln!("OverExile: updating the tray tooltip: {error}");
        }
    }

    pub fn poll(&mut self) -> Option<TrayAction> {
        // Opening or moving over the native menu must not implicitly resume
        // the overlay. Drain icon events so their queue cannot grow over time.
        TrayIconEvent::receiver().try_iter().for_each(drop);
        MenuEvent::receiver()
            .try_iter()
            .find_map(|event| self.menu.action(event.id()))
    }
}

/// WKWebView uses the application's native Edit menu responders for the
/// usual Command+C/V/X/A shortcuts. These actions target the focused view;
/// OverExile does not read the clipboard itself or grant JavaScript access.
#[cfg(any(target_os = "macos", test))]
struct ApplicationMenu {
    menu: Menu,
    edit: tray_icon::menu::Submenu,
    shortcuts: [(&'static str, PredefinedMenuItem); 4],
}

#[cfg(any(target_os = "macos", test))]
impl ApplicationMenu {
    fn new(quit: &MenuItem) -> Result<Self> {
        use tray_icon::menu::Submenu;
        let app = Submenu::with_items("OverExile", true, &[quit])?;
        let shortcuts = [
            ("Cut", PredefinedMenuItem::cut(None)),
            ("Copy", PredefinedMenuItem::copy(None)),
            ("Paste", PredefinedMenuItem::paste(None)),
            ("Select All", PredefinedMenuItem::select_all(None)),
        ];
        let [(_, cut), (_, copy), (_, paste), (_, select_all)] = &shortcuts;
        let edit = Submenu::with_items(
            "Edit",
            true,
            &[
                cut,
                copy,
                paste,
                &PredefinedMenuItem::separator(),
                select_all,
            ],
        )?;
        let menu = Menu::with_items(&[&app, &edit])?;
        let result = Self {
            menu,
            edit,
            shortcuts,
        };
        result.set_locale(Locale::default());
        Ok(result)
    }

    fn set_locale(&self, locale: Locale) {
        self.edit.set_text(locale.text("Edit"));
        for (source, item) in &self.shortcuts {
            item.set_text(locale.text(source));
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Tray {
    fn drop(&mut self) {
        self.main_menu.menu.remove_for_nsapp();
    }
}

struct TrayMenu {
    menu: Menu,
    overlay_status: MenuItem,
    update_status: MenuItem,
    resume: MenuItem,
    pause: MenuItem,
    reset_opacity: MenuItem,
    check: MenuItem,
    automatic: CheckMenuItem,
    install: MenuItem,
    releases: MenuItem,
    quit: MenuItem,
    state: TrayState,
}

impl TrayMenu {
    fn new() -> Result<Self> {
        let state = TrayState {
            overlay_status: "Starting".into(),
            update_status: "Starting".into(),
            ..TrayState::default()
        };
        let version = MenuItem::new(
            concat!("OverExile v", env!("CARGO_PKG_VERSION")),
            false,
            None,
        );
        let overlay_status = MenuItem::new("Overlay: Starting", false, None);
        let update_status = MenuItem::new("Updates: Starting", false, None);
        let resume = MenuItem::new("Show / resume", true, None);
        let pause = MenuItem::new("Pause overlay", true, None);
        let reset_opacity = MenuItem::new("Reset overlay opacity", true, None);
        let check = MenuItem::new("Check for updates", false, None);
        let automatic = CheckMenuItem::new("Automatic updates", false, false, None);
        let install = MenuItem::new("Install update and restart", false, None);
        let releases = MenuItem::new("Open release page", true, None);
        let quit = MenuItem::new("Quit OverExile", true, None);
        let menu = Menu::with_items(&[
            &version,
            &overlay_status,
            &resume,
            &pause,
            &reset_opacity,
            &PredefinedMenuItem::separator(),
            &update_status,
            &check,
            &automatic,
            &install,
            &releases,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .context("creating the native tray menu")?;
        Ok(Self {
            menu,
            overlay_status,
            update_status,
            resume,
            pause,
            reset_opacity,
            check,
            automatic,
            install,
            releases,
            quit,
            state,
        })
    }

    fn refresh(&mut self, state: &TrayState) {
        // Each native menu mutation can emit a D-Bus change notification.
        // Only write changed fields (this method runs on controller ticks).
        let locale = state.locale;
        let language_changed = self.state.locale != locale;
        if language_changed {
            self.resume.set_text(locale.text("Show / resume"));
            self.pause.set_text(locale.text("Pause overlay"));
            self.reset_opacity
                .set_text(locale.text("Reset overlay opacity"));
            self.check.set_text(locale.text("Check for updates"));
            self.automatic.set_text(locale.text("Automatic updates"));
            self.releases.set_text(locale.text("Open release page"));
            self.quit.set_text(locale.text("Quit OverExile"));
        }
        if language_changed || self.state.overlay_status != state.overlay_status {
            self.overlay_status.set_text(status_text(
                locale.text("Overlay: {status}"),
                locale.text(&state.overlay_status),
            ));
        }
        if language_changed || self.state.update_status != state.update_status {
            self.update_status.set_text(status_text(
                locale.text("Updates: {status}"),
                &state.update_status,
            ));
        }
        if self.state.paused != state.paused {
            self.pause.set_enabled(!state.paused);
        }
        if self.state.can_check != state.can_check {
            self.check.set_enabled(state.can_check);
        }
        if self.state.auto_supported != state.auto_supported {
            self.automatic.set_enabled(state.auto_supported);
        }
        if language_changed || self.state.update_ready != state.update_ready {
            self.install.set_text(locale.text(if state.update_ready {
                "Update ready — restart OverExile"
            } else {
                "Install update and restart"
            }));
        }
        if self.state.can_install != state.can_install {
            self.install.set_enabled(state.can_install);
        }
        // Native check menu items also toggle on click. Reconcile against
        // the controller's persisted preference even in an unchanged state.
        let checked = state.auto_supported && state.auto_update;
        if self.automatic.is_checked() != checked {
            self.automatic.set_checked(checked);
        }
        if &self.state != state {
            self.state = state.clone();
        }
    }

    fn action(&self, id: &MenuId) -> Option<TrayAction> {
        // An event may have been queued just before the controller disabled
        // its menu item. Check the current state as well as the unique ID.
        match id {
            id if id == self.resume.id() => Some(TrayAction::Resume),
            id if id == self.pause.id() && !self.state.paused => Some(TrayAction::Pause),
            id if id == self.reset_opacity.id() => Some(TrayAction::ResetOpacity),
            id if id == self.check.id() && self.state.can_check => Some(TrayAction::CheckUpdates),
            id if id == self.automatic.id() && self.state.auto_supported => {
                Some(TrayAction::ToggleAutoUpdate)
            }
            id if id == self.install.id() && self.state.can_install => {
                Some(TrayAction::InstallUpdate)
            }
            id if id == self.releases.id() => Some(TrayAction::OpenReleases),
            id if id == self.quit.id() => Some(TrayAction::Quit),
            _ => None,
        }
    }
}

// Menu labels may include update errors or recovery messages. Keep them on
// one line, without embedded NULs or accidental native keyboard mnemonics.
fn status_text(template: &str, status: &str) -> String {
    template
        .replace("{status}", status)
        .replace(char::is_control, " ")
        .replace('&', "&&")
}

const ICON_SIZE: u32 = 32;

fn native_icon(update_ready: bool) -> Result<Icon> {
    Icon::from_rgba(
        icon_pixels(cfg!(target_os = "macos"), update_ready),
        ICON_SIZE,
        ICON_SIZE,
    )
    .context("creating the OverExile tray icon")
}

// An original, compact OE monogram. The macOS template variant leaves out
// the dark tile so AppKit can recolor the glyph for the menu bar's appearance.
fn icon_pixels(template: bool, update_ready: bool) -> Vec<u8> {
    const GLYPH: [&[u8; 11]; 7] = [
        b".OOO..EEEEE",
        b"O...O.E....",
        b"O...O.E....",
        b"O...O.EEEE.",
        b"O...O.E....",
        b"O...O.E....",
        b".OOO..EEEEE",
    ];
    let mut pixels = Vec::with_capacity((ICON_SIZE * ICON_SIZE * 4) as usize);
    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let mark = if (5..27).contains(&x) && (9..23).contains(&y) {
                GLYPH[((y - 9) / 2) as usize][((x - 5) / 2) as usize]
            } else {
                b'.'
            };
            let edge_x = x.min(ICON_SIZE - 1 - x);
            let edge_y = y.min(ICON_SIZE - 1 - y);
            let tile = edge_x > 0 && edge_y > 0 && edge_x + edge_y >= 5;
            let badge_distance = x.abs_diff(26).pow(2) + y.abs_diff(5).pow(2);
            let pixel = if update_ready && badge_distance <= 16 {
                // A small amber update marker. The gap around its silhouette
                // also makes it distinct on a monochrome macOS template.
                if template {
                    [0, 0, 0, 255]
                } else {
                    [255, 207, 85, 255]
                }
            } else if update_ready && badge_distance <= 25 {
                [0, 0, 0, 0]
            } else {
                match (mark, template) {
                    (b'O' | b'E', true) => [0, 0, 0, 255],
                    (_, true) => [0, 0, 0, 0],
                    (b'O', false) => [244, 248, 246, 255],
                    (b'E', false) => [106, 229, 201, 255],
                    (_, false) if tile => [22, 50, 57, 255],
                    _ => [0, 0, 0, 0],
                }
            };
            pixels.extend_from_slice(&pixel);
        }
    }
    pixels
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn application_edit_menu_contains_native_paste_and_the_tray_quit_action() {
        let tray = TrayMenu::new().unwrap();
        let menu = ApplicationMenu::new(&tray.quit).unwrap();
        let items = menu.menu.items();
        let app = items[0].as_submenu().unwrap();
        let edit = items[1].as_submenu().unwrap();
        assert_eq!(edit.text(), "Edit");
        assert!(app.items().iter().any(|item| item.id() == tray.quit.id()));
        let labels: Vec<_> = edit
            .items()
            .iter()
            .filter_map(|item| item.as_predefined_menuitem().map(|item| item.text()))
            .collect();
        for action in ["Cut", "Copy", "Paste", "Select All"] {
            assert!(
                labels.iter().any(|label| label == action),
                "{action}: {labels:?}"
            );
        }
    }

    fn active_state() -> TrayState {
        TrayState {
            locale: Locale::default(),
            paused: false,
            overlay_status: "Waiting for game".into(),
            update_status: "Ready: v0.2.0".into(),
            auto_update: true,
            auto_supported: true,
            can_check: true,
            can_install: true,
            update_ready: true,
        }
    }

    #[test]
    fn a_planner_language_change_relabels_the_same_enabled_menu_actions() {
        let mut menu = TrayMenu::new().unwrap();
        let mut state = active_state();
        let resume_id = menu.resume.id().clone();
        let install_id = menu.install.id().clone();
        let fr = Locale::parse("fr").unwrap();
        state.locale = fr;
        state.overlay_status = "Sign-in window open".into();
        state.update_status = fr.text("You have the latest release").into();
        menu.refresh(&state);
        assert_ne!(fr.text("Show / resume"), "Show / resume");
        assert_eq!(menu.resume.text(), fr.text("Show / resume"));
        assert_eq!(
            menu.install.text(),
            fr.text("Update ready — restart OverExile")
        );
        assert_eq!(
            menu.overlay_status.text(),
            fr.text("Overlay: {status}")
                .replace("{status}", fr.text("Sign-in window open"))
        );
        assert_eq!(
            menu.update_status.text(),
            fr.text("Updates: {status}")
                .replace("{status}", &state.update_status)
        );
        assert!(menu.automatic.is_checked());
        assert_eq!(menu.action(&resume_id), Some(TrayAction::Resume));
        assert_eq!(menu.action(&install_id), Some(TrayAction::InstallUpdate));

        let app = ApplicationMenu::new(&menu.quit).unwrap();
        app.set_locale(fr);
        assert_eq!(app.edit.text(), fr.text("Edit"));
        for (source, item) in &app.shortcuts {
            assert_eq!(item.text(), fr.text(source));
        }
        assert_eq!(
            app.menu.items()[0].as_submenu().unwrap().items()[0].id(),
            menu.quit.id()
        );

        state.locale = Locale::default();
        menu.refresh(&state);
        assert_eq!(menu.resume.text(), "Show / resume");
        assert_eq!(menu.action(&resume_id), Some(TrayAction::Resume));
    }

    #[test]
    fn every_enabled_command_maps_to_its_own_action() {
        let mut menu = TrayMenu::new().unwrap();
        menu.refresh(&active_state());
        let cases = [
            (menu.resume.id(), TrayAction::Resume),
            (menu.pause.id(), TrayAction::Pause),
            (menu.check.id(), TrayAction::CheckUpdates),
            (menu.automatic.id(), TrayAction::ToggleAutoUpdate),
            (menu.install.id(), TrayAction::InstallUpdate),
            (menu.releases.id(), TrayAction::OpenReleases),
            (menu.reset_opacity.id(), TrayAction::ResetOpacity),
            (menu.quit.id(), TrayAction::Quit),
        ];
        for (id, expected) in cases {
            assert_eq!(menu.action(id), Some(expected));
        }
        assert_eq!(menu.action(menu.overlay_status.id()), None);
        assert_eq!(menu.action(menu.update_status.id()), None);
        let unrelated = MenuItem::new("Not our menu", true, None);
        assert_eq!(menu.action(unrelated.id()), None);
    }

    #[test]
    fn installed_version_remains_visible_and_read_only() {
        use tray_icon::menu::MenuItemKind;

        let mut menu = TrayMenu::new().unwrap();
        menu.refresh(&active_state());
        let header = menu
            .menu
            .items()
            .into_iter()
            .find_map(|item| match item {
                MenuItemKind::MenuItem(item)
                    if item.text() == concat!("OverExile v", env!("CARGO_PKG_VERSION")) =>
                {
                    Some(item)
                }
                _ => None,
            })
            .expect("the version remains in the menu after a status change");
        assert!(!header.is_enabled());
        assert_eq!(menu.action(header.id()), None);
    }

    #[test]
    fn status_rows_are_read_only_and_follow_controller_state() {
        let mut menu = TrayMenu::new().unwrap();
        let mut state = active_state();
        menu.refresh(&state);
        assert_eq!(menu.overlay_status.text(), "Overlay: Waiting for game");
        assert_eq!(menu.update_status.text(), "Updates: Ready: v0.2.0");
        assert!(!menu.overlay_status.is_enabled());
        assert!(!menu.update_status.is_enabled());

        state.overlay_status = "Paused".into();
        state.update_status = "Checking for updates".into();
        menu.refresh(&state);
        assert_eq!(menu.overlay_status.text(), "Overlay: Paused");
        assert_eq!(menu.update_status.text(), "Updates: Checking for updates");
    }

    #[test]
    fn status_is_safe_for_single_line_native_menu_text() {
        use tray_icon::menu::{ContextMenu, MenuItemKindSnapshot};

        let mut menu = TrayMenu::new().unwrap();
        let mut state = active_state();
        state.update_status = "Checked & ready\n\0".into();
        menu.refresh(&state);

        // Inspect the exact exported menu string, before native rendering or
        // mnemonic processing. D-Bus rejects embedded NUL characters.
        let status = menu
            .menu
            .snapshot_handle()
            .items()
            .into_iter()
            .find_map(|item| match item {
                MenuItemKindSnapshot::MenuItem(item) if item.text().starts_with("Updates:") => {
                    Some(item.text())
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(status, "Updates: Checked && ready  ");
    }

    #[test]
    fn pause_is_disabled_until_explicit_resume() {
        let mut menu = TrayMenu::new().unwrap();
        let mut state = active_state();
        menu.refresh(&state);
        assert!(menu.pause.is_enabled());

        state.paused = true;
        menu.refresh(&state);
        assert!(!menu.pause.is_enabled());
        assert_eq!(menu.action(menu.pause.id()), None);
        assert!(menu.resume.is_enabled());
        assert_eq!(menu.action(menu.resume.id()), Some(TrayAction::Resume));

        state.paused = false;
        menu.refresh(&state);
        assert!(menu.pause.is_enabled());
    }

    #[test]
    fn unavailable_update_controls_cannot_dispatch_actions() {
        let mut menu = TrayMenu::new().unwrap();
        let mut state = active_state();
        menu.refresh(&state);
        assert!(menu.automatic.is_checked());

        state.can_check = false;
        state.auto_supported = false;
        state.can_install = false;
        menu.refresh(&state);
        assert!(!menu.check.is_enabled());
        assert_eq!(menu.action(menu.check.id()), None);
        assert!(!menu.automatic.is_enabled());
        assert!(!menu.automatic.is_checked());
        assert_eq!(menu.action(menu.automatic.id()), None);
        assert!(!menu.install.is_enabled());
        assert_eq!(menu.action(menu.install.id()), None);

        state.can_check = true;
        menu.refresh(&state);
        assert_eq!(menu.action(menu.check.id()), Some(TrayAction::CheckUpdates));
        assert_eq!(menu.action(menu.install.id()), None);
    }

    #[test]
    fn update_ready_is_visible_even_when_restart_is_disabled() {
        let mut menu = TrayMenu::new().unwrap();
        let mut state = active_state();
        state.update_ready = false;
        state.can_install = false;
        menu.refresh(&state);
        assert_eq!(menu.install.text(), "Install update and restart");
        assert!(!menu.install.is_enabled());

        state.update_ready = true;
        menu.refresh(&state);
        assert_eq!(menu.install.text(), "Update ready — restart OverExile");
        assert!(!menu.install.is_enabled());
        assert_eq!(menu.action(menu.install.id()), None);

        state.can_install = true;
        menu.refresh(&state);
        assert_eq!(menu.install.text(), "Update ready — restart OverExile");
        assert!(menu.install.is_enabled());
        assert_eq!(
            menu.action(menu.install.id()),
            Some(TrayAction::InstallUpdate)
        );

        state.can_install = false;
        menu.refresh(&state);
        assert_eq!(menu.install.text(), "Update ready — restart OverExile");
        assert!(!menu.install.is_enabled());

        state.update_ready = false;
        menu.refresh(&state);
        assert_eq!(menu.install.text(), "Install update and restart");
    }

    #[test]
    fn ready_icon_adds_a_visible_badge_on_color_and_template_icons() {
        for template in [false, true] {
            let normal = icon_pixels(template, false);
            let ready = icon_pixels(template, true);
            let badge_center = ((5 * ICON_SIZE + 26) * 4) as usize;
            let monogram = ((9 * ICON_SIZE + 7) * 4) as usize;
            assert_ne!(
                &ready[badge_center..badge_center + 4],
                &normal[badge_center..badge_center + 4]
            );
            assert_eq!(ready[badge_center + 3], 255);
            assert_eq!(
                &ready[monogram..monogram + 4],
                &normal[monogram..monogram + 4]
            );
            // The ready mark must have visible alpha even when the operating
            // system ignores the RGB channels of a template image.
            if template {
                assert_eq!(normal[badge_center + 3], 0);
                let gap = ((10 * ICON_SIZE + 26) * 4 + 3) as usize;
                assert_eq!(ready[gap], 0);
            }
            assert!(Icon::from_rgba(ready, ICON_SIZE, ICON_SIZE).is_ok());
        }
    }

    #[test]
    fn preference_checkbox_follows_controller_not_native_toggle() {
        let mut menu = TrayMenu::new().unwrap();
        let mut state = active_state();
        state.auto_update = false;
        menu.refresh(&state);
        assert!(menu.automatic.is_enabled());
        assert!(!menu.automatic.is_checked());

        // A native check menu item updates itself on click. The actual preference
        // may stay unchanged (e.g. if saving settings fails).
        menu.automatic.set_checked(true);
        menu.refresh(&state);
        assert!(!menu.automatic.is_checked());

        state.auto_update = true;
        menu.refresh(&state);
        assert!(menu.automatic.is_checked());
    }

    /// Exercise the actual SNI registration, icon and dbusmenu service on
    /// a private bus. The test is optional because it needs dbus-run-session
    /// and Python's dbus/GLib bindings. No display server is used.
    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires dbus-run-session and Python dbus/GLib bindings"]
    fn isolated_native_tray_session() {
        use std::{
            env,
            path::Path,
            process::Command,
            thread,
            time::{Duration, Instant},
        };

        if let Some(address) = env::var_os("OVEREXILE_TRAY_FIXTURE_BUS") {
            // Only the child of the private-bus watcher creates a native icon.
            assert_eq!(Some(address), env::var_os("DBUS_SESSION_BUS_ADDRESS"));
            let mut tray = Tray::new().unwrap();
            let mut state = active_state();
            state.update_ready = false;
            state.can_install = false;
            state.update_status = "No pending update".into();
            tray.refresh(&state);
            for expected in [
                TrayAction::Resume,
                TrayAction::Pause,
                TrayAction::CheckUpdates,
                TrayAction::ToggleAutoUpdate,
                TrayAction::InstallUpdate,
                TrayAction::OpenReleases,
                TrayAction::Quit,
            ] {
                let deadline = Instant::now() + Duration::from_secs(8);
                let actual = loop {
                    // Real controller ticks refresh even if nothing changes.
                    tray.refresh(&state);
                    if let Some(action) = tray.poll() {
                        break action;
                    }
                    assert!(Instant::now() < deadline, "no action for {expected:?}");
                    thread::sleep(Duration::from_millis(10));
                };
                assert_eq!(actual, expected);
                // Exercise refresh after menu events without launching an
                // application, opening a browser, or installing any update.
                match actual {
                    TrayAction::Resume => {
                        state.paused = false;
                        state.overlay_status = "Resumed".into();
                    }
                    TrayAction::Pause => {
                        state.paused = true;
                        state.overlay_status = "Paused".into();
                    }
                    TrayAction::CheckUpdates => {
                        state.can_check = false;
                        state.update_ready = true;
                        state.can_install = false;
                        state.update_status = "Ready: v0.2.0".into();
                    }
                    TrayAction::ToggleAutoUpdate => {
                        state.auto_update = false;
                        state.can_install = true;
                        state.locale = Locale::parse("fr").unwrap();
                    }
                    TrayAction::InstallUpdate => {
                        state.update_ready = false;
                        state.can_install = false;
                        state.locale = Locale::default();
                        state.update_status = "Installing".into();
                    }
                    TrayAction::OpenReleases => {
                        state.update_status = "Release page requested".into();
                    }
                    TrayAction::Quit | TrayAction::ResetOpacity => {}
                }
                tray.refresh(&state);
            }
            return;
        }

        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tray_sni_session.py");
        let test_name = format!(
            "{}::isolated_native_tray_session",
            module_path!().split_once("::").unwrap().1
        );
        let status = Command::new("dbus-run-session")
            .args(["--", "python3"])
            .arg(script)
            .arg(env::current_exe().unwrap())
            .arg(test_name)
            .arg(env!("CARGO_PKG_VERSION"))
            .env("OVEREXILE_TRAY_FIXTURE", "1")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("XAUTHORITY")
            .status()
            .expect("start a private D-Bus session");
        assert!(status.success(), "private SNI fixture failed");
    }

    #[test]
    fn icon_has_a_visible_mark_and_transparent_pixels() {
        for template in [false, true] {
            let pixels = icon_pixels(template, false);
            assert_eq!(pixels.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
            assert!(pixels.chunks_exact(4).any(|pixel| pixel[3] == 255));
            assert!(pixels.chunks_exact(4).any(|pixel| pixel[3] == 0));
            assert!(Icon::from_rgba(pixels, ICON_SIZE, ICON_SIZE).is_ok());
        }
    }
}
