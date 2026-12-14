//! Particle field: thousands of points that scatter from the cursor and drift home.

use windows::core::Result;
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;

use super::{Frame, Wallpaper};
use crate::gpu::{Gpu, Target};

const SRC: &str = include_str!("../shaders/particles.hlsl");

/// One particle per this many screen pixels.
const PIXELS_PER_PARTICLE: f32 = 90.0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Params {
    screen: [f32; 2],
    cursor: [f32; 2],
    dt: f32,
    time: f32,
    cursor_on: f32,
    scale: f32,
    click: [f32; 2],
    click_age: f32,
    count: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Particle {
    pos: [f32; 2],
    vel: [f32; 2],
    home: [f32; 2],
    seed: f32,
    pad: f32,
}

pub struct Particles {
    count: u32,
    _buffer: ID3D11Buffer,
    uav: ID3D11UnorderedAccessView,
    srv: ID3D11ShaderResourceView,
    trail: Target,
    cs: ID3D11ComputeShader,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    ps_fade: ID3D11PixelShader,
    ps_composite: ID3D11PixelShader,
    cb: ID3D11Buffer,
    click: [f32; 2],
    click_time: f32,
}

/// Small deterministic RNG (xorshift).
struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}

impl Particles {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Result<Self> {
        // Jittered grid of home positions.
        let cell = PIXELS_PER_PARTICLE.sqrt();
        let cols = (width as f32 / cell) as u32;
        let rows = (height as f32 / cell) as u32;
        let mut rng = Rng(0x9E37_79B9 ^ width ^ (height << 12));
        let mut data = Vec::with_capacity((cols * rows) as usize);
        for y in 0..rows {
            for x in 0..cols {
                let home = [(x as f32 + rng.next()) * cell, (y as f32 + rng.next()) * cell];
                data.push(Particle { pos: home, vel: [0.0; 2], home, seed: rng.next(), pad: 0.0 });
            }
        }
        let count = data.len() as u32;

        let desc = D3D11_BUFFER_DESC {
            ByteWidth: count * std::mem::size_of::<Particle>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_UNORDERED_ACCESS.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: std::mem::size_of::<Particle>() as u32,
        };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as *const _, SysMemPitch: 0, SysMemSlicePitch: 0 };
        let (buffer, uav, srv) = unsafe {
            let mut b = None;
            gpu.device.CreateBuffer(&desc, Some(&init), Some(&mut b))?;
            let b = b.unwrap();
            let mut u = None;
            gpu.device.CreateUnorderedAccessView(&b, None, Some(&mut u))?;
            let mut s = None;
            gpu.device.CreateShaderResourceView(&b, None, Some(&mut s))?;
            (b, u.unwrap(), s.unwrap())
        };

        Ok(Particles {
            count,
            _buffer: buffer,
            uav,
            srv,
            trail: Target::new(gpu, width, height, DXGI_FORMAT_R16G16B16A16_FLOAT)?,
            cs: gpu.compute_shader(SRC, "cs_update")?,
            vs: gpu.vertex_shader(SRC, "vs_particle")?,
            ps: gpu.pixel_shader(SRC, "ps_particle")?,
            ps_fade: gpu.pixel_shader(SRC, "ps_fade")?,
            ps_composite: gpu.pixel_shader(SRC, "ps_composite")?,
            cb: gpu.cbuffer::<Params>()?,
            click: [0.0; 2],
            click_time: -100.0,
        })
    }
}

impl Wallpaper for Particles {
    fn render(&mut self, gpu: &Gpu, out: &ID3D11RenderTargetView, f: &Frame) {
        let dt = f.dt.clamp(0.001, 1.0 / 30.0);
        if let Some(c) = f.click {
            self.click = c;
            self.click_time = f.time;
        }
        let p = Params {
            screen: [f.width as f32, f.height as f32],
            cursor: f.cursor.unwrap_or([-1e5, -1e5]),
            dt,
            time: f.time,
            cursor_on: if f.cursor.is_some() { 1.0 } else { 0.0 },
            scale: f.scale,
            click: self.click,
            click_age: f.time - self.click_time,
            count: self.count as f32,
        };
        gpu.upload(&self.cb, &p);

        unsafe {
            let ctx = &gpu.ctx;

            // Simulate.
            ctx.CSSetShader(&self.cs, None);
            ctx.CSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            let uav = Some(self.uav.clone());
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&uav), None);
            ctx.Dispatch(self.count.div_ceil(256), 1, 1);
            let none: Option<ID3D11UnorderedAccessView> = None;
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&none), None);

            // Fade trails.
            ctx.OMSetBlendState(&gpu.blend_mul, None, 0xffff_ffff);
            gpu.pass(&self.ps_fade, &self.cb, &[], &self.trail.rtv, f.width, f.height);

            // Draw particles additively.
            ctx.OMSetBlendState(&gpu.blend_add, None, 0xffff_ffff);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vs, None);
            ctx.VSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            ctx.VSSetShaderResources(0, Some(&[Some(self.srv.clone())]));
            ctx.PSSetShader(&self.ps, None);
            ctx.Draw(self.count * 6, 0);
            ctx.VSSetShaderResources(0, Some(&[None]));
            ctx.OMSetBlendState(None, None, 0xffff_ffff);

            // Composite to the screen.
            gpu.pass(&self.ps_composite, &self.cb, &[&self.trail.srv, &self.trail.srv], out, f.width, f.height);
        }
    }
}
