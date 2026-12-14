//! Monitor enumeration.

use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};

#[derive(Clone, Debug)]
pub struct Monitor {
    pub index: usize,
    /// Full monitor rect in virtual-screen coordinates.
    pub rect: RECT,
    /// Work area (monitor minus taskbar), virtual-screen coordinates.
    pub work: RECT,
    pub device: String,
    pub primary: bool,
}

pub fn enumerate() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(on_monitor), LPARAM(&mut list as *mut _ as isize));
    }
    // Stable order: left to right, then top to bottom.
    list.sort_by_key(|m| (m.rect.left, m.rect.top));
    for (i, m) in list.iter_mut().enumerate() {
        m.index = i;
    }
    list
}

unsafe extern "system" fn on_monitor(hmon: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let list = &mut *(data.0 as *mut Vec<Monitor>);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
        let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
        list.push(Monitor {
            index: 0,
            rect: info.monitorInfo.rcMonitor,
            work: info.monitorInfo.rcWork,
            device: String::from_utf16_lossy(&info.szDevice[..len]),
            primary: info.monitorInfo.dwFlags & 1 != 0,
        });
    }
    BOOL(1)
}
