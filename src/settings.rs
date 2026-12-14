//! Settings file (`%APPDATA%\WallPaperME\settings.ini`) and the start-with-Windows entry.
//!
//! Format: one `key=value` per line. Per-monitor wallpapers use `monitor.<device>=<name>`.
//! `WPME_SETTINGS=<path>` overrides the file location (used by tests).

use std::collections::BTreeMap;
use std::path::PathBuf;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

use crate::wallpapers;

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("WallPaperME");

#[derive(Clone, Debug)]
pub struct Settings {
    pub fps: u32,
    pub pause_covered: bool,
    pub pause_battery: bool,
    /// Monitor device name (e.g. `\\.\DISPLAY1`) -> wallpaper name.
    pub walls: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { fps: 60, pause_covered: true, pause_battery: true, walls: BTreeMap::new() }
    }
}

pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("WPME_SETTINGS") {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("WallPaperME").join("settings.ini")
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Settings::default();
        let Ok(text) = std::fs::read_to_string(path()) else { return s };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "fps" => s.fps = v.parse().unwrap_or(60).clamp(5, 240),
                "pause_covered" => s.pause_covered = v == "true",
                "pause_battery" => s.pause_battery = v == "true",
                _ => {
                    if let Some(dev) = k.strip_prefix("monitor.") {
                        if wallpapers::NAMES.contains(&v) {
                            s.walls.insert(dev.to_string(), v.to_string());
                        }
                    }
                }
            }
        }
        s
    }

    pub fn save(&self) {
        let mut out = String::from("# WallPaperME settings\n");
        out += &format!("fps={}\npause_covered={}\npause_battery={}\n", self.fps, self.pause_covered, self.pause_battery);
        for (dev, wall) in &self.walls {
            out += &format!("monitor.{dev}={wall}\n");
        }
        let p = path();
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&p, out) {
            eprintln!("could not save settings to {}: {e}", p.display());
        }
    }

    /// Saved wallpaper for a monitor, or the default rotation.
    pub fn wall_for(&self, device: &str, index: usize) -> String {
        self.walls
            .get(device)
            .cloned()
            .unwrap_or_else(|| wallpapers::NAMES[index % wallpapers::NAMES.len()].to_string())
    }
}

pub fn autostart_enabled() -> bool {
    unsafe {
        let mut size = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, None, Some(&mut size)) == ERROR_SUCCESS
    }
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let exe = std::env::current_exe().unwrap_or_default();
            let cmd: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain(Some(0)).collect();
            let r = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(cmd.as_ptr() as *const _),
                (cmd.len() * 2) as u32,
            );
            if r != ERROR_SUCCESS {
                eprintln!("could not enable start with Windows: {r:?}");
            }
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
        }
    }
}
