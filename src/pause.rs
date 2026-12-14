//! Auto-pause signals: windows covering a monitor, battery power, exclusive fullscreen.
//! (Session lock arrives as WM_WTSSESSION_CHANGE on the control window.)

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowLongW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

/// True when running on battery (and the machine has one).
pub fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).is_ok() && s.ACLineStatus == 0 && s.BatteryFlag != 128 }
}

/// True when a game runs in exclusive fullscreen or presentation mode is on.
pub fn exclusive_fullscreen() -> bool {
    unsafe {
        matches!(SHQueryUserNotificationState(), Ok(s) if s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE)
    }
}

struct Scan {
    work_areas: Vec<RECT>,
    covered: Vec<bool>,
    own_pid: u32,
}

/// For each monitor work area, whether a visible app window fully covers it
/// (maximized or fullscreen).
pub fn covered(work_areas: &[RECT]) -> Vec<bool> {
    let mut scan = Scan {
        work_areas: work_areas.to_vec(),
        covered: vec![false; work_areas.len()],
        own_pid: std::process::id(),
    };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut scan as *mut Scan as isize));
    }
    scan.covered
}

unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
    let scan = &mut *(data.0 as *mut Scan);
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return BOOL(1);
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    // Overlays and tool windows (click-through, never activated) do not hide the desktop.
    if ex & (WS_EX_TRANSPARENT.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
        return BOOL(1);
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == scan.own_pid {
        return BOOL(1);
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4).is_ok() && cloaked != 0 {
        return BOOL(1);
    }
    let mut buf = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut buf) as usize;
    let class = String::from_utf16_lossy(&buf[..n]);
    if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return BOOL(1);
    }
    let mut r = RECT::default();
    if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
        return BOOL(1);
    }
    const TOL: i32 = 2;
    for (i, w) in scan.work_areas.iter().enumerate() {
        if r.left <= w.left + TOL && r.top <= w.top + TOL && r.right >= w.right - TOL && r.bottom >= w.bottom - TOL {
            scan.covered[i] = true;
        }
    }
    BOOL(1)
}
