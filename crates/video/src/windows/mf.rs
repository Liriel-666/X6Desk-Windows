//! Windows Media Foundation runtime and transform discovery.
//!
//! The codec worker creates an MTA COM apartment before using these functions.
//! MFT enumeration is system-wide: it does not by itself prove that a transform
//! is bound to the selected D3D12 adapter or that a given stream profile opens.
use std::{
    ffi::c_void,
    ptr,
    slice,
    sync::{Arc, OnceLock},
};

use windows::Win32::Media::MediaFoundation::{
    IMFActivate, MFTEnumEx, MFT_REGISTER_TYPE_INFO, MFT_ENUM_FLAG,
    MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER,
    MFMediaType_Video, MFVideoFormat_H264, MFVideoFormat_HEVC,
    MFVideoFormat_NV12, MFVideoFormat_P010,
};

const MF_VERSION: u32 = 0x0002_0070;
const MFSTARTUP_FULL: u32 = 0;
const COINIT_MULTITHREADED: u32 = 0;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

/// Media Foundation and COM process/thread entry points.
#[link(name = "mfplat")]
unsafe extern "system" {
    fn MFStartup(version: u32, flags: u32) -> i32;
    fn MFShutdown() -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoTaskMemFree(memory: *const c_void);
}

struct Runtime;

impl Runtime {
    fn start() -> Result<Self, String> {
        // MF_VERSION 2.7 is the baseline ABI supported by Windows 10/11.
        let hr = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) };
        if hr < 0 {
            return Err(format!("MFStartup failed: HRESULT 0x{:08X}", hr as u32));
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

/// A process-wide MF runtime lease, cloned by decoder and encoder sessions.
#[derive(Clone)]
pub(crate) struct MediaFoundation(Arc<Runtime>);

impl MediaFoundation {
    pub(crate) fn acquire() -> Result<Self, String> {
        static RUNTIME: OnceLock<Result<Arc<Runtime>, String>> = OnceLock::new();
        match RUNTIME.get_or_init(|| Runtime::start().map(Arc::new)) {
            Ok(runtime) => Ok(Self(runtime.clone())),
            Err(error) => Err(error.clone()),
        }
    }

    /// Keep the process runtime lease live for the lifetime of a codec session.
    pub(crate) fn keep_alive(&self) {
        let _ = Arc::strong_count(&self.0);
    }
}

/// One COM apartment on the calling thread. S_FALSE is a successful nested
/// initialization and must be balanced; RPC_E_CHANGED_MODE means this thread
/// already has an apartment of a different type, which is still COM-initialized.
struct ComApartment {
    owned: bool,
}
impl ComApartment {
    fn mta() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED) };
        if hr >= 0 {
            Ok(Self { owned: true })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self { owned: false })
        } else {
            Err(format!("CoInitializeEx failed: HRESULT 0x{:08X}", hr as u32))
        }
    }
}
impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.owned {
            unsafe { CoUninitialize() };
        }
    }
}

/// Hardware transforms found by Media Foundation. These are machine-wide
/// registrations, not adapter-specific guarantees.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HardwareCodecs {
    pub h264_decode: bool,
    pub h265_decode: bool,
    pub h265_main10_decode: bool,
    pub h264_encode: bool,
    pub h265_encode: bool,
    pub h265_main10_encode: bool,
}

fn transform_count(
    category: windows::core::GUID,
    input: MFT_REGISTER_TYPE_INFO,
    output: Option<MFT_REGISTER_TYPE_INFO>,
) -> Result<u32, String> {
    let _runtime = MediaFoundation::acquire()?;
    let _com = ComApartment::mta()?;
    let flags: MFT_ENUM_FLAG = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
    let mut activations: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0u32;
    let result = unsafe {
        MFTEnumEx(
            category,
            flags,
            Some(&input as *const _),
            output.as_ref().map(|v| v as *const _),
            &mut activations,
            &mut count,
        )
    };
    if let Err(error) = result {
        if !activations.is_null() {
            unsafe { CoTaskMemFree(Some(activations.cast())) };
        }
        return Err(format!("MFTEnumEx failed: {error}"));
    }

    // MFTEnumEx allocates an array of COM interface pointers with CoTaskMem.
    // Drop each wrapper (Release) before freeing the containing array.
    if !activations.is_null() {
        if count > 0 {
            let entries = unsafe { slice::from_raw_parts_mut(activations, count as usize) };
            for entry in entries {
                *entry = None;
            }
        }
        unsafe { CoTaskMemFree(Some(activations.cast())) };
    }
    Ok(count)
}

/// Enumerate hardware decoder and encoder transforms for H.264 and HEVC.
/// No transform is opened here; media types and profile support are validated
/// when a real clip or export session is created.
pub(crate) fn hardware_codecs() -> Result<HardwareCodecs, String> {
    static CODECS: OnceLock<Result<HardwareCodecs, String>> = OnceLock::new();
    CODECS.get_or_init(discover_hardware_codecs).clone()
}

fn discover_hardware_codecs() -> Result<HardwareCodecs, String> {
    let video = MFMediaType_Video;
    let h264 = MFT_REGISTER_TYPE_INFO {
        guidMajorType: video,
        guidSubtype: MFVideoFormat_H264,
    };
    let h265 = MFT_REGISTER_TYPE_INFO {
        guidMajorType: video,
        guidSubtype: MFVideoFormat_HEVC,
    };
    let nv12 = MFT_REGISTER_TYPE_INFO {
        guidMajorType: video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let p010 = MFT_REGISTER_TYPE_INFO {
        guidMajorType: video,
        guidSubtype: MFVideoFormat_P010,
    };

    // Decoder input is compressed H.264/HEVC. Constraining the output subtype
    // distinguishes 8-bit NV12 from 10-bit P010 instead of guessing from the
    // codec name alone.
    let h264_decode = transform_count(MFT_CATEGORY_VIDEO_DECODER, h264, Some(nv12))? > 0;
    let h265_decode = transform_count(MFT_CATEGORY_VIDEO_DECODER, h265, Some(nv12))? > 0;
    let h265_main10_decode = transform_count(MFT_CATEGORY_VIDEO_DECODER, h265, Some(p010))? > 0;
    // Encoder input is uncompressed NV12/P010; output is compressed H.264/HEVC.
    let h264_encode = transform_count(MFT_CATEGORY_VIDEO_ENCODER, nv12, Some(h264))? > 0;
    let h265_encode = transform_count(MFT_CATEGORY_VIDEO_ENCODER, nv12, Some(h265))? > 0;
    let h265_main10_encode = transform_count(MFT_CATEGORY_VIDEO_ENCODER, p010, Some(h265))? > 0;
    Ok(HardwareCodecs {
        h264_decode, h265_decode, h265_main10_decode,
        h264_encode, h265_encode, h265_main10_encode,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn enum_flag_has_hardware_filter() {
        use windows::Win32::Media::MediaFoundation::{
            MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
        };
        let flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
        assert!(flags.contains(MFT_ENUM_FLAG_HARDWARE));
    }
}
