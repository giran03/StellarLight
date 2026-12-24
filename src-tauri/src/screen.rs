//! Screen capture through DXGI desktop duplication.
//!
//! Windows only hands over a frame when a monitor changes, and the GPU shrinks it
//! (mipmaps) before the CPU reads it, so an idle desktop costs next to nothing.

use crate::layout::Rect;
use crate::settings::Method;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

/// Mip level read back: each pixel covers 8 x 8 screen pixels.
const MIP: u32 = 3;
const SCALE: i32 = 1 << MIP;

/// The shrunken picture of one monitor, placed on the desktop.
struct Frame {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    /// BGRA, tightly packed.
    pixels: Vec<u8>,
}

struct Output {
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    mips: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    staging: ID3D11Texture2D,
    frame: Frame,
    primed: bool,
}

impl Output {
    fn new(adapter: &IDXGIAdapter1, output: &IDXGIOutput, desc: &DXGI_OUTPUT_DESC) -> Result<Self> {
        // SAFETY: D3D11/DXGI calls with valid, live interfaces and out pointers.
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let (device, context) = (device.unwrap(), context.unwrap());
            let duplication = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
            let mode = duplication.GetDesc().ModeDesc;

            let mut texture = D3D11_TEXTURE2D_DESC {
                Width: mode.Width,
                Height: mode.Height,
                MipLevels: MIP + 1,
                ArraySize: 1,
                // Not mode.Format: duplicated frames are always BGRA8, also on HDR and 10-bit
                // displays. A mismatched copy fails silently and reads as black.
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            };
            let mut mips = None;
            device.CreateTexture2D(&texture, None, Some(&mut mips))?;
            let mips = mips.unwrap();
            let mut view = None;
            device.CreateShaderResourceView(&mips, None, Some(&mut view))?;

            let (width, height) = ((mode.Width >> MIP).max(1), (mode.Height >> MIP).max(1));
            texture.Width = width;
            texture.Height = height;
            texture.MipLevels = 1;
            texture.Usage = D3D11_USAGE_STAGING;
            texture.BindFlags = 0;
            texture.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            texture.MiscFlags = 0;
            let mut staging = None;
            device.CreateTexture2D(&texture, None, Some(&mut staging))?;

            Ok(Output {
                context,
                duplication,
                mips,
                view: view.unwrap(),
                staging: staging.unwrap(),
                frame: Frame {
                    left: desc.DesktopCoordinates.left,
                    top: desc.DesktopCoordinates.top,
                    width: width as i32,
                    height: height as i32,
                    pixels: vec![0; (width * height * 4) as usize],
                },
                primed: false,
            })
        }
    }

    /// Picks up a new picture if this monitor changed. Never waits.
    fn update(&mut self) -> Result<()> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        // SAFETY: an acquired frame is always released before returning.
        unsafe {
            if let Err(e) = self.duplication.AcquireNextFrame(0, &mut info, &mut resource) {
                return if e.code() == DXGI_ERROR_WAIT_TIMEOUT { Ok(()) } else { Err(e) };
            }
            // A zero present time means only the mouse moved.
            let changed = info.LastPresentTime != 0 || !self.primed;
            let copied = match resource {
                Some(r) if changed => r.cast::<ID3D11Texture2D>().map(|source| {
                    self.context.CopySubresourceRegion(&self.mips, 0, 0, 0, 0, &source, 0, None);
                    true
                }),
                _ => Ok(false),
            };
            self.duplication.ReleaseFrame()?;
            if copied? {
                self.read_back()?;
                self.primed = true;
            }
        }
        Ok(())
    }

    fn read_back(&mut self) -> Result<()> {
        // SAFETY: the mapped pointer is valid for `height` rows of `RowPitch` bytes until Unmap.
        unsafe {
            self.context.GenerateMips(&self.view);
            self.context.CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &self.mips, MIP, None);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let row = self.frame.width as usize * 4;
            for (y, target) in self.frame.pixels.chunks_exact_mut(row).enumerate() {
                let source = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
                target.copy_from_slice(std::slice::from_raw_parts(source, row));
            }
            self.context.Unmap(&self.staging, 0);
        }
        Ok(())
    }
}

/// Opens every monitor except those whose top-left corner is in `off`.
fn open_outputs(off: &[[i32; 2]]) -> std::result::Result<Vec<Output>, String> {
    let mut outputs = Vec::new();
    let (mut attached, mut rotated) = (0, 0);
    // SAFETY: plain DXGI enumeration; it ends at the first "not found" error.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e.message())?;
        for adapter in (0..).map_while(|i| factory.EnumAdapters1(i).ok()) {
            for output in (0..).map_while(|i| adapter.EnumOutputs(i).ok()) {
                let desc = output.GetDesc().map_err(|e| e.message())?;
                if !desc.AttachedToDesktop.as_bool() {
                    continue;
                }
                attached += 1;
                let at = desc.DesktopCoordinates;
                if off.contains(&[at.left, at.top]) {
                    continue;
                }
                if desc.Rotation.0 > DXGI_MODE_ROTATION_IDENTITY.0 {
                    // Left out, so one portrait monitor does not stop the others.
                    rotated += 1;
                    continue;
                }
                let opened = Output::new(&adapter, &output, &desc);
                outputs.push(opened.map_err(|e| format!("cannot capture a monitor: {}", e.message()))?);
            }
        }
    }
    if attached == 0 {
        return Err("no monitors found".into());
    }
    if outputs.is_empty() && rotated > 0 {
        return Err("rotated monitors are not supported".into());
    }
    Ok(outputs)
}

/// Top-left corners of rotated monitors, which cannot be captured yet.
pub fn rotated() -> Vec<[i32; 2]> {
    let mut found = Vec::new();
    // SAFETY: plain DXGI enumeration; it ends at the first "not found" error.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return found };
        for adapter in (0..).map_while(|i| factory.EnumAdapters1(i).ok()) {
            for desc in (0..).map_while(|i| adapter.EnumOutputs(i).ok()).filter_map(|o| o.GetDesc().ok()) {
                if desc.Rotation.0 > DXGI_MODE_ROTATION_IDENTITY.0 {
                    found.push([desc.DesktopCoordinates.left, desc.DesktopCoordinates.top]);
                }
            }
        }
    }
    found
}

/// Calls `pixel` with the RGB of every shrunken pixel inside a desktop area.
fn pixels<'a>(frames: impl Iterator<Item = &'a Frame>, r: Rect, mut pixel: impl FnMut([u32; 3])) {
    let scale = SCALE as f32;
    for f in frames {
        let (left, top) = (f.left as f32, f.top as f32);
        let x0 = (((r.x0 - left) / scale).floor() as i32).clamp(0, f.width);
        let y0 = (((r.y0 - top) / scale).floor() as i32).clamp(0, f.height);
        let x1 = (((r.x1 - left) / scale).ceil() as i32).clamp(0, f.width);
        let y1 = (((r.y1 - top) / scale).ceil() as i32).clamp(0, f.height);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * f.width + x) * 4) as usize;
                pixel([f.pixels[i + 2], f.pixels[i + 1], f.pixels[i]].map(u32::from));
            }
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Sum {
    rgb: [u64; 3],
    weight: u64,
}

impl Sum {
    fn add(&mut self, pixel: [u32; 3], weight: u32) {
        for (s, v) in self.rgb.iter_mut().zip(pixel) {
            *s += u64::from(v * weight);
        }
        self.weight += u64::from(weight);
    }

    fn mean(self) -> [f32; 3] {
        self.rgb.map(|s| s as f32 / self.weight.max(1) as f32)
    }
}

/// One colour (RGB) for a desktop area, across however many monitors it touches.
fn sample<'a>(frames: impl Iterator<Item = &'a Frame>, r: Rect, method: Method) -> [f32; 3] {
    let mut all = Sum::default();
    match method {
        Method::Average => pixels(frames, r, |p| all.add(p, 1)),
        // Colourful pixels count up to 255 times as much as grey ones.
        Method::Vivid => pixels(frames, r, |p| {
            let chroma = p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]);
            all.add(p, 1 + chroma * chroma / 256);
        }),
        // The average of the fullest of 64 colour groups (top two bits per channel).
        Method::Dominant => {
            let mut groups = [Sum::default(); 64];
            pixels(frames, r, |p| groups[((p[0] >> 6) * 16 + (p[1] >> 6) * 4 + (p[2] >> 6)) as usize].add(p, 1));
            all = groups.into_iter().max_by_key(|g| g.weight).unwrap_or_default();
        }
    }
    all.mean()
}

pub struct Screen {
    /// None until capture can be (re)opened. Empty when every monitor is switched off.
    outputs: Option<Vec<Output>>,
    off: Vec<[i32; 2]>,
    retry_at: Instant,
}

impl Screen {
    pub fn new(off: &[[i32; 2]]) -> std::result::Result<Self, String> {
        // SAFETY: no arguments to get wrong; failure only means it was already set.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        Ok(Screen { outputs: Some(open_outputs(off)?), off: off.to_vec(), retry_at: Instant::now() })
    }

    /// Returns false while capture is unavailable (lock screen, UAC, display change).
    /// It reopens all monitors, at most once a second, until it works again.
    pub fn capture(&mut self) -> bool {
        if self.outputs.is_none() {
            if Instant::now() < self.retry_at {
                return false;
            }
            self.retry_at = Instant::now() + Duration::from_secs(1);
            self.outputs = open_outputs(&self.off).ok();
        }
        let Some(outputs) = self.outputs.as_mut() else { return false };
        if outputs.iter_mut().any(|o| o.update().is_err()) {
            self.outputs = None;
            return false;
        }
        true
    }

    pub fn sample(&self, r: Rect, method: Method) -> [f32; 3] {
        sample(self.outputs.iter().flatten().map(|o| &o.frame), r, method)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_across_two_monitors() {
        let frame = |left, bgra: [u8; 4]| Frame { left, top: 0, width: 1, height: 1, pixels: bgra.to_vec() };
        let frames = [frame(0, [0, 0, 200, 255]), frame(8, [100, 0, 0, 255])];
        let both = Rect { x0: 0.0, y0: 0.0, x1: 16.0, y1: 8.0 };
        assert_eq!(sample(frames.iter(), both, Method::Average), [100.0, 0.0, 50.0]);
        let outside = Rect { x0: 100.0, y0: 0.0, x1: 108.0, y1: 8.0 };
        assert_eq!(sample(frames.iter(), outside, Method::Average), [0.0; 3]);
    }

    #[test]
    fn vivid_and_dominant_favour_colour_and_majority() {
        // Three grey pixels and one red one, as BGRA.
        let pixels = [[100, 100, 100, 255], [100, 100, 100, 255], [100, 100, 100, 255], [0, 0, 255, 255]].concat();
        let frames = [Frame { left: 0, top: 0, width: 4, height: 1, pixels }];
        let all = Rect { x0: 0.0, y0: 0.0, x1: 32.0, y1: 8.0 };
        assert!(sample(frames.iter(), all, Method::Vivid)[0] > 240.0);
        assert_eq!(sample(frames.iter(), all, Method::Dominant), [100.0; 3]);
    }
}
