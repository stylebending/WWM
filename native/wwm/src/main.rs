#![windows_subsystem = "windows"]

//! Windows Workspace Manager — native Rust.
//!
//! Accesses Windows virtual desktops via the `winvd` crate (compiled in),
//! installs a low-level keyboard hook, wires the desktop hotkeys, and runs the
//! master/stack tiler plus focus management on a worker thread so the hotkey
//! path stays instant.

mod commands;
mod config;
mod focus;
mod hook;
mod lockpolicy;
mod logging;
mod overlay;
mod tiling;
mod vda;

use std::ffi::c_void;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use log::{debug, info};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use commands::{Command, Direction};
use focus::FocusManager;
use vda::VirtualDesktopAccessor;

/// Restore Windows locking even when the process dies via a panic.
///
/// `panic = "abort"` in the release profile skips destructors, so the
/// `RestoreOnExit` guard never runs on a panic. The panic hook, however,
/// *does* run before the abort, so this restores locking (and logs the panic)
/// with zero binary-size cost compared to switching to `panic = "unwind"`.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        lockpolicy::ensure(false);
        log::error!("panic: {info}");
        log::logger().flush();
    }));
}

fn main() {
    logging::init().expect("init logger");

    // Elevated helper run: write the DisableLockWorkstation policy and exit.
    if let Some(pos) = std::env::args().position(|a| a == "--wwm-set-disable-lock") {
        let value = std::env::args()
            .nth(pos + 1)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1);
        std::process::exit(if lockpolicy::write(value) { 0 } else { 1 });
    }

    install_panic_hook();

    // Match DWM's coordinate space (per-monitor DPI aware).
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwareness(
            windows::Win32::UI::HiDpi::PROCESS_PER_MONITOR_DPI_AWARE,
        );
    }

    // VirtualDesktopAccessor uses COM internally; initialize this thread too.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let vd = Arc::new(VirtualDesktopAccessor::load().expect("virtual desktop COM unavailable"));

    let config = config::Config::load();
    let config_path = config::config_path();

    lockpolicy::ensure(config.disable_lock_workstation);

    // Restore Windows locking on the way out (e.g. normal quit). Kept alive
    // for the whole process so it runs on any clean exit.
    let _restore_lock = lockpolicy::RestoreOnExit;

    info!(
        "WWM native: {} virtual desktops, current {}",
        vd.count(),
        vd.current()
    );

    let keybinds = config.keybinds.clone();
    let overlay_ms = config.overlay_ms;

    // Serializes desktop create/switch/move/remove between the hotkey thread
    // and the tiler worker so indices can't shift mid-operation.
    let desktop_lock = Arc::new(Mutex::new(()));

    // The worker owns tiling + focus/flash-clearing. The main thread only runs
    // the keyboard hook and the actual desktop switch, so switching is instant.
    let (worker_tx, worker_rx) = mpsc::channel::<Command>();
    let worker_vd = vd.clone();
    let worker_lock = desktop_lock.clone();
    std::thread::spawn(move || worker(worker_vd, worker_rx, config, worker_lock));

    hook::run((*vd).clone(), worker_tx, keybinds, overlay_ms, desktop_lock, config_path);
}

fn worker(
    vd: Arc<VirtualDesktopAccessor>,
    rx: mpsc::Receiver<Command>,
    config: config::Config,
    desktop_lock: Arc<Mutex<()>>,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let mut tiler = tiling::Tiler::new((*vd).clone(), &config, desktop_lock);
    tiler.tile_all();
    let mut focus = FocusManager::new();
    focus.warmup();

    let mut tile_interval = Duration::from_millis(tiler.interval_ms());
    let focus_timeout = Duration::from_millis(800);
    let mut last_tile = Instant::now();
    let mut focus_until: Option<Instant> = None;
    let mut focus_target: Option<u128> = None;
    let mut focus_since: Option<Instant> = None;

    loop {
        let now = Instant::now();

        if now.duration_since(last_tile) >= tile_interval {
            tiler.tile_current();
            tiler.prune_empty_desktops();
            last_tile = now;
        }

        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Command::FocusAfterSwitch(target) => {
                    // Tile the new desktop immediately instead of waiting for
                    // the next tile poll.
                    tiler.tile_current();
                    last_tile = Instant::now();
                    focus.clear_flash_for(unsafe { GetForegroundWindow() });
                    focus_target = target;
                    focus_until = Some(Instant::now() + focus_timeout);
                    focus_since = Some(Instant::now());
                }
                Command::Focus(dir) => {
                    focus_directional(&tiler, &mut focus, &vd, dir);
                }
                Command::Reorder(dir) => {
                    tiler.move_focused(dir);
                }
                Command::ToggleFloat => {
                    tiler.toggle_float();
                }
                Command::Snap(dir) => {
                    tiler.snap(dir);
                }
                Command::AdjustRatio(delta) => {
                    tiler.adjust_ratio(delta);
                }
                Command::Reload(cfg) => {
                    tiler.update_config(&cfg);
                    tile_interval = Duration::from_millis(tiler.interval_ms());
                }
            }
        }

        if let Some(until) = focus_until {
            if now > until {
                focus_until = None;
                focus_target = None;
                focus_since = None;
            } else {
                // Focus a window on the desktop we asked to switch to, rather
                // than whatever `vd.current()` reports at this instant. During
                // rapid 1->2->1 switching `vd.current()` can briefly still be
                // desktop 2; focusing that is what makes desktop 2's taskbar
                // button appear on desktop 1.
                debug!(
                    "focus block entry elapsed_ms={}",
                    focus_since.map(|s| s.elapsed().as_millis()).unwrap_or(0)
                );
                let done = match focus_target {
                    Some(target) => focus.focus_desktop(&vd, target),
                    None => focus.focus_current_desktop(&vd),
                };
                focus.clear_flash_for(unsafe { GetForegroundWindow() });
                debug!(
                    "focus attempt done={done} target={focus_target:?} elapsed_ms={}",
                    focus_since.map(|s| s.elapsed().as_millis()).unwrap_or(0)
                );
                if done {
                    focus_until = None;
                    focus_target = None;
                    focus_since = None;
                }
            }
        }

        std::thread::sleep(Duration::from_millis(40));
    }
}

fn focus_directional(
    tiler: &tiling::Tiler,
    focus: &mut FocusManager,
    vd: &VirtualDesktopAccessor,
    dir: Direction,
) {
    let desktop = vd.current();
    let active = unsafe { GetForegroundWindow() };
    if active.0.is_null() {
        return;
    }

    let order = tiler.ordered_windows(desktop);
    if order.len() < 2 {
        return;
    }

    let mut idx = 0usize;
    for (i, h) in order.iter().enumerate() {
        if *h == active.0 as isize {
            idx = i + 1;
            break;
        }
    }
    if idx == 0 {
        return;
    }

    let n = order.len();
    let target = if dir.is_prev() {
        if idx == 1 { n } else { idx - 1 }
    } else {
        if idx == n { 1 } else { idx + 1 }
    };

    let hwnd = HWND(order[target - 1] as *mut c_void);
    focus.focus_window(hwnd);
}
