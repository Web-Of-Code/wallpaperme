//! Shared Direct3D 11 / DirectComposition state and small rendering helpers.

use std::ffi::CString;

use windows::core::{Interface, Result, PCSTR};
use windows::Win32::Foundation::{FALSE, HMODULE, TRUE};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, IDXGIDevice, IDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS};

/// HLSL shared by every wallpaper: fullscreen triangle, sampler, brand colours.
pub const COMMON_HLSL: &str = include_str!("shaders/common.hlsl");

pub struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub factory: IDXGIFactory2,
    /// No usable GPU: rendering runs on the CPU (WARP or the Basic Render Driver).
    pub software: bool,
    pub dcomp: IDCompositionDevice,
    pub vs_full: ID3D11VertexShader,
    pub linear: ID3D11SamplerState,
    /// dest += src
    pub blend_add: ID3D11BlendState,
    /// dest *= src
    pub blend_mul: ID3D11BlendState,
}

unsafe fn create_device(
    kind: D3D_DRIVER_TYPE,
    device: &mut Option<ID3D11Device>,
    ctx: &mut Option<ID3D11DeviceContext>,
) -> Result<()> {
    D3D11CreateDevice(
        None,
        kind,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        Some(&[D3D_FEATURE_LEVEL_11_0]),
        D3D11_SDK_VERSION,
        Some(device),
        None,
        Some(ctx),
    )
}

impl Gpu {
    pub fn new() -> Result<Self> {
        unsafe {
            // Hardware first; WARP (CPU rasterizer) when there is no usable GPU.
            // WPME_WARP=1 forces WARP for testing.
            let force_warp = std::env::var_os("WPME_WARP").is_some();
            let mut device = None;
            let mut ctx = None;
            let mut warp = force_warp;
            if !force_warp {
                if let Err(e) = create_device(D3D_DRIVER_TYPE_HARDWARE, &mut device, &mut ctx) {
                    eprintln!("no hardware Direct3D 11 device ({e}); using software rendering");
                    warp = true;
                }
            }
            if warp {
                create_device(D3D_DRIVER_TYPE_WARP, &mut device, &mut ctx)?;
            }
            let device: ID3D11Device = device.unwrap();
            let ctx = ctx.unwrap();
            let dxgi: IDXGIDevice = device.cast()?;
            // The Basic Render Driver (vendor 0x1414) is WARP behind a hardware device type.
            let basic = dxgi.GetAdapter().and_then(|a| a.GetDesc()).map(|d| d.VendorId == 0x1414).unwrap_or(false);
            let software = warp || basic;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;

            let code = compile(COMMON_HLSL, "vs_full", "vs_5_0")?;
            let mut vs_full = None;
            device.CreateVertexShader(&code, None, Some(&mut vs_full))?;

            let sd = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: f32::MAX,
            };
            let mut linear = None;
            device.CreateSamplerState(&sd, Some(&mut linear))?;

            let blend_add = blend(&device, D3D11_BLEND_ONE, D3D11_BLEND_ONE)?;
            let blend_mul = blend(&device, D3D11_BLEND_ZERO, D3D11_BLEND_SRC_COLOR)?;

            Ok(Gpu {
                device,
                ctx,
                factory,
                software,
                dcomp,
                vs_full: vs_full.unwrap(),
                linear: linear.unwrap(),
                blend_add,
                blend_mul,
            })
        }
    }

    pub fn pixel_shader(&self, src: &str, entry: &str) -> Result<ID3D11PixelShader> {
        let code = compile(src, entry, "ps_5_0")?;
        let mut s = None;
        unsafe { self.device.CreatePixelShader(&code, None, Some(&mut s))? };
        Ok(s.unwrap())
    }

    pub fn vertex_shader(&self, src: &str, entry: &str) -> Result<ID3D11VertexShader> {
        let code = compile(src, entry, "vs_5_0")?;
        let mut s = None;
        unsafe { self.device.CreateVertexShader(&code, None, Some(&mut s))? };
        Ok(s.unwrap())
    }

    pub fn compute_shader(&self, src: &str, entry: &str) -> Result<ID3D11ComputeShader> {
        let code = compile(src, entry, "cs_5_0")?;
        let mut s = None;
        unsafe { self.device.CreateComputeShader(&code, None, Some(&mut s))? };
        Ok(s.unwrap())
    }

    /// Constant buffer sized for `T` (rounded up to 16 bytes).
    pub fn cbuffer<T>(&self) -> Result<ID3D11Buffer> {
        let size = (std::mem::size_of::<T>() as u32 + 15) & !15;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut b = None;
        unsafe { self.device.CreateBuffer(&desc, None, Some(&mut b))? };
        Ok(b.unwrap())
    }

    pub fn upload<T>(&self, buf: &ID3D11Buffer, v: &T) {
        unsafe { self.ctx.UpdateSubresource(buf, 0, None, v as *const T as *const _, 0, 0) };
    }

    pub fn viewport(&self, w: u32, h: u32) {
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: w as f32,
            Height: h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe { self.ctx.RSSetViewports(Some(&[vp])) };
    }

    /// Fullscreen pass: `ps` reads `srvs` (t0..) with constants `cb` (b0), writes `rtv`.
    pub fn pass(
        &self,
        ps: &ID3D11PixelShader,
        cb: &ID3D11Buffer,
        srvs: &[&ID3D11ShaderResourceView],
        rtv: &ID3D11RenderTargetView,
        w: u32,
        h: u32,
    ) {
        unsafe {
            let ctx = &self.ctx;
            ctx.PSSetShaderResources(0, Some(&[None, None]));
            ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.viewport(w, h);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs_full, None);
            ctx.PSSetShader(ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.linear.clone())]));
            if !srvs.is_empty() {
                let list: Vec<Option<ID3D11ShaderResourceView>> =
                    srvs.iter().map(|s| Some((*s).clone())).collect();
                ctx.PSSetShaderResources(0, Some(&list));
            }
            ctx.Draw(3, 0);
        }
    }
}

fn blend(device: &ID3D11Device, src: D3D11_BLEND, dst: D3D11_BLEND) -> Result<ID3D11BlendState> {
    let rt = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: TRUE,
        SrcBlend: src,
        DestBlend: dst,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_ZERO,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let desc = D3D11_BLEND_DESC {
        AlphaToCoverageEnable: FALSE,
        IndependentBlendEnable: FALSE,
        RenderTarget: [rt; 8],
    };
    let mut b = None;
    unsafe { device.CreateBlendState(&desc, Some(&mut b))? };
    Ok(b.unwrap())
}

/// Compile HLSL with the shared prelude prepended when `src` is not the prelude itself.
pub fn compile(src: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    let full = if std::ptr::eq(src, COMMON_HLSL) { src.to_string() } else { format!("{COMMON_HLSL}\n{src}") };
    let entry_c = CString::new(entry).unwrap();
    let target_c = CString::new(target).unwrap();
    unsafe {
        let mut code = None;
        let mut errors = None;
        let r = D3DCompile(
            full.as_ptr() as *const _,
            full.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry_c.as_ptr() as *const u8),
            PCSTR(target_c.as_ptr() as *const u8),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Err(e) = r {
            if let Some(b) = errors {
                let msg = std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize());
                eprintln!("shader {entry}: {}", String::from_utf8_lossy(msg));
            }
            return Err(e);
        }
        let b = code.unwrap();
        Ok(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec())
    }
}

/// Render-target texture readable as a shader resource.
pub struct Target {
    pub rtv: ID3D11RenderTargetView,
    pub srv: ID3D11ShaderResourceView,
}

impl Target {
    pub fn new(gpu: &Gpu, w: u32, h: u32, format: DXGI_FORMAT) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        unsafe {
            let mut tex = None;
            gpu.device.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let tex = tex.unwrap();
            let mut rtv = None;
            gpu.device.CreateRenderTargetView(&tex, None, Some(&mut rtv))?;
            let mut srv = None;
            gpu.device.CreateShaderResourceView(&tex, None, Some(&mut srv))?;
            let rtv = rtv.unwrap();
            gpu.ctx.ClearRenderTargetView(&rtv, &[0.0; 4]);
            Ok(Target { rtv, srv: srv.unwrap() })
        }
    }
}

/// Two targets swapped after each write.
pub struct PingPong {
    pub read: Target,
    pub write: Target,
}

impl PingPong {
    pub fn new(gpu: &Gpu, w: u32, h: u32, format: DXGI_FORMAT) -> Result<Self> {
        Ok(PingPong { read: Target::new(gpu, w, h, format)?, write: Target::new(gpu, w, h, format)? })
    }
    pub fn swap(&mut self) {
        std::mem::swap(&mut self.read, &mut self.write);
    }
}
