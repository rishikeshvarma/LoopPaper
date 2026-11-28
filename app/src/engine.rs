//! The video engine.
//!
//! Why this is light on CPU, RAM and battery:
//!  * Media Foundation decodes the video on the graphics card (hardware decoder).
//!  * The decoder writes frames straight into a composition swap chain that Windows' own
//!    compositor (DWM) shows, so LoopPaper's process does no per-frame work at all.
//!  * The image fade is a DirectComposition animation that DWM runs; we only wake up about
//!    three times per loop (start of fade-in, end of video, end of hold).
//!  * Every screen (each monitor, the video lock screen) shows the *same* decoder output, so
//!    they are in perfect sync and the video is decoded only once.
//!  * Audio streams are switched off so nothing is decoded or sent to the sound card.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use windows::core::{implement, Interface, Result, BSTR, HSTRING, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{
    CloseHandle, BOOL, FALSE, GENERIC_READ, HANDLE, HMODULE, HWND, POINT, RECT, S_OK, TRUE,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIFactory2, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    CreateEventW, CreateWaitableTimerExW, SetEvent, SetWaitableTimer, WaitForMultipleObjects,
    WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS,
};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetCoalescableTimer, WM_APP};

use crate::logf;
use crate::util::SendHwnd;

pub const WM_APP_MEDIA: u32 = WM_APP + 1;
pub const TIMER_HOLD: usize = 101;
pub const TIMER_OUTRO: usize = 102;

const EV_ERROR: u32 = 5;
const EV_LOADEDMETADATA: u32 = 10;
const EV_CANPLAY: u32 = 14;
const EV_ENDED: u32 = 19;
const EV_FORMATCHANGE: u32 = 1000;
const EV_FIRSTFRAMEREADY: u32 = 1009;

/// Why playback is paused (any reason pauses it).
pub mod pause {
    pub const USER: u32 = 1;
    pub const FULLSCREEN: u32 = 2;
    pub const MAXIMIZED: u32 = 4;
    pub const LOCKED: u32 = 8;
    pub const DISPLAY_OFF: u32 = 16;
    pub const BATTERY: u32 = 32;
    pub const BATTERY_SAVER: u32 = 64;
}

// ---------------------------------------------------------------- graphics devices

pub struct Gfx {
    pub d3d: ID3D11Device,
    pub d2d: ID2D1Device,
    pub dcomp: IDCompositionDesktopDevice,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
}

impl Gfx {
    pub fn new() -> Result<Gfx> {
        unsafe {
            let levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            // Use the graphics card that drives the main screen: no copies between GPUs, and on
            // laptops that is the power-saving integrated GPU.
            let adapter: Option<IDXGIAdapter> = display_adapter().and_then(|a| a.cast().ok());
            let mut d3d = None;
            let attempts = [
                (true, D3D_DRIVER_TYPE_UNKNOWN, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT),
                (false, D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT),
                (false, D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_BGRA_SUPPORT),
                (false, D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT),
            ];
            let mut last = Ok(());
            for (use_adapter, kind, flags) in attempts {
                if use_adapter && adapter.is_none() {
                    continue;
                }
                last = D3D11CreateDevice(
                    if use_adapter { adapter.as_ref() } else { None },
                    kind,
                    HMODULE::default(),
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    None,
                );
                if last.is_ok() && d3d.is_some() {
                    break;
                }
            }
            last?;
            let d3d: ID3D11Device = d3d.unwrap();
            // Media Foundation uses the device from its own threads.
            if let Ok(ctx) = d3d.GetImmediateContext() {
                if let Ok(mt) = ctx.cast::<ID3D11Multithread>() {
                    let _ = mt.SetMultithreadProtected(TRUE);
                }
            }
            let dxgi: IDXGIDevice = d3d.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = factory.CreateDevice(&dxgi)?;
            let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice2(&d2d)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            Ok(Gfx { d3d, d2d, dcomp, dwrite, wic })
        }
    }

    /// Draw into a composition surface with Direct2D.
    pub fn draw(&self, surface: &IDCompositionSurface, f: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<()> {
        unsafe {
            let mut offset = POINT::default();
            let dc: ID2D1DeviceContext = surface.BeginDraw(None, &mut offset)?;
            dc.SetDpi(96.0, 96.0);
            dc.SetTransform(&Matrix3x2::translation(offset.x as f32, offset.y as f32));
            let r = f(&dc);
            surface.EndDraw()?;
            r
        }
    }

    /// Decode an image file into a Direct2D bitmap.
    pub fn load_bitmap(&self, dc: &ID2D1DeviceContext, path: &str) -> Result<(ID2D1Bitmap1, u32, u32)> {
        unsafe {
            let dec = self.wic.CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = dec.GetFrame(0)?;
            let conv = self.wic.CreateFormatConverter()?;
            conv.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeMedianCut,
            )?;
            let (mut w, mut h) = (0u32, 0u32);
            conv.GetSize(&mut w, &mut h)?;
            let bmp = dc.CreateBitmapFromWicBitmap(&conv, None)?;
            Ok((bmp, w, h))
        }
    }

    pub fn image_size(&self, path: &str) -> Result<(u32, u32)> {
        unsafe {
            let dec = self.wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame = dec.GetFrame(0)?;
            let (mut w, mut h) = (0u32, 0u32);
            frame.GetSize(&mut w, &mut h)?;
            Ok((w, h))
        }
    }
}

/// The GPU whose outputs include the primary monitor.
fn display_adapter() -> Option<IDXGIAdapter1> {
    unsafe {
        let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            let mut j = 0;
            while let Ok(output) = adapter.EnumOutputs(j) {
                if let Ok(desc) = output.GetDesc() {
                    if desc.Monitor == primary {
                        if let Ok(ad) = adapter.GetDesc1() {
                            logf!("Using GPU: {}", crate::util::from_wide(&ad.Description));
                        }
                        return Some(adapter);
                    }
                }
                j += 1;
            }
            i += 1;
        }
        None
    }
}

/// Scale + centre so `src` fully covers `dst` (like "Fill" wallpaper mode).
pub fn cover(src_w: f32, src_h: f32, dst_w: f32, dst_h: f32) -> Matrix3x2 {
    let s = (dst_w / src_w.max(1.0)).max(dst_h / src_h.max(1.0));
    Matrix3x2 {
        M11: s,
        M12: 0.0,
        M21: 0.0,
        M22: s,
        M31: (dst_w - src_w * s) / 2.0,
        M32: (dst_h - src_h * s) / 2.0,
    }
}

fn cover_size(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> (u32, u32) {
    let s = (dst_w as f64 / src_w.max(1) as f64).max(dst_h as f64 / src_h.max(1) as f64);
    (((src_w as f64 * s).round() as u32).max(1), ((src_h as f64 * s).round() as u32).max(1))
}

// ---------------------------------------------------------------- media engine callback

#[implement(IMFMediaEngineNotify)]
struct Notify {
    hwnd: SendHwnd,
}

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> Result<()> {
        // Runs on a Media Foundation thread: hand the event to the UI thread.
        let packed = ((param2 as u64) << 32 | (param1 as u32 as u64)) as isize;
        self.hwnd.post(WM_APP_MEDIA, event as usize, packed);
        Ok(())
    }
}

struct Video {
    engine: IMFMediaEngine,
    ex: IMFMediaEngineEx,
    _manager: IMFDXGIDeviceManager,
    /// "windowless" = the media engine presents frames itself (more GPU memory, it queues many frames).
    /// Otherwise we pull each frame into our own 2-buffer swap chain (much less memory).
    windowless: bool,
    handle: Option<HANDLE>,
    swap: Option<IDXGISwapChain1>,
    render: Option<Render>,
    width: u32,
    height: u32,
    stream_w: u32,
    stream_h: u32,
    duration: f64,
}

// ---------------------------------------------------------------- frame pump (non-windowless mode)

struct SendCom<T>(T);
unsafe impl<T> Send for SendCom<T> {}

struct RenderShared {
    stop: AtomicBool,
    active: AtomicBool,
    size: AtomicU64,
    wake: isize,
}

/// A tiny thread that copies each new video frame (decoded on the GPU) into our swap chain.
/// It sleeps until the next frame is due and blocks completely while paused.
struct Render {
    sh: Arc<RenderShared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Render {
    fn start(engine: IMFMediaEngine, swap: IDXGISwapChain1, w: u32, h: u32) -> Option<Render> {
        let wake = unsafe { CreateEventW(None, FALSE, FALSE, PCWSTR::null()).ok()? };
        let sh = Arc::new(RenderShared {
            stop: AtomicBool::new(false),
            active: AtomicBool::new(false),
            size: AtomicU64::new(((w as u64) << 32) | h as u64),
            wake: wake.0 as isize,
        });
        let sh2 = sh.clone();
        let (e, s) = (SendCom(engine), SendCom(swap));
        let thread = std::thread::Builder::new()
            .name("frame-pump".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let (e, s) = (e, s);
                unsafe { render_loop(&sh2, &e.0, &s.0, w, h) }
            })
            .ok()?;
        Some(Render { sh, thread: Some(thread) })
    }

    fn wake(&self) {
        unsafe {
            let _ = SetEvent(HANDLE(self.sh.wake as _));
        }
    }

    fn set_active(&self, on: bool) {
        self.sh.active.store(on, Ordering::SeqCst);
        if on {
            self.wake();
        }
    }

    fn set_size(&self, w: u32, h: u32) {
        self.sh.size.store(((w as u64) << 32) | h as u64, Ordering::SeqCst);
        self.wake();
    }

    fn stop(&mut self) {
        self.sh.stop.store(true, Ordering::SeqCst);
        self.wake();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        unsafe {
            let _ = CloseHandle(HANDLE(self.sh.wake as _));
        }
    }
}

unsafe fn render_loop(sh: &RenderShared, engine: &IMFMediaEngine, swap: &IDXGISwapChain1, w0: u32, h0: u32) {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let wake = HANDLE(sh.wake as _);
    let timer = CreateWaitableTimerExW(None, PCWSTR::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)
        .unwrap_or_default();
    let border = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
    let (mut cw, mut ch) = (w0, h0);
    let mut last_pts: i64 = -1;
    let mut frame_100ns: i64 = 333_333; // assume 30 fps until measured
    let vtbl = Interface::vtable(engine);
    loop {
        if sh.stop.load(Ordering::SeqCst) {
            break;
        }
        if !sh.active.load(Ordering::SeqCst) {
            WaitForSingleObject(wake, INFINITE); // paused: no wake-ups at all
            continue;
        }
        let packed = sh.size.load(Ordering::SeqCst);
        let (w, h) = ((packed >> 32) as u32, packed as u32);
        if (w, h) != (cw, ch) && w > 0 && h > 0 {
            if swap.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)).is_ok() {
                cw = w;
                ch = h;
                last_pts = -1;
            }
        }
        let mut pts: i64 = 0;
        let hr = (vtbl.OnVideoStreamTick)(Interface::as_raw(engine), &mut pts);
        let wait_ms: i64 = if hr == S_OK {
            if last_pts >= 0 && pts > last_pts {
                let d = pts - last_pts;
                if (50_000..2_000_000).contains(&d) {
                    frame_100ns = (frame_100ns * 3 + d) / 4;
                }
            }
            last_pts = pts;
            if let Ok(buf) = swap.GetBuffer::<ID3D11Texture2D>(0) {
                let dst = RECT { left: 0, top: 0, right: cw as i32, bottom: ch as i32 };
                if engine.TransferVideoFrame(&buf, None, &dst, Some(&border)).is_ok() {
                    let _ = swap.Present(1, DXGI_PRESENT(0));
                }
            }
            // Sleep until just before the next frame is due.
            (frame_100ns / 10_000 - 5).clamp(1, 200)
        } else {
            3
        };
        if !timer.is_invalid() {
            let due: i64 = -(wait_ms * 10_000); // relative, 100 ns units
            if SetWaitableTimer(timer, &due, 0, None, None, FALSE).is_ok() {
                WaitForMultipleObjects(&[timer, wake], FALSE, INFINITE);
                continue;
            }
        }
        WaitForSingleObject(wake, wait_ms as u32);
    }
    if !timer.is_invalid() {
        let _ = CloseHandle(timer);
    }
}

// ---------------------------------------------------------------- scenes (one per window)

pub struct Scene {
    pub hwnd: HWND,
    pub w: i32,
    pub h: i32,
    _target: IDCompositionTarget,
    pub root: IDCompositionVisual2,
    video_vis: IDCompositionVisual2,
    pub image_vis: IDCompositionVisual2,
    effect: IDCompositionEffectGroup,
    has_video_content: bool,
    /// Extra layers (clock, hints) owned by the lock screen.
    pub extras: Vec<IDCompositionVisual2>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Loading,
    Hold,
    Playing,
}

pub enum EngineEvent {
    None,
    Ready,
    Failed(String),
}

pub struct Engine {
    pub gfx: Gfx,
    host: SendHwnd,
    video: Option<Video>,
    image: Option<(IDCompositionSurface, u32, u32)>,
    image_path: String,
    scenes: Vec<Scene>,
    biggest: (u32, u32),

    phase: Phase,
    pause_mask: u32,
    hold_left: f64,
    hold_started: Option<Instant>,

    // Current opacity animation of the end image (so it can be frozen / resumed).
    op_from: f32,
    op_to: f32,
    op_start: Instant,
    op_dur: f64,

    ready_sent: bool,
    pub fade_secs: f64,
    pub hold_secs: f64,
}

impl Engine {
    pub fn new(host: HWND) -> Result<Engine> {
        Ok(Engine {
            gfx: Gfx::new()?,
            host: SendHwnd::of(host),
            video: None,
            image: None,
            image_path: String::new(),
            scenes: Vec::new(),
            biggest: (1920, 1080),
            phase: Phase::Loading,
            pause_mask: 0,
            hold_left: 0.0,
            hold_started: None,
            op_from: 0.0,
            op_to: 0.0,
            op_start: Instant::now(),
            op_dur: 0.0,
            ready_sent: false,
            fade_secs: 1.5,
            hold_secs: 2.5,
        })
    }

    pub fn has_image(&self) -> bool {
        self.image.is_some()
    }

    pub fn is_paused(&self) -> bool {
        self.pause_mask != 0
    }

    pub fn pause_mask(&self) -> u32 {
        self.pause_mask
    }

    /// The largest monitor decides how big the decoded frames and the image are rendered.
    pub fn set_biggest_screen(&mut self, w: u32, h: u32) {
        let new = (w.max(320), h.max(240));
        if new == self.biggest {
            return;
        }
        self.biggest = new;
        self.update_stream_size();
        if !self.image_path.is_empty() {
            let p = self.image_path.clone();
            let _ = self.build_image(&p);
        }
        self.refresh_all_scenes();
    }

    // ------------------------------------------------------------ loading

    pub fn load(&mut self, video_path: &str, image_path: &str) -> Result<()> {
        self.kill_timers();
        self.shutdown_video();
        self.phase = Phase::Loading;
        self.ready_sent = false;

        self.image = None;
        self.image_path.clear();
        if !image_path.is_empty() && std::path::Path::new(image_path).exists() {
            match self.build_image(image_path) {
                Ok(()) => self.image_path = image_path.to_string(),
                Err(e) => logf!("Could not load end image {image_path}: {e}"),
            }
        }
        self.refresh_all_scenes();
        // While the video opens, show the end image (if any) so the screen is never empty.
        self.set_opacity(if self.image.is_some() { 1.0 } else { 0.0 });

        logf!("Loading video {video_path}");
        unsafe {
            let mut token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.unwrap();
            manager.ResetDevice(&self.gfx.d3d, token)?;

            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.unwrap();
            let notify: IMFMediaEngineNotify = Notify { hwnd: self.host }.into();
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
            let windowless = std::env::var("LOOPPAPER_MODE").as_deref() == Ok("windowless");
            attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;

            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            // 0x4 = MF_MEDIA_ENGINE_FORCEMUTE: never render audio.
            let engine = factory.CreateInstance(0x4, &attrs)?;
            let ex: IMFMediaEngineEx = engine.cast()?;
            if windowless {
                ex.EnableWindowlessSwapchainMode(TRUE)?;
            }
            engine.SetMuted(TRUE)?;
            engine.SetAutoPlay(FALSE)?;
            engine.SetLoop(FALSE)?;
            engine.SetSource(&BSTR::from(video_path))?;
            self.video = Some(Video {
                engine,
                ex,
                _manager: manager,
                windowless,
                handle: None,
                swap: None,
                render: None,
                width: 0,
                height: 0,
                stream_w: 0,
                stream_h: 0,
                duration: 0.0,
            });
        }
        Ok(())
    }

    fn build_image(&mut self, path: &str) -> Result<()> {
        let (iw, ih) = self.gfx.image_size(path)?;
        let (sw, sh) = cover_size(iw, ih, self.biggest.0, self.biggest.1);
        // Never upscale beyond 4x the source (wastes GPU memory without adding detail).
        let (sw, sh) = if sw > iw * 4 { (iw * 4, ih * 4) } else { (sw, sh) };
        let surface = unsafe {
            self.gfx.dcomp.CreateSurface(sw, sh, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?
        };
        let gfx = &self.gfx;
        gfx.draw(&surface, |dc| unsafe {
            dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
            let (bmp, _, _) = gfx.load_bitmap(dc, path)?;
            let dest = D2D_RECT_F { left: 0.0, top: 0.0, right: sw as f32, bottom: sh as f32 };
            dc.DrawBitmap(&bmp, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            Ok(())
        })?;
        self.image = Some((surface, sw, sh));
        Ok(())
    }

    fn shutdown_video(&mut self) {
        if let Some(mut v) = self.video.take() {
            if let Some(mut r) = v.render.take() {
                r.stop();
            }
            for s in &mut self.scenes {
                unsafe {
                    let _ = s.video_vis.SetContent(None::<&windows::core::IUnknown>);
                }
                s.has_video_content = false;
            }
            unsafe {
                let _ = self.gfx.dcomp.Commit();
                let _ = v.engine.Shutdown();
            }
        }
    }

    fn update_stream_size(&mut self) {
        let biggest = self.biggest;
        if let Some(v) = self.video.as_mut() {
            if v.width == 0 {
                return;
            }
            let (w, h) = cover_size(v.width, v.height, biggest.0, biggest.1);
            // Never bigger than the video itself: a smaller buffer uses less memory, and the
            // compositor stretches it to the screen for free.
            let (w, h) = if w > v.width || h > v.height { (v.width, v.height) } else { (w, h) };
            v.stream_w = w;
            v.stream_h = h;
            if v.windowless {
                let dst = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
                let border = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
                unsafe {
                    if let Err(e) = v.ex.UpdateVideoStream(None, Some(&dst), Some(&border)) {
                        logf!("UpdateVideoStream failed: {e}");
                    }
                }
            } else if let Some(r) = &v.render {
                r.set_size(w, h);
            }
        }
    }

    /// Frame-pump mode: create our 2-buffer swap chain and the thread that fills it.
    fn ensure_swapchain(&mut self) {
        let Some(v) = self.video.as_mut() else { return };
        if v.windowless || v.swap.is_some() || v.stream_w == 0 {
            return;
        }
        let result: Result<IDXGISwapChain1> = unsafe {
            (|| {
                let dxgi: IDXGIDevice = self.gfx.d3d.cast()?;
                let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: v.stream_w,
                    Height: v.stream_h,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                    AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                    ..Default::default()
                };
                factory.CreateSwapChainForComposition(&self.gfx.d3d, &desc, None)
            })()
        };
        match result {
            Ok(swap) => {
                v.render = Render::start(v.engine.clone(), swap.clone(), v.stream_w, v.stream_h);
                v.swap = Some(swap);
                logf!("Frame pump started, {}x{}", v.stream_w, v.stream_h);
                self.refresh_all_scenes();
                self.update_render_activity();
            }
            Err(e) => logf!("Could not create swap chain: {e}"),
        }
    }

    /// The frame pump only runs while the video is actually playing.
    fn update_render_activity(&self) {
        if let Some(Some(r)) = self.video.as_ref().map(|v| v.render.as_ref()) {
            r.set_active(self.phase == Phase::Playing && !self.is_paused());
        }
    }

    // ------------------------------------------------------------ scenes

    pub fn add_scene(&mut self, hwnd: HWND, w: i32, h: i32) -> Result<()> {
        unsafe {
            let dc = &self.gfx.dcomp;
            let target = dc.CreateTargetForHwnd(hwnd, TRUE)?;
            let root = dc.CreateVisual()?;
            let video_vis = dc.CreateVisual()?;
            let image_vis = dc.CreateVisual()?;
            let effect = dc.CreateEffectGroup()?;
            image_vis.SetEffect(&effect)?;
            video_vis.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            image_vis.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            root.AddVisual(&video_vis, TRUE, None::<&IDCompositionVisual>)?;
            root.AddVisual(&image_vis, TRUE, &video_vis)?;
            target.SetRoot(&root)?;
            self.scenes.push(Scene {
                hwnd,
                w,
                h,
                _target: target,
                root,
                video_vis,
                image_vis,
                effect,
                has_video_content: false,
                extras: Vec::new(),
            });
        }
        let idx = self.scenes.len() - 1;
        self.refresh_scene(idx);
        // Bring the new scene's fade in line with the others.
        self.reapply_opacity();
        unsafe { self.gfx.dcomp.Commit()? };
        Ok(())
    }

    pub fn scene_mut(&mut self, hwnd: HWND) -> Option<&mut Scene> {
        self.scenes.iter_mut().find(|s| s.hwnd == hwnd)
    }

    pub fn remove_scene(&mut self, hwnd: HWND) {
        self.scenes.retain(|s| s.hwnd != hwnd);
        unsafe {
            let _ = self.gfx.dcomp.Commit();
        }
    }

    pub fn scene_count(&self) -> usize {
        self.scenes.len()
    }

    /// Adds a layer (e.g. the lock screen clock) on top of a scene. With `fade_out_after`,
    /// the layer fades away on its own (the compositor runs the animation).
    pub fn add_layer(&mut self, hwnd: HWND, surface: &IDCompositionSurface, fade_out_after: Option<f64>) -> Result<()> {
        unsafe {
            let dc = &self.gfx.dcomp;
            let vis = dc.CreateVisual()?;
            vis.SetContent(surface)?;
            if let Some(delay) = fade_out_after {
                let fx = dc.CreateEffectGroup()?;
                let anim = dc.CreateAnimation()?;
                anim.AddCubic(0.0, 1.0, 0.0, 0.0, 0.0)?;
                anim.AddCubic(delay, 1.0, -1.0 / 1.2, 0.0, 0.0)?;
                anim.End(delay + 1.2, 0.0)?;
                fx.SetOpacity(&anim)?;
                vis.SetEffect(&fx)?;
            }
            let Some(s) = self.scenes.iter_mut().find(|s| s.hwnd == hwnd) else { return Ok(()) };
            let reference: IDCompositionVisual = match s.extras.last() {
                Some(v) => v.cast()?,
                None => s.image_vis.cast()?,
            };
            s.root.AddVisual(&vis, TRUE, &reference)?;
            s.extras.push(vis);
            dc.Commit()?;
        }
        Ok(())
    }

    pub fn commit(&self) {
        unsafe {
            let _ = self.gfx.dcomp.Commit();
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready_sent
    }

    fn refresh_all_scenes(&mut self) {
        for i in 0..self.scenes.len() {
            self.refresh_scene(i);
        }
        unsafe {
            let _ = self.gfx.dcomp.Commit();
        }
    }

    /// (Re)attach the video and image to one scene and size them to cover its window.
    fn refresh_scene(&mut self, idx: usize) {
        let (w, h) = (self.scenes[idx].w as f32, self.scenes[idx].h as f32);
        enum Content {
            Swap(IDXGISwapChain1, u32, u32),
            Handle(HANDLE, u32, u32),
            Nothing,
        }
        let content = match self.video.as_ref() {
            Some(v) if v.swap.is_some() => Content::Swap(v.swap.clone().unwrap(), v.stream_w, v.stream_h),
            Some(v) if v.handle.is_some() => Content::Handle(v.handle.unwrap(), v.stream_w, v.stream_h),
            _ => Content::Nothing,
        };
        let s = &mut self.scenes[idx];
        unsafe {
            match content {
                Content::Swap(swap, sw, sh) => {
                    if !s.has_video_content {
                        let _ = s.video_vis.SetContent(&swap);
                        s.has_video_content = true;
                    }
                    let _ = s.video_vis.SetTransform2(&cover(sw as f32, sh as f32, w, h));
                }
                Content::Handle(hd, sw, sh) => {
                    if !s.has_video_content {
                        match self.gfx.dcomp.CreateSurfaceFromHandle(hd) {
                            Ok(surf) => {
                                let _ = s.video_vis.SetContent(&surf);
                                s.has_video_content = true;
                            }
                            Err(e) => logf!("CreateSurfaceFromHandle failed: {e}"),
                        }
                    }
                    let _ = s.video_vis.SetTransform2(&cover(sw as f32, sh as f32, w, h));
                }
                Content::Nothing => {
                    let _ = s.video_vis.SetContent(None::<&windows::core::IUnknown>);
                    s.has_video_content = false;
                }
            }
            match &self.image {
                Some((surf, iw, ih)) => {
                    let _ = s.image_vis.SetContent(surf);
                    let _ = s.image_vis.SetTransform2(&cover(*iw as f32, *ih as f32, w, h));
                }
                None => {
                    let _ = s.image_vis.SetContent(None::<&windows::core::IUnknown>);
                }
            }
        }
    }

    // ------------------------------------------------------------ end-image opacity

    fn current_opacity(&self) -> f32 {
        if self.op_dur <= 0.0 {
            return self.op_to;
        }
        let t = (self.op_start.elapsed().as_secs_f64() / self.op_dur).clamp(0.0, 1.0) as f32;
        self.op_from + (self.op_to - self.op_from) * t
    }

    fn set_opacity(&mut self, v: f32) {
        self.op_from = v;
        self.op_to = v;
        self.op_dur = 0.0;
        for s in &self.scenes {
            unsafe {
                let _ = s.effect.SetOpacity2(v);
            }
        }
        unsafe {
            let _ = self.gfx.dcomp.Commit();
        }
    }

    /// Fade from the current opacity to `to` over `secs`, run entirely by the compositor.
    fn animate_opacity(&mut self, to: f32, secs: f64) {
        let from = self.current_opacity();
        if secs <= 0.02 || (to - from).abs() < 0.001 {
            self.set_opacity(to);
            return;
        }
        self.op_from = from;
        self.op_to = to;
        self.op_start = Instant::now();
        self.op_dur = secs;
        self.apply_animation(from, to, secs);
    }

    fn apply_animation(&self, from: f32, to: f32, secs: f64) {
        unsafe {
            let Ok(anim) = self.gfx.dcomp.CreateAnimation() else { return };
            let _ = anim.AddCubic(0.0, from, ((to - from) as f64 / secs) as f32, 0.0, 0.0);
            let _ = anim.End(secs, to);
            for s in &self.scenes {
                let _ = s.effect.SetOpacity(&anim);
            }
            let _ = self.gfx.dcomp.Commit();
        }
    }

    /// Re-send the in-progress fade (e.g. to a newly added screen).
    fn reapply_opacity(&mut self) {
        let now = self.current_opacity();
        if self.op_dur > 0.0 {
            let left = self.op_dur - self.op_start.elapsed().as_secs_f64();
            if left > 0.02 {
                let to = self.op_to;
                self.op_from = now;
                self.op_start = Instant::now();
                self.op_dur = left;
                self.apply_animation(now, to, left);
                return;
            }
        }
        self.set_opacity(now);
    }

    // ------------------------------------------------------------ the loop

    fn timer(&self, id: usize, secs: f64) {
        let ms = (secs * 1000.0).clamp(1.0, 86_400_000.0) as u32;
        unsafe {
            // A little tolerance lets Windows batch this wake-up with others (saves battery).
            SetCoalescableTimer(self.host.get(), id, ms, None, (ms / 50).clamp(1, 30));
        }
    }

    fn kill_timers(&self) {
        unsafe {
            let _ = KillTimer(self.host.get(), TIMER_HOLD);
            let _ = KillTimer(self.host.get(), TIMER_OUTRO);
        }
    }

    fn fade(&self) -> f64 {
        let d = self.video.as_ref().map(|v| v.duration).unwrap_or(0.0);
        let f = self.fade_secs.max(0.1);
        if d > 0.0 {
            f.min(d / 3.0)
        } else {
            f
        }
    }

    fn enter_hold(&mut self) {
        self.kill_timers();
        self.phase = Phase::Hold;
        self.update_render_activity();
        self.set_opacity(1.0);
        if let Some(v) = &self.video {
            unsafe {
                let _ = v.engine.Pause();
                let _ = v.engine.SetCurrentTime(0.0);
            }
        }
        self.hold_left = self.hold_secs.max(0.0);
        self.hold_started = None;
        if !self.is_paused() {
            self.hold_started = Some(Instant::now());
            self.timer(TIMER_HOLD, self.hold_left.max(0.05));
        }
    }

    fn start_playing(&mut self) {
        self.phase = Phase::Playing;
        if let Some(v) = &self.video {
            unsafe {
                let _ = v.engine.Play();
            }
        }
        self.update_render_activity();
        if self.image.is_some() {
            let f = self.fade();
            self.animate_opacity(0.0, f);
            self.schedule_outro();
        }
    }

    fn schedule_outro(&self) {
        if self.image.is_none() || self.is_paused() {
            return;
        }
        let Some(v) = &self.video else { return };
        if v.duration <= 0.0 {
            return;
        }
        let t = unsafe { v.engine.GetCurrentTime() };
        let wait = v.duration - self.fade() - t;
        self.timer(TIMER_OUTRO, wait.max(0.0));
    }

    pub fn on_timer(&mut self, id: usize) {
        unsafe {
            let _ = KillTimer(self.host.get(), id);
        }
        if self.is_paused() {
            return;
        }
        match id {
            TIMER_HOLD if self.phase == Phase::Hold => self.start_playing(),
            TIMER_OUTRO if self.phase == Phase::Playing => {
                let Some(v) = &self.video else { return };
                let left = v.duration - unsafe { v.engine.GetCurrentTime() };
                if left > self.fade() + 0.15 {
                    self.schedule_outro(); // woke up early (e.g. after a seek); try again
                } else {
                    self.animate_opacity(1.0, left.max(0.05));
                }
            }
            _ => {}
        }
    }

    pub fn on_media_event(&mut self, event: u32, packed: isize) -> EngineEvent {
        let p1 = (packed as u64 & 0xFFFF_FFFF) as u32;
        let p2 = ((packed as u64) >> 32) as u32;
        match event {
            EV_LOADEDMETADATA | EV_FORMATCHANGE => {
                self.on_metadata();
                EngineEvent::None
            }
            EV_CANPLAY | EV_FIRSTFRAMEREADY => {
                self.ensure_handle();
                self.ensure_swapchain();
                let has_content = self.video.as_ref().map(|v| v.handle.is_some() || v.swap.is_some()).unwrap_or(false);
                if has_content && !self.ready_sent {
                    self.ready_sent = true;
                    EngineEvent::Ready
                } else {
                    EngineEvent::None
                }
            }
            EV_ENDED => {
                if self.image.is_some() && self.phase == Phase::Playing {
                    self.enter_hold();
                }
                EngineEvent::None
            }
            EV_ERROR => {
                let msg = format!("Windows could not play this video (media error {p1}, 0x{p2:08X}).");
                logf!("{msg}");
                self.kill_timers();
                self.shutdown_video();
                EngineEvent::Failed(msg)
            }
            _ => EngineEvent::None,
        }
    }

    fn on_metadata(&mut self) {
        let Some(v) = self.video.as_mut() else { return };
        unsafe {
            let (mut w, mut h) = (0u32, 0u32);
            let _ = v.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h));
            v.width = w;
            v.height = h;
            v.duration = v.engine.GetDuration();
            if !v.duration.is_finite() {
                v.duration = 0.0;
            }
            // Switch off audio streams: nothing decoded, the sound device can stay asleep.
            if let Ok(n) = v.ex.GetNumberOfStreams() {
                let mut changed = false;
                for i in 0..n {
                    if let Ok(pv) = v.ex.GetStreamAttribute(i, &MF_MT_MAJOR_TYPE) {
                        if pv.to_string().to_ascii_uppercase().contains("73647561") {
                            let _ = v.ex.SetStreamSelection(i, FALSE);
                            changed = true;
                        }
                    }
                }
                if changed {
                    let _ = v.ex.ApplyStreamSelections();
                    logf!("Audio stream disabled");
                }
            }
            if self.image.is_none() {
                let _ = v.engine.SetLoop(TRUE); // plain seamless loop, no wake-ups at all
            }
            logf!("Video: {}x{}, {:.2}s", w, h, v.duration);
        }
        self.update_stream_size();
        self.ensure_handle();
        self.ensure_swapchain();
        if self.phase == Phase::Loading {
            if self.image.is_some() {
                self.enter_hold();
            } else {
                self.phase = Phase::Playing;
                self.set_opacity(0.0);
                if !self.is_paused() {
                    if let Some(v) = &self.video {
                        unsafe {
                            let _ = v.engine.Play();
                        }
                    }
                }
                self.update_render_activity();
            }
        }
    }

    fn ensure_handle(&mut self) {
        let Some(v) = self.video.as_mut() else { return };
        if !v.windowless || v.handle.is_some() || v.width == 0 {
            return;
        }
        match unsafe { v.ex.GetVideoSwapchainHandle() } {
            Ok(hd) if !hd.is_invalid() && !hd.0.is_null() => {
                v.handle = Some(hd);
                logf!("Got video surface; stream {}x{}", v.stream_w, v.stream_h);
                self.refresh_all_scenes();
            }
            Ok(_) => {}
            Err(e) => logf!("GetVideoSwapchainHandle not ready: {e}"),
        }
    }

    // ------------------------------------------------------------ pause / resume

    pub fn set_pause(&mut self, reason: u32, on: bool) {
        let was = self.is_paused();
        if on {
            self.pause_mask |= reason;
        } else {
            self.pause_mask &= !reason;
        }
        let now = self.is_paused();
        if was == now {
            return;
        }
        self.update_render_activity();
        if now {
            self.kill_timers();
            if let Some(v) = &self.video {
                unsafe {
                    let _ = v.engine.Pause();
                }
            }
            if self.phase == Phase::Hold {
                if let Some(t) = self.hold_started.take() {
                    self.hold_left = (self.hold_left - t.elapsed().as_secs_f64()).max(0.0);
                }
            }
            let op = self.current_opacity();
            self.set_opacity(op);
        } else {
            self.resume();
        }
    }

    fn resume(&mut self) {
        match self.phase {
            Phase::Loading => {}
            Phase::Hold => {
                self.hold_started = Some(Instant::now());
                self.timer(TIMER_HOLD, self.hold_left.max(0.05));
            }
            Phase::Playing => {
                let Some(v) = &self.video else { return };
                let (t, d) = unsafe {
                    let _ = v.engine.Play();
                    (v.engine.GetCurrentTime(), v.duration)
                };
                if self.image.is_some() && d > 0.0 {
                    let f = self.fade();
                    if t < f {
                        self.animate_opacity(0.0, f - t);
                        self.schedule_outro();
                    } else if t >= d - f {
                        self.animate_opacity(1.0, (d - t).max(0.05));
                    } else {
                        self.set_opacity(0.0);
                        self.schedule_outro();
                    }
                }
            }
        }
    }

    /// After unlocking the PC: show the end image (same as the lock screen) and fade into the video.
    pub fn restart_from_image(&mut self) {
        if self.video.is_none() || self.phase == Phase::Loading {
            return;
        }
        if self.image.is_some() {
            self.enter_hold();
        } else if let Some(v) = &self.video {
            unsafe {
                let _ = v.engine.SetCurrentTime(0.0);
            }
        }
    }

    pub fn shutdown(&mut self) {
        self.kill_timers();
        self.scenes.clear();
        self.shutdown_video();
    }
}

#[allow(dead_code)]
fn _assert_bool(_: BOOL) {}
