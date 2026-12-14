//! WallPaperME — live, interactive wallpapers behind the desktop icons.
//!
//! Runs as a tray app (no console window in release builds). Settings live in
//! `%APPDATA%\WallPaperME\settings.ini` and are changed from the tray menu.
//!
//! Optional flags (session only, not saved):
//!   --walls fluid,particles,...  wallpaper per monitor, left to right, cycling
//!   --fps N                      frame cap
//!   --no-autopause               never auto-pause (covered, battery, fullscreen)
//!   --seconds N                  quit after N seconds
//!
//! Debug env: WPME_DEBUG=1 (stats), WPME_DEMO=1 (synthetic cursor),
//! WPME_SNAP=<dir> + WPME_SNAP_AT=<seconds> (save each monitor's frame as BMP),
//! WPME_SETTINGS=<path> (settings file location), WPME_WARP=1 (force software rendering).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod desktop;
mod gpu;
mod input;
mod monitors;
mod pause;
mod settings;
mod surface;
mod tray;
mod wallpapers;

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, BOOL, ERROR_ALREADY_EXISTS, FALSE, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    RECT, WPARAM,
};
use windows::Win32::System::Console::{AttachConsole, SetConsoleCtrlHandler, ATTACH_PARENT_PROCESS};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, MessageBoxW, MB_ICONERROR, MB_OK, DispatchMessageW, EndMenu, GetCursorPos, KillTimer,
    MsgWaitForMultipleObjects, PeekMessageW, PostQuitMessage, PostThreadMessageW,
    RegisterClassExW, RegisterWindowMessageW, SetTimer, TranslateMessage, HMENU, MSG, PM_REMOVE,
    QS_ALLINPUT, WINDOW_EX_STYLE, WM_APP, WM_DISPLAYCHANGE, WM_LBUTTONUP, WM_QUIT, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSEXW, WS_OVERLAPPED,
};

use desktop::Host;
use gpu::Gpu;
use input::Input;
use settings::Settings;
use surface::Surface;
use tray::{MenuState, Tray};
use wallpapers::Frame;

const TIMER_EXIT: usize = 1;
const TIMER_REBUILD: usize = 2;
const TIMER_END_MENU: usize = 3;

/// Test hook: wParam = menu command id.
const WM_TEST_COMMAND: u32 = WM_APP + 2;
/// Test hook: open the tray menu at lParam (x, y) and close it after 2.5 s.
const WM_TEST_MENU: u32 = WM_APP + 3;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WTS_SESSION_LOCK: usize = 7;
const WTS_SESSION_UNLOCK: usize = 8;

static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

#[derive(Default)]
struct PauseState {
    user: bool,
    locked: bool,
    battery: bool,
    exclusive: bool,
    covered: Vec<bool>,
}

struct App {
    hinst: HINSTANCE,
    gpu: Gpu,
    settings: Settings,
    walls_override: Option<Vec<String>>,
    fps_override: Option<u32>,
    autopause: bool,
    host: Option<Host>,
    surfaces: Vec<Surface>,
    /// Union of all monitor rects (virtual screen).
    bounds: RECT,
    pause: PauseState,
    tray: Option<Tray>,
    tip: String,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

impl App {
    fn fps(&self) -> u32 {
        match self.fps_override {
            Some(f) => f,
            // Software rendering: cap at 20 fps to keep CPU use down.
            None if self.gpu.software => self.settings.fps.min(20),
            None => self.settings.fps,
        }
    }

    fn wall_for(&self, mon: &monitors::Monitor) -> String {
        match &self.walls_override {
            Some(w) => w[mon.index % w.len()].clone(),
            // Software rendering defaults to the lightest wallpaper until the user picks one.
            None if self.gpu.software && !self.settings.walls.contains_key(&mon.device) => "particles".into(),
            None => self.settings.wall_for(&mon.device, mon.index),
        }
    }

    /// Why surface `i` is paused, if it is.
    fn paused_reason(&self, i: usize) -> Option<&'static str> {
        let p = &self.pause;
        if p.user {
            return Some("paused");
        }
        if p.locked {
            return Some("paused while locked");
        }
        if self.autopause {
            if self.settings.pause_battery && p.battery {
                return Some("paused on battery");
            }
            if p.exclusive {
                return Some("paused for a fullscreen app");
            }
            if self.settings.pause_covered && p.covered.get(i).copied().unwrap_or(false) {
                return Some("covered");
            }
        }
        None
    }

    fn status(&self) -> String {
        let n = self.surfaces.len();
        let running = (0..n).filter(|&i| self.paused_reason(i).is_none()).count();
        if running == n {
            return if self.gpu.software { "running (no GPU, light mode)".into() } else { "running".into() };
        }
        if running == 0 {
            if let Some(r) = (0..n).find_map(|i| self.paused_reason(i)) {
                if r != "covered" {
                    return r.into();
                }
            }
            return "paused (apps cover every screen)".into();
        }
        format!("running on {running} of {n} monitors")
    }

    fn refresh_pause(&mut self) {
        self.pause.battery = pause::on_battery();
        self.pause.exclusive = pause::exclusive_fullscreen();
        let work: Vec<RECT> = self.surfaces.iter().map(|s| s.monitor.work).collect();
        self.pause.covered = pause::covered(&work);
        self.update_tip();
    }

    fn update_tip(&mut self) {
        let tip = format!("WallPaperME — {}", self.status());
        if tip != self.tip {
            if let Some(t) = &self.tray {
                t.set_tip(&tip);
            }
            if std::env::var_os("WPME_DEBUG").is_some() {
                println!("status: {}", self.status());
            }
            self.tip = tip;
        }
    }

    /// Persist the current per-monitor wallpapers (drops any --walls override).
    fn pin_walls(&mut self) {
        for s in &self.surfaces {
            self.settings.walls.insert(s.monitor.device.clone(), s.wallpaper_name.clone());
        }
        self.walls_override = None;
    }

    fn set_wall(&mut self, index: usize, name: &str) {
        self.pin_walls();
        if let Some(s) = self.surfaces.get_mut(index) {
            match s.set_wallpaper(&self.gpu, name) {
                Ok(()) => {
                    self.settings.walls.insert(s.monitor.device.clone(), name.to_string());
                }
                Err(e) => eprintln!("could not switch monitor {} to {name}: {e}", index + 1),
            }
        }
    }

    fn handle_command(&mut self, cmd: u32) {
        use tray::*;
        match cmd {
            c if (CMD_WALL_BASE..CMD_ALL_BASE).contains(&c) => {
                let m = ((c - CMD_WALL_BASE) / 16) as usize;
                let i = ((c - CMD_WALL_BASE) % 16) as usize;
                if let Some(name) = wallpapers::NAMES.get(i) {
                    self.set_wall(m, name);
                    self.settings.save();
                }
            }
            c if (CMD_ALL_BASE..CMD_ALL_BASE + 16).contains(&c) => {
                if let Some(name) = wallpapers::NAMES.get((c - CMD_ALL_BASE) as usize) {
                    for m in 0..self.surfaces.len() {
                        self.set_wall(m, name);
                    }
                    self.settings.save();
                }
            }
            CMD_PAUSE => self.pause.user = !self.pause.user,
            CMD_FPS_30 | CMD_FPS_60 => {
                self.settings.fps = if cmd == CMD_FPS_30 { 30 } else { 60 };
                self.fps_override = None;
                self.settings.save();
            }
            CMD_PAUSE_COVERED => {
                self.settings.pause_covered = !self.settings.pause_covered;
                self.settings.save();
            }
            CMD_PAUSE_BATTERY => {
                self.settings.pause_battery = !self.settings.pause_battery;
                self.settings.save();
            }
            CMD_AUTOSTART => settings::set_autostart(!settings::autostart_enabled()),
            CMD_QUIT => unsafe { PostQuitMessage(0) },
            _ => return,
        }
        if std::env::var_os("WPME_DEBUG").is_some() {
            println!("command {cmd} handled");
        }
        self.update_tip();
    }

    fn menu_state(&self) -> MenuState {
        MenuState {
            monitors: self
                .surfaces
                .iter()
                .map(|s| (format!("Monitor {}", s.monitor.index + 1), s.wallpaper_name.clone()))
                .collect(),
            status: self.status(),
            paused: self.pause.user,
            fps: self.fps(),
            pause_covered: self.settings.pause_covered,
            pause_battery: self.settings.pause_battery,
            autostart: settings::autostart_enabled(),
        }
    }
}

fn build(app: &mut App) {
    app.surfaces.clear();
    let host = match desktop::find_host() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("could not find desktop host: {e}");
            return;
        }
    };
    println!(
        "host: {} layout, parent={:?}, below icons={:?}",
        if host.modern { "24H2+" } else { "legacy" },
        host.parent.0,
        host.below.map(|h| h.0)
    );
    let mut bounds = RECT { left: i32::MAX, top: i32::MAX, right: i32::MIN, bottom: i32::MIN };
    for mon in monitors::enumerate() {
        bounds.left = bounds.left.min(mon.rect.left);
        bounds.top = bounds.top.min(mon.rect.top);
        bounds.right = bounds.right.max(mon.rect.right);
        bounds.bottom = bounds.bottom.max(mon.rect.bottom);
        let wall = app.wall_for(&mon);
        let started = Instant::now();
        match surface::create(&app.gpu, app.hinst, &host, &mon, &wall) {
            Ok(s) => {
                println!(
                    "  monitor {} {} {}x{} at ({},{}){} -> {} ({} ms)",
                    mon.index + 1,
                    mon.device,
                    s.width,
                    s.height,
                    mon.rect.left,
                    mon.rect.top,
                    if mon.primary { " [primary]" } else { "" },
                    wall,
                    started.elapsed().as_millis()
                );
                app.surfaces.push(s);
            }
            Err(e) => eprintln!("  monitor {} failed: {e}", mon.index + 1),
        }
    }
    app.host = Some(host);
    app.bounds = bounds;
    app.refresh_pause();
}

/// Open the tray menu and run the chosen command. The APP borrow is released while the
/// menu's modal loop runs, since that loop dispatches messages to `control_proc`.
fn open_menu(hwnd: HWND, x: i32, y: i32) {
    let Some(state) = APP.with(|a| a.borrow().as_ref().map(|app| app.menu_state())) else { return };
    let cmd = tray::show_menu(hwnd, x, y, &state);
    if cmd != 0 {
        APP.with(|a| {
            if let Some(app) = a.borrow_mut().as_mut() {
                app.handle_command(cmd);
            }
        });
    }
}

unsafe extern "system" fn ctrl_handler(_: u32) -> BOOL {
    let _ = PostThreadMessageW(MAIN_THREAD.load(Ordering::SeqCst), WM_QUIT, WPARAM(0), LPARAM(0));
    // Give the main thread a moment to clean up before the process is torn down.
    std::thread::sleep(Duration::from_millis(1500));
    BOOL(1)
}

unsafe extern "system" fn control_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let taskbar = TASKBAR_CREATED.load(Ordering::Relaxed);
    if msg == WM_DISPLAYCHANGE || (taskbar != 0 && msg == taskbar) {
        if msg == taskbar {
            APP.with(|a| {
                if let Some(t) = a.borrow().as_ref().and_then(|app| app.tray.as_ref()) {
                    t.add();
                }
            });
        }
        // Debounce: layout changes arrive in bursts.
        SetTimer(hwnd, TIMER_REBUILD, 700, None);
        return LRESULT(0);
    }
    match msg {
        tray::WM_TRAY => {
            let event = (lp.0 & 0xFFFF) as u32;
            if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                open_menu(hwnd, p.x, p.y);
            }
            LRESULT(0)
        }
        WM_TEST_COMMAND => {
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    app.handle_command(wp.0 as u32);
                }
            });
            LRESULT(0)
        }
        WM_TEST_MENU => {
            let x = (lp.0 & 0xFFFF) as i16 as i32;
            let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
            SetTimer(hwnd, TIMER_END_MENU, 2500, None);
            open_menu(hwnd, x, y);
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            let locked = match wp.0 {
                WTS_SESSION_LOCK => Some(true),
                WTS_SESSION_UNLOCK => Some(false),
                _ => None,
            };
            if let Some(l) = locked {
                APP.with(|a| {
                    if let Some(app) = a.borrow_mut().as_mut() {
                        app.pause.locked = l;
                        app.update_tip();
                    }
                });
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                TIMER_EXIT => PostQuitMessage(0),
                TIMER_END_MENU => {
                    let _ = KillTimer(hwnd, TIMER_END_MENU);
                    let _ = EndMenu();
                }
                TIMER_REBUILD => {
                    let _ = KillTimer(hwnd, TIMER_REBUILD);
                    println!("display or Explorer changed; rebuilding");
                    APP.with(|a| {
                        if let Some(app) = a.borrow_mut().as_mut() {
                            build(app);
                        }
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

/// Pump pending window messages. Returns false on WM_QUIT.
fn pump() -> bool {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

/// Show an error dialog; release builds have no console, so this is the only visible report.
fn error_box(text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(HWND::default(), PCWSTR(text.as_ptr()), w!("WallPaperME"), MB_OK | MB_ICONERROR);
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("{info}");
        error_box(&format!("WallPaperME stopped because of an internal error:

{info}"));
    }));
    if let Err(e) = run() {
        eprintln!("{e}");
        error_box(&format!(
            "WallPaperME could not start.

{e}

This PC needs Windows 10 or 11 with Direct3D 11 (a GPU is optional)."
        ));
    }
}

fn run() -> Result<()> {
    unsafe {
        // Print to the terminal we were started from, if any (release builds have no console).
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }

    // One instance per user session.
    let _instance = unsafe { CreateMutexW(None, true, w!("Local\\WallPaperME.Instance"))? };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        println!("WallPaperME is already running");
        return Ok(());
    }

    let walls_override: Option<Vec<String>> = arg("--walls").map(|s| {
        s.split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| wallpapers::NAMES.contains(&s.as_str()))
            .collect()
    });
    let walls_override = walls_override.filter(|w| !w.is_empty());
    let fps_override = arg("--fps").and_then(|s| s.parse::<u32>().ok()).map(|f| f.clamp(5, 240));
    let debug = std::env::var_os("WPME_DEBUG").is_some();
    let snap_dir = std::env::var_os("WPME_SNAP").map(std::path::PathBuf::from);
    let snap_at: f32 = std::env::var("WPME_SNAP_AT").ok().and_then(|s| s.parse().ok()).unwrap_or(3.0);
    let settings = Settings::load();
    println!("settings: {}", settings::path().display());

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        MAIN_THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
        let _ = SetConsoleCtrlHandler(Some(ctrl_handler), true);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);

        let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
        surface::register_class(hinst);

        // Hidden top-level window: tray callbacks, display/Explorer/session broadcasts.
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(control_proc),
            hInstance: hinst,
            lpszClassName: w!("WallPaperME.Control"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let control = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("WallPaperME.Control"),
            w!("WallPaperME"),
            WS_OVERLAPPED,
            0, 0, 0, 0,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )?;
        let _ = WTSRegisterSessionNotification(control, NOTIFY_FOR_THIS_SESSION);

        let gpu = Gpu::new()?;
        let mut app = App {
            hinst,
            gpu,
            settings,
            walls_override,
            fps_override,
            autopause: !flag("--no-autopause"),
            host: None,
            surfaces: Vec::new(),
            bounds: RECT::default(),
            pause: PauseState::default(),
            tray: Some(Tray::new(control, hinst)),
            tip: String::new(),
        };
        build(&mut app);
        if app.gpu.software {
            println!("software rendering: one-third resolution, up to 20 fps");
        }
        if app.surfaces.is_empty() {
            error_box(
                "WallPaperME could not place a wallpaper behind the desktop icons.

                 It will try again when the display or Explorer changes. Quit it from the tray icon.",
            );
        }
        println!("status: {}", app.status());
        APP.with(|a| *a.borrow_mut() = Some(app));

        if let Some(secs) = arg("--seconds").and_then(|s| s.parse::<u32>().ok()) {
            SetTimer(control, TIMER_EXIT, secs * 1000, None);
            println!("running for {secs}s");
        }
    }

    let start = Instant::now();
    let mut next = Instant::now();
    let mut last = 0.0f32;
    let mut input = Input::new();
    let mut snapped = false;
    let mut frames = 0u32;
    let mut stat_t = 0.0f32;
    let mut z_check = 0.0f32;
    let mut pause_check = 0.0f32;

    while pump() {
        let time = start.elapsed().as_secs_f32();
        let dt = (time - last).max(1e-4);
        last = time;

        let (active, fps) = APP.with(|a| {
            let mut a = a.borrow_mut();
            let Some(app) = a.as_mut() else { return (false, 60) };

            if time - pause_check >= 0.5 {
                pause_check = time;
                app.refresh_pause();
            }
            let paused: Vec<bool> = (0..app.surfaces.len()).map(|i| app.paused_reason(i).is_some()).collect();
            let active = paused.iter().any(|p| !p);

            if active {
                input.poll(time, app.bounds);
                for (i, s) in app.surfaces.iter_mut().enumerate() {
                    if paused[i] {
                        continue;
                    }
                    let r = s.monitor.rect;
                    let inside = input.pos[0] >= r.left as f32
                        && input.pos[0] < r.right as f32
                        && input.pos[1] >= r.top as f32
                        && input.pos[1] < r.bottom as f32;
                    let k = s.render_scale;
                    let local = [(input.pos[0] - r.left as f32) * k, (input.pos[1] - r.top as f32) * k];
                    let here = inside && input.over_desktop;
                    let frame = Frame {
                        width: s.width,
                        height: s.height,
                        time,
                        dt,
                        cursor: here.then_some(local),
                        delta: if here { [input.delta[0] * k, input.delta[1] * k] } else { [0.0; 2] },
                        click: (here && input.clicked).then_some(local),
                        scale: s.height as f32 / 1080.0,
                    };
                    s.render(&app.gpu, &frame);
                }
                if let Some(dir) = &snap_dir {
                    if !snapped && time >= snap_at {
                        snapped = true;
                        for s in &app.surfaces {
                            let path = dir.join(format!("monitor{}_{}.bmp", s.monitor.index + 1, s.wallpaper_name));
                            match s.snapshot(&app.gpu, &path) {
                                Ok(()) => println!("snapshot {}", path.display()),
                                Err(e) => eprintln!("snapshot failed: {e}"),
                            }
                        }
                    }
                }
                for (i, s) in app.surfaces.iter().enumerate() {
                    if !paused[i] {
                        s.present();
                    }
                }
            }

            if time - z_check >= 1.0 {
                z_check = time;
                if let Some(host) = &app.host {
                    let hwnds: Vec<HWND> = app.surfaces.iter().map(|s| s.hwnd).collect();
                    if desktop::enforce_z_order(host, &hwnds) && debug {
                        println!("z-order restored below icons");
                    }
                }
            }
            (active, app.fps())
        });

        if active {
            frames += 1;
        }
        if debug && time - stat_t >= 2.0 {
            println!("fps {:.1}", frames as f32 / (time - stat_t));
            frames = 0;
            stat_t = time;
        }

        if active {
            // Pace to the frame cap.
            next += Duration::from_secs_f32(1.0 / fps as f32);
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                next = now;
            }
        } else {
            // Everything paused: sleep until a message arrives or the next pause check.
            unsafe {
                MsgWaitForMultipleObjects(None, FALSE, 250, QS_ALLINPUT);
            }
            next = Instant::now();
        }
    }

    // Tear down surfaces and GPU objects here, not in the thread-local destructor.
    let app = APP.with(|a| a.borrow_mut().take());
    let host = app.as_ref().and_then(|a| a.host);
    if let Some(t) = app.as_ref().and_then(|a| a.tray.as_ref()) {
        t.remove();
    }
    drop(app);
    desktop::restore_wallpaper(host);
    println!("stopped; wallpaper restored");
    Ok(())
}
