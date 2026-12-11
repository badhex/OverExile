use crate::platform::ReleaseActivity;
use anyhow::{ensure, Context, Result};
use std::collections::{HashMap, HashSet};
use x11rb::{
    connection::Connection,
    protocol::{
        xinput::{self, ConnectionExt as _, Device, DeviceType, NotifyDetail, XIEventMask},
        xproto::{self, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window},
        Event,
    },
    rust_connection::RustConnection,
};

/// A separate X connection gives each foreground game its own event queue.
/// Dropping it removes every selection and discards events awaiting a poll.
pub struct ReleaseInput {
    listener: Option<GameListener>,
    // A button held across focus/target loss belongs to the old interaction.
    canceled: HashSet<(xinput::DeviceId, u32)>,
}

impl ReleaseInput {
    pub fn new() -> Result<Self> {
        Ok(Self {
            listener: None,
            canceled: HashSet::new(),
        })
    }

    pub fn poll(&mut self, game_window: Option<u64>) -> Result<ReleaseActivity> {
        let window = game_window.map(Window::try_from).transpose()?;
        if self.listener.as_ref().map(|l| l.window) != window {
            self.disarm();
            self.listener = window.map(GameListener::open).transpose()?;
        }
        let Some(listener) = &mut self.listener else {
            return Ok(ReleaseActivity::default());
        };
        let result = listener.poll(&mut self.canceled);
        if result.is_err() {
            self.disarm();
        }
        result
    }

    fn disarm(&mut self) {
        if let Some(listener) = self.listener.take() {
            self.canceled.extend(listener.held);
        }
    }
}

struct GameListener {
    connection: RustConnection,
    window: Window,
    root: Window,
    pointer: xinput::DeviceId,
    keyboard: xinput::DeviceId,
    focused: bool,
    armed: bool,
    pointer_inside: bool,
    held: HashSet<(xinput::DeviceId, u32)>,
    positions: HashMap<xinput::DeviceId, PointerPosition>,
    dragging: bool,
}

#[derive(Default)]
struct PointerPosition {
    axes: [Option<(i32, u32)>; 2],
    entered_at: Option<(i32, i32)>,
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
        // Core enter/leave events on this connection must follow the game's seat.
        connection
            .xinput_xi_set_client_pointer(x11rb::NONE, seat.deviceid)?
            .check()?;

        // Attached-device motion propagates through the game's children while
        // Wine keeps its normal master-pointer events and implicit click grab.
        let mut selections = vec![mask(
            keyboard,
            XIEventMask::FOCUS_IN | XIEventMask::FOCUS_OUT,
        )];
        let mut positions = HashMap::new();
        for device in devices
            .iter()
            .filter(|d| d.type_ == DeviceType::SLAVE_POINTER && d.attachment == seat.deviceid)
        {
            let mut position = PointerPosition::default();
            for class in &device.classes {
                if let xinput::DeviceClassData::Valuator(axis) = &class.data {
                    if let Some(value) = position.axes.get_mut(usize::from(axis.number)) {
                        *value = Some((axis.value.integral, axis.value.frac));
                    }
                }
            }
            positions.insert(device.deviceid, position);
            selections.push(mask(
                device.deviceid,
                XIEventMask::MOTION | XIEventMask::BUTTON_RELEASE,
            ));
        }
        connection
            .xinput_xi_select_events(window, &selections)?
            .check()?;
        connection
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().event_mask(
                    EventMask::STRUCTURE_NOTIFY | EventMask::ENTER_WINDOW | EventMask::LEAVE_WINDOW,
                ),
            )?
            .check()?;

        let mut focus = connection.xinput_xi_get_focus(keyboard)?.reply()?.focus;
        while focus != window && focus != root && focus > 1 {
            focus = connection.query_tree(focus)?.reply()?.parent;
        }
        let mut under_pointer = root;
        while under_pointer != window && under_pointer != x11rb::NONE {
            under_pointer = connection
                .xinput_xi_query_pointer(under_pointer, seat.deviceid)?
                .reply()?
                .child;
        }
        let mut listener = Self {
            connection,
            window,
            root,
            pointer: seat.deviceid,
            keyboard,
            focused: focus == window,
            armed: false,
            pointer_inside: under_pointer == window,
            held: HashSet::new(),
            positions,
            dragging: false,
        };
        listener.update_seat()?;
        Ok(listener)
    }

    fn update_seat(&mut self) -> Result<()> {
        if self.focused != self.armed {
            // Normal master key selection diverts core key-up. Selecting an
            // attached-device button press can give this client an implicit grab.
            // Observe seat edges and qualify presses using the game's enter/leave
            // events. This also keeps the matching release when a drag exits it.
            let (keys, buttons) = if self.focused {
                (
                    XIEventMask::RAW_KEY_RELEASE,
                    XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE,
                )
            } else {
                (XIEventMask::default(), XIEventMask::default())
            };
            self.connection
                .xinput_xi_select_events(
                    self.root,
                    &[mask(self.keyboard, keys), mask(self.pointer, buttons)],
                )?
                .check()?;
            self.armed = self.focused;
        }
        Ok(())
    }

    fn cancel(
        &mut self,
        canceled: &mut HashSet<(xinput::DeviceId, u32)>,
        activity: &mut ReleaseActivity,
    ) {
        canceled.extend(self.held.drain());
        self.dragging = false;
        *activity = ReleaseActivity::default();
    }

    fn poll(&mut self, canceled: &mut HashSet<(xinput::DeviceId, u32)>) -> Result<ReleaseActivity> {
        let mut activity = ReleaseActivity::default();
        let mut devices_changed = false;
        let mut check_entry = None;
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
                    if !self.focused {
                        self.cancel(canceled, &mut activity);
                        check_entry = None;
                    }
                }
                Event::EnterNotify(e) | Event::LeaveNotify(e)
                    if e.detail != xproto::NotifyDetail::INFERIOR =>
                {
                    self.pointer_inside = e.response_type == xproto::ENTER_NOTIFY_EVENT;
                    let point = (i32::from(e.root_x), i32::from(e.root_y));
                    if self.pointer_inside {
                        // Motion outside the game was never selected. The next
                        // sample starts at this crossing, independent of old axes.
                        for position in self.positions.values_mut() {
                            position.entered_at = Some(point);
                        }
                    } else if check_entry.take().is_some_and(|entry| entry != point) {
                        activity.drag_started = true;
                        self.dragging = !self.held.is_empty();
                    }
                }
                Event::XinputRawKeyRelease(e) if self.focused => {
                    activity.released |= !e.flags.contains(xinput::KeyEventFlags::KEY_REPEAT);
                }
                Event::XinputRawButtonPress(e)
                    if self.focused && (self.pointer_inside || !self.held.is_empty()) =>
                {
                    if mouse_button(e.detail, e.flags) {
                        canceled.remove(&(e.sourceid, e.detail));
                        self.held.insert((e.sourceid, e.detail));
                    }
                }
                Event::XinputRawButtonRelease(e) if self.focused => {
                    if self.held.remove(&(e.sourceid, e.detail)) {
                        activity.released = true;
                        self.dragging &= !self.held.is_empty();
                    }
                }
                Event::XinputButtonRelease(e) if self.focused && self.pointer_inside => {
                    activity.released |= mouse_button(e.detail, e.flags)
                        && !canceled.contains(&(e.sourceid, e.detail));
                    let point = (e.root_x >> 16, e.root_y >> 16);
                    if check_entry.take().is_some_and(|entry| entry != point) {
                        activity.drag_started = true;
                        self.dragging = !self.held.is_empty();
                    }
                }
                Event::XinputMotion(e)
                    if e.valuator_mask.first().is_some_and(|axes| axes & 3 != 0)
                        && !e
                            .flags
                            .contains(xinput::PointerEventFlags::POINTER_EMULATED) =>
                {
                    if let Some(position) = self.positions.get_mut(&e.sourceid) {
                        let moved = position_changed(&mut position.axes, &e);
                        let entry = position.entered_at.take();
                        if self.focused && !self.held.is_empty() && !self.dragging {
                            if entry.is_some() {
                                check_entry = entry;
                            } else if moved {
                                activity.drag_started = true;
                                self.dragging = true;
                                check_entry = None;
                            }
                        }
                    }
                }
                Event::UnmapNotify(_) | Event::DestroyNotify(_) => {
                    self.focused = false;
                    self.cancel(canceled, &mut activity);
                    check_entry = None;
                }
                Event::XinputHierarchy(_) => devices_changed = true,
                _ => {}
            }
        }
        if devices_changed {
            self.cancel(canceled, &mut activity);
            *self = Self::open(self.window)?;
        } else {
            if let Some(entry) = check_entry {
                // An attached device can report its master's previous screen
                // position on the very first move after entry.
                let p = self
                    .connection
                    .xinput_xi_query_pointer(self.root, self.pointer)?
                    .reply()?;
                if entry != (p.root_x >> 16, p.root_y >> 16) {
                    activity.drag_started = true;
                    self.dragging = !self.held.is_empty();
                }
            }
            self.update_seat()?;
        }
        activity.dragging = self.dragging;
        Ok(activity)
    }
}

fn mouse_button(detail: u32, flags: xinput::PointerEventFlags) -> bool {
    matches!(detail, 1..=3 | 8..) && !flags.contains(xinput::PointerEventFlags::POINTER_EMULATED)
}

fn position_changed(position: &mut [Option<(i32, u32)>; 2], motion: &xinput::MotionEvent) -> bool {
    // XI2 includes the updated axes in bit order. X/Y are the first two
    // pointer axes. Scroll and pressure can also generate motion events.
    let axes = motion.valuator_mask.first().copied().unwrap_or_default();
    let mut values = motion.axisvalues.iter();
    let mut moved = false;
    for (number, previous) in position.iter_mut().enumerate() {
        if axes & (1 << number) == 0 {
            continue;
        }
        if let Some(value) = values.next() {
            let next = (value.integral, value.frac);
            moved |= previous.replace(next).is_some_and(|old| old != next);
        }
    }
    moved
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
                        | EventMask::BUTTON_RELEASE
                        | EventMask::POINTER_MOTION,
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
        let game_drag_motion = std::cell::Cell::new(false);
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
                    Event::MotionNotify(e)
                        if e.event == child && e.state.contains(xproto::KeyButMask::BUTTON1) =>
                    {
                        game_drag_motion.set(true);
                    }
                    _ => {}
                }
            }
            Ok(deliveries)
        };
        let observe =
            |input: &mut ReleaseInput, window: Option<Window>| -> Result<ReleaseActivity> {
                if let Some(listener) = &input.listener {
                    listener.connection.sync()?;
                }
                input.poll(window.map(u64::from))
            };
        let poll = |input: &mut ReleaseInput, window: Option<Window>| -> Result<bool> {
            Ok(observe(input, window)?.released)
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

        let motion = |x, y| {
            c.xtest_fake_input(xproto::MOTION_NOTIFY_EVENT, 0, 0, root, x, y, 0)?
                .check()
        };
        let idle = ReleaseActivity::default();
        let start = ReleaseActivity {
            drag_started: true,
            dragging: true,
            ..idle
        };
        let dragging = ReleaseActivity {
            dragging: true,
            ..idle
        };
        let up = ReleaseActivity {
            released: true,
            ..idle
        };
        motion(40, 40)?;
        assert_eq!(observe(&mut input, Some(game))?, idle, "hover");
        send(BUTTON_PRESS_EVENT, 1)?;
        motion(40, 40)?;
        assert_eq!(observe(&mut input, Some(game))?, idle, "stationary press");
        motion(55, 46)?;
        assert_eq!(observe(&mut input, Some(game))?, start, "first held motion");
        received()?;
        assert!(
            game_drag_motion.get(),
            "game receives its held-button motion"
        );
        assert_eq!(
            observe(&mut input, Some(game))?,
            dragging,
            "paused mid-drag"
        );
        send(BUTTON_PRESS_EVENT, 8)?;
        send(BUTTON_RELEASE_EVENT, 1)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            ReleaseActivity {
                released: true,
                ..dragging
            },
            "chord still held"
        );
        motion(270, 55)?;
        send(BUTTON_RELEASE_EVENT, 8)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            up,
            "drag ends outside game"
        );
        motion(120, 45)?;
        send(BUTTON_PRESS_EVENT, 1)?;
        motion(275, 45)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            start,
            "first movement leaves game"
        );
        send(BUTTON_RELEASE_EVENT, 1)?;
        assert_eq!(observe(&mut input, Some(game))?, up);
        motion(130, 45)?;
        send(BUTTON_PRESS_EVENT, 3)?;
        motion(280, 45)?;
        send(BUTTON_RELEASE_EVENT, 3)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            ReleaseActivity {
                drag_started: true,
                ..up
            },
            "complete drag ending across boundary between polls"
        );
        motion(282, 45)?;
        motion(125, 43)?;
        send(BUTTON_PRESS_EVENT, 1)?;
        motion(125, 43)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            idle,
            "stationary motion after entering game"
        );
        send(BUTTON_RELEASE_EVENT, 1)?;
        assert_eq!(observe(&mut input, Some(game))?, up);
        motion(60, 55)?;
        send(BUTTON_PRESS_EVENT, 2)?;
        motion(65, 55)?;
        send(BUTTON_RELEASE_EVENT, 2)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            ReleaseActivity {
                drag_started: true,
                ..up
            },
            "entire drag between polls"
        );
        assert_eq!(observe(&mut input, Some(game))?, idle);
        motion(265, 45)?;
        send(BUTTON_PRESS_EVENT, 1)?;
        motion(65, 65)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            idle,
            "drag originated outside game"
        );
        send(BUTTON_RELEASE_EVENT, 1)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            idle,
            "unrelated drag ended over game"
        );
        send(BUTTON_PRESS_EVENT, 3)?;
        motion(70, 70)?;
        assert_eq!(observe(&mut input, Some(game))?, start);
        focus(other)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            idle,
            "focus loss cancels drag"
        );
        send(BUTTON_RELEASE_EVENT, 3)?;
        focus(child)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            idle,
            "release while unfocused"
        );
        send(BUTTON_PRESS_EVENT, 1)?;
        motion(74, 70)?;
        assert_eq!(observe(&mut input, Some(game))?, start);
        focus(other)?;
        focus(child)?;
        send(BUTTON_RELEASE_EVENT, 1)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            idle,
            "canceled drag released after refocus"
        );
        send(BUTTON_PRESS_EVENT, 1)?;
        motion(75, 70)?;
        assert_eq!(observe(&mut input, Some(game))?, start);
        assert_eq!(observe(&mut input, None)?, idle, "disarming cancels drag");
        send(BUTTON_RELEASE_EVENT, 1)?;
        assert_eq!(observe(&mut input, Some(game))?, idle);

        send(BUTTON_PRESS_EVENT, 1)?;
        motion(77, 70)?;
        assert_eq!(observe(&mut input, Some(game))?, start);
        focus(other)?;
        motion(265, 70)?;
        assert_eq!(observe(&mut input, Some(other))?, idle);
        send(BUTTON_RELEASE_EVENT, 1)?;
        assert_eq!(
            observe(&mut input, Some(other))?,
            idle,
            "old drag released over replacement"
        );
        focus(child)?;
        motion(70, 70)?;
        assert_eq!(observe(&mut input, Some(game))?, idle);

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
