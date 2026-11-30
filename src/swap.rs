//! Swap places with the Windows Terminal window we were started from, give it back on exit.
//! The hidden terminal is recorded in `%TEMP%\notes-hidden-terminal-<pid>` so a later start can
//! bring it back if we got killed.

use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const PREFIX: &str = "notes-hidden-terminal-";
const STILL_ACTIVE: u32 = 259;

/// The terminal we hid, 0 when none. Swapped out on restore so it only happens once.
static HIDDEN: AtomicIsize = AtomicIsize::new(0);

fn hwnd(h: isize) -> HWND {
    h as HWND
}

/// Only Windows Terminal windows are ever hidden or shown.
fn is_terminal(h: isize) -> bool {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd(h), buf.as_mut_ptr(), buf.len() as i32) };
    let is_window = unsafe { IsWindow(hwnd(h)) != 0 };
    is_window && String::from_utf16_lossy(&buf[..n.max(0) as usize]) == "CASCADIA_HOSTING_WINDOW_CLASS"
}

pub fn visible(h: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(h)) != 0 }
}

fn file(pid: u32) -> PathBuf {
    std::env::temp_dir().join(format!("{PREFIX}{pid}"))
}

fn pid_of(file_name: &str) -> Option<u32> {
    file_name.strip_prefix(PREFIX)?.parse().ok()
}

fn running(pid: u32) -> bool {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return false;
        }
        let mut code = 0;
        let alive = GetExitCodeProcess(p, &mut code) != 0 && code == STILL_ACTIVE;
        CloseHandle(p);
        alive
    }
}

/// Bring back terminals hidden by notes processes that are gone (killed or crashed).
pub fn recover() {
    let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for e in rd.flatten() {
        let Some(pid) = pid_of(&e.file_name().to_string_lossy()) else { continue };
        if pid == std::process::id() || running(pid) {
            continue;
        }
        let h = std::fs::read_to_string(e.path()).ok().and_then(|s| s.trim().parse::<isize>().ok());
        if let Some(h) = h
            && is_terminal(h)
            && !visible(h)
        {
            unsafe { ShowWindow(hwnd(h), SW_SHOW) };
        }
        let _ = std::fs::remove_file(e.path());
    }
}

/// The Windows Terminal window in the foreground, if that is what started us.
pub fn foreground_terminal() -> Option<isize> {
    std::env::var_os("WT_SESSION")?;
    let h = unsafe { GetForegroundWindow() } as isize;
    (h != 0 && is_terminal(h)).then_some(h)
}

// before our window is shown, so it doesn't flash somewhere else
pub fn take_place(own: isize, term: isize) {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe {
        if GetWindowRect(hwnd(term), &mut r) != 0 {
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(hwnd(own), std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
        }
    }
}

/// Hide the terminal; recorded first, so a crash right after still finds it.
pub fn hide(term: isize) {
    if !is_terminal(term) || std::fs::write(file(std::process::id()), term.to_string()).is_err() {
        return; // no record, no hide: never risk losing the terminal
    }
    HIDDEN.store(term, Ordering::SeqCst);
    unsafe { ShowWindow(hwnd(term), SW_HIDE) };
}

/// Safe to call from any exit path, any number of times.
pub fn restore() {
    let h = HIDDEN.swap(0, Ordering::SeqCst);
    if h == 0 {
        return;
    }
    if is_terminal(h) {
        unsafe {
            ShowWindow(hwnd(h), SW_SHOW);
            SetForegroundWindow(hwnd(h));
        }
    }
    let _ = std::fs::remove_file(file(std::process::id()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_file_names() {
        let f = file(4242);
        let name = f.file_name().unwrap().to_string_lossy();
        assert_eq!(pid_of(&name), Some(4242));
        assert_eq!(pid_of("notes-hidden-terminal-x"), None);
        assert_eq!(pid_of("other-4242"), None);
        assert!(running(std::process::id()));
    }
}
