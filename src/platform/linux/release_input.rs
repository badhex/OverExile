use crate::platform::tree_shortcut::{Bindings, ALT, CTRL, SHIFT, SUPER};
use crate::platform::{in_pan_corner, ReleaseActivity};
use anyhow::{ensure, Context, Result};
use overexile::overlay::Viewport;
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

    pub fn poll(
        &mut self,
        game_window: Option<u64>,
        binding: Bindings,
        pan_view: Option<Viewport>,
    ) -> Result<ReleaseActivity> {
        let window = game_window.map(Window::try_from).transpose()?;
        if self.listener.as_ref().map(|l| l.window) != window {
            self.disarm();
            self.listener = window.map(GameListener::open).transpose()?;
        }
        let Some(listener) = &mut self.listener else {
            return Ok(ReleaseActivity::default());
        };
        let result = listener.poll(&mut self.canceled, binding, pan_view);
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
    in_pan_corner: bool,
    held: HashSet<(xinput::DeviceId, u32)>,
    keys: HashSet<(xinput::DeviceId, u32)>,
    keymap: Vec<u32>,
    positions: HashMap<xinput::DeviceId, PointerPosition>,
    dragging: bool,
}

#[derive(Default)]
struct PointerPosition {
    axes: [Option<(i32, u32)>; 2],
    entered_at: Option<(i32, i32)>,
    scroll_axes: Vec<(u16, (i32, u32))>,
}

fn mask(deviceid: xinput::DeviceId, events: XIEventMask) -> xinput::EventMask {
    xinput::EventMask {
        deviceid,
        mask: vec![events],
    }
}

// Translate the base keysym in the server's actual keymap to PoE's virtual key.
fn keysyms(connection: &RustConnection) -> Result<Vec<u32>> {
    let setup = connection.setup();
    let first = setup.min_keycode;
    let mapping = connection
        .get_keyboard_mapping(first, setup.max_keycode - first + 1)?
        .reply()?;
    let mut keys = vec![0; usize::from(first)];
    keys.extend(
        mapping
            .keysyms
            .chunks(usize::from(mapping.keysyms_per_keycode).max(1))
            .map(|s| s[0]),
    );
    Ok(keys)
}

fn game_key(sym: u32) -> Option<u16> {
    Some(match sym {
        0x61..=0x7a => (sym - 32) as u16,
        0x41..=0x5a | 0x30..=0x39 | 0x20 => sym as u16,
        0xffbe..=0xffd5 => (sym - 0xffbe + 112) as u16,
        0xffb0..=0xffb9 => (sym - 0xffb0 + 96) as u16,
        0xff1b => 27,
        0xff08 => 8,
        0xff09 => 9,
        0xff0d | 0xff8d => 13,
        0xffff => 46,
        0xff63 => 45,
        0xff50 => 36,
        0xff57 => 35,
        0xff55 => 33,
        0xff56 => 34,
        0xff51 => 37,
        0xff52 => 38,
        0xff53 => 39,
        0xff54 => 40,
        0xffaa => 106,
        0xffab => 107,
        0xffad => 109,
        0xffae => 110,
        0xffaf => 111,
        0x3b => 186,
        0x3d => 187,
        0x2c => 188,
        0x2d => 189,
        0x2e => 190,
        0x2f => 191,
        0x60 => 192,
        0x5b => 219,
        0x5c => 220,
        0x5d => 221,
        0x27 => 222,
        _ => return None,
    })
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
                    if device.classes.iter().any(|c| matches!(&c.data,
                        xinput::DeviceClassData::Scroll(scroll) if scroll.number == axis.number && scroll.scroll_type == xinput::ScrollType::VERTICAL)) {
                        position.scroll_axes.push((axis.number, (axis.value.integral, axis.value.frac)));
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
        // Button ownership must be known before the press that activates
        // this window. Accept only starts under its pointer, and require
        // focus before reporting any interaction to the capture scheduler.
        connection
            .xinput_xi_select_events(
                root,
                &[mask(
                    seat.deviceid,
                    XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE,
                )],
            )?
            .check()?;
        let keymap = keysyms(&connection)?;
        let mut listener = Self {
            connection,
            window,
            root,
            pointer: seat.deviceid,
            keyboard,
            focused: focus == window,
            armed: false,
            pointer_inside: under_pointer == window,
            in_pan_corner: false,
            held: HashSet::new(),
            keys: HashSet::new(),
            keymap,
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
            let keys = if self.focused {
                XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_KEY_RELEASE
            } else {
                XIEventMask::default()
            };
            self.connection
                .xinput_xi_select_events(self.root, &[mask(self.keyboard, keys)])?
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
        self.keys.clear();
        self.dragging = false;
        *activity = ReleaseActivity::default();
    }

    fn poll(
        &mut self,
        canceled: &mut HashSet<(xinput::DeviceId, u32)>,
        binding: Bindings,
        pan_view: Option<Viewport>,
    ) -> Result<ReleaseActivity> {
        let mut activity = ReleaseActivity {
            in_pan_corner: pan_view.is_some() && self.in_pan_corner,
            ..Default::default()
        };
        let mut devices_changed = false;
        let mut check_entry = None;
        // The attached device reports the preceding master position. Resolve each
        // move at the next one (or once at the end), preserving intervening releases.
        let mut pending_motion: Option<bool> = None;
        let resolve_position =
            |activity: &mut ReleaseActivity, pending: &mut Option<bool>, view, x, y| {
                let inside = in_pan_corner(view, f64::from(x) / 65536., f64::from(y) / 65536.);
                activity.observe_pan_corner(inside);
                if pending.take() == Some(true) {
                    activity.corner_blocks_refresh = false;
                }
            };
        while let Some(event) = self.connection.poll_for_event()? {
            if event.response_type() & 0x80 != 0 {
                continue;
            }
            let mut released = false;
            let mut wheel = false;
            match event {
                Event::MappingNotify(_) => self.keymap = keysyms(&self.connection)?,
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
                        pending_motion = None;
                        check_entry = None;
                    }
                }
                Event::EnterNotify(e) | Event::LeaveNotify(e)
                    if e.detail != xproto::NotifyDetail::INFERIOR =>
                {
                    self.pointer_inside = e.response_type == xproto::ENTER_NOTIFY_EVENT;
                    pending_motion = None;
                    let point = (i32::from(e.root_x), i32::from(e.root_y));
                    activity.observe_pan_corner(
                        self.focused
                            && self.pointer_inside
                            && pan_view.is_some_and(|view| {
                                in_pan_corner(view, f64::from(e.root_x), f64::from(e.root_y))
                            }),
                    );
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
                Event::XinputRawKeyPress(e) if self.focused => {
                    if !e.flags.contains(xinput::KeyEventFlags::KEY_REPEAT)
                        && self.keys.insert((e.sourceid, e.detail))
                    {
                        if let Some(key) = self
                            .keymap
                            .get(e.detail as usize)
                            .copied()
                            .and_then(game_key)
                            .filter(|key| binding.watches(*key))
                        {
                            let modifiers = self
                                .keys
                                .iter()
                                .filter_map(|(_, k)| self.keymap.get(*k as usize))
                                .fold(0, |mods, sym| {
                                    mods | match *sym {
                                        0xffe1 | 0xffe2 => SHIFT,
                                        0xffe3 | 0xffe4 => CTRL,
                                        0xffe9 | 0xffea | 0xfe03 => ALT,
                                        0xffeb | 0xffec | 0xffe7 | 0xffe8 => SUPER,
                                        _ => 0,
                                    }
                                });
                            binding.record(&mut activity, key, modifiers);
                        }
                    }
                }
                Event::XinputRawKeyRelease(e) if self.focused => {
                    if !e.flags.contains(xinput::KeyEventFlags::KEY_REPEAT)
                        && self.keys.remove(&(e.sourceid, e.detail))
                    {
                        released = true;
                        activity.key_released = true;
                    }
                }
                Event::XinputRawButtonPress(e)
                    if self.pointer_inside || (self.focused && !self.held.is_empty()) =>
                {
                    if matches!(e.detail, 4 | 5)
                        && !e
                            .flags
                            .contains(xinput::PointerEventFlags::POINTER_EMULATED)
                    {
                        if self.focused && self.pointer_inside {
                            wheel = true;
                        }
                    } else if mouse_button(e.detail, e.flags) {
                        canceled.remove(&(e.sourceid, e.detail));
                        self.held.insert((e.sourceid, e.detail));
                    }
                }
                Event::XinputRawButtonRelease(e) => {
                    if self.held.remove(&(e.sourceid, e.detail)) {
                        if self.focused {
                            released = true;
                        }
                        self.dragging &= !self.held.is_empty();
                    }
                }
                Event::XinputButtonRelease(e) if self.focused && self.pointer_inside => {
                    if mouse_button(e.detail, e.flags)
                        && self.held.remove(&(e.sourceid, e.detail))
                        && !canceled.contains(&(e.sourceid, e.detail))
                    {
                        released = true;
                    }
                    self.dragging &= !self.held.is_empty();
                    let point = (e.root_x >> 16, e.root_y >> 16);
                    if check_entry.take().is_some_and(|entry| entry != point) {
                        activity.drag_started = true;
                        self.dragging = !self.held.is_empty();
                    }
                }
                Event::XinputMotion(e)
                    if !e
                        .flags
                        .contains(xinput::PointerEventFlags::POINTER_EMULATED) =>
                {
                    if let Some(position) = self.positions.get_mut(&e.sourceid) {
                        // XWayland can replay the valuators at the first pointer
                        // position after a surface crossing, including scrolling
                        // that happened on the other surface. Rebase that sample.
                        let entry_motion = position.entered_at.is_some()
                            && e.valuator_mask.first().is_some_and(|axes| axes & 3 != 0);
                        for (number, last) in &mut position.scroll_axes {
                            if let Some(value) = valuator(&e.valuator_mask, &e.axisvalues, *number)
                            {
                                if !entry_motion
                                    && self.focused
                                    && self.pointer_inside
                                    && *last != value
                                {
                                    wheel = true;
                                }
                                *last = value;
                            }
                        }
                        if e.valuator_mask.first().is_some_and(|axes| axes & 3 != 0) {
                            if let Some(view) =
                                pan_view.filter(|_| self.focused && self.pointer_inside)
                            {
                                resolve_position(
                                    &mut activity,
                                    &mut pending_motion,
                                    view,
                                    e.root_x,
                                    e.root_y,
                                );
                                pending_motion = Some(false);
                            }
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
                }
                Event::UnmapNotify(_) | Event::DestroyNotify(_) => {
                    self.focused = false;
                    self.cancel(canceled, &mut activity);
                    pending_motion = None;
                    check_entry = None;
                }
                Event::XinputHierarchy(_) => devices_changed = true,
                _ => {}
            }
            if released {
                activity.record_release();
            }
            if wheel {
                activity.record_wheel();
            }
            if released || wheel {
                if let Some(after_move) = pending_motion.as_mut() {
                    *after_move = true;
                }
            }
        }
        if devices_changed {
            self.cancel(canceled, &mut activity);
            *self = Self::open(self.window)?;
        } else {
            if check_entry.is_some()
                || (pending_motion.is_some() && self.focused && self.pointer_inside)
            {
                // Resolve the final master position once per motion batch. Idle
                // iterations never query the pointer or read the screen.
                let p = self
                    .connection
                    .xinput_xi_query_pointer(self.root, self.pointer)?
                    .reply()?;
                if let Some(view) = pan_view
                    .filter(|_| pending_motion.is_some() && self.focused && self.pointer_inside)
                {
                    resolve_position(&mut activity, &mut pending_motion, view, p.root_x, p.root_y);
                }
                if check_entry.is_some_and(|entry| entry != (p.root_x >> 16, p.root_y >> 16)) {
                    activity.drag_started = true;
                    self.dragging = !self.held.is_empty();
                }
            }
            self.update_seat()?;
        }
        activity.dragging = self.dragging;
        self.in_pan_corner = activity.in_pan_corner;
        Ok(activity)
    }
}

fn mouse_button(detail: u32, flags: xinput::PointerEventFlags) -> bool {
    matches!(detail, 1..=3 | 8..) && !flags.contains(xinput::PointerEventFlags::POINTER_EMULATED)
}

/// XI2 packs only the axes identified by the mask into the value array.
fn valuator(mask: &[u32], values: &[xinput::Fp3232], number: u16) -> Option<(i32, u32)> {
    let word = usize::from(number / 32);
    let bit = 1u32 << (number % 32);
    let bits = *mask.get(word)?;
    if bits & bit == 0 {
        return None;
    }
    let preceding: u32 = mask[..word].iter().map(|m| m.count_ones()).sum();
    let value = values.get((preceding + (bits & (bit - 1)).count_ones()) as usize)?;
    Some((value.integral, value.frac))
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
    fn a_vertical_scroll_axis_uses_its_packed_valuator_position() {
        let axes = [1 | (1 << 29), 1 << 3];
        let values = [
            xinput::Fp3232 {
                integral: 1,
                frac: 0,
            },
            xinput::Fp3232 {
                integral: 2,
                frac: 0,
            },
            xinput::Fp3232 {
                integral: -1,
                frac: 0x80000000,
            },
        ];
        assert_eq!(valuator(&axes, &values, 35), Some((-1, 0x80000000)));
        assert_eq!(valuator(&axes, &values, 3), None);
        assert_eq!(valuator(&axes, &values[..2], 35), None);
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
                input.poll(
                    window.map(u64::from),
                    Bindings::for_game(overexile::game::Game::Poe2),
                    window.map(|id| Viewport {
                        x: if id == game { 0 } else { 240 },
                        y: 0,
                        width: 160,
                        height: 140,
                    }),
                )
            };
        let poll = |input: &mut ReleaseInput, window: Option<Window>| -> Result<bool> {
            Ok(observe(input, window)?.released)
        };
        // An activating press can precede FocusIn. The first drag after
        // switching back from the planner must work before any prior click.
        focus(other)?;
        point(child)?;
        let mut input = ReleaseInput::new()?;
        assert!(!poll(&mut input, Some(game))?);
        send(BUTTON_PRESS_EVENT, 1)?;
        focus(child)?;
        c.xtest_fake_input(xproto::MOTION_NOTIFY_EVENT, 0, 0, root, 70, 60, 0)?
            .check()?;
        let first_drag = observe(&mut input, Some(game))?;
        assert!(
            first_drag.drag_started && first_drag.dragging && !first_drag.released,
            "activating drag: {first_drag:?}"
        );
        send(BUTTON_RELEASE_EVENT, 1)?;
        assert!(poll(&mut input, Some(game))?);
        received()?;
        point(child)?;
        assert!(!poll(&mut input, Some(game))?);
        tap()?;
        assert!(poll(&mut input, Some(game))?, "tap completed between polls");
        assert!(!poll(&mut input, Some(game))?);
        assert_eq!(
            received()?,
            [(KEY_PRESS_EVENT, child), (KEY_RELEASE_EVENT, child)]
        );

        // The game receives the ordinary keys; only a first down is a shortcut.
        let code = |sym: u32| {
            input
                .listener
                .as_ref()
                .unwrap()
                .keymap
                .iter()
                .position(|&s| s == sym)
                .unwrap() as u8
        };
        let (p_key, esc, shift) = (code(u32::from(b'p')), code(0xff1b), code(0xffe1));
        send(KEY_PRESS_EVENT, p_key)?;
        assert_eq!(
            observe(&mut input, Some(game))?.tree_action,
            Some(crate::platform::tree_shortcut::TreeAction::Toggle)
        );
        send(KEY_RELEASE_EVENT, p_key)?;
        assert!(observe(&mut input, Some(game))?.key_released);
        send(KEY_PRESS_EVENT, shift)?;
        send(KEY_PRESS_EVENT, p_key)?;
        assert_eq!(observe(&mut input, Some(game))?.tree_action, None);
        send(KEY_RELEASE_EVENT, p_key)?;
        send(KEY_RELEASE_EVENT, shift)?;
        send(KEY_PRESS_EVENT, esc)?;
        assert_eq!(
            observe(&mut input, Some(game))?.tree_action,
            Some(crate::platform::tree_shortcut::TreeAction::Close)
        );
        send(KEY_RELEASE_EVENT, esc)?;
        observe(&mut input, Some(game))?;
        assert_eq!(received()?.len(), 8);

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
        for wheel in [4, 5] {
            send(BUTTON_PRESS_EVENT, wheel)?;
            let tick = observe(&mut input, Some(game))?;
            assert_ne!(tick, ReleaseActivity::default(), "vertical wheel {wheel}");
            assert!(!tick.drag_started && !tick.dragging);
            send(BUTTON_RELEASE_EVENT, wheel)?;
            assert_eq!(
                observe(&mut input, Some(game))?,
                ReleaseActivity::default(),
                "one refresh per detent"
            );
            assert_eq!(
                received()?,
                [(BUTTON_PRESS_EVENT, child), (BUTTON_RELEASE_EVENT, child)]
            );
        }
        for tilt in [6, 7] {
            click(tilt)?;
        }
        point(game)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            ReleaseActivity::default(),
            "horizontal scroll and hover"
        );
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
        click(4)?;
        assert_eq!(
            observe(&mut input, Some(game))?,
            ReleaseActivity::default(),
            "wheel in an unrelated window"
        );
        click(1)?;
        assert!(
            !poll(&mut input, Some(game))?,
            "button in an unrelated window"
        );
        tap()?;
        let key = observe(&mut input, Some(game))?;
        assert!(
            key.released && key.key_released,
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
        for (x, y) in [(0, 0), (159, 0), (0, 139), (159, 139)] {
            motion(x, y)?;
            let entry = observe(&mut input, Some(game))?;
            assert!(
                entry.entered_pan_corner && entry.in_pan_corner,
                "corner {x},{y}: {entry:?}"
            );
            assert!(!entry.released && !entry.wheel && !entry.drag_started);
            assert!(
                !observe(&mut input, Some(game))?.entered_pan_corner,
                "parked pointer"
            );
            motion(40, 40)?;
            assert_eq!(observe(&mut input, Some(game))?, idle, "leaving a corner");
        }
        motion(159, 70)?;
        assert_eq!(observe(&mut input, Some(game))?, idle, "middle of an edge");
        motion(159, 139)?;
        motion(40, 40)?;
        let visit = observe(&mut input, Some(game))?;
        assert!(visit.entered_pan_corner && !visit.in_pan_corner && !visit.released);
        motion(159, 139)?;
        motion(40, 40)?;
        click(1)?;
        let after = observe(&mut input, Some(game))?;
        assert!(after.entered_pan_corner && after.released && !after.corner_blocks_refresh);
        click(1)?;
        motion(159, 139)?;
        motion(40, 40)?;
        let before = observe(&mut input, Some(game))?;
        assert!(before.entered_pan_corner && before.released && before.corner_blocks_refresh);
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
