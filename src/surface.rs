//! One wallpaper surface per monitor: a child window behind the desktop icons,
//! presented through a DirectComposition swap chain.

use windows::core::{w, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{FALSE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::MapWindowPoints;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SetParent,
    SetWindowLongPtrW, SetWindowPos, GWL_STYLE, HMENU, HWND_TOP, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, WM_ERASEBKGND, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::desktop::Host;
use crate::gpu::Gpu;
use crate::monitors::Monitor;
use crate::wallpapers::{self, Frame, Wallpaper};

const CLASS: PCWSTR = w!("WallPaperME.Surface");

pub struct Surface {
    pub hwnd: HWND,
    pub monitor: Monitor,
    pub width: u32,
    pub height: u32,
    /// Render pixels per screen pixel (below 1 in software mode, then stretched up).
    pub render_scale: f32,
    pub wallpaper_name: String,
    wallpaper: Box<dyn Wallpaper>,
    rtv: ID3D11RenderTargetView,
    swapchain: IDXGISwapChain1,
    _visual: IDCompositionVisual,
    _target: IDCompositionTarget,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

pub fn register_class(hinst: HINSTANCE) {
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(surface_proc),
        hInstance: hinst,
        lpszClassName: CLASS,
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&wc);
    }
}

pub fn create(gpu: &Gpu, hinst: HINSTANCE, host: &Host, mon: &Monitor, wallpaper: &str) -> Result<Surface> {
    unsafe {
        // Monitor rect (screen coords) -> parent client coords.
        let mut pts = [
            POINT { x: mon.rect.left, y: mon.rect.top },
            POINT { x: mon.rect.right, y: mon.rect.bottom },
        ];
        MapWindowPoints(HWND::default(), host.parent, &mut pts);
        let (x, y) = (pts[0].x, pts[0].y);
        let (w, h) = (pts[1].x - pts[0].x, pts[1].y - pts[0].y);

        // Explorer refuses cross-process CreateWindowEx with its window as parent,
        // so create a hidden popup first, then reparent it. The popup is born tiny on the
        // primary monitor so its DPI matches Progman's before it is reparented; with popups
        // born on their own monitors, surfaces on other-DPI monitors did not show.
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("WallPaperME"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )
        .inspect_err(|e| eprintln!("    CreateWindowExW: {e}"))?;
        // From here the window is cleaned up by this guard if a later step fails.
        let guard = WindowGuard(hwnd);

        SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_CHILD | WS_CLIPSIBLINGS).0 as isize);
        SetParent(hwnd, host.parent).inspect_err(|e| eprintln!("    SetParent: {e}"))?;
        let after = host.below.unwrap_or(HWND_TOP);
        SetWindowPos(hwnd, after, x, y, w, h, SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW)
            .inspect_err(|e| eprintln!("    SetWindowPos: {e}"))?;

        // Without a GPU every pixel costs CPU time: render at one-third size, stretch on present.
        let render_scale = if gpu.software { 1.0 / 3.0 } else { 1.0 };
        let width = ((w.max(1) as f32 * render_scale).round() as u32).max(1);
        let height = ((h.max(1) as f32 * render_scale).round() as u32).max(1);
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: FALSE,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        let swapchain = gpu
            .factory
            .CreateSwapChainForComposition(&gpu.device, &desc, None)
            .inspect_err(|e| eprintln!("    CreateSwapChainForComposition: {e}"))?;
        if render_scale != 1.0 {
            let sc2: IDXGISwapChain2 = swapchain.cast()?;
            let k = 1.0 / render_scale;
            sc2.SetMatrixTransform(&DXGI_MATRIX_3X2_F { _11: k, _22: k, ..Default::default() })
                .inspect_err(|e| eprintln!("    SetMatrixTransform: {e}"))?;
        }
        let back: ID3D11Texture2D = swapchain.GetBuffer(0)?;
        let mut rtv = None;
        gpu.device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;

        let target = gpu
            .dcomp
            .CreateTargetForHwnd(hwnd, true)
            .inspect_err(|e| eprintln!("    CreateTargetForHwnd: {e}"))?;
        let visual = gpu.dcomp.CreateVisual()?;
        visual.SetContent(&swapchain)?;
        target.SetRoot(&visual)?;
        gpu.dcomp.Commit()?;

        let wallpaper_box = wallpapers::create(wallpaper, gpu, width, height)
            .inspect_err(|e| eprintln!("    wallpaper {wallpaper}: {e}"))?;

        std::mem::forget(guard);
        Ok(Surface {
            hwnd,
            monitor: mon.clone(),
            width,
            height,
            render_scale,
            wallpaper_name: wallpaper.to_string(),
            wallpaper: wallpaper_box,
            rtv: rtv.unwrap(),
            swapchain,
            _visual: visual,
            _target: target,
        })
    }
}

struct WindowGuard(HWND);
impl Drop for WindowGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

impl Surface {
    pub fn set_wallpaper(&mut self, gpu: &Gpu, name: &str) -> Result<()> {
        if self.wallpaper_name != name {
            self.wallpaper = wallpapers::create(name, gpu, self.width, self.height)?;
            self.wallpaper_name = name.to_string();
        }
        Ok(())
    }

    pub fn render(&mut self, gpu: &Gpu, frame: &Frame) {
        self.wallpaper.render(gpu, &self.rtv, frame);
    }

    pub fn present(&self) {
        unsafe {
            let _ = self.swapchain.Present(0, DXGI_PRESENT(0));
        }
    }

    /// Debug: save the current back buffer as a 32-bit BMP.
    pub fn snapshot(&self, gpu: &Gpu, path: &std::path::Path) -> Result<()> {
        unsafe {
            let back: ID3D11Texture2D = self.swapchain.GetBuffer(0)?;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging = None;
            gpu.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.unwrap();
            gpu.ctx.CopyResource(&staging, &back);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let (w, h) = (self.width as usize, self.height as usize);
            let mut pixels = Vec::with_capacity(w * h * 4);
            for row in 0..h {
                let src = (mapped.pData as *const u8).add(row * mapped.RowPitch as usize);
                pixels.extend_from_slice(std::slice::from_raw_parts(src, w * 4));
            }
            gpu.ctx.Unmap(&staging, 0);
            write_bmp(path, w as u32, h as u32, &pixels).map_err(|_| windows::core::Error::from_win32())
        }
    }
}

fn write_bmp(path: &std::path::Path, w: u32, h: u32, bgra: &[u8]) -> std::io::Result<()> {
    let mut f = Vec::with_capacity(54 + bgra.len());
    let size = 54 + bgra.len() as u32;
    f.extend_from_slice(b"BM");
    f.extend_from_slice(&size.to_le_bytes());
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&54u32.to_le_bytes());
    f.extend_from_slice(&40u32.to_le_bytes());
    f.extend_from_slice(&(w as i32).to_le_bytes());
    f.extend_from_slice(&(-(h as i32)).to_le_bytes()); // top-down
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&32u16.to_le_bytes());
    f.extend_from_slice(&[0; 24]);
    f.extend_from_slice(bgra);
    std::fs::write(path, f)
}

unsafe extern "system" fn surface_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

