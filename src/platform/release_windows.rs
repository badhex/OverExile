use super::{GameInput, ReleaseActivity, Viewport};
use crate::platform::in_pan_corner;
use crate::platform::tree_shortcut::{Bindings, ALT, CTRL, SHIFT, SUPER};
use anyhow::{ensure, Context, Result};
use std::{
    cell::OnceCell,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WAIT_OBJECT_0, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateEventW, SetEvent, INFINITE},
    },
    UI::WindowsAndMessaging::*,
};

// Both low-level callbacks execute on the thread that installed them.
thread_local! {
    static WATCH: OnceCell<(HWND, Bindings, Arc<Mutex<GameInput>>)> = const { OnceCell::new() };
}

fn with_input(note: impl FnOnce(HWND, Bindings, &mut GameInput)) {
    WATCH.with(|watch| {
        if let Some((game, binding, input)) = watch.get() {
            if let Ok(mut input) = input.lock() {
                note(*game, *binding, &mut input);
            }
        }
    });
}

fn mouse_targets_game(game: HWND, point: POINT) -> bool {
    // A captured drag belongs to the capturing window, even off its edge.
    // For ordinary clicks, exclude other windows that don't take focus.
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(0, &mut info) } == 0 {
        return false;
    }
    let recipient = if info.hwndCapture.is_null() {
        unsafe { WindowFromPoint(point) }
    } else {
        info.hwndCapture
    };
    unsafe { GetAncestor(recipient, GA_ROOT) == game }
}

unsafe extern "system" fn keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && matches!(
            message as u32,
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP
        )
    {
        // For HC_ACTION, lParam points to the documented low-level hook structure.
        if (*(data as *const KBDLLHOOKSTRUCT)).flags & LLKHF_INJECTED == 0 {
            with_input(|game, binding, input| {
                if GetForegroundWindow() == game {
                    let key = (*(data as *const KBDLLHOOKSTRUCT)).vkCode;
                    if input.key(key, matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN))
                        && binding.watches(key as u16)
                    {
                        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
                        let held = |vk| GetAsyncKeyState(i32::from(vk)) < 0;
                        let modifiers = u8::from(held(VK_SHIFT)) * SHIFT
                            | u8::from(held(VK_CONTROL)) * CTRL
                            | u8::from(held(VK_MENU)) * ALT
                            | u8::from(held(VK_LWIN) || held(VK_RWIN)) * SUPER;
                        binding.record(&mut input.activity, key as u16, modifiers);
                    }
                } else {
                    *input = GameInput::default();
                }
            });
        }
    }
    CallNextHookEx(null_mut(), code, message, data)
}

enum MouseAction {
    Move,
    Wheel,
    Down(u32),
    Up(u32),
}

impl MouseAction {
    fn from_message(message: u32, mouse_data: u32) -> Option<Self> {
        let extra = ((mouse_data >> 16) & u32::from(XBUTTON1 | XBUTTON2)) << 3;
        Some(match message {
            WM_MOUSEMOVE => Self::Move,
            WM_MOUSEWHEEL if (mouse_data >> 16) != 0 => Self::Wheel,
            WM_LBUTTONDOWN => Self::Down(1),
            WM_LBUTTONUP => Self::Up(1),
            WM_RBUTTONDOWN => Self::Down(2),
            WM_RBUTTONUP => Self::Up(2),
            WM_MBUTTONDOWN => Self::Down(4),
            WM_MBUTTONUP => Self::Up(4),
            WM_XBUTTONDOWN if extra != 0 => Self::Down(extra),
            WM_XBUTTONUP if extra != 0 => Self::Up(extra),
            _ => return None,
        })
    }

    fn note(self, game: HWND, input: &mut GameInput, point: POINT) {
        // The press that activates the game can arrive before the foreground
        // notification. Keep its origin so the very first movement counts.
        let position = [f64::from(point.x), f64::from(point.y)];
        if matches!(self, Self::Move) {
            // Ordinary hover needs only the coordinate test. Consult window
            // ownership at a corner so another app or a web control cannot pan.
            input.activity.observe_pan_corner(
                input
                    .pan_view
                    .is_some_and(|view| in_pan_corner(view, position[0], position[1]))
                    && unsafe { GetForegroundWindow() } == game
                    && mouse_targets_game(game, point),
            );
            if input.buttons == 0 {
                return;
            }
        }
        match self {
            Self::Down(buttons) => {
                if mouse_targets_game(game, point) {
                    input.press(buttons, position);
                } else {
                    input.clear_buttons(buttons);
                }
            }
            _ if unsafe { GetForegroundWindow() } != game => *input = GameInput::default(),
            Self::Move => input.moved(position, false),
            Self::Wheel => {
                if mouse_targets_game(game, point) {
                    input.activity.record_wheel();
                }
            }
            Self::Up(buttons) => input.release_buttons(buttons, mouse_targets_game(game, point)),
        }
    }
}

unsafe extern "system" fn mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = &*(data as *const MSLLHOOKSTRUCT);
        if event.flags & LLMHF_INJECTED == 0 {
            if let Some(action) = MouseAction::from_message(message as u32, event.mouseData) {
                with_input(|game, _, input| action.note(game, input, event.pt));
            }
        }
    }
    CallNextHookEx(null_mut(), code, message, data)
}

struct Hook(HHOOK);

impl Hook {
    fn install(kind: WINDOWS_HOOK_ID, callback: HOOKPROC) -> io::Result<Self> {
        let handle = unsafe { SetWindowsHookExW(kind, callback, GetModuleHandleW(null()), 0) };
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe { UnhookWindowsHookEx(self.0) };
    }
}

pub(super) struct Monitor {
    game: u64,
    input: Arc<Mutex<GameInput>>,
    stop: Arc<OwnedHandle>,
    worker: Option<JoinHandle<()>>,
}

impl Monitor {
    pub(super) fn new(game: u64, binding: Bindings) -> Result<Self> {
        let stop = unsafe { CreateEventW(null(), 1, 0, null()) };
        if stop.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let stop = Arc::new(unsafe { OwnedHandle::from_raw_handle(stop) });
        let worker_stop = Arc::clone(&stop);
        let input = Arc::new(Mutex::new(GameInput::default()));
        let output = Arc::clone(&input);
        let (ready, started) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("game-releases".into())
            .spawn(move || {
                // Pump promptly on this thread so polling and capture never delay input.
                WATCH.with(|watch| {
                    let _ = watch.set((game as usize as HWND, binding, output));
                });
                let hooks = Hook::install(WH_KEYBOARD_LL, Some(keyboard))
                    .and_then(|keys| Ok((keys, Hook::install(WH_MOUSE_LL, Some(mouse))?)));
                let _hooks = match hooks {
                    Ok(hooks) => hooks,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                let handle = worker_stop.as_raw_handle();
                let mut message = MSG::default();
                unsafe {
                    while MsgWaitForMultipleObjectsEx(
                        1,
                        &handle,
                        INFINITE,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    ) == WAIT_OBJECT_0 + 1
                    {
                        // PeekMessage dispatches the sent hook callbacks. This thread owns no windows.
                        while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {}
                    }
                }
            })?;
        started
            .recv()
            .context("Windows input observer exited during setup")?
            .context("install Windows game release observer")?;
        Ok(Self {
            game,
            input,
            stop,
            worker: Some(worker),
        })
    }

    pub(super) fn take_activity(&self, pan_view: Option<Viewport>) -> Result<ReleaseActivity> {
        ensure!(
            self.worker
                .as_ref()
                .is_some_and(|worker| !worker.is_finished()),
            "Windows input observer stopped"
        );
        let mut input = self
            .input
            .lock()
            .ok()
            .context("Windows input observer stopped")?;
        input.watch_pan_corners(pan_view);
        if (input.activity.tree_action.is_some()
            || input.activity.last_guide.is_some()
            || input.activity.dragging
            || input.activity.released
            || input.activity.wheel
            || input.activity.drag_started)
            && unsafe { GetForegroundWindow() } != self.game as usize as HWND
        {
            *input = GameInput::default();
        }
        Ok(input.take_activity())
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn either_vertical_direction_is_one_wheel_input() {
        for delta in [-120i16, 1, 120] {
            assert!(matches!(
                MouseAction::from_message(WM_MOUSEWHEEL, u32::from(delta as u16) << 16),
                Some(MouseAction::Wheel)
            ));
        }
        assert!(MouseAction::from_message(WM_MOUSEWHEEL, 0).is_none());
        assert!(MouseAction::from_message(WM_MOUSEHWHEEL, 120 << 16).is_none());
    }
}
