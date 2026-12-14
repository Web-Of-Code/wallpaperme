//! Fluid ink: the cursor stirs coloured ink; three slow emitters keep it alive.

use windows::core::Result;
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11PixelShader, ID3D11RenderTargetView};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R16_FLOAT,
};

use super::{brand, Frame, Wallpaper};
use crate::gpu::{Gpu, PingPong, Target};

const SRC: &str = include_str!("../shaders/fluid.hlsl");

const SIM_SHORT_SIDE: u32 = 192;
const DYE_SHORT_SIDE: u32 = 600;
const JACOBI_ITERATIONS: u32 = 20;
const CURL: f32 = 22.0;
const PRESSURE_DECAY: f32 = 0.8;
const VELOCITY_DISSIPATION: f32 = 0.2;
const DYE_DISSIPATION: f32 = 0.7;
const CURSOR_FORCE: f32 = 1.2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Params {
    texel: [f32; 2],
    dt: f32,
    value: f32,
    center: [f32; 2],
    radius: f32,
    aspect: f32,
    color: [f32; 4],
    extra: [f32; 4],
}

struct Shaders {
    splat: ID3D11PixelShader,
    advect: ID3D11PixelShader,
    curl: ID3D11PixelShader,
    vorticity: ID3D11PixelShader,
    divergence: ID3D11PixelShader,
    scale: ID3D11PixelShader,
    pressure: ID3D11PixelShader,
    gradient: ID3D11PixelShader,
    display: ID3D11PixelShader,
}

pub struct Fluid {
    sim: (u32, u32),
    jacobi: u32,
    dye_size: (u32, u32),
    aspect: f32,
    vel: PingPong,
    dye: PingPong,
    pressure: PingPong,
    div: Target,
    curl: Target,
    ps: Shaders,
    cb: ID3D11Buffer,
    emit_prev: [[f32; 2]; 3],
}

fn grid(w: u32, h: u32, short: u32) -> (u32, u32) {
    let s = short as f32 / w.min(h) as f32;
    (((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1))
}

impl Fluid {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Result<Self> {
        // Software rendering: coarser sim, dye no finer than the output, fewer solver passes.
        let (sim_short, jacobi) = if gpu.software { (96, 10) } else { (SIM_SHORT_SIDE, JACOBI_ITERATIONS) };
        let dye_short = if gpu.software { DYE_SHORT_SIDE.min(width.min(height)) } else { DYE_SHORT_SIDE };
        let sim = grid(width, height, sim_short);
        let dye_size = grid(width, height, dye_short);
        let ps = |e: &str| gpu.pixel_shader(SRC, e);
        Ok(Fluid {
            sim,
            jacobi,
            dye_size,
            aspect: width as f32 / height as f32,
            vel: PingPong::new(gpu, sim.0, sim.1, DXGI_FORMAT_R16G16_FLOAT)?,
            dye: PingPong::new(gpu, dye_size.0, dye_size.1, DXGI_FORMAT_R16G16B16A16_FLOAT)?,
            pressure: PingPong::new(gpu, sim.0, sim.1, DXGI_FORMAT_R16_FLOAT)?,
            div: Target::new(gpu, sim.0, sim.1, DXGI_FORMAT_R16_FLOAT)?,
            curl: Target::new(gpu, sim.0, sim.1, DXGI_FORMAT_R16_FLOAT)?,
            ps: Shaders {
                splat: ps("ps_splat")?,
                advect: ps("ps_advect")?,
                curl: ps("ps_curl")?,
                vorticity: ps("ps_vorticity")?,
                divergence: ps("ps_divergence")?,
                scale: ps("ps_scale")?,
                pressure: ps("ps_pressure")?,
                gradient: ps("ps_gradient")?,
                display: ps("ps_display")?,
            },
            cb: gpu.cbuffer::<Params>()?,
            emit_prev: [[0.5; 2]; 3],
        })
    }

    /// Add velocity (sim texels/s) and dye at `uv`.
    fn splat(&mut self, gpu: &Gpu, uv: [f32; 2], vel: [f32; 2], dye: [f32; 3], radius: f32) {
        let mut p = Params { center: uv, radius, aspect: self.aspect, ..Default::default() };
        p.color = [vel[0], vel[1], 0.0, 0.0];
        gpu.upload(&self.cb, &p);
        gpu.pass(&self.ps.splat, &self.cb, &[&self.vel.read.srv], &self.vel.write.rtv, self.sim.0, self.sim.1);
        self.vel.swap();
        p.color = [dye[0], dye[1], dye[2], 0.0];
        gpu.upload(&self.cb, &p);
        gpu.pass(&self.ps.splat, &self.cb, &[&self.dye.read.srv], &self.dye.write.rtv, self.dye_size.0, self.dye_size.1);
        self.dye.swap();
    }

    fn step(&mut self, gpu: &Gpu, dt: f32) {
        let (sw, sh) = self.sim;
        let texel = [1.0 / sw as f32, 1.0 / sh as f32];
        let mut p = Params { texel, dt, aspect: self.aspect, ..Default::default() };
        let cb = &self.cb;

        gpu.upload(cb, &p);
        gpu.pass(&self.ps.curl, cb, &[&self.vel.read.srv], &self.curl.rtv, sw, sh);

        p.value = CURL;
        gpu.upload(cb, &p);
        gpu.pass(&self.ps.vorticity, cb, &[&self.vel.read.srv, &self.curl.srv], &self.vel.write.rtv, sw, sh);
        self.vel.swap();

        gpu.pass(&self.ps.divergence, cb, &[&self.vel.read.srv], &self.div.rtv, sw, sh);

        p.value = PRESSURE_DECAY;
        gpu.upload(cb, &p);
        gpu.pass(&self.ps.scale, cb, &[&self.pressure.read.srv], &self.pressure.write.rtv, sw, sh);
        self.pressure.swap();

        for _ in 0..self.jacobi {
            gpu.pass(&self.ps.pressure, cb, &[&self.pressure.read.srv, &self.div.srv], &self.pressure.write.rtv, sw, sh);
            self.pressure.swap();
        }

        gpu.pass(&self.ps.gradient, cb, &[&self.pressure.read.srv, &self.vel.read.srv], &self.vel.write.rtv, sw, sh);
        self.vel.swap();

        p.value = VELOCITY_DISSIPATION;
        gpu.upload(cb, &p);
        gpu.pass(&self.ps.advect, cb, &[&self.vel.read.srv, &self.vel.read.srv], &self.vel.write.rtv, sw, sh);
        self.vel.swap();

        p.value = DYE_DISSIPATION;
        gpu.upload(cb, &p);
        gpu.pass(&self.ps.advect, cb, &[&self.vel.read.srv, &self.dye.read.srv], &self.dye.write.rtv, self.dye_size.0, self.dye_size.1);
        self.dye.swap();
    }
}

impl Wallpaper for Fluid {
    fn render(&mut self, gpu: &Gpu, out: &ID3D11RenderTargetView, f: &Frame) {
        let dt = f.dt.clamp(0.001, 1.0 / 30.0);
        let (w, h) = (f.width as f32, f.height as f32);
        let (sw, sh) = (self.sim.0 as f32, self.sim.1 as f32);
        let base_radius = 0.0022;

        // Ambient emitters on slow Lissajous paths.
        for i in 0..3 {
            let k = i as f32;
            let t = f.time * (0.11 + 0.03 * k) + k * 2.1;
            let uv = [0.5 + 0.40 * (t * 1.0 + k).sin(), 0.5 + 0.36 * (t * 1.37 + k * 1.7).sin()];
            let prev = self.emit_prev[i];
            self.emit_prev[i] = uv;
            let vel = [(uv[0] - prev[0]) / dt * sw * 1.6, (uv[1] - prev[1]) / dt * sh * 1.6];
            let c = brand(f.time * 0.12 + k * 1.33);
            let s = 0.075;
            self.splat(gpu, uv, vel, [c[0] * s, c[1] * s, c[2] * s], base_radius * 0.9);
        }

        // Cursor stirs the ink.
        if let Some(c) = f.cursor {
            if f.delta != [0.0, 0.0] {
                let uv = [c[0] / w, c[1] / h];
                let vel = [f.delta[0] * sw / w / dt * CURSOR_FORCE, f.delta[1] * sh / h / dt * CURSOR_FORCE];
                let speed = (f.delta[0].hypot(f.delta[1]) / (8.0 * f.scale)).min(1.0);
                let col = brand(f.time * 0.25);
                let s = 0.10 + 0.25 * speed;
                self.splat(gpu, uv, vel, [col[0] * s, col[1] * s, col[2] * s], base_radius);
            }
        }

        // Click: radial burst.
        if let Some(c) = f.click {
            let uv = [c[0] / w, c[1] / h];
            for i in 0..10 {
                let a = i as f32 / 10.0 * std::f32::consts::TAU + f.time;
                let dir = [a.cos(), a.sin()];
                let col = brand(f.time * 0.25 + i as f32 * 0.4);
                let at = [uv[0] + dir[0] * 0.01 / self.aspect, uv[1] + dir[1] * 0.01];
                self.splat(gpu, at, [dir[0] * 420.0, dir[1] * 420.0], [col[0] * 0.5, col[1] * 0.5, col[2] * 0.5], base_radius * 0.8);
            }
        }

        self.step(gpu, dt);

        let p = Params {
            texel: [1.0 / self.dye_size.0 as f32, 1.0 / self.dye_size.1 as f32],
            dt,
            aspect: self.aspect,
            extra: [f.time, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        gpu.upload(&self.cb, &p);
        gpu.pass(&self.ps.display, &self.cb, &[&self.dye.read.srv], out, f.width, f.height);
    }
}
