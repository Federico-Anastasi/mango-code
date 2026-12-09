//! The file and folder pickers of Windows open at the top-left corner of the window that owns them, and size themselves
//! a moment after they appear. `centred` shows one over the middle of that window, and keeps it there while it sizes
//! itself.

use std::cell::Cell;
use std::time::{Duration, Instant};
use tauri::Window;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetClassNameW, GetWindow, GetWindowRect, IsIconic, SetWindowPos, SetWindowsHookExW, UnhookWindowsHookEx,
    GW_OWNER, HCBT_ACTIVATE, HHOOK, SET_WINDOW_POS_FLAGS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WH_CBT,
    WINDOWPOS, WM_ENTERSIZEMOVE, WM_NCDESTROY, WM_WINDOWPOSCHANGING,
};

thread_local! {
    /// The window the picker being shown on this thread belongs to, until the picker has been found.
    static OWNER: Cell<isize> = const { Cell::new(0) };
    /// When the picker was found.
    static SHOWN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The class of the windows of the common dialogs.
const DIALOG_CLASS: &str = "#32770";
/// How long after it appears a picker keeps being centred as it changes size: the size it remembers arrives late.
const SETTLES_IN: Duration = Duration::from_secs(2);

/// Runs `show`, which opens a picker owned by `owner`, on a thread of its own and with the picker centred over `owner`
/// and kept on its screen.
pub(crate) async fn centred<T: Send + 'static>(
    owner: Window,
    show: impl FnOnce(&Window) -> T + Send + 'static,
) -> tauri::Result<T> {
    tauri::async_runtime::spawn_blocking(move || centred_here(&owner, || show(&owner))).await
}

/// The hook of one picker: taken away, with what the thread knows of the picker, however `show` ends (a panic too), since
/// the thread is the pool's and serves again.
struct Hooked(Option<HHOOK>);

impl Drop for Hooked {
    fn drop(&mut self) {
        OWNER.set(0);
        SHOWN.set(None);
        if let Some(hook) = self.0 {
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        }
    }
}

fn centred_here<T>(owner: &Window, show: impl FnOnce() -> T) -> T {
    let hook = owner.hwnd().map_err(|e| e.to_string()).and_then(|hwnd| {
        OWNER.set(hwnd.0 as isize);
        unsafe { SetWindowsHookExW(WH_CBT, Some(on_activate), HINSTANCE::default(), GetCurrentThreadId()) }
            .map_err(|e| e.to_string())
    });
    if let Err(e) = &hook {
        eprintln!("Picker not centred over the window: {e}");
    }
    let _hooked = Hooked(hook.ok());
    show()
}

/// The picker is placed as Windows activates it, before it is first seen.
unsafe extern "system" fn on_activate(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HCBT_ACTIVATE as i32 {
        let owner = HWND(OWNER.get() as *mut _);
        let dialog = HWND(wparam.0 as *mut _);
        if !owner.is_invalid() && belongs_to(dialog, owner) {
            OWNER.set(0);
            SHOWN.set(Some(Instant::now()));
            let mut at = RECT::default();
            if GetWindowRect(dialog, &mut at).is_ok() {
                if let Some((x, y)) = origin(owner, at.right - at.left, at.bottom - at.top) {
                    let _ = SetWindowPos(dialog, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
            let _ = SetWindowSubclass(dialog, Some(keep_centred), 1, owner.0 as usize);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// While the picker settles, a new size keeps it centred.
unsafe extern "system" fn keep_centred(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    owner: usize,
) -> LRESULT {
    if message == WM_WINDOWPOSCHANGING && SHOWN.get().is_some_and(|since| since.elapsed() < SETTLES_IN) {
        let position = &mut *(lparam.0 as *mut WINDOWPOS);
        if position.flags.0 & SWP_NOSIZE.0 == 0 {
            if let Some((x, y)) = origin(HWND(owner as *mut _), position.cx, position.cy) {
                (position.x, position.y) = (x, y);
                position.flags = SET_WINDOW_POS_FLAGS(position.flags.0 & !SWP_NOMOVE.0);
            }
        }
    }
    // the user moves or sizes it: from now on it stays where they put it
    if message == WM_ENTERSIZEMOVE {
        SHOWN.set(None);
    }
    if message == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(window, Some(keep_centred), id);
    }
    DefSubclassProc(window, message, wparam, lparam)
}

fn belongs_to(dialog: HWND, owner: HWND) -> bool {
    let mut class = [0u16; 16];
    let length = unsafe { GetClassNameW(dialog, &mut class) } as usize;
    String::from_utf16_lossy(&class[..length]) == DIALOG_CLASS && unsafe { GetWindow(dialog, GW_OWNER) }.ok() == Some(owner)
}

/// The top-left corner that centres a picker of this size over `owner`, kept on the owner's screen.
fn origin(owner: HWND, width: i32, height: i32) -> Option<(i32, i32)> {
    let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let on_screen = unsafe { GetMonitorInfoW(MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST), &mut screen) }.as_bool();
    // a minimised window has no place on the screen: the picker goes to the middle of the screen it was on
    let mut over = RECT::default();
    if unsafe { IsIconic(owner) }.as_bool() {
        over = if on_screen { screen.rcWork } else { return None };
    } else {
        unsafe { GetWindowRect(owner, &mut over) }.ok()?;
    }
    let mut x = over.left + (over.right - over.left - width) / 2;
    let mut y = over.top + (over.bottom - over.top - height) / 2;
    if on_screen {
        x = x.clamp(screen.rcWork.left, (screen.rcWork.right - width).max(screen.rcWork.left));
        y = y.clamp(screen.rcWork.top, (screen.rcWork.bottom - height).max(screen.rcWork.top));
    }
    Some((x, y))
}
