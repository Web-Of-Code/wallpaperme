//! Notification-area icon and its menu.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetSystemMetrics, LoadImageW, PostMessageW,
    SetForegroundWindow, TrackPopupMenu, HICON, HMENU, IMAGE_ICON, LR_DEFAULTCOLOR, MF_CHECKED,
    MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, SM_CXSMICON, SM_CYSMICON, TPM_BOTTOMALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_RIGHTALIGN, WM_APP, WM_NULL,
};

use crate::wallpapers;

/// Callback message for tray icon events.
pub const WM_TRAY: u32 = WM_APP + 1;

// Menu command ids.
pub const CMD_WALL_BASE: u32 = 1000; // + monitor * 16 + wallpaper index
pub const CMD_ALL_BASE: u32 = 1900; // + wallpaper index
pub const CMD_PAUSE: u32 = 2001;
pub const CMD_FPS_30: u32 = 2002;
pub const CMD_FPS_60: u32 = 2003;
pub const CMD_PAUSE_COVERED: u32 = 2004;
pub const CMD_PAUSE_BATTERY: u32 = 2005;
pub const CMD_AUTOSTART: u32 = 2006;
pub const CMD_QUIT: u32 = 2099;

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
}

pub struct MenuState {
    /// (label, current wallpaper) per monitor.
    pub monitors: Vec<(String, String)>,
    pub status: String,
    pub paused: bool,
    pub fps: u32,
    pub pause_covered: bool,
    pub pause_battery: bool,
    pub autostart: bool,
}

pub fn display_name(wall: &str) -> &'static str {
    match wall {
        "fluid" => "Fluid ink",
        "particles" => "Particles",
        "ripples" => "Ripple water",
        "sky" => "Sky (follows the clock)",
        "audio" => "Audio waves",
        _ => "?",
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

impl Tray {
    pub fn new(hwnd: HWND, hinst: HINSTANCE) -> Tray {
        let icon = unsafe {
            LoadImageW(
                hinst,
                PCWSTR(1 as *const u16),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
            .map(|h| HICON(h.0))
            .unwrap_or_default()
        };
        let t = Tray { hwnd, icon };
        t.add();
        t
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..Default::default()
        }
    }

    /// Add the icon (also after Explorer restarts).
    pub fn add(&self) {
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = WM_TRAY;
        d.hIcon = self.icon;
        copy_tip(&mut d.szTip, "WallPaperME");
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &d);
        }
    }

    pub fn set_tip(&self, tip: &str) {
        let mut d = self.data();
        d.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy_tip(&mut d.szTip, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    pub fn remove(&self) {
        let d = self.data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
        }
    }
}

fn copy_tip(dst: &mut [u16; 128], s: &str) {
    for (i, c) in s.encode_utf16().take(127).enumerate() {
        dst[i] = c;
    }
}

unsafe fn item(menu: HMENU, id: u32, label: &str, checked: bool) {
    let flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
    let text = wide(label);
    let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(text.as_ptr()));
}

unsafe fn separator(menu: HMENU) {
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
}

unsafe fn submenu(menu: HMENU, sub: HMENU, label: &str) {
    let text = wide(label);
    let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(text.as_ptr()));
}

/// Show the menu at (x, y) and return the chosen command (0 when dismissed).
pub fn show_menu(hwnd: HWND, x: i32, y: i32, s: &MenuState) -> u32 {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        let title = wide(&format!("WallPaperME — {}", s.status));
        let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(title.as_ptr()));
        separator(menu);

        for (m, (label, current)) in s.monitors.iter().enumerate() {
            let Ok(sub) = CreatePopupMenu() else { continue };
            for (i, name) in wallpapers::NAMES.iter().enumerate() {
                item(sub, CMD_WALL_BASE + m as u32 * 16 + i as u32, display_name(name), current == name);
            }
            submenu(menu, sub, &format!("{label}: {}", display_name(current)));
        }
        if s.monitors.len() > 1 {
            if let Ok(sub) = CreatePopupMenu() {
                for (i, name) in wallpapers::NAMES.iter().enumerate() {
                    item(sub, CMD_ALL_BASE + i as u32, display_name(name), false);
                }
                submenu(menu, sub, "All monitors");
            }
        }
        separator(menu);

        item(menu, CMD_PAUSE, if s.paused { "Resume" } else { "Pause" }, false);
        if let Ok(sub) = CreatePopupMenu() {
            item(sub, CMD_FPS_30, "30 fps (lighter)", s.fps == 30);
            item(sub, CMD_FPS_60, "60 fps (smoother)", s.fps == 60);
            submenu(menu, sub, "Frame rate");
        }
        item(menu, CMD_PAUSE_COVERED, "Pause when an app covers the screen", s.pause_covered);
        item(menu, CMD_PAUSE_BATTERY, "Pause on battery", s.pause_battery);
        item(menu, CMD_AUTOSTART, "Start with Windows", s.autostart);
        separator(menu);
        item(menu, CMD_QUIT, "Quit", false);

        // Required so the menu closes when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
            x,
            y,
            0,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    }
}
