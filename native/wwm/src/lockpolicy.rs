//! Manages the `DisableLockWorkstation` policy value that frees Win+L.

use log::info;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Policies\System";
const VALUE: &str = "DisableLockWorkstation";

/// Enforce the policy to match `enabled`. `true` disables Windows' Win+L lock
/// (so WWM can claim Win+L); `false` restores it. The key is admin-only, so a
/// state change needs a one-time UAC elevation.
pub fn ensure(enabled: bool) {
    if reg_lock_is_disabled() == enabled {
        info!("DisableLockWorkstation already {enabled}");
        return;
    }
    let value = if enabled { 1u32 } else { 0u32 };
    if write(value) {
        info!("DisableLockWorkstation set to {value}");
    } else {
        info!("DisableLockWorkstation write denied; requesting one-time elevation");
        elevate(value);
    }
}

/// Write the value directly. Used by the elevated `--wwm-set-disable-lock`
/// helper process.
pub fn write(value: u32) -> bool {
    let data = value.to_string();
    let status = std::process::Command::new("reg")
        .args([
            "add",
            KEY,
            "/v",
            VALUE,
            "/t",
            "REG_DWORD",
            "/d",
            data.as_str(),
            "/f",
        ])
        .status();
    match status {
        Ok(s) if s.success() => true,
        Ok(s) => {
            info!("reg add DisableLockWorkstation failed: {s}");
            false
        }
        Err(e) => {
            info!("failed to run reg.exe: {e}");
            false
        }
    }
}

fn reg_lock_is_disabled() -> bool {
    let out = std::process::Command::new("reg")
        .args(["query", KEY, "/v", VALUE])
        .output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .to_lowercase()
            .contains("0x1"),
        _ => false,
    }
}

fn elevate(value: u32) {
    let Ok(exe) = std::env::current_exe() else {
        info!("could not resolve wwm.exe path for elevation");
        return;
    };
    let exe = HSTRING::from(exe.as_os_str().to_string_lossy().as_ref());
    let verb = HSTRING::from("runas");
    let args = HSTRING::from(format!("--wwm-set-disable-lock {value}"));
    let null = PCWSTR::null();
    let hinst = unsafe { ShellExecuteW(None, &verb, &exe, &args, null, SW_SHOWNORMAL) };
    if hinst.0 as isize > 32 {
        info!("launched elevated helper to set DisableLockWorkstation to {value}");
    } else {
        info!("elevation cancelled or failed: ShellExecuteW returned {hinst:?}");
    }
}

/// RAII guard that restores Windows locking when dropped.
///
/// `main` keeps one of these alive for the whole process lifetime, so when
/// WWM exits normally (e.g. the quit hotkey) the policy is reset to
/// `DisableLockWorkstation = 0` on the way out. This is the
/// "act as if `disable_lock_workstation = false`" shutdown behaviour.
pub struct RestoreOnExit;

impl Drop for RestoreOnExit {
    fn drop(&mut self) {
        ensure(false);
    }
}
