//! Thin wrappers around the Win32 API (Windows only).

use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND,
};

pub use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_A, VK_C, VK_HOME, VK_V};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn error_box(text: &str) {
    message_box(text, MB_ICONERROR);
}

pub fn info_box(text: &str) {
    message_box(text, MB_ICONINFORMATION);
}

fn message_box(text: &str, icon: u32) {
    let text = wide(text);
    let caption = wide("report-formatter");
    // SAFETY: both strings are NUL terminated and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | icon | MB_SETFOREGROUND,
        );
    }
}

/// Local time as `YYYY-MM-DD hh:mm:ss`.
pub fn local_timestamp() -> String {
    // SAFETY: t is a valid out pointer.
    let t = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

pub fn beep() {
    // SAFETY: no pointers involved.
    unsafe {
        MessageBeep(MB_ICONERROR);
    }
}

/// Held for the whole process lifetime to keep a single tray instance.
pub struct InstanceGuard(#[allow(dead_code)] HANDLE);

/// Returns `None` when another instance is already running.
pub fn single_instance() -> Option<InstanceGuard> {
    let name = wide("Local\\report-formatter-tray");
    // SAFETY: name is NUL terminated; null security attributes are allowed.
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if handle.is_null() || GetLastError() == ERROR_ALREADY_EXISTS {
            return None;
        }
        Some(InstanceGuard(handle))
    }
}

fn is_down(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: no pointers involved.
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

/// Wait until the user has released every modifier key of the hotkey.
/// Otherwise our Ctrl+A would arrive as e.g. Ctrl+Shift+A.
pub fn wait_modifiers_released(timeout: Duration) -> bool {
    let start = Instant::now();
    let modifiers = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN];
    while modifiers.iter().any(|&vk| is_down(vk)) {
        if start.elapsed() > timeout {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: (if up { KEYEVENTF_KEYUP } else { 0 })
                    // Home is an extended key; without the flag it can be
                    // taken as numpad 7 when NumLock is on.
                    | (if vk == VK_HOME { KEYEVENTF_EXTENDEDKEY } else { 0 }),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Send Ctrl + `vk` to the foreground window.
pub fn send_ctrl(vk: VIRTUAL_KEY) -> bool {
    let inputs = [
        key(VK_CONTROL, false),
        key(vk, false),
        key(vk, true),
        key(VK_CONTROL, true),
    ];
    // SAFETY: the array is valid for the given length and element size.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    sent as usize == inputs.len()
}
