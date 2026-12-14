//! Time-of-day sky following the local clock.
//!
//! `WPME_SKY_HOUR=<0..24>` pins the hour (testing).

use windows::core::Result;
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11PixelShader, ID3D11RenderTargetView};
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::{Frame, Wallpaper};
use crate::gpu::Gpu;

const SRC: &str = include_str!("../shaders/sky.hlsl");

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Params {
    screen: [f32; 2],
    time: f32,
    scale: f32,
    cursor: [f32; 2],
    cursor_on: f32,
    hour: f32,
    sunrise: f32,
    sunset: f32,
    shoot_age: f32,
    seed: f32,
    shoot: [f32; 2],
    shoot_dir: [f32; 2],
}

pub struct Sky {
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    seed: f32,
    shoot: [f32; 2],
    shoot_dir: [f32; 2],
    shoot_time: f32,
    next_ambient: f32,
    rng: u32,
}

impl Sky {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Result<Self> {
        Ok(Sky {
            ps: gpu.pixel_shader(SRC, "ps_sky")?,
            cb: gpu.cbuffer::<Params>()?,
            seed: (width ^ (height << 3)) as f32 * 0.013,
            shoot: [0.0; 2],
            shoot_dir: [0.0; 2],
            shoot_time: -100.0,
            next_ambient: 8.0,
            rng: 0x1234_5678 ^ width,
        })
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// (hour, sunrise, sunset) for today. Day length follows the season for about 40°N.
fn clock() -> (f32, f32, f32) {
    let t = unsafe { GetLocalTime() };
    let mut hour = t.wHour as f32 + t.wMinute as f32 / 60.0 + t.wSecond as f32 / 3600.0;
    if let Some(h) = std::env::var("WPME_SKY_HOUR").ok().and_then(|s| s.parse::<f32>().ok()) {
        hour = h.rem_euclid(24.0);
    }
    let doy = (t.wMonth as f32 - 1.0) * 30.44 + t.wDay as f32;
    let day_len = 12.0 + 2.8 * (std::f32::consts::TAU * (doy - 80.0) / 365.0).sin();
    let noon = 12.75;
    (hour, noon - day_len / 2.0, noon + day_len / 2.0)
}

impl Wallpaper for Sky {
    fn render(&mut self, gpu: &Gpu, out: &ID3D11RenderTargetView, f: &Frame) {
        let (hour, sunrise, sunset) = clock();
        let aspect = f.width as f32 / f.height as f32;
        if let Some(c) = f.click {
            self.shoot = [c[0] / f.height as f32, c[1] / f.height as f32];
            let side = if self.shoot[0] < aspect * 0.5 { 1.0 } else { -1.0 };
            self.shoot_dir = [side * 0.85, 0.5];
            self.shoot_time = f.time;
        } else if f.time >= self.next_ambient {
            // An ambient shooting star every 12-30 s (visible at night).
            self.next_ambient = f.time + 12.0 + 18.0 * self.rand();
            self.shoot = [aspect * (0.2 + 0.6 * self.rand()), 0.05 + 0.25 * self.rand()];
            let side = if self.rand() < 0.5 { 1.0 } else { -1.0 };
            self.shoot_dir = [side * 0.85, 0.45];
            self.shoot_time = f.time;
        }
        let p = Params {
            screen: [f.width as f32, f.height as f32],
            time: f.time,
            scale: f.scale,
            cursor: f.cursor.unwrap_or([-1e5, -1e5]),
            cursor_on: if f.cursor.is_some() { 1.0 } else { 0.0 },
            hour,
            sunrise,
            sunset,
            shoot_age: f.time - self.shoot_time,
            seed: self.seed,
            shoot: self.shoot,
            shoot_dir: self.shoot_dir,
        };
        gpu.upload(&self.cb, &p);
        gpu.pass(&self.ps, &self.cb, &[], out, f.width, f.height);
    }
}
