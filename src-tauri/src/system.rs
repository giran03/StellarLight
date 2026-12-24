//! Small Windows helpers: registry values and opening links.

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: PCWSTR = w!("StellarLight");

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn autostart() -> bool {
    // SAFETY: only asks whether the value exists.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    // A dev build must not take over the installed app's startup entry.
    if cfg!(debug_assertions) {
        return Err("Start with Windows is switched off in dev builds".into());
    }
    let result = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command = wide(&format!("\"{}\"", exe.display()));
        // SAFETY: `command` is NUL-terminated and its byte length is passed.
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, REG_SZ.0, Some(command.as_ptr().cast()), (command.len() * 2) as u32)
        }
    } else if autostart() {
        // SAFETY: deletes only this app's own value.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) }
    } else {
        return Ok(());
    };
    result.ok().map_err(|e| e.message())
}

/// True when Windows apps are set to light mode.
pub fn windows_is_light() -> bool {
    let mut value = 0u32;
    let mut size = 4u32;
    // SAFETY: the buffer and its size describe one u32.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && value == 1
}

/// Opens WLED's dashboard. `host` has already been validated as a plain host name.
pub fn open_dashboard(host: &str) {
    let url = wide(&format!("http://{host}/"));
    // SAFETY: `url` outlives the call.
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(url.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}
