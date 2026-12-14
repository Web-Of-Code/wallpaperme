//! Ripple water: the cursor trails ripples, a click drops a stone, light rain falls.

use windows::core::Result;
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11PixelShader, ID3D11RenderTargetView};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16_FLOAT;

use super::{Frame, Wallpaper};
use crate::gpu::{Gpu, PingPong};

const SRC: &str = include_str!("../shaders/ripples.hlsl");

/// Simulation runs at 1/2 of screen resolution, fixed 60 steps per second.
const SIM_DIVISOR: u32 = 2;
const STEP: f32 = 1.0 / 60.0;
const DAMPING: f32 = 0.985;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Params {
    texel: [f32; 2],
    damping: f32,
    strength: f32,
    center: [f32; 2],
    radius: f32,
    aspect: f32,
    screen: [f32; 2],
    time: f32,
    scale: f32,
}

pub struct Ripples {
    sim: (u32, u32),
    aspect: f32,
    height: PingPong,
    ps_drop: ID3D11PixelShader,
    ps_step: ID3D11PixelShader,
    ps_display: ID3D11PixelShader,
    cb: ID3D11Buffer,
    acc: f32,
    next_rain: f32,
    rng: u32,
}

impl Ripples {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Result<Self> {
        let sim = ((width / SIM_DIVISOR).max(1), (height / SIM_DIVISOR).max(1));
        Ok(Ripples {
            sim,
            aspect: width as f32 / height as f32,
            height: PingPong::new(gpu, sim.0, sim.1, DXGI_FORMAT_R16G16_FLOAT)?,
            ps_drop: gpu.pixel_shader(SRC, "ps_drop")?,
            ps_step: gpu.pixel_shader(SRC, "ps_step")?,
            ps_display: gpu.pixel_shader(SRC, "ps_display")?,
            cb: gpu.cbuffer::<Params>()?,
            acc: 0.0,
            next_rain: 0.5,
            rng: 0xC0FF_EE11 ^ width,
        })
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    fn params(&self) -> Params {
        Params {
            texel: [1.0 / self.sim.0 as f32, 1.0 / self.sim.1 as f32],
            damping: DAMPING,
            aspect: self.aspect,
            ..Default::default()
        }
    }

    fn drop(&mut self, gpu: &Gpu, uv: [f32; 2], radius: f32, strength: f32) {
        let mut p = self.params();
        p.center = uv;
        p.radius = radius;
        p.strength = strength;
        gpu.upload(&self.cb, &p);
        gpu.pass(&self.ps_drop, &self.cb, &[&self.height.read.srv], &self.height.write.rtv, self.sim.0, self.sim.1);
        self.height.swap();
    }
}

impl Wallpaper for Ripples {
    fn render(&mut self, gpu: &Gpu, out: &ID3D11RenderTargetView, f: &Frame) {
        let (w, h) = (f.width as f32, f.height as f32);

        // Light rain.
        if f.time >= self.next_rain {
            self.next_rain = f.time + 0.25 + 0.9 * self.rand();
            let uv = [self.rand(), self.rand()];
            let s = 0.25 + 0.35 * self.rand();
            self.drop(gpu, uv, 0.014, -s);
        }
        // Cursor trail.
        if let Some(c) = f.cursor {
            let speed = f.delta[0].hypot(f.delta[1]) / f.scale;
            if speed > 0.5 {
                self.drop(gpu, [c[0] / w, c[1] / h], 0.018, -(0.04 + 0.012 * speed).min(0.5));
            }
        }
        // Click: a stone.
        if let Some(c) = f.click {
            self.drop(gpu, [c[0] / w, c[1] / h], 0.04, -1.6);
        }

        self.acc = (self.acc + f.dt).min(STEP * 4.0);
        let p = self.params();
        gpu.upload(&self.cb, &p);
        while self.acc >= STEP {
            self.acc -= STEP;
            gpu.pass(&self.ps_step, &self.cb, &[&self.height.read.srv], &self.height.write.rtv, self.sim.0, self.sim.1);
            self.height.swap();
        }

        let mut p = self.params();
        p.screen = [w, h];
        p.time = f.time;
        p.scale = f.scale;
        gpu.upload(&self.cb, &p);
        gpu.pass(&self.ps_display, &self.cb, &[&self.height.read.srv], out, f.width, f.height);
    }
}
