//! Low-overhead `SetWinEventHook` lifecycle & foreground watcher (`P4-01`).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CREATE, EVENT_OBJECT_NAMECHANGE, EVENT_SYSTEM_FOREGROUND, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

static LIFECYCLE_DIRTY: AtomicBool = AtomicBool::new(false);
static LAST_FOREGROUND_HWND: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    if hwnd.0 == 0 || id_object != OBJID_WINDOW.0 {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        LAST_FOREGROUND_HWND.store(hwnd.0, Ordering::Release);
    }
    LIFECYCLE_DIRTY.store(true, Ordering::Release);
}

/// RAII guard for out-of-context Win32 window creation/title/foreground event hooks.
pub struct WinEventWatcher {
    hooks: Vec<HWINEVENTHOOK>,
}

impl WinEventWatcher {
    /// Registers lightweight WinEvent hooks for window creation, destruction, title changes, and foreground changes.
    pub fn install() -> Self {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut hooks = Vec::with_capacity(2);

        let obj_hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_NAMECHANGE,
                None,
                Some(win_event_callback),
                0,
                0,
                flags,
            )
        };
        if !obj_hook.is_invalid() {
            hooks.push(obj_hook);
        }

        let fg_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_callback),
                0,
                0,
                flags,
            )
        };
        if !fg_hook.is_invalid() {
            hooks.push(fg_hook);
        }

        Self { hooks }
    }

    /// Returns `true` (and clears the flag) if a Win32 window lifecycle event arrived since last check.
    pub fn take_dirty(&self) -> bool {
        LIFECYCLE_DIRTY.swap(false, Ordering::AcqRel)
    }

    /// Returns the most recently observed foreground HWND if a hook event fired.
    pub fn last_foreground_hwnd(&self) -> Option<isize> {
        let raw = LAST_FOREGROUND_HWND.load(Ordering::Acquire);
        (raw != 0).then_some(raw)
    }
}

impl Drop for WinEventWatcher {
    fn drop(&mut self) {
        for hook in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}
