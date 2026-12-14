//! Wallpaper implementations.

pub mod audio_waves;
pub mod fluid;
pub mod particles;
pub mod ripples;
pub mod sky;

use windows::core::Result;
use windows::Win32::Graphics::Direct3D11::ID3D11RenderTargetView;

use crate::gpu::Gpu;

/// Per-frame inputs for one surface, in that surface's pixel space.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub time: f32,
    pub dt: f32,
    /// Cursor position when it is over the desktop on this monitor.
    pub cursor: Option<[f32; 2]>,
    pub delta: [f32; 2],
    /// Click position, on the frame the click happened.
    pub click: Option<[f32; 2]>,
    /// Size multiplier relative to a 1080p screen.
    pub scale: f32,
}

pub trait Wallpaper {
    fn render(&mut self, gpu: &Gpu, out: &ID3D11RenderTargetView, f: &Frame);
}

pub const NAMES: &[&str] = &["fluid", "particles", "ripples", "sky", "audio"];

pub fn create(name: &str, gpu: &Gpu, width: u32, height: u32) -> Result<Box<dyn Wallpaper>> {
    Ok(match name {
        "particles" => Box::new(particles::Particles::new(gpu, width, height)?),
        "ripples" => Box::new(ripples::Ripples::new(gpu, width, height)?),
        "sky" => Box::new(sky::Sky::new(gpu, width, height)?),
        "audio" => Box::new(audio_waves::AudioWaves::new(gpu)?),
        _ => Box::new(fluid::Fluid::new(gpu, width, height)?),
    })
}

/// Smoothly cycling brand colour.
pub fn brand(t: f32) -> [f32; 3] {
    const C: [[f32; 3]; 4] = [
        [0.00, 0.90, 0.78], // teal
        [0.04, 0.24, 1.00], // blue
        [1.00, 0.04, 0.55], // magenta
        [0.45, 0.12, 1.00], // violet
    ];
    let t = t.rem_euclid(C.len() as f32);
    let i = t as usize;
    let f = t - i as f32;
    let f = f * f * (3.0 - 2.0 * f);
    let a = C[i];
    let b = C[(i + 1) % C.len()];
    [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f]
}
