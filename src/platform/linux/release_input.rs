use anyhow::{ensure, Context, Result};
use x11rb::{
    connection::Connection,
    protocol::{
        xinput::{self, ConnectionExt as _, Device, DeviceType, NotifyDetail, XIEventMask},
        xproto::{ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window},
        Event,
    },
    rust_connection::RustConnection,
};

/// A separate X connection gives each foreground game its own event queue.
/// Dropping it removes every selection and discards events awaiting a poll.
pub struct ReleaseInput {
    listener: Option<GameListener>,
}

impl ReleaseInput {
    pub fn new() -> Result<Self> {
        Ok(Self { listener: None })
    }

    pub fn poll(&mut self, game_window: Option<u64>) -> Result<bool> {
        let window = game_window.map(Window::try_from).transpose()?;
        if self.listener.as_ref().map(|l| l.window) != window {
            self.listener = None;
            self.listener = window.map(GameListener::open).transpose()?;
        }
        let Some(listener) = &mut self.listener else {
            return Ok(false);
        };
        let result = listener.poll();
        if result.is_err() {
            self.listener = None;
        }
        result
    }
}

struct GameListener {
    connection: RustConnection,
    window: Window,
    root: Window,
    keyboard: xinput::DeviceId,
    focused: bool,
    keyboard_armed: bool,
}

fn mask(deviceid: xinput::DeviceId, events: XIEventMask) -> xinput::EventMask {
    xinput::EventMask {
        deviceid,
        mask: vec![events],
    }
}

impl GameListener {
    fn open(window: Window) -> Result<Self> {
        let (connection, screen) = x11rb::connect(None).context("connect to X11/XWayland input")?;
        let root = connection.setup().roots[screen].root;
        ensure!(window != root, "expected a game client window");
        let version = connection.xinput_xi_query_version(2, 2)?.reply()?;
        ensure!(
            (version.major_version, version.minor_version) >= (2, 1),
            "XInput 2.1 is required for game release notifications"
        );
        connection
            .xinput_xi_select_events(root, &[mask(Device::ALL.into(), XIEventMask::HIERARCHY)])?
            .check()?;
        let pointer = connection.xinput_xi_get_client_pointer(window)?.reply()?;
        let devices = connection
            .xinput_xi_query_device(Device::ALL)?
            .reply()?
            .infos;
        let seat = devices
            .iter()
            .find(|d| {
                d.type_ == DeviceType::MASTER_POINTER
                    && (!pointer.set || d.deviceid == pointer.deviceid)
            })
            .context("game window has no XInput pointer")?;
        let keyboard = seat.attachment;

        // Button releases from the attached devices propagate through the game's
        // children even while Wine holds the master pointer's implicit click grab.
        let mut selections = vec![mask(
            keyboard,
            XIEventMask::FOCUS_IN | XIEventMask::FOCUS_OUT,
        )];
        selections.extend(
            devices
                .iter()
                .filter(|d| d.type_ == DeviceType::SLAVE_POINTER && d.attachment == seat.deviceid)
                .map(|d| mask(d.deviceid, XIEventMask::BUTTON_RELEASE)),
        );
        connection
            .xinput_xi_select_events(window, &selections)?
            .check()?;
        connection
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
            )?
            .check()?;

        let mut focus = connection.xinput_xi_get_focus(keyboard)?.reply()?.focus;
        while focus != window && focus != root && focus > 1 {
            focus = connection.query_tree(focus)?.reply()?.parent;
        }
        let mut listener = Self {
            connection,
            window,
            root,
            keyboard,
            focused: focus == window,
            keyboard_armed: false,
        };
        listener.update_keyboard()?;
        Ok(listener)
    }

    fn update_keyboard(&mut self) -> Result<()> {
        if self.focused != self.keyboard_armed {
            // Selecting ordinary master key events can divert core key-up from
            // the game. XI2 exposes actual releases for its seat on the root.
            let events = if self.focused {
                XIEventMask::RAW_KEY_RELEASE
            } else {
                XIEventMask::default()
            };
            self.connection
                .xinput_xi_select_events(self.root, &[mask(self.keyboard, events)])?
                .check()?;
            self.keyboard_armed = self.focused;
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<bool> {
        let mut released = false;
        let mut devices_changed = false;
        while let Some(event) = self.connection.poll_for_event()? {
            if event.response_type() & 0x80 != 0 {
                continue;
            }
            match event {
                Event::XinputFocusIn(e) | Event::XinputFocusOut(e)
                    if matches!(
                        e.detail,
                        NotifyDetail::ANCESTOR
                            | NotifyDetail::VIRTUAL
                            | NotifyDetail::NONLINEAR
                            | NotifyDetail::NONLINEAR_VIRTUAL
                    ) =>
                {
                    // The server orders these with releases. A switch away and
                    // back between worker polls still invalidates the old input.
                    self.focused = e.event_type == xinput::FOCUS_IN_EVENT;
                    released &= self.focused;
                }
                Event::XinputRawKeyRelease(e) if self.focused => {
                    released |= !e.flags.contains(xinput::KeyEventFlags::KEY_REPEAT);
                }
                Event::XinputButtonRelease(e) if self.focused => {
                    released |= matches!(e.detail, 1..=3 | 8..)
                        && !e
                            .flags
                            .contains(xinput::PointerEventFlags::POINTER_EMULATED);
                }
                Event::UnmapNotify(_) | Event::DestroyNotify(_) => {
                    self.focused = false;
                    released = false;
                }
                Event::XinputHierarchy(_) => devices_changed = true,
                _ => {}
            }
        }
        if devices_changed {
            *self = Self::open(self.window)?;
        } else {
            self.update_keyboard()?;
        }
        Ok(released && self.focused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::Path,
        thread,
        time::{Duration, Instant},
    };
    use x11rb::{
        protocol::{
            xproto::{
                CreateWindowAux, GrabMode, GrabStatus, InputFocus, WindowClass, BUTTON_PRESS_EVENT,
                BUTTON_RELEASE_EVENT, KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
            },
            xtest::ConnectionExt as _,
        },
        wrapper::ConnectionExt as _,
    };

    fn require_private_xvfb() -> Result<()> {
        let authority = std::env::var_os("XAUTHORITY").context("run with xvfb-run -a")?;
        ensure!(
            Path::new(&authority)
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name.to_string_lossy().starts_with("xvfb-run.")),
            "expected xvfb-run's private Xauthority"
        );
        let display = std::env::var("DISPLAY")?;
        let number: u32 = display
            .strip_prefix(':')
            .context("expected local Xvfb")?
            .split('.')
            .next()
            .unwrap_or_default()
            .parse()?;
        let pid: u32 = std::fs::read_to_string(format!("/tmp/.X{number}-lock"))?
            .trim()
            .parse()?;
        ensure!(
            std::fs::read_to_string(format!("/proc/{pid}/comm"))?.trim() == "Xvfb",
            "fixture input requires a private Xvfb server"
        );
        Ok(())
    }

    #[test]
    #[ignore = "run with xvfb-run -a on a private display"]
    fn x11_game_releases_preserve_delivery_and_follow_focus() -> Result<()> {
        require_private_xvfb()?;
        let (c, screen) = x11rb::connect(None)?;
        let root = c.setup().roots[screen].root;
        let window = |parent, x| -> Result<Window> {
            let id = c.generate_id()?;
            c.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                parent,
                x,
                0,
                160,
                140,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new().event_mask(
                    EventMask::KEY_PRESS
                        | EventMask::KEY_RELEASE
                        | EventMask::BUTTON_PRESS
                        | EventMask::BUTTON_RELEASE,
                ),
            )?
            .check()?;
            c.map_window(id)?.check()?;
            Ok(id)
        };
        let game = window(root, 0)?;
        let other = window(root, 240)?;
        let child = window(game, 5)?;
        let focus = |w| {
            c.set_input_focus(InputFocus::PARENT, w, x11rb::CURRENT_TIME)?
                .check()
        };
        let point = |w| c.warp_pointer(x11rb::NONE, w, 0, 0, 0, 0, 25, 25)?.check();
        let send = |kind, detail| c.xtest_fake_input(kind, detail, 0, root, 0, 0, 0)?.check();
        let tap = || -> Result<()> {
            send(KEY_PRESS_EVENT, 38)?;
            send(KEY_RELEASE_EVENT, 38)?;
            Ok(())
        };
        let click = |button| -> Result<()> {
            send(BUTTON_PRESS_EVENT, button)?;
            send(BUTTON_RELEASE_EVENT, button)?;
            Ok(())
        };
        let received = || -> Result<Vec<(u8, Window)>> {
            let mut deliveries = vec![];
            while let Some(event) = c.poll_for_event()? {
                match event {
                    Event::KeyPress(e) | Event::KeyRelease(e) => {
                        deliveries.push((e.response_type, e.event))
                    }
                    Event::ButtonPress(e) | Event::ButtonRelease(e) => {
                        deliveries.push((e.response_type, e.event))
                    }
                    _ => {}
                }
            }
            Ok(deliveries)
        };
        let poll = |input: &mut ReleaseInput, window: Option<Window>| -> Result<bool> {
            if let Some(listener) = &input.listener {
                listener.connection.sync()?;
            }
            input.poll(window.map(u64::from))
        };
        focus(child)?;
        point(child)?;
        let mut input = ReleaseInput::new()?;
        assert!(!poll(&mut input, Some(game))?);
        tap()?;
        assert!(poll(&mut input, Some(game))?, "tap completed between polls");
        assert!(!poll(&mut input, Some(game))?);
        assert_eq!(
            received()?,
            [(KEY_PRESS_EVENT, child), (KEY_RELEASE_EVENT, child)]
        );

        for button in [1, 2, 3, 8, 9] {
            send(BUTTON_PRESS_EVENT, button)?;
            assert!(!poll(&mut input, Some(game))?, "button down");
            send(BUTTON_RELEASE_EVENT, button)?;
            assert!(poll(&mut input, Some(game))?, "button {button} up");
            assert_eq!(
                received()?,
                [(BUTTON_PRESS_EVENT, child), (BUTTON_RELEASE_EVENT, child)]
            );
        }
        for wheel in 4..=7 {
            click(wheel)?;
        }
        point(game)?;
        assert!(!poll(&mut input, Some(game))?, "scroll and motion");
        received()?;

        send(KEY_PRESS_EVENT, 38)?;
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut presses = 0;
        while presses < 2 {
            presses += received()?
                .iter()
                .filter(|(kind, _)| *kind == KEY_PRESS_EVENT)
                .count();
            assert!(!poll(&mut input, Some(game))?, "held key or autorepeat");
            ensure!(
                Instant::now() < deadline,
                "fixture keyboard did not autorepeat"
            );
            thread::sleep(Duration::from_millis(5));
        }
        send(KEY_RELEASE_EVENT, 38)?;
        assert!(poll(&mut input, Some(game))?);

        point(other)?;
        click(1)?;
        assert!(
            !poll(&mut input, Some(game))?,
            "button in an unrelated window"
        );
        tap()?;
        assert!(
            poll(&mut input, Some(game))?,
            "focused key with pointer outside"
        );
        point(child)?;
        focus(other)?;
        tap()?;
        click(1)?;
        focus(child)?;
        assert!(
            !poll(&mut input, Some(game))?,
            "unrelated foreground between polls"
        );
        let grab = c
            .grab_keyboard(
                false,
                other,
                x11rb::CURRENT_TIME,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )?
            .reply()?;
        assert_eq!(grab.status, GrabStatus::SUCCESS);
        tap()?;
        c.ungrab_keyboard(x11rb::CURRENT_TIME)?.check()?;
        assert!(
            !poll(&mut input, Some(game))?,
            "another window's keyboard grab"
        );

        let new_child = window(child, 0)?;
        point(new_child)?;
        click(1)?;
        assert!(poll(&mut input, Some(game))?, "new descendant after arming");

        tap()?;
        assert!(!poll(&mut input, None)?, "disarming drops pending releases");
        tap()?;
        assert!(!poll(&mut input, Some(game))?, "input while disarmed");
        tap()?;
        focus(other)?;
        assert!(
            !poll(&mut input, Some(other))?,
            "target switch drops old releases"
        );
        point(other)?;
        click(1)?;
        assert!(poll(&mut input, Some(other))?, "replacement target");
        c.destroy_window(other)?.check()?;
        focus(child)?;
        tap()?;
        assert!(!poll(&mut input, Some(other))?, "destroyed target");
        Ok(())
    }
}
