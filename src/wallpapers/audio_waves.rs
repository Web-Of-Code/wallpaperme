//! Audio waves: ribbons driven by the system audio spectrum.

use std::sync::Arc;

use windows::core::Result;
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11PixelShader, ID3D11RenderTargetView};

use super::{Frame, Wallpaper};
use crate::audio::{self, Analyzer, BANDS};
use crate::gpu::Gpu;

const SRC: &str = include_str!("../shaders/audio.hlsl");

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Params {
    screen: [f32; 2],
    time: f32,
    scale: f32,
    cursor: [f32; 2],
    cursor_on: f32,
    bass: f32,
    click: [f32; 2],
    click_age: f32,
    level: f32,
    bands: [[f32; 4]; BANDS / 4],
}

pub struct AudioWaves {
    analyzer: Arc<Analyzer>,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    click: [f32; 2],
    click_time: f32,
}

impl AudioWaves {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        Ok(AudioWaves {
            analyzer: audio::get(),
            ps: gpu.pixel_shader(SRC, "ps_audio")?,
            cb: gpu.cbuffer::<Params>()?,
            click: [0.0; 2],
            click_time: -100.0,
        })
    }
}

impl Wallpaper for AudioWaves {
    fn render(&mut self, gpu: &Gpu, out: &ID3D11RenderTargetView, f: &Frame) {
        if let Some(c) = f.click {
            self.click = c;
            self.click_time = f.time;
        }
        let b = self.analyzer.bands();
        let mut bands = [[0.0f32; 4]; BANDS / 4];
        for (i, v) in b.iter().enumerate() {
            bands[i / 4][i % 4] = *v;
        }
        let p = Params {
            screen: [f.width as f32, f.height as f32],
            time: f.time,
            scale: f.scale,
            cursor: f.cursor.unwrap_or([-1e5, -1e5]),
            cursor_on: if f.cursor.is_some() { 1.0 } else { 0.0 },
            bass: b[..8].iter().sum::<f32>() / 8.0,
            click: self.click,
            click_age: f.time - self.click_time,
            level: b.iter().sum::<f32>() / BANDS as f32,
            bands,
        };
        gpu.upload(&self.cb, &p);
        gpu.pass(&self.ps, &self.cb, &[], out, f.width, f.height);
    }
}
