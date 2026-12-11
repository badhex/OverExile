use anyhow::{ensure, Context, Result};
use objc2_core_foundation::{
    kCFRunLoopDefaultMode, CFMachPort, CFRetained, CFRunLoop, CFRunLoopRunResult, CFRunLoopSource,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapOptions,
    CGEventTapPlacement, CGEventTapProxy, CGEventType, CGPreflightListenEventAccess,
};
use std::{cell::Cell, ffi::c_void, ptr::NonNull, rc::Rc};

const RELEASE_EVENTS: u64 = (1 << CGEventType::KeyUp.0)
    | (1 << CGEventType::LeftMouseUp.0)
    | (1 << CGEventType::RightMouseUp.0)
    | (1 << CGEventType::OtherMouseUp.0)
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
    released: Cell<bool>,
}

impl TapState {
    fn note(&self, kind: CGEventType, flags: CGEventFlags, repeat: bool) {
        let held = flags.0 & HELD_MODIFIERS;
        let previous = self.held.replace(held);
        let released = match kind {
            CGEventType::FlagsChanged => previous & !held != 0 && held & !previous == 0,
            CGEventType::KeyUp => !repeat,
            CGEventType::LeftMouseUp | CGEventType::RightMouseUp | CGEventType::OtherMouseUp => {
                true
            }
            _ => false,
        };
        if released {
            self.released.set(true);
        }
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
    let repeat = kind == CGEventType::KeyUp
        && CGEvent::integer_value_field(value, CGEventField::KeyboardEventAutorepeat) != 0;
    state.note(kind, CGEvent::flags(value), repeat);
    event.as_ptr()
}

pub(super) struct Monitor {
    window: xcap::Window,
    port: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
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
            released: Cell::new(false),
        });
        // Quartz routes only events delivered to this game process to the tap.
        let port = unsafe {
            CGEvent::tap_create_for_pid(
                pid,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                RELEASE_EVENTS,
                Some(observe),
                Rc::as_ptr(&state).cast_mut().cast(),
            )
        }
        .context("open macOS game release observer")?;
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)
            .context("open macOS input event source")?;
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
        CGEvent::tap_enable(&port, true);
        Ok(Self {
            window,
            port,
            source,
            state,
        })
    }

    pub(super) fn take_release(&self) -> Result<bool> {
        while CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.0, true)
            == CFRunLoopRunResult::HandledSource
        {}
        ensure!(
            self.port.is_valid() && CGEvent::tap_is_enabled(&self.port),
            "macOS game release observer was disabled"
        );
        Ok(self.state.released.replace(false) && self.window.is_focused()?)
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
            released: Cell::new(false),
        };
        let left_shift = CGEventFlags(CGEventFlags::MaskShift.0 | 0x2);
        let both_shifts = CGEventFlags(left_shift.0 | 0x4);
        state.note(CGEventType::FlagsChanged, left_shift, false);
        state.note(CGEventType::FlagsChanged, both_shifts, false);
        assert!(!state.released.get());
        state.note(CGEventType::FlagsChanged, left_shift, false);
        assert!(state.released.replace(false));
        state.note(CGEventType::FlagsChanged, CGEventFlags::empty(), false);
        assert!(state.released.replace(false));
        state.note(
            CGEventType::FlagsChanged,
            CGEventFlags::MaskAlphaShift,
            false,
        );
        state.note(CGEventType::FlagsChanged, CGEventFlags::empty(), false);
        assert!(!state.released.get());
    }
}
