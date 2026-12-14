//! Finding the desktop window that sits between the wallpaper and the icons.

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, MAX_PATH, WPARAM};
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, HRGN, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetWindow, SendMessageTimeoutW, SetWindowPos,
    SystemParametersInfoW, GW_HWNDNEXT, SMTO_NORMAL, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SPI_GETDESKWALLPAPER, SPI_SETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Undocumented Progman message that makes Explorer split off a WorkerW behind the icons.
const WM_SPAWN_WORKER: u32 = 0x052C;

/// Where our surfaces get parented.
#[derive(Clone, Copy, Debug)]
pub struct Host {
    /// Parent window for every surface.
    pub parent: HWND,
    /// Sibling our surfaces are placed directly below (the icon view), if any.
    pub below: Option<HWND>,
    /// True on the Windows 11 24H2+ desktop layout.
    pub modern: bool,
}

pub fn find_host() -> Result<Host> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), PCWSTR::null())?;
        let mut res = 0usize;
        SendMessageTimeoutW(progman, WM_SPAWN_WORKER, WPARAM(0xD), LPARAM(0x1), SMTO_NORMAL, 1000, Some(&mut res));
        SendMessageTimeoutW(progman, WM_SPAWN_WORKER, WPARAM(0), LPARAM(0), SMTO_NORMAL, 1000, Some(&mut res));

        // 24H2+: icon view and WorkerW are both children of Progman.
        let defview = FindWindowExW(progman, HWND::default(), w!("SHELLDLL_DefView"), PCWSTR::null()).ok();
        let child_worker = FindWindowExW(progman, HWND::default(), w!("WorkerW"), PCWSTR::null()).ok();
        if let (Some(defview), Some(_)) = (defview, child_worker) {
            return Ok(Host { parent: progman, below: Some(defview), modern: true });
        }

        // Legacy: the icon view lives in a top-level WorkerW; the WorkerW right after it is ours.
        let mut found = HWND::default();
        let _ = EnumWindows(Some(find_legacy_worker), LPARAM(&mut found as *mut HWND as isize));
        if !found.is_invalid() {
            return Ok(Host { parent: found, below: None, modern: false });
        }

        // Fallback: Progman itself (icons may cover nothing on some setups).
        Ok(Host { parent: progman, below: defview, modern: true })
    }
}

unsafe extern "system" fn find_legacy_worker(top: HWND, out: LPARAM) -> BOOL {
    if FindWindowExW(top, HWND::default(), w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok() {
        if let Ok(worker) = FindWindowExW(HWND::default(), top, w!("WorkerW"), PCWSTR::null()) {
            *(out.0 as *mut HWND) = worker;
            return BOOL(0);
        }
    }
    BOOL(1)
}

/// Keep our surfaces directly below the icon view. Explorer can raise its own WorkerW
/// above them after they are created. Returns true when the order had to be fixed.
pub fn enforce_z_order(host: &Host, surfaces: &[HWND]) -> bool {
    let Some(icons) = host.below else { return false };
    unsafe {
        // Walk siblings below the icon view: all surfaces must come before anything else.
        let mut seen = 0;
        let mut next = GetWindow(icons, GW_HWNDNEXT).unwrap_or_default();
        while !next.is_invalid() && surfaces.contains(&next) {
            seen += 1;
            next = GetWindow(next, GW_HWNDNEXT).unwrap_or_default();
        }
        if seen == surfaces.len() {
            return false;
        }
        for &s in surfaces.iter().rev() {
            let _ = SetWindowPos(s, icons, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
        true
    }
}

/// Make Explorer repaint its own wallpaper after our surfaces are gone.
pub fn restore_wallpaper(host: Option<Host>) {
    unsafe {
        if let Some(h) = host {
            let _ = RedrawWindow(h.parent, None, HRGN::default(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
        }
        // Re-apply the current image wallpaper. Skipped when there is no image path
        // (solid colour or slideshow), since an empty path would clear the wallpaper.
        let mut buf = [0u16; MAX_PATH as usize];
        let got = SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        if got.is_ok() && buf[0] != 0 {
            let _ = SystemParametersInfoW(
                SPI_SETDESKWALLPAPER,
                0,
                Some(buf.as_mut_ptr().cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
    }
}
