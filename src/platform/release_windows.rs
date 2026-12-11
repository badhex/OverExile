use anyhow::{ensure, Context, Result};
use std::{
    cell::OnceCell,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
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
    static WATCH: OnceCell<(HWND, Arc<AtomicBool>)> = const { OnceCell::new() };
}

fn note_release(point: Option<POINT>) {
    WATCH.with(|watch| {
        let Some((game, released)) = watch.get() else {
            return;
        };
        if unsafe { GetForegroundWindow() } != *game {
            return;
        }
        if let Some(point) = point {
            // A captured drag belongs to the capturing window, even off its edge.
            // For ordinary clicks, exclude other windows that don't take focus.
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetGUIThreadInfo(0, &mut info) } == 0 {
                return;
            }
            let recipient = if info.hwndCapture.is_null() {
                unsafe { WindowFromPoint(point) }
            } else {
                info.hwndCapture
            };
            if unsafe { GetAncestor(recipient, GA_ROOT) } != *game {
                return;
            }
        }
        released.store(true, Ordering::Relaxed);
    });
}

unsafe extern "system" fn keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(message as u32, WM_KEYUP | WM_SYSKEYUP) {
        // For HC_ACTION, lParam points to the documented low-level hook structure.
        if (*(data as *const KBDLLHOOKSTRUCT)).flags & LLKHF_INJECTED == 0 {
            note_release(None);
        }
    }
    CallNextHookEx(null_mut(), code, message, data)
}

unsafe extern "system" fn mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32
        && matches!(
            message as u32,
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP
        )
    {
        let event = &*(data as *const MSLLHOOKSTRUCT);
        if event.flags & LLMHF_INJECTED == 0 {
            note_release(Some(event.pt));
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
    released: Arc<AtomicBool>,
    stop: Arc<OwnedHandle>,
    worker: Option<JoinHandle<()>>,
}

impl Monitor {
    pub(super) fn new(game: u64) -> Result<Self> {
        let stop = unsafe { CreateEventW(null(), 1, 0, null()) };
        if stop.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let stop = Arc::new(unsafe { OwnedHandle::from_raw_handle(stop) });
        let worker_stop = Arc::clone(&stop);
        let released = Arc::new(AtomicBool::new(false));
        let output = Arc::clone(&released);
        let (ready, started) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("game-releases".into())
            .spawn(move || {
                // Pump promptly on this thread so polling and capture never delay input.
                WATCH.with(|watch| {
                    let _ = watch.set((game as usize as HWND, output));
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
            released,
            stop,
            worker: Some(worker),
        })
    }

    pub(super) fn take_release(&self) -> Result<bool> {
        ensure!(
            self.worker
                .as_ref()
                .is_some_and(|worker| !worker.is_finished()),
            "Windows input observer stopped"
        );
        Ok(self.released.swap(false, Ordering::Relaxed)
            && unsafe { GetForegroundWindow() } == self.game as usize as HWND)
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
