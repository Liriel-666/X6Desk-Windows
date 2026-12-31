//! Reduced preview pictures: D3D11 surfaces are shrunk by the GPU's video processor (FFmpeg's `scale_d3d11`)
//! before they are read back, so reading back, uploading and stitching all handle fewer pixels. [`shrink`] does the
//! same on the CPU for drivers that refuse the filter.
use ffmpeg::ffi;
use std::{ffi::CString, ptr};

/// A filter graph `buffer -> scale_d3d11 -> buffersink` for the surfaces of one decoder.
pub(super) struct Scaler {
    graph: *mut ffi::AVFilterGraph,
    source: *mut ffi::AVFilterContext,
    sink: *mut ffi::AVFilterContext,
    /// the surface pool it was made for
    frames: usize,
}

// The graph is only ever used by one thread at a time (behind the decoder's lock).
unsafe impl Send for Scaler {}

impl Drop for Scaler {
    fn drop(&mut self) {
        unsafe { ffi::avfilter_graph_free(&mut self.graph) }
    }
}

impl Scaler {
    /// Whether this graph takes `frame`'s surfaces.
    ///
    /// # Safety
    /// `frame` points to a decoded hardware frame.
    pub(super) unsafe fn fits(&self, frame: *const ffi::AVFrame) -> bool {
        unsafe { !(*frame).hw_frames_ctx.is_null() && (*(*frame).hw_frames_ctx).data as usize == self.frames }
    }

    /// A graph that divides the size of `frame`'s whole surface (the picture and its alignment padding) by `div`.
    ///
    /// # Safety
    /// `frame` points to a decoded D3D11 frame.
    pub(super) unsafe fn new(frame: *const ffi::AVFrame, div: u32, deep: bool) -> Result<Self, String> {
        unsafe {
            let pool = (*frame).hw_frames_ctx;
            if pool.is_null() {
                return Err("the decoded frame has no hardware frame pool".into());
            }
            let surfaces = (*pool).data as *const ffi::AVHWFramesContext;
            let (width, height) = ((*surfaces).width, (*surfaces).height);
            let (out_w, out_h) = ((width / div as i32) & !1, (height / div as i32) & !1);
            let graph = ffi::avfilter_graph_alloc();
            if graph.is_null() {
                return Err("out of memory".into());
            }
            let mut scaler = Scaler { graph, source: ptr::null_mut(), sink: ptr::null_mut(), frames: (*pool).data as usize };
            let buffer = ffi::avfilter_get_by_name(c"buffer".as_ptr());
            let scale = ffi::avfilter_get_by_name(c"scale_d3d11".as_ptr());
            let buffersink = ffi::avfilter_get_by_name(c"buffersink".as_ptr());
            if buffer.is_null() || scale.is_null() || buffersink.is_null() {
                return Err("this FFmpeg build has no scale_d3d11 filter".into());
            }
            scaler.source = ffi::avfilter_graph_alloc_filter(graph, buffer, c"in".as_ptr());
            if scaler.source.is_null() {
                return Err("out of memory".into());
            }
            let params = ffi::av_buffersrc_parameters_alloc();
            if params.is_null() {
                return Err("out of memory".into());
            }
            let d3d11: ffi::AVPixelFormat = ffmpeg::format::Pixel::D3D11.into();
            (*params).format = d3d11.0;
            (*params).width = width;
            (*params).height = height;
            (*params).time_base = ffi::AVRational { num: 1, den: 10_000_000 };
            // the source takes its own reference
            (*params).hw_frames_ctx = pool;
            let set = ffi::av_buffersrc_parameters_set(scaler.source, params);
            ffi::av_free(params.cast());
            check("configuring the filter input", set)?;
            check("opening the filter input", ffi::avfilter_init_str(scaler.source, ptr::null()))?;
            let format = if deep { "p010le" } else { "nv12" };
            let args = CString::new(format!("width={out_w}:height={out_h}:format={format}")).map_err(|e| e.to_string())?;
            let mut filter: *mut ffi::AVFilterContext = ptr::null_mut();
            check("creating scale_d3d11", ffi::avfilter_graph_create_filter(
                &mut filter, scale, c"scale".as_ptr(), args.as_ptr(), ptr::null_mut(), graph,
            ))?;
            check("creating the filter output", ffi::avfilter_graph_create_filter(
                &mut scaler.sink, buffersink, c"out".as_ptr(), ptr::null(), ptr::null_mut(), graph,
            ))?;
            check("linking scale_d3d11", ffi::avfilter_link(scaler.source, 0, filter, 0))?;
            check("linking the filter output", ffi::avfilter_link(filter, 0, scaler.sink, 0))?;
            check("configuring the filter graph", ffi::avfilter_graph_config(graph, ptr::null_mut()))?;
            Ok(scaler)
        }
    }

    /// The scaled copy of `frame`, still a D3D11 surface.
    pub(super) fn scale(&mut self, frame: &mut ffmpeg::frame::Video) -> Result<ffmpeg::frame::Video, String> {
        let mut out = ffmpeg::frame::Video::empty();
        unsafe {
            check("feeding scale_d3d11", ffi::av_buffersrc_add_frame_flags(
                self.source, frame.as_mut_ptr(), ffi::AV_BUFFERSRC_FLAG_KEEP_REF.0 as i32,
            ))?;
            check("scaling a D3D11 frame", ffi::av_buffersink_get_frame(self.sink, out.as_mut_ptr()))?;
        }
        Ok(out)
    }
}

fn check(what: &str, code: i32) -> Result<(), String> {
    if code < 0 {
        Err(format!("{what} failed ({code})"))
    } else {
        Ok(())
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
