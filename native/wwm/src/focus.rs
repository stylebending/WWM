//! Focus management: stop taskbar flashing and focus a window on the new
//! desktop after a switch. Uses the undocumented `IApplicationView::SetFocus`
//! COM trick inline (no FocusBridge.dll).

use std::ffi::c_void;
use std::time::Instant;

use log::debug;
use windows::core::{Interface, GUID, HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{
    CoAllowSetForegroundWindow, CoCreateInstance, CLSCTX_LOCAL_SERVER, IServiceProvider,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FlashWindowEx, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, IsIconic,
    IsWindow, IsWindowVisible, SetForegroundWindow, SetWindowPos, FLASHWINFO, FLASHW_STOP,
    GWL_EXSTYLE, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOOWNERZORDER,
    WS_EX_TOOLWINDOW,
};

use crate::vda::VirtualDesktopAccessor;

const CLSID_IMMERSIVE_SHELL: GUID = GUID {
    data1: 0xC2F03A33,
    data2: 0x21F5,
    data3: 0x47FA,
    data4: [0xB4, 0xBB, 0x15, 0x63, 0x62, 0xA2, 0xF2, 0x39],
};

#[allow(non_snake_case)]
#[repr(C)]
pub struct IApplicationView_Vtbl {
    base: IUnknown_Vtbl,
    GetIids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT,
    GetRuntimeClassName: unsafe extern "system" fn(*mut c_void, *mut windows::core::HSTRING) -> HRESULT,
    GetTrustLevel: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
    SetFocus: unsafe extern "system" fn(*mut c_void) -> HRESULT,
}
windows::core::imp::define_interface!(
    IApplicationView,
    IApplicationView_Vtbl,
    0x372e1d3b_38d3_42e4_a15b_8ab2b178f513
);
windows::core::imp::interface_hierarchy!(IApplicationView, IUnknown);
#[allow(non_snake_case)]
impl IApplicationView {
    pub unsafe fn SetFocus(&self) -> HRESULT {
        (Interface::vtable(self).SetFocus)(Interface::as_raw(self))
    }
}

#[allow(non_snake_case)]
#[repr(C)]
pub struct IApplicationViewCollection_Vtbl {
    base: IUnknown_Vtbl,
    GetViews: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    GetViewsByZOrder: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    GetViewsByAppUserModelId:
        unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut c_void) -> HRESULT,
    GetViewForHwnd: unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT,
}
windows::core::imp::define_interface!(
    IApplicationViewCollection,
    IApplicationViewCollection_Vtbl,
    0x1841c6d7_4f9d_42c0_af41_8747538f10e5
);
windows::core::imp::interface_hierarchy!(IApplicationViewCollection, IUnknown);
#[allow(non_snake_case)]
impl IApplicationViewCollection {
    pub unsafe fn GetViewForHwnd(&self, hwnd: HWND) -> windows::core::Result<IApplicationView> {
        let mut view: *mut c_void = std::ptr::null_mut();
        (Interface::vtable(self).GetViewForHwnd)(Interface::as_raw(self), hwnd, &mut view).ok()?;
        if view.is_null() {
            return Err(windows::core::Error::from_hresult(HRESULT(-2147467259))); // E_POINTER
        }
        Ok(IApplicationView::from_raw(view))
    }
}

pub struct FocusManager {
    provider: Option<IServiceProvider>,
    collection: Option<IApplicationViewCollection>,
}

impl FocusManager {
    pub fn new() -> Self {
        Self {
            provider: None,
            collection: None,
        }
    }

    /// Pre-creates the Immersive Shell COM bridge at startup so the first
    /// focus after a switch doesn't pay the `CoCreateInstance` cost.
    pub fn warmup(&mut self) {
        self.ensure_bridge();
    }

    /// Creates the Immersive Shell COM bridge once and reuses it for every
    /// focus attempt. Creating it per attempt (`CoCreateInstance` +
    /// `QueryService`) can block for hundreds of ms while the shell is busy.
    fn ensure_bridge(&mut self) -> bool {
        if self.provider.is_some() && self.collection.is_some() {
            return true;
        }

        unsafe {
            let provider: IServiceProvider =
                match CoCreateInstance(&CLSID_IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER) {
                    Ok(provider) => provider,
                    Err(_) => {
                        debug!("FocusBridge CoCreateInstance failed");
                        return false;
                    }
                };
            let collection: IApplicationViewCollection =
                match provider.QueryService(&IApplicationViewCollection::IID) {
                    Ok(collection) => collection,
                    Err(_) => {
                        debug!("FocusBridge QueryService failed");
                        return false;
                    }
                };
            self.provider = Some(provider);
            self.collection = Some(collection);
        }
        true
    }

    /// Clears the flash on a single window. Much cheaper than enumerating every
    /// top-level window, and the only window that can flash from a focus
    /// attempt is the one we tried to focus.
    pub fn clear_flash_for(&self, hwnd: HWND) {
        clear_flash(hwnd);
    }

    /// Focuses a window belonging to the current desktop. Returns true once
    /// the foreground window is on the current desktop.
    pub fn focus_current_desktop(&mut self, vd: &VirtualDesktopAccessor) -> bool {
        let desktop = vd.current();
        let fg = unsafe { GetForegroundWindow() };
        if is_focusable(fg) && vd.window_desktop(fg.0 as isize) == desktop {
            return true;
        }

        let Some(target) = pick_target(vd, desktop) else {
            return false;
        };

        self.focus_window(target)
    }

    /// Focuses a window on the requested desktop (by GUID), regardless of
    /// whether Windows' "current desktop" query has caught up yet.
    pub fn focus_desktop(&mut self, vd: &VirtualDesktopAccessor, target: u128) -> bool {
        let started = Instant::now();
        let fg = unsafe { GetForegroundWindow() };
        debug!(
            "focus_desktop start fg={fg:?} t={}ms",
            started.elapsed().as_millis()
        );
        if is_focusable(fg) && vd.window_desktop_guid(fg.0 as isize) == Some(target) {
            debug!(
                "focus_desktop foreground already on target t={}ms",
                started.elapsed().as_millis()
            );
            return true;
        }

        let Some(hwnd) = pick_target_guid(vd, target) else {
            debug!(
                "focus_desktop no target window t={}ms",
                started.elapsed().as_millis()
            );
            return false;
        };

        debug!(
            "focus_desktop picked {hwnd:?} t={}ms",
            started.elapsed().as_millis()
        );
        self.focus_window(hwnd)
    }

    /// Focuses a specific window. The fast path uses a direct
    /// `SetForegroundWindow` (the per-window COM `SetFocus` calls can block
    /// for hundreds of ms while the shell is busy); the COM bridge is only
    /// used as a fallback for windows that `SetForegroundWindow` can't focus.
    pub fn focus_window(&mut self, hwnd: HWND) -> bool {
        debug!("focus_window {hwnd:?}");
        unsafe {
            if self.ensure_bridge() {
                if let Some(provider) = &self.provider {
                    if let Ok(unknown) = provider.cast::<IUnknown>() {
                        let _ = CoAllowSetForegroundWindow(&unknown, None);
                    }
                }
            }

            // Release the foreground lock (classic Alt tap), then ask Windows
            // to focus the target directly. This returns immediately.
            keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(hwnd);
        }

        if unsafe { GetForegroundWindow().0 == hwnd.0 } {
            debug!("SetForegroundWindow focus ok for {hwnd:?}");
            return true;
        }

        debug!("SetForegroundWindow failed, trying COM SetFocus for {hwnd:?}");
        self.focus_com(hwnd)
    }

    /// Slow fallback using the cached Immersive Shell bridge.
    fn focus_com(&mut self, hwnd: HWND) -> bool {
        if !self.ensure_bridge() {
            return false;
        }
        unsafe {
            let provider = self.provider.as_ref().unwrap();
            let collection = self.collection.as_ref().unwrap();
            let Ok(view) = collection.GetViewForHwnd(hwnd) else {
                debug!("GetViewForHwnd failed for {hwnd:?}");
                return false;
            };
            let Ok(unknown) = provider.cast::<IUnknown>() else {
                return false;
            };
            let _ = CoAllowSetForegroundWindow(&unknown, None);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
            let ok = view.SetFocus().is_ok();
            debug!("FocusBridge commit={ok} for {hwnd:?}");
            ok
        }
    }
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    let windows = &mut *(lparam.0 as *mut Vec<HWND>);
    windows.push(hwnd);
    windows::core::BOOL(1)
}

fn clear_flash(hwnd: HWND) {
    let mut info = FLASHWINFO::default();
    info.cbSize = std::mem::size_of::<FLASHWINFO>() as u32;
    info.hwnd = hwnd;
    info.dwFlags = FLASHW_STOP;
    info.uCount = 0;
    info.dwTimeout = 0;
    unsafe {
        let _ = FlashWindowEx(&info);
    }
}

fn pick_target(vd: &VirtualDesktopAccessor, desktop: i32) -> Option<HWND> {
    let mut hwnds: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut hwnds as *mut Vec<HWND> as isize));
    }
    for hwnd in hwnds {
        if is_focusable(hwnd) && vd.window_desktop(hwnd.0 as isize) == desktop {
            return Some(hwnd);
        }
    }
    None
}

fn pick_target_guid(vd: &VirtualDesktopAccessor, target: u128) -> Option<HWND> {
    let mut hwnds: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut hwnds as *mut Vec<HWND> as isize));
    }
    for hwnd in hwnds {
        if is_focusable(hwnd) && vd.window_desktop_guid(hwnd.0 as isize) == Some(target) {
            return Some(hwnd);
        }
    }
    None
}

fn is_focusable(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return false;
        }
    }
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
        return false;
    }
    // Deliberately avoid GetWindowText here: it can block for hundreds of ms
    // on a busy foreground window, which stalls post-switch focus. Class names
    // are non-blocking and are enough to skip shell/hidden windows.
    !is_shell_class(hwnd)
}

fn is_shell_class(hwnd: HWND) -> bool {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n == 0 {
        return false;
    }
    let class = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
    matches!(
        class.as_str(),
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "progman"
            | "workerw"
            | "windows.ui.core.corewindow"
            | "xamlexplorerhostislandwindow"
            | "multitaskingviewframe"
            | "foregroundstaging"
    )
}
