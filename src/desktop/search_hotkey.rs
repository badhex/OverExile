//! Scoped desktop shortcut for the portable (Wry) presentation backend.
//! KDE Wayland uses the native helper's compositor shortcut instead.
use super::UserEvent;
use anyhow::Result;
use tao::event_loop::EventLoopProxy;
use tao::window::Window;

#[cfg(target_os = "linux")]
mod backend {
    use super::*;
    use anyhow::Context;
    use std::time::{Duration, Instant};
    use x11rb::{
        connection::Connection,
        protocol::{
            xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, GrabMode, ModMask},
            Event,
        },
        rust_connection::RustConnection,
    };

    /// A passive grab for exactly Ctrl+K. No raw keyboard device, global
    /// key observer, or grab of unrelated input is used.
    pub(super) struct NativeShortcut {
        conn: RustConnection,
        root: u32,
        keycode: u8,
        masks: Vec<ModMask>,
        last_fire: Option<Instant>,
    }

    impl NativeShortcut {
        pub(super) fn new(_: EventLoopProxy<UserEvent>) -> Result<Self> {
            Self::connect()
        }

        pub(super) fn connect() -> Result<Self> {
            let (conn, screen) = x11rb::connect(None)?;
            let root = conn.setup().roots[screen].root;
            let min = conn.setup().min_keycode;
            let n = conn.setup().max_keycode - min + 1;
            let mapping = conn.get_keyboard_mapping(min, n)?.reply()?;
            let keycode = |symbol| {
                mapping
                    .keysyms
                    .chunks(usize::from(mapping.keysyms_per_keycode))
                    .position(|keys| keys.contains(&symbol))
                    .map(|i| min + i as u8)
            };
            let k = keycode(0x006b)
                .or_else(|| keycode(0x004b))
                .context("X11 K key unavailable")?;
            let mut masks = vec![ModMask::CONTROL, ModMask::CONTROL | ModMask::LOCK];
            if let Some(num) = keycode(0xff7f) {
                let mods = conn.get_modifier_mapping()?.reply()?;
                let count = usize::from(mods.keycodes_per_modifier());
                if count > 0 {
                    if let Some(index) = mods
                        .keycodes
                        .chunks(count)
                        .position(|codes| codes.contains(&num))
                    {
                        // Ignore NumLock only if it occupies one of the
                        // normal lock modifier slots, not Shift/Alt/Meta.
                        if matches!(index, 4 | 5 | 7) {
                            let lock = ModMask::from(1u16 << index);
                            masks.extend([
                                ModMask::CONTROL | lock,
                                ModMask::CONTROL | ModMask::LOCK | lock,
                            ]);
                        }
                    }
                }
            }
            Ok(Self {
                conn,
                root,
                keycode: k,
                masks,
                last_fire: None,
            })
        }

        pub(super) fn register(&mut self) -> Result<()> {
            let mut acquired = Vec::new();
            for &mask in &self.masks {
                let attempt = (|| -> Result<()> {
                    self.conn
                        .grab_key(
                            false,
                            self.root,
                            mask,
                            self.keycode,
                            GrabMode::ASYNC,
                            GrabMode::ASYNC,
                        )?
                        .check()?;
                    Ok(())
                })();
                if let Err(error) = attempt {
                    for old in acquired {
                        if let Ok(cookie) = self.conn.ungrab_key(self.keycode, self.root, old) {
                            let _ = cookie.check();
                        }
                    }
                    return Err(error);
                }
                acquired.push(mask);
            }
            self.conn.flush()?;
            self.last_fire = None;
            Ok(())
        }

        pub(super) fn unregister(&mut self) -> Result<()> {
            for &mask in &self.masks {
                self.conn
                    .ungrab_key(self.keycode, self.root, mask)?
                    .check()?;
            }
            // The server has acknowledged every ungrab before we return.
            self.conn.flush()?;
            while self.conn.poll_for_event()?.is_some() {}
            Ok(())
        }

        pub(super) fn poll(&mut self) -> Result<Option<u32>> {
            let mut fired = None;
            while let Some(event) = self.conn.poll_for_event()? {
                // The window manager can transfer the keyboard seat once the
                // X11 passive key grab has ended on release.
                if let Event::KeyRelease(key) = event {
                    if key.detail == self.keycode
                        && self
                            .last_fire
                            .is_none_or(|t| t.elapsed() > Duration::from_millis(200))
                    {
                        fired = Some(key.time);
                        self.last_fire = Some(Instant::now());
                    }
                }
            }
            Ok(fired)
        }

        pub(super) fn focus(
            &self,
            overlay: u32,
            game: Option<u32>,
            timestamp: u32,
        ) -> Result<bool> {
            let atom = self
                .conn
                .intern_atom(false, b"_NET_ACTIVE_WINDOW")?
                .reply()?
                .atom;
            let active = self
                .conn
                .get_property(false, self.root, atom, AtomEnum::WINDOW, 0, 1)?
                .reply()?
                .value32()
                .and_then(|mut words| words.next());
            if active == Some(overlay) {
                return Ok(true);
            }
            let Some(game) = game.filter(|&id| active == Some(id)) else {
                return Ok(false);
            };
            // This registered shortcut is the user's explicit window switch.
            // KWin can decline an ordinary application focus request from the
            // pointer-only overlay over another process's fullscreen window.
            let request = ClientMessageEvent::new(32, overlay, atom, [2, timestamp, game, 0, 0]);
            self.conn
                .send_event(
                    false,
                    self.root,
                    EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                    request,
                )?
                .check()?;
            Ok(true)
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod backend {
    use super::*;
    use global_hotkey::{
        hotkey::{Code, HotKey, Modifiers},
        GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    };

    // Standard native RegisterHotKey / Carbon hotkey API. The manager is
    // created on the desktop UI event-loop thread.
    pub(super) struct NativeShortcut {
        manager: GlobalHotKeyManager,
        key: HotKey,
    }
    impl NativeShortcut {
        pub(super) fn new(proxy: EventLoopProxy<UserEvent>) -> Result<Self> {
            let manager = GlobalHotKeyManager::new()?;
            let key = HotKey::new(Some(Modifiers::CONTROL), Code::KeyK);
            let id = key.id();
            GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
                if event.id() == id && event.state() == HotKeyState::Pressed {
                    let _ = proxy.send_event(UserEvent::SearchHotkey(0));
                }
            }));
            Ok(Self { manager, key })
        }
        pub(super) fn register(&mut self) -> Result<()> {
            self.manager.register(self.key)?;
            Ok(())
        }
        pub(super) fn unregister(&mut self) -> Result<()> {
            self.manager.unregister(self.key)?;
            Ok(())
        }
        pub(super) fn poll(&mut self) -> Result<Option<u32>> {
            Ok(None)
        }
    }
}
use backend::NativeShortcut;

pub(super) struct SearchHotkey {
    native: Option<NativeShortcut>,
    proxy: EventLoopProxy<UserEvent>,
    desired: bool,
    registered: bool,
}

impl SearchHotkey {
    pub(super) fn new(proxy: EventLoopProxy<UserEvent>, enabled: bool) -> Self {
        let mut result = Self {
            native: None,
            proxy,
            desired: false,
            registered: false,
        };
        if !enabled {
            return result;
        }
        match NativeShortcut::new(result.proxy.clone()) {
            Ok(native) => result.native = Some(native),
            Err(error) => eprintln!("Ctrl+K desktop shortcut unavailable: {error}"),
        }
        result
    }

    pub(super) fn set_active(&mut self, active: bool) {
        if self.desired == active {
            return;
        }
        self.desired = active;
        if let Some(native) = &mut self.native {
            if active {
                match native.register() {
                    Ok(()) => self.registered = true,
                    Err(error) => {
                        self.registered = false;
                        eprintln!("Ctrl+K unavailable (another shortcut may own it): {error}");
                    }
                }
            } else if self.registered {
                match native.unregister() {
                    Ok(()) => self.registered = false,
                    Err(error) => {
                        // Closing the dedicated connection/manager also
                        // releases its registration on an error.
                        eprintln!("Ctrl+K release failed: {error}");
                        self.registered = false;
                        self.native = None;
                    }
                }
            }
        }
    }

    pub(super) fn poll(&mut self) {
        if self.registered {
            if let Some(native) = &mut self.native {
                match native.poll() {
                    Ok(Some(timestamp)) => {
                        let _ = self.proxy.send_event(UserEvent::SearchHotkey(timestamp));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("Ctrl+K shortcut connection lost: {error}");
                        self.registered = false;
                        self.native = None;
                    }
                }
            }
        }
    }

    pub(super) fn focus(&self, window: &Window, game: Option<u64>, timestamp: u32) -> bool {
        #[cfg(target_os = "linux")]
        {
            use tao::rwh_06::{HasWindowHandle, RawWindowHandle};
            let Some(RawWindowHandle::Xlib(handle)) =
                window.window_handle().ok().map(|h| h.as_raw())
            else {
                return false;
            };
            let Ok(overlay) = u32::try_from(handle.window) else {
                return false;
            };
            let game = game.and_then(|id| u32::try_from(id).ok());
            self.native
                .as_ref()
                .is_some_and(|native| native.focus(overlay, game, timestamp).unwrap_or(false))
        }
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        {
            let _ = (game, timestamp);
            window.set_focus();
            true
        }
    }
}

impl Drop for SearchHotkey {
    fn drop(&mut self) {
        self.set_active(false);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use x11rb::{
        connection::Connection,
        protocol::{
            xproto::{
                AtomEnum, ChangeWindowAttributesAux, ConnectionExt, CreateWindowAux, EventMask,
                InputFocus, PropMode, WindowClass,
            },
            xtest::ConnectionExt as XTestConnectionExt,
            Event,
        },
        wrapper::ConnectionExt as _,
    };

    #[test]
    #[ignore = "isolated Xvfb fixture only; never sends input to the game"]
    fn x11_shortcut_consumes_only_while_registered() {
        assert_eq!(
            std::env::var("OVEREXILE_TEST_HOTKEY_XVFB").as_deref(),
            Ok("1")
        );
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = &conn.setup().roots[screen];
        // A private dummy application in the isolated test X server.
        let fixture = conn.generate_id().unwrap();
        conn.create_window(
            root.root_depth,
            fixture,
            root.root,
            0,
            0,
            320,
            240,
            0,
            WindowClass::INPUT_OUTPUT,
            root.root_visual,
            &CreateWindowAux::new().event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE),
        )
        .unwrap()
        .check()
        .unwrap();
        conn.map_window(fixture).unwrap().check().unwrap();
        conn.set_input_focus(InputFocus::PARENT, fixture, 0u32)
            .unwrap()
            .check()
            .unwrap();
        let first = conn.setup().min_keycode;
        let count = conn.setup().max_keycode - first + 1;
        let mapping = conn
            .get_keyboard_mapping(first, count)
            .unwrap()
            .reply()
            .unwrap();
        let find = |symbol| {
            mapping
                .keysyms
                .chunks(usize::from(mapping.keysyms_per_keycode))
                .position(|keys| keys.contains(&symbol))
                .map(|i| first + i as u8)
                .unwrap()
        };
        let (control, k) = (find(0xffe3), find(0x006b));
        let send = || {
            for (kind, key) in [(2, control), (2, k), (3, k), (3, control)] {
                conn.xtest_fake_input(kind, key, 0, root.root, 0, 0, 0)
                    .unwrap()
                    .check()
                    .unwrap();
            }
        };
        let received_by_fixture = || {
            let deadline = Instant::now() + Duration::from_millis(100);
            let mut received = false;
            while Instant::now() < deadline {
                while let Some(event) = conn.poll_for_event().unwrap() {
                    if let Event::KeyPress(press) = event {
                        received |= press.detail == k;
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            received
        };
        let mut manager = NativeShortcut::connect().unwrap();
        manager.register().unwrap();
        // A second application must not be able to steal the active key.
        let mut other = NativeShortcut::connect().unwrap();
        assert!(other.register().is_err());
        send();
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut fired = None;
        while fired.is_none() && Instant::now() < deadline {
            fired = manager.poll().unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            fired.is_some_and(|time| time != 0),
            "missing shortcut timestamp"
        );
        assert!(
            !received_by_fixture(),
            "registered shortcut leaked to focused fixture"
        );
        // Observe exactly the window-manager request for the real key event.
        let overlay = conn.generate_id().unwrap();
        let active = conn
            .intern_atom(false, b"_NET_ACTIVE_WINDOW")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        conn.change_window_attributes(
            root.root,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
        )
        .unwrap()
        .check()
        .unwrap();
        conn.change_property32(
            PropMode::REPLACE,
            root.root,
            active,
            AtomEnum::WINDOW,
            &[fixture],
        )
        .unwrap()
        .check()
        .unwrap();
        let time = fired.unwrap();
        assert!(!manager.focus(overlay, None, time).unwrap());
        assert!(!manager.focus(overlay, Some(root.root), time).unwrap());
        assert!(conn.poll_for_event().unwrap().is_none());
        assert!(manager.focus(overlay, Some(fixture), time).unwrap());
        let Some(Event::ClientMessage(event)) = conn.poll_for_event().unwrap() else {
            panic!("missing window-manager activation");
        };
        assert_eq!((event.window, event.type_), (overlay, active));
        assert_eq!(event.data.as_data32(), [2, time, fixture, 0, 0]);
        manager.unregister().unwrap();
        send();
        assert!(
            received_by_fixture(),
            "released shortcut was still intercepted"
        );
        conn.destroy_window(fixture).unwrap().check().unwrap();
    }
}
