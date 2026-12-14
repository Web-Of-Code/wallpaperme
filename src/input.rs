//! Global cursor state, polled once per frame (no hooks).
//!
//! `WPME_DEMO=1` replaces the real cursor with a synthetic path and periodic clicks,
//! so the wallpapers can be tested without touching the mouse.

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetCursorPos, WindowFromPoint, GA_ROOT,
};

pub struct Input {
    /// Cursor in virtual-screen pixels.
    pub pos: [f32; 2],
    /// Movement since last frame (zero when the cursor just arrived on the desktop).
    pub delta: [f32; 2],
    /// Cursor is over the desktop (not over an app window).
    pub over_desktop: bool,
    /// Left button went down this frame while over the desktop.
    pub clicked: bool,
    was_down: bool,
    was_over: bool,
    demo: bool,
    demo_clicks: i64,
}

impl Input {
    pub fn new() -> Self {
        Input {
            pos: [0.0; 2],
            delta: [0.0; 2],
            over_desktop: false,
            clicked: false,
            was_down: false,
            was_over: false,
            demo: std::env::var_os("WPME_DEMO").is_some(),
            demo_clicks: 0,
        }
    }

    pub fn poll(&mut self, time: f32, bounds: RECT) {
        let (pos, over, down) = if self.demo { self.demo_state(time, bounds) } else { real_state() };
        self.delta = if over && self.was_over { [pos[0] - self.pos[0], pos[1] - self.pos[1]] } else { [0.0; 2] };
        self.clicked = over && down && !self.was_down;
        self.pos = pos;
        self.over_desktop = over;
        self.was_over = over;
        self.was_down = down;
    }

    fn demo_state(&mut self, t: f32, b: RECT) -> ([f32; 2], bool, bool) {
        let w = (b.right - b.left) as f32;
        let h = (b.bottom - b.top) as f32;
        let x = b.left as f32 + w * (0.5 + 0.46 * (t * 0.23).sin());
        let y = b.top as f32 + h * (0.5 + 0.36 * (t * 1.31).sin());
        let n = (t / 2.5) as i64;
        let down = n != self.demo_clicks;
        self.demo_clicks = n;
        ([x, y], true, down)
    }
}

fn real_state() -> ([f32; 2], bool, bool) {
    unsafe {
        let mut p = POINT::default();
        if GetCursorPos(&mut p).is_err() {
            return ([0.0; 2], false, false);
        }
        let root = GetAncestor(WindowFromPoint(p), GA_ROOT);
        let mut buf = [0u16; 32];
        let n = GetClassNameW(root, &mut buf) as usize;
        let class = String::from_utf16_lossy(&buf[..n]);
        let over = class == "Progman" || class == "WorkerW";
        let down = GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0;
        ([p.x as f32, p.y as f32], over, down)
    }
}
