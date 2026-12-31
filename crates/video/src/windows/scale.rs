//! Reduced preview pictures: the decoder's D3D11 surfaces are shrunk by the GPU's video processor before they are
//! read back, so only the small picture crosses to system memory. [`shrink`] does the same on the CPU for drivers
//! that refuse it.
//!
//! Not FFmpeg's `scale_d3d11`: it asks for video-encoder textures, which AMD's driver (Vega) refuses.
use ffmpeg::ffi;
use std::{ffi::c_void, mem::ManuallyDrop, ptr};
use windows::{
    core::Interface,
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_RATIONAL, DXGI_SAMPLE_DESC},
        },
    },
};

/// The start of FFmpeg's `AVD3D11VADeviceContext` (libavutil/hwcontext_d3d11va.h).
#[repr(C)]
struct DeviceContext {
    device: *mut c_void,
    device_context: *mut c_void,
    video_device: *mut c_void,
    video_context: *mut c_void,
    lock: Option<unsafe extern "C" fn(*mut c_void)>,
    unlock: Option<unsafe extern "C" fn(*mut c_void)>,
    lock_ctx: *mut c_void,
}

/// FFmpeg's lock on the device's immediate and video contexts, held for one picture.
struct Lock<'a>(&'a DeviceContext);

impl<'a> Lock<'a> {
    unsafe fn new(hw: &'a DeviceContext) -> Self {
        if let Some(lock) = hw.lock {
            unsafe { lock(hw.lock_ctx) }
        }
        Lock(hw)
    }
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        if let Some(unlock) = self.0.unlock {
            unsafe { unlock(self.0.lock_ctx) }
        }
    }
}

/// The video processor and textures for one picture size on one decoder's device.
pub(super) struct Scaler {
    /// (device, picture width, picture height) it was made for
    key: (usize, u32, u32),
    size: (u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    target: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
    staging: ID3D11Texture2D,
}

// Used by one thread at a time (behind the decoder's lock), and under FFmpeg's device lock.
unsafe impl Send for Scaler {}

fn failed(what: &str) -> impl FnOnce(windows::core::Error) -> String + '_ {
    move |error| format!("{what} failed: {error}")
}

/// The device a decoded frame lives on.
unsafe fn device_of<'a>(frame: *const ffi::AVFrame) -> Result<&'a DeviceContext, String> {
    unsafe {
        let pool = (*frame).hw_frames_ctx;
        if pool.is_null() {
            return Err("the decoded frame has no hardware frame pool".into());
        }
        let surfaces = (*pool).data as *const ffi::AVHWFramesContext;
        let device = (*surfaces).device_ctx;
        ((*device).hwctx as *const DeviceContext)
            .as_ref()
            .ok_or_else(|| "the frame pool has no D3D11 device".to_string())
    }
}

impl Scaler {
    /// Writes the decoded `frame`'s picture, divided by `div`, into `out`: NV12 / P010 rows of `out_row` bytes, the
    /// luma plane of `out_height` rows and then the chroma plane. `slot` keeps the processor between pictures.
    ///
    /// # Safety
    /// `frame` points to a decoded D3D11 frame.
    pub(super) unsafe fn read(
        slot: &mut Option<Scaler>,
        frame: *const ffi::AVFrame,
        div: u32,
        deep: bool,
        out: &mut [u8],
        out_row: usize,
        out_height: usize,
    ) -> Result<(), String> {
        unsafe {
            let hw = device_of(frame)?;
            let (width, height) = ((*frame).width as u32, (*frame).height as u32);
            let size = ((width / div) & !1, (height / div) & !1);
            let key = (hw.device as usize, width, height);
            let _lock = Lock::new(hw);
            if slot.as_ref().is_none_or(|s| s.key != key || s.size != size) {
                *slot = None;
                *slot = Some(Scaler::new(hw, key, size, deep)?);
            }
            let scaler = slot.as_ref().ok_or("no scaler")?;
            scaler.run(hw, frame)?;
            scaler.map(hw, deep, out, out_row, out_height)
        }
    }

    unsafe fn new(hw: &DeviceContext, key: (usize, u32, u32), size: (u32, u32), deep: bool) -> Result<Self, String> {
        unsafe {
            let device = ID3D11Device::from_raw_borrowed(&hw.device).ok_or("no D3D11 device")?;
            let video = ID3D11VideoDevice::from_raw_borrowed(&hw.video_device).ok_or("no D3D11 video device")?;
            let rate = DXGI_RATIONAL { Numerator: 30, Denominator: 1 };
            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: rate,
                InputWidth: key.1,
                InputHeight: key.2,
                OutputFrameRate: rate,
                OutputWidth: size.0,
                OutputHeight: size.1,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let enumerator = video
                .CreateVideoProcessorEnumerator(&content)
                .map_err(failed("creating the video processor enumerator"))?;
            let processor = video
                .CreateVideoProcessor(&enumerator, 0)
                .map_err(failed("creating the video processor"))?;
            let mut desc = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: if deep { DXGI_FORMAT_P010 } else { DXGI_FORMAT_NV12 },
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut target = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut target))
                .map_err(failed("creating the reduced texture"))?;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut staging = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut staging))
                .map_err(failed("creating the readback texture"))?;
            let (target, staging) = (target.ok_or("no reduced texture")?, staging.ok_or("no readback texture")?);
            let out = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let mut view = None;
            video
                .CreateVideoProcessorOutputView(&target, &enumerator, &out, Some(&mut view))
                .map_err(failed("creating the video processor's output view"))?;
            let view = view.ok_or("no output view")?;
            Ok(Scaler { key, size, enumerator, processor, target, view, staging })
        }
    }

    /// Scales `frame` into `target` and copies that to `staging`.
    unsafe fn run(&self, hw: &DeviceContext, frame: *const ffi::AVFrame) -> Result<(), String> {
        unsafe {
            let video = ID3D11VideoDevice::from_raw_borrowed(&hw.video_device).ok_or("no D3D11 video device")?;
            let context = ID3D11VideoContext::from_raw_borrowed(&hw.video_context).ok_or("no D3D11 video context")?;
            let immediate =
                ID3D11DeviceContext::from_raw_borrowed(&hw.device_context).ok_or("no D3D11 context")?;
            // D3D11 frames: data[0] is the texture array, data[1] the slice
            let surface = (*frame).data[0] as *mut c_void;
            let source = ID3D11Texture2D::from_raw_borrowed(&surface).ok_or("no decoder surface")?;
            let input = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: (*frame).data[1] as usize as u32 },
                },
            };
            let mut view = None;
            video
                .CreateVideoProcessorInputView(source, &self.enumerator, &input, Some(&mut view))
                .map_err(failed("creating the video processor's input view"))?;
            // the picture without the surface's alignment padding
            let picture = RECT { left: 0, top: 0, right: self.key.1 as i32, bottom: self.key.2 as i32 };
            context.VideoProcessorSetStreamSourceRect(&self.processor, 0, true, Some(ptr::from_ref(&picture)));
            context.VideoProcessorSetStreamFrameFormat(&self.processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            // no driver "enhancements": the pictures must stay as decoded
            context.VideoProcessorSetStreamAutoProcessingMode(&self.processor, 0, false);
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(view),
                ..Default::default()
            };
            let done = context.VideoProcessorBlt(&self.processor, &self.view, 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            done.map_err(failed("scaling the decoder surface"))?;
            immediate.CopyResource(&self.staging, &self.target);
            Ok(())
        }
    }

    unsafe fn map(
        &self,
        hw: &DeviceContext,
        deep: bool,
        out: &mut [u8],
        out_row: usize,
        out_height: usize,
    ) -> Result<(), String> {
        unsafe {
            let immediate =
                ID3D11DeviceContext::from_raw_borrowed(&hw.device_context).ok_or("no D3D11 context")?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            immediate
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(failed("reading the reduced picture back"))?;
            let (width, height) = (self.size.0 as usize, self.size.1 as usize);
            let row = (width * if deep { 2 } else { 1 }).min(out_row);
            let pitch = mapped.RowPitch as usize;
            let base = mapped.pData as *const u8;
            // chroma follows the luma rows of the whole texture
            let planes = [(0, height, 0), (pitch * height, height / 2, out_row * out_height)];
            let mut fits = true;
            for (from, rows, to) in planes {
                for y in 0..rows.min(out_height) {
                    let Some(target) = out.get_mut(to + y * out_row..to + y * out_row + row) else {
                        fits = false;
                        break;
                    };
                    target.copy_from_slice(std::slice::from_raw_parts(base.add(from + y * pitch), row));
                }
            }
            immediate.Unmap(&self.staging, 0);
            if fits { Ok(()) } else { Err("the reduced picture does not fit its buffer".into()) }
        }
    }
}

/// One decoded plane shrunk by `div` into `out`: every output sample is the mean of four samples spread over its
/// `div`×`div` block. `comps` is 1 for luma, 2 for interleaved chroma; `deep` means 16-bit samples.
#[allow(clippy::too_many_arguments)]
pub(super) fn shrink(
    out: &mut [u8],
    out_row: usize,
    src: &[u8],
    stride: usize,
    width: usize,
    rows: usize,
    div: usize,
    comps: usize,
    deep: bool,
) -> Result<(), String> {
    let bytes = if deep { 2 } else { 1 };
    let pixel = bytes * comps;
    let half = div / 2;
    for y in 0..rows {
        let line = |at: usize| {
            src.get(at * stride..at * stride + width * div * pixel)
                .ok_or_else(|| "D3D11VA plane data is truncated".to_string())
        };
        let (a, b) = (line(y * div)?, line(y * div + half)?);
        let target = out.get_mut(y * out_row..y * out_row + width * pixel)
            .ok_or_else(|| "reduced picture is too small".to_string())?;
        for x in 0..width {
            for c in 0..comps {
                let p = (x * div * comps + c) * bytes;
                let q = p + half * pixel;
                let t = (x * comps + c) * bytes;
                if deep {
                    let read = |line: &[u8], at: usize| u32::from(u16::from_le_bytes([line[at], line[at + 1]]));
                    let mean = (read(a, p) + read(a, q) + read(b, p) + read(b, q) + 2) / 4;
                    target[t..t + 2].copy_from_slice(&(mean as u16).to_le_bytes());
                } else {
                    let mean = (u32::from(a[p]) + u32::from(a[q]) + u32::from(b[p]) + u32::from(b[q]) + 2) / 4;
                    target[t] = mean as u8;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::shrink;

    #[test]
    fn shrink_averages_luma_blocks() {
        // two 2×2 blocks side by side
        let src = [10, 20, 100, 100, 30, 40, 100, 104];
        let mut out = [0u8; 2];
        shrink(&mut out, 2, &src, 4, 2, 1, 2, 1, false).unwrap();
        assert_eq!(out, [25, 101]);
    }

    #[test]
    fn shrink_keeps_interleaved_chroma_apart_at_ten_bits() {
        // one 2×2 block of U, V pairs: U all 1000, V all 2000
        let src: Vec<u8> = [1000u16, 2000, 1000, 2000, 1000, 2000, 1000, 2000]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let mut out = [0u8; 4];
        shrink(&mut out, 4, &src, 8, 1, 1, 2, 2, true).unwrap();
        assert_eq!(out, [1000u16.to_le_bytes(), 2000u16.to_le_bytes()].concat()[..]);
    }
}
