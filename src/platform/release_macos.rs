use super::{GameInput, ReleaseActivity};
use anyhow::{ensure, Context, Result};
use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopRunResult, CFRunLoopSource, CFString,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType, CGMouseButton, CGPreflightListenEventAccess,
};
use std::{cell::Cell, ffi::c_void, ptr::NonNull, rc::Rc};

const GAME_EVENTS: u64 = (1 << CGEventType::KeyDown.0)
    | (1 << CGEventType::KeyUp.0)
    | (1 << CGEventType::LeftMouseDown.0)
    | (1 << CGEventType::RightMouseDown.0)
    | (1 << CGEventType::OtherMouseDown.0)
    | (1 << CGEventType::LeftMouseDragged.0)
    | (1 << CGEventType::RightMouseDragged.0)
    | (1 << CGEventType::OtherMouseDragged.0)
    | (1 << CGEventType::LeftMouseUp.0)
    | (1 << CGEventType::RightMouseUp.0)
    | (1 << CGEventType::OtherMouseUp.0)
    | (1 << CGEventType::ScrollWheel.0)
    | (1 << CGEventType::FlagsChanged.0);

// IOKit's IOLLEvent.h also distinguishes the left/right keys and the physical
// Caps Lock key. Its ordinary AlphaShift flag is the latched lock setting.
const HELD_MODIFIERS: u64 = CGEventFlags::MaskShift.0
    | CGEventFlags::MaskControl.0
    | CGEventFlags::MaskAlternate.0
    | CGEventFlags::MaskCommand.0
    | CGEventFlags::MaskHelp.0
    | CGEventFlags::MaskSecondaryFn.0
    | 0x0000_20ff // NX_DEVICE modifier bits
    | 0x0100_0000; // NX_ALPHASHIFT_STATELESS_MASK

struct TapState {
    held: Cell<u64>,
    input: Cell<GameInput>,
}

impl TapState {
    fn note_modifiers(&self, flags: CGEventFlags) {
        let held = flags.0 & HELD_MODIFIERS;
        let previous = self.held.replace(held);
        if previous & !held != 0 && held & !previous == 0 {
            let mut input = self.input.get();
            input.activity.released = true;
            input.activity.key_released = true;
            self.input.set(input);
        }
    }

    fn note_mouse(&self, kind: CGEventType, event: &CGEvent) {
        let mut input = self.input.get();
        if matches!(
            kind,
            CGEventType::LeftMouseDragged
                | CGEventType::RightMouseDragged
                | CGEventType::OtherMouseDragged
        ) && (input.buttons == 0 || input.activity.dragging)
        {
            return;
        }
        if kind == CGEventType::ScrollWheel {
            let event = Some(event);
            let manual =
                CGEvent::integer_value_field(event, CGEventField::ScrollWheelEventMomentumPhase)
                    == 0;
            let vertical = [
                CGEventField::ScrollWheelEventDeltaAxis1,
                CGEventField::ScrollWheelEventPointDeltaAxis1,
                CGEventField::ScrollWheelEventFixedPtDeltaAxis1,
            ]
            .into_iter()
            .any(|field| CGEvent::double_value_field(event, field) != 0.);
            input.activity.wheel |= manual && vertical;
            self.input.set(input);
            return;
        }
        let button =
            CGEvent::integer_value_field(Some(event), CGEventField::MouseEventButtonNumber);
        let bit = u32::try_from(button)
            .ok()
            .and_then(|n| 1u32.checked_shl(n))
            .unwrap_or(0);
        let p = CGEvent::location(Some(event));
        match kind {
            CGEventType::LeftMouseDown
            | CGEventType::RightMouseDown
            | CGEventType::OtherMouseDown => {
                input.press(bit, [p.x, p.y]);
            }
            CGEventType::LeftMouseDragged
            | CGEventType::RightMouseDragged
            | CGEventType::OtherMouseDragged
                if input.buttons & bit != 0 =>
            {
                let moved =
                    CGEvent::integer_value_field(Some(event), CGEventField::MouseEventDeltaX) != 0
                        || CGEvent::integer_value_field(
                            Some(event),
                            CGEventField::MouseEventDeltaY,
                        ) != 0;
                input.moved([p.x, p.y], moved);
            }
            CGEventType::LeftMouseUp | CGEventType::RightMouseUp | CGEventType::OtherMouseUp => {
                input.release_buttons(bit, true);
                self.held
                    .set(CGEvent::flags(Some(event)).0 & HELD_MODIFIERS);
            }
            _ => return,
        }
        self.input.set(input);
    }
}

unsafe extern "C-unwind" fn observe(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    info: *mut c_void,
) -> *mut CGEvent {
    if matches!(
        kind,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    ) {
        return event.as_ptr();
    }
    let value = Some(event.as_ref());
    if CGEvent::integer_value_field(value, CGEventField::EventSourceStateID)
        != i64::from(CGEventSourceStateID::HIDSystemState.0)
    {
        return event.as_ptr();
    }
    // The state lives until both the source and the port have been invalidated.
    // This callback runs exclusively on the worker's run loop.
    let state = &*info.cast::<TapState>();
    if kind == CGEventType::FlagsChanged {
        state.note_modifiers(CGEvent::flags(value));
    } else if matches!(kind, CGEventType::KeyUp | CGEventType::KeyDown) {
        if CGEvent::integer_value_field(value, CGEventField::KeyboardEventAutorepeat) == 0 {
            let mut input = state.input.get();
            let key = CGEvent::integer_value_field(value, CGEventField::KeyboardEventKeycode);
            if let Ok(key) = u32::try_from(key) {
                input.key(key, kind == CGEventType::KeyDown);
            }
            state.input.set(input);
        }
    } else {
        state.note_mouse(kind, event.as_ref());
    }
    event.as_ptr()
}

pub(super) struct Monitor {
    window: xcap::Window,
    pid: i32,
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
    mode: CFRetained<CFString>,
    state: Rc<TapState>,
}

impl Monitor {
    pub(super) fn new(game: u64) -> Result<Self> {
        ensure!(
            CGPreflightListenEventAccess(),
            "macOS Input Monitoring access is unavailable"
        );
        let window = xcap::Window::all()?
            .into_iter()
            .find(|window| window.id().ok().map(u64::from) == Some(game))
            .context("game window closed before input monitoring started")?;
        let pid = i32::try_from(window.pid()?)?;
        let run_loop = CFRunLoop::current().context("open macOS input run loop")?;
        let state = Rc::new(TapState {
            held: Cell::new(
                CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).0 & HELD_MODIFIERS,
            ),
            input: Cell::default(),
        });
        // Quartz routes only events delivered to this game process to the tap.
        let port = unsafe {
            CGEvent::tap_create_for_pid(
                pid,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                GAME_EVENTS,
                Some(observe),
                Rc::as_ptr(&state).cast_mut().cast(),
            )
        }
        .context("open macOS game release observer")?;
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)
            .context("open macOS input event source")?;
        // Only the explicit drain below can dispatch our callbacks. AppKit
        // queries may run their own sources while we examine the input state.
        let mode = CFString::from_str("com.overexile.game-input");
        run_loop.add_source(Some(&source), Some(&mode));
        CGEvent::tap_enable(&port, true);
        Ok(Self {
            window,
            pid,
            port,
            source,
            mode,
            state,
        })
    }

    pub(super) fn take_activity(&self) -> Result<ReleaseActivity> {
        while CFRunLoop::run_in_mode(Some(&self.mode), 0.0, true)
            == CFRunLoopRunResult::HandledSource
        {}
        ensure!(
            self.port.is_valid() && CGEvent::tap_is_enabled(&self.port),
            "macOS game release observer was disabled"
        );
        let mut input = self.state.input.get();
        let focused =
            if input.activity.released || input.activity.wheel || input.activity.drag_started {
                self.window.is_focused()?
            } else if input.buttons == 0 {
                true
            } else if let Some(app) =
                NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)
            {
                // A held button only needs its owner's active state. XCap also
                // enumerates windows to resolve that owner on each focus query.
                app.isActive()
            } else {
                self.window.is_focused()?
            };
        if !focused {
            input = GameInput::default();
        }
        // A button may be released over another app while the game stays
        // frontmost. Quartz only delivers that up event to its recipient.
        let mut held = input.buttons;
        while held != 0 {
            let n = held.trailing_zeros();
            if !CGEventSource::button_state(CGEventSourceStateID::HIDSystemState, CGMouseButton(n))
            {
                input.release_buttons(1 << n, false);
            }
            held &= held - 1;
        }
        let activity = input.take_activity();
        self.state.input.set(input);
        Ok(activity)
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.source.invalidate();
        self.port.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_releases_survive_chords_and_ignore_the_caps_lock_toggle() {
        let state = TapState {
            held: Cell::new(0),
            input: Cell::default(),
        };
        let left_shift = CGEventFlags(CGEventFlags::MaskShift.0 | 0x2);
        let both_shifts = CGEventFlags(left_shift.0 | 0x4);
        state.note_modifiers(left_shift);
        state.note_modifiers(both_shifts);
        assert!(!state.input.get().activity.released);
        state.note_modifiers(left_shift);
        assert!(state.input.take().activity.released);
        state.note_modifiers(CGEventFlags::empty());
        assert!(state.input.take().activity.released);
        state.note_modifiers(CGEventFlags::MaskAlphaShift);
        state.note_modifiers(CGEventFlags::empty());
        assert!(!state.input.get().activity.released);
    }
}
