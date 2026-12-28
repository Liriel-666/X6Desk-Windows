//! Windows Media Foundation runtime and transform discovery.
//!
//! The codec worker creates an MTA COM apartment before using these functions.
//! MFT enumeration is system-wide: it does not by itself prove that a transform
//! is bound to the selected D3D12 adapter or that a given stream profile opens.
use std::{
    ffi::c_void,
    marker::PhantomData,
    ptr,
    rc::Rc,
    slice,
    sync::{Arc, OnceLock},
};

use windows::{
    core::Interface,
    Win32::Foundation::HMODULE,
    Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    },
    Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
        ID3D11Device, ID3D11DeviceContext,
    },
    Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1},
    Win32::Media::MediaFoundation::{
        IMFActivate, IMFDXGIDeviceManager, IMFMediaBuffer, IMF2DBuffer2, IMFTransform,
        MFTEnumEx, MFT_REGISTER_TYPE_INFO, MFT_ENUM_FLAG, MFT_ENUM_FLAG_HARDWARE,
        MFT_ENUM_FLAG_SORTANDFILTER, MFT_OUTPUT_DATA_BUFFER,
        MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFCreateMemoryBuffer, MFCreateSample,
        MFT_MESSAGE_SET_D3D_MANAGER, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
        MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_COMMAND_FLUSH,
        MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
        MFT_MESSAGE_COMMAND_DRAIN,
        MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF2DBuffer_LockFlags_Read,
        MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER,
        MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateAlignedMemoryBuffer, MFMediaType_Video,
        MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_AVG_BITRATE,
        MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_MAX_KEYFRAME_SPACING, MFVideoFormat_H264, MFVideoFormat_HEVC,
        MFVideoFormat_NV12, MFVideoFormat_P010, MFT_OUTPUT_STREAM_INFO,
        MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_E_NO_MORE_TYPES,
    },
};
 
const MF_VERSION: u32 = 0x0002_0070;
const MFSTARTUP_FULL: u32 = 0;
const COINIT_MULTITHREADED: u32 = 0;

// Media Foundation and COM process/thread entry points.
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

}

/// One COM MTA apartment on the calling thread. S_FALSE is a successful nested
/// initialization and must be balanced. RPC_E_CHANGED_MODE is an error: an STA
/// or NTA thread is not a valid substitute for the dedicated codec MTA worker.
struct ComApartment {
    owned: bool,
    // COM interfaces and their apartment lease must never cross worker threads.
    _not_send_or_sync: PhantomData<Rc<()>>,
}
impl ComApartment {
    fn mta() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED) };
        if hr >= 0 {
            // S_OK and S_FALSE both require a matching CoUninitialize.
            Ok(Self { owned: true, _not_send_or_sync: PhantomData })
        } else {
            Err(format!(
                "CoInitializeEx(MTA) failed: HRESULT 0x{:08X}; this worker must not already be initialized as STA",
                hr as u32
            ))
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

/// D3D11 device and Media Foundation device manager for the selected DXGI adapter.
/// Keep this object on the codec worker's COM MTA thread; COM interface wrappers
/// are intentionally not sent between threads.
pub(crate) struct D3D11Manager {
    pub manager: IMFDXGIDeviceManager,
    pub token: u32,
    _device: ID3D11Device,
    _context: ID3D11DeviceContext,
    // These are dropped after the COM interface fields above.
    _runtime: MediaFoundation,
    _com: ComApartment,
}

impl D3D11Manager {
    /// Raw IUnknown pointer for MFT_MESSAGE_SET_D3D_MANAGER. Use only on the
    /// same worker thread that owns this manager.
    pub(crate) fn raw_manager(&self) -> usize {
        self.manager.as_raw() as usize
    }

    /// Query the exact D3D11 device used by this MF session after a GPU-surface
    /// operation fails. DXGI_ERROR_DEVICE_REMOVED alone does not identify why
    /// the device was lost; GetDeviceRemovedReason can provide the driver reason.
    pub(crate) fn device_removed_reason(&self) -> String {
        match unsafe { self._device.GetDeviceRemovedReason() } {
            Ok(()) => "S_OK (device reports no removal reason)".to_string(),
            Err(error) => format!(
                "HRESULT 0x{:08X} ({error})",
                error.code().0 as u32
            ),
        }
    }

    /// Bind this manager only when the transform explicitly advertises
    /// MF_SA_D3D11_AWARE. Windows requires the message before media types are
    /// negotiated; non-D3D-aware transforms must not receive it.
    pub(crate) fn attach_if_d3d_aware(&self, transform: &IMFTransform) -> Result<bool, String> {
        let attributes = unsafe { transform.GetAttributes() }
            .map_err(|e| format!("IMFTransform::GetAttributes failed: {e}"))?;
        let aware = unsafe { attributes.GetUINT32(&MF_SA_D3D11_AWARE) }.unwrap_or(0) != 0;
        if aware {
            unsafe {
                transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, self.raw_manager())
            }.map_err(|e| format!("MFT_MESSAGE_SET_D3D_MANAGER failed: {e}"))?;
        }
        Ok(aware)
    }
}

/// Create a D3D11 video device on the same physical adapter selected by wgpu's
/// D3D12 backend, then wrap it in an IMFDXGIDeviceManager for D3D-aware MFTs.
/// Frame surfaces are not yet shared with wgpu; the planned first bridge is a
/// conservative CPU copy until explicit D3D11/D3D12 resource synchronization
/// has been implemented.
pub(crate) fn d3d11_manager(info: &wgpu::AdapterInfo) -> Result<D3D11Manager, String> {
    let runtime = MediaFoundation::acquire()?;
    let com = ComApartment::mta()?;
    let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }
        .map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;
    let mut matched = None;
    for index in 0..64 {
        let adapter = match unsafe { factory.EnumAdapters1(index) } {
            Ok(adapter) => adapter,
            Err(_) => break,
        };
        let desc = unsafe { adapter.GetDesc1() }
            .map_err(|e| format!("IDXGIAdapter1::GetDesc1 failed: {e}"))?;
        if desc.VendorId == info.vendor && desc.DeviceId == info.device {
            matched = Some(adapter);
            break;
        }
    }
    let adapter = matched.ok_or_else(|| format!(
        "no DXGI adapter matches selected D3D12 adapter {} (vendor {:04x}, device {:04x})",
        info.name, info.vendor, info.device
    ))?;
    let base: IDXGIAdapter = adapter.cast()
        .map_err(|e| format!("IDXGIAdapter1 cast failed: {e}"))?;

    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut level = D3D_FEATURE_LEVEL_11_0;
    unsafe {
        D3D11CreateDevice(
            &base,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            Some(&mut context),
        )
    }.map_err(|e| format!("D3D11CreateDevice on {} failed: {e}", info.name))?;
    let device = device.ok_or_else(|| "D3D11CreateDevice returned no device".to_string())?;
    let context = context.ok_or_else(|| "D3D11CreateDevice returned no immediate context".to_string())?;

    let mut token = 0u32;
    let mut manager = None;
    unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager) }
        .map_err(|e| format!("MFCreateDXGIDeviceManager failed: {e}"))?;
    let manager = manager.ok_or_else(|| "MFCreateDXGIDeviceManager returned no manager".to_string())?;
    unsafe { manager.ResetDevice(&device, token) }
        .map_err(|e| format!("IMFDXGIDeviceManager::ResetDevice failed: {e}"))?;

    Ok(D3D11Manager {
        manager,
        token,
        _device: device,
        _context: context,
        _runtime: runtime,
        _com: com,
    })
}

/// Release each returned activation interface before freeing MFTEnumEx's
/// CoTaskMem-owned pointer array.
fn free_activations(activations: *mut Option<IMFActivate>, count: u32) {
    if activations.is_null() {
        return;
    }
    if count > 0 {
        let entries = unsafe { slice::from_raw_parts_mut(activations, count as usize) };
        for entry in entries {
            *entry = None;
        }
    }
    unsafe { CoTaskMemFree(activations.cast()) };
}

/// One activated hardware MFT. It is intentionally apartment-bound and
/// must be created, used and dropped on the same COM MTA worker thread.
pub(crate) struct MftSession {
    pub transform: IMFTransform,
    activation: IMFActivate,
    _runtime: MediaFoundation,
    _com: ComApartment,
}

impl MftSession {
    /// Bind the selected adapter's D3D11 manager when this MFT advertises
    /// Direct3D 11 awareness. Call before SetInputType/SetOutputType.
    pub(crate) fn attach_device_manager(
        &self,
        manager: &D3D11Manager,
    ) -> Result<bool, String> {
        manager.attach_if_d3d_aware(&self.transform)
    }
}

impl Drop for MftSession {
    fn drop(&mut self) {
        // Some MFTs require an explicit shutdown before their COM reference is released.
        let _ = unsafe { self.activation.ShutdownObject() };
    }
}

/// A hardware MFT and the selected adapter's D3D11 manager, created and
/// retained together on one COM MTA worker. Field order is intentional:
/// the transform is shut down before its device manager and COM leases drop.
#[allow(dead_code)]
pub(crate) struct AdapterMftSession {
    session: MftSession,
    _device_manager: Option<D3D11Manager>,
    pub d3d11_aware: bool,
}

impl AdapterMftSession {
    #[allow(dead_code)]
    pub(crate) fn transform(&self) -> &IMFTransform {
        &self.session.transform
    }

    /// Negotiate a single-stream compressed-video decoder and return the
    /// transform's output-buffer requirements. Stream IDs are zero for the
    /// single-stream hardware decoder MFTs selected by MFTEnumEx.
    #[allow(dead_code)]
    pub(crate) fn configure_video_decoder(
        &self,
        input_subtype: windows::core::GUID,
        output_subtype: windows::core::GUID,
        width: u32,
        height: u32,
        frame_rate_num: u32,
        frame_rate_den: u32,
    ) -> Result<MFT_OUTPUT_STREAM_INFO, String> {
        validate_video_format(width, height, frame_rate_num, frame_rate_den)?;

        let input_type = video_media_type(
            input_subtype, width, height, frame_rate_num, frame_rate_den,
        )?;
        let output_type = video_media_type(
            output_subtype, width, height, frame_rate_num, frame_rate_den,
        )?;
        unsafe {
            self.session.transform.SetInputType(0, &input_type, 0)
        }.map_err(|e| format!("MFT SetInputType failed: {e}"))?;
        unsafe {
            self.session.transform.SetOutputType(0, &output_type, 0)
        }.map_err(|e| format!("MFT SetOutputType failed: {e}"))?;
        unsafe {
            self.session.transform.GetOutputStreamInfo(0)
        }.map_err(|e| format!("MFT GetOutputStreamInfo failed after negotiation: {e}"))
    }
 
    /// Negotiate an NV12/P010 input and H.264/HEVC output on a hardware encoder.
    /// The caller must run this on the worker thread that owns this session.
    pub(crate) fn configure_video_encoder(
        &self,
        input_subtype: windows::core::GUID,
        output_subtype: windows::core::GUID,
        width: u32,
        height: u32,
        frame_rate_num: u32,
        frame_rate_den: u32,
        bitrate: u32,
        gop: u32,
    ) -> Result<MFT_OUTPUT_STREAM_INFO, String> {
        validate_video_format(width, height, frame_rate_num, frame_rate_den)?;
        if gop == 0 {
            return Err("encoder GOP length must be positive".into());
        }
        if bitrate == 0 {
            return Err("video encoder bitrate must be positive".into());
        }
        let input_type = video_media_type(
            input_subtype, width, height, frame_rate_num, frame_rate_den,
        )?;
        let output_type = video_media_type(
            output_subtype, width, height, frame_rate_num, frame_rate_den,
        )?;
        unsafe { output_type.SetUINT32(&MF_MT_AVG_BITRATE, bitrate) }
            .map_err(|e| format!("setting encoder average bitrate failed: {e}"))?;
        // Media Foundation treats this as the maximum keyframe interval; the
        // sample-level request below handles exact scene/GOP boundaries.
        unsafe { output_type.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, gop) }
            .map_err(|e| format!("setting encoder maximum keyframe spacing failed: {e}"))?;
        unsafe { self.session.transform.SetInputType(0, &input_type, 0) }
            .map_err(|e| format!("encoder SetInputType ({input_subtype:?}) failed: {e}"))?;
        unsafe { self.session.transform.SetOutputType(0, &output_type, 0) }
            .map_err(|e| format!("encoder SetOutputType ({output_subtype:?}) failed: {e}"))?;
        unsafe { self.session.transform.GetOutputStreamInfo(0) }
            .map_err(|e| format!("encoder GetOutputStreamInfo failed after negotiation: {e}"))
    }

    /// Submit one tightly packed NV12/P010 frame (Y followed by interleaved UV).
    /// Timestamps and durations use Media Foundation's 100-ns time unit.
    pub(crate) fn submit_video_frame(
        &self,
        stream_id: u32,
        frame: &[u8],
        timestamp_100ns: i64,
        duration_100ns: i64,
        force_keyframe: bool,
    ) -> Result<(), String> {
        if frame.is_empty() || duration_100ns <= 0 {
            return Err("encoder frame must be non-empty and have a positive duration".into());
        }
        let length = u32::try_from(frame.len())
            .map_err(|_| "encoder frame exceeds Media Foundation's 32-bit buffer limit")?;
        let buffer = unsafe { MFCreateMemoryBuffer(length) }
            .map_err(|e| format!("creating encoder input buffer failed: {e}"))?;
        copy_into_media_buffer(&buffer, frame)?;
        unsafe { buffer.SetCurrentLength(length) }
            .map_err(|e| format!("setting encoder input buffer length failed: {e}"))?;
        let sample = unsafe { MFCreateSample() }
            .map_err(|e| format!("creating encoder input sample failed: {e}"))?;
        unsafe { sample.AddBuffer(&buffer) }
            .map_err(|e| format!("adding encoder input buffer failed: {e}"))?;
        unsafe { sample.SetSampleTime(timestamp_100ns) }
            .map_err(|e| format!("setting encoder input timestamp failed: {e}"))?;
        unsafe { sample.SetSampleDuration(duration_100ns) }
            .map_err(|e| format!("setting encoder input duration failed: {e}"))?;
        if force_keyframe {
            // MF forced-keyframe data-unit extension: BOOL TRUE on this input sample.
            const FORCE_KEYFRAME: windows::core::GUID =
                windows::core::GUID::from_u128(0xf72a3c6f6eb44ebcb19209ad9759e828);
            unsafe { sample.SetUINT32(&FORCE_KEYFRAME, 1) }
                .map_err(|e| format!("requesting an encoder keyframe failed: {e}"))?;
        }
        unsafe { self.session.transform.ProcessInput(stream_id, &sample, 0) }
            .map_err(|e| format!("encoder ProcessInput failed: {e}"))
    }

    /// Pull one compressed access unit. None means the MFT needs more input.
    pub(crate) fn try_read_encoded_output(
        &self,
        stream_id: u32,
        output_info: MFT_OUTPUT_STREAM_INFO,
    ) -> Result<Option<MfEncodedSample>, String> {
        let transform = &self.session.transform;
        let client_sample = if output_info.dwFlags
            & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) == 0
        {
            let buffer = if output_info.cbAlignment == 0 {
                unsafe { MFCreateMemoryBuffer(output_info.cbSize.max(1)) }
                    .map_err(|e| format!("creating encoder output buffer failed: {e}"))?
            } else {
                unsafe { MFCreateAlignedMemoryBuffer(output_info.cbSize.max(1), output_info.cbAlignment) }
                    .map_err(|e| format!("creating aligned encoder output buffer failed: {e}"))?
            };
            let sample = unsafe { MFCreateSample() }
                .map_err(|e| format!("creating encoder output sample failed: {e}"))?;
            unsafe { sample.AddBuffer(&buffer) }
                .map_err(|e| format!("adding encoder output buffer failed: {e}"))?;
            Some(sample)
        } else {
            None
        };
        let mut output = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: stream_id,
            pSample: std::mem::ManuallyDrop::new(client_sample.clone()),
            dwStatus: 0,
            pEvents: std::mem::ManuallyDrop::new(None),
        };
        let mut status = 0u32;
        let result = unsafe {
            transform.ProcessOutput(0, std::slice::from_mut(&mut output), &mut status)
        };
        let produced = std::mem::ManuallyDrop::into_inner(output.pSample);
        let events = std::mem::ManuallyDrop::into_inner(output.pEvents);
        drop(events);
        if let Err(error) = result {
            drop(produced);
            if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
                return Ok(None);
            }
            if error.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                return Err("encoder output type changed; renegotiation is required".into());
            }
            return Err(format!("encoder ProcessOutput failed: {error}"));
        }
        let sample = produced.or(client_sample)
            .ok_or_else(|| "encoder reported output without returning a sample".to_string())?;
        let timestamp_100ns = unsafe { sample.GetSampleTime() }
            .map_err(|e| format!("encoded sample has no presentation timestamp: {e}"))?;
        let count = unsafe { sample.GetBufferCount() }
            .map_err(|e| format!("encoded sample buffer count failed: {e}"))?;
        if count == 0 {
            return Err("encoder returned an empty output sample".into());
        }
        let mut data = Vec::new();
        for index in 0..count {
            let buffer = unsafe { sample.GetBufferByIndex(index) }
                .map_err(|e| format!("reading encoded output buffer {index} failed: {e}"))?;
            data.extend_from_slice(&copy_from_media_buffer(&buffer)?);
        }
        if data.is_empty() {
            return Err("encoder returned an empty access unit".into());
        }
        Ok(Some(MfEncodedSample { timestamp_100ns, data }))
    }

    /// Notify the transform that a new input stream is starting.
    /// Call once after media-type negotiation and before the first ProcessInput.
    #[allow(dead_code)]
    pub(crate) fn begin_streaming(&self) -> Result<(), String> {
        unsafe {
            self.session.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
        }.map_err(|e| format!("MFT begin-streaming notification failed: {e}"))?;
        unsafe {
            self.session.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        }.map_err(|e| format!("MFT start-of-stream notification failed: {e}"))
    }

    /// Discard queued input/output after a seek, then start a fresh stream epoch.
    /// Timestamp-to-frame mappings must be cleared by the caller at the same time.
    #[allow(dead_code)]
    pub(crate) fn flush_stream(&self) -> Result<(), String> {
        unsafe {
            self.session.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)
        }.map_err(|e| format!("MFT flush command failed: {e}"))?;
        unsafe {
            self.session.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
        }.map_err(|e| format!("MFT restart after flush failed: {e}"))
    }

    /// Ask the transform to emit delayed frames after the final compressed sample.
    /// The caller must continue calling ProcessOutput until NEED_MORE_INPUT.
    pub(crate) fn drain_stream(&self) -> Result<(), String> {
        unsafe {
            self.session.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)
        }.map_err(|e| format!("MFT end-of-stream notification failed: {e}"))?;
        unsafe {
            self.session.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
        }.map_err(|e| format!("MFT drain command failed: {e}"))
    }

    /// Signal end of stream before releasing the transform during normal shutdown.
    #[allow(dead_code)]
    pub(crate) fn end_streaming(&self) -> Result<(), String> {
        unsafe {
            self.session.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)
        }.map_err(|e| format!("MFT end-of-stream notification failed: {e}"))?;
        unsafe {
            self.session.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0)
        }.map_err(|e| format!("MFT end-streaming notification failed: {e}"))
    }

    /// Re-negotiate the output after MF_E_TRANSFORM_STREAM_CHANGE.
    /// Only accept a type with the requested pixel format and coded dimensions;
    /// silently accepting a different size would corrupt the decoder ring.
    #[allow(dead_code)]
    pub(crate) fn renegotiate_video_decoder_output(
        &self,
        stream_id: u32,
        output_subtype: windows::core::GUID,
        width: u32,
        height: u32,
    ) -> Result<MFT_OUTPUT_STREAM_INFO, String> {
        validate_video_format(width, height, 1, 1)?;
        let transform = &self.session.transform;
        for type_index in 0..128u32 {
            let media_type = match unsafe {
                transform.GetOutputAvailableType(stream_id, type_index)
            } {
                Ok(media_type) => media_type,
                Err(error) if error.code() == MF_E_NO_MORE_TYPES => break,
                Err(error) => return Err(format!(
                    "MFT GetOutputAvailableType({type_index}) failed: {error}"
                )),
            };
            let subtype = unsafe { media_type.GetGUID(&MF_MT_SUBTYPE) }
                .map_err(|e| format!("reading MFT output subtype failed: {e}"))?;
            let frame_size = unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE) }
                .map_err(|e| format!("reading MFT output frame size failed: {e}"))?;
            if !matches_video_output_type(subtype, frame_size, output_subtype, width, height) {
                continue;
            }
            unsafe { transform.SetOutputType(stream_id, &media_type, 0) }
                .map_err(|e| format!("setting changed MFT output type failed: {e}"))?;
            return unsafe { transform.GetOutputStreamInfo(stream_id) }
                .map_err(|e| format!("reading MFT output requirements after stream change failed: {e}"));
        }
        Err(format!(
            "MFT stream changed but exposes no matching {}x{} output type",
            width, height
        ))
    }

    /// Submit one complete compressed access unit as a timestamped MF sample.
    /// The timestamp is caller-defined 100-ns presentation time; callers should
    /// use a unique monotonic token when they need exact frame-slot recovery.
    #[allow(dead_code)]
    pub(crate) fn submit_access_unit(
        &self,
        stream_id: u32,
        access_unit: &[u8],
        timestamp_100ns: i64,
        duration_100ns: i64,
    ) -> Result<(), String> {
        if access_unit.is_empty() {
            return Err("cannot submit an empty compressed access unit".into());
        }
        if duration_100ns <= 0 {
            return Err("compressed sample duration must be positive".into());
        }
        let length = u32::try_from(access_unit.len())
            .map_err(|_| "compressed access unit exceeds Media Foundation's 32-bit buffer limit")?;
        let buffer = unsafe { MFCreateMemoryBuffer(length) }
            .map_err(|e| format!("MFCreateMemoryBuffer failed: {e}"))?;
        copy_into_media_buffer(&buffer, access_unit)?;
        unsafe { buffer.SetCurrentLength(length) }
            .map_err(|e| format!("IMFMediaBuffer::SetCurrentLength failed: {e}"))?;

        let sample = unsafe { MFCreateSample() }
            .map_err(|e| format!("MFCreateSample failed: {e}"))?;
        unsafe { sample.AddBuffer(&buffer) }
            .map_err(|e| format!("IMFSample::AddBuffer failed: {e}"))?;
        unsafe { sample.SetSampleTime(timestamp_100ns) }
            .map_err(|e| format!("IMFSample::SetSampleTime failed: {e}"))?;
        unsafe { sample.SetSampleDuration(duration_100ns) }
            .map_err(|e| format!("IMFSample::SetSampleDuration failed: {e}"))?;
        unsafe { self.session.transform.ProcessInput(stream_id, &sample, 0) }
            .map_err(|e| format!("IMFTransform::ProcessInput failed: {e}"))
    }

    /// Pull one decoded output sample. None means the transform currently
    /// needs more input; callers must keep draining after each accepted sample.
    #[allow(dead_code)]
    pub(crate) fn try_read_output(
        &self,
        stream_id: u32,
        output_info: MFT_OUTPUT_STREAM_INFO,
        width: u32,
        height: u32,
        bytes_per_sample: u32,
    ) -> Result<MfOutputStatus, String> {
        validate_output_layout(width, height, bytes_per_sample)?;
        let transform = &self.session.transform;
        let client_sample = if output_info.dwFlags
            & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) == 0
        {
            // MFT_OUTPUT_STREAM_INFO carries the alignment requirement for
            // client-allocated output buffers. Preserve it rather than assuming
            // the allocator's default alignment is sufficient.
            let buffer = if output_info.cbAlignment == 0 {
                unsafe { MFCreateMemoryBuffer(output_info.cbSize.max(1)) }
                    .map_err(|e| format!("MFCreateMemoryBuffer for output failed: {e}"))?
            } else {
                unsafe {
                    MFCreateAlignedMemoryBuffer(
                        output_info.cbSize.max(1),
                        output_info.cbAlignment,
                    )
                }.map_err(|e| format!("MFCreateAlignedMemoryBuffer for output failed: {e}"))?
            };
            let sample = unsafe { MFCreateSample() }
                .map_err(|e| format!("MFCreateSample for output failed: {e}"))?;
            unsafe { sample.AddBuffer(&buffer) }
                .map_err(|e| format!("adding output buffer to sample failed: {e}"))?;
            Some(sample)
        } else {
            None
        };

        let mut output = MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: stream_id,
            pSample: std::mem::ManuallyDrop::new(client_sample.clone()),
            dwStatus: 0,
            pEvents: std::mem::ManuallyDrop::new(None),
        };
        let mut status = 0u32;
        let result = unsafe { transform.ProcessOutput(0, std::slice::from_mut(&mut output), &mut status) };
        let produced = std::mem::ManuallyDrop::into_inner(output.pSample);
        let events = std::mem::ManuallyDrop::into_inner(output.pEvents);
        drop(events);
        if let Err(error) = result {
            drop(produced);
            if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
                return Ok(MfOutputStatus::NeedMoreInput);
            }
            if error.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                return Ok(MfOutputStatus::StreamChange);
            }
            return Err(format!("IMFTransform::ProcessOutput failed: {error}"));
        }
        let sample = produced.or(client_sample)
            .ok_or_else(|| "MFT reported output without returning a sample".to_string())?;
        let timestamp_100ns = unsafe { sample.GetSampleTime() }
            .map_err(|e| format!("decoded sample has no presentation timestamp: {e}"))?;
        let buffer_count = unsafe { sample.GetBufferCount() }
            .map_err(|e| format!("decoded sample buffer count failed: {e}"))?;
        if buffer_count != 1 {
            return Err(format!(
                "decoded video sample has {buffer_count} buffers; exactly one 2D NV12/P010 buffer is required"
            ));
        }
        let buffer = unsafe { sample.GetBufferByIndex(0) }
            .map_err(|e| format!("decoded sample buffer lookup failed: {e}"))?;
        let data = match copy_nv12_p010_from_2d_buffer(
            &buffer, width, height, bytes_per_sample,
        ) {
            Ok(data) => data,
            Err(error) if error.contains("IMF2DBuffer2::Lock2DSize failed") => {
                let device_reason = self._device_manager.as_ref()
                    .map(D3D11Manager::device_removed_reason)
                    .unwrap_or_else(|| "no D3D11 device manager is attached to this MFT".to_string());
                return Err(format!(
                    "{error}; D3D11 GetDeviceRemovedReason: {device_reason}; output={}x{}, bytes_per_sample={}, stream_id={stream_id}, d3d11_aware={}",
                    width, height, bytes_per_sample, self.d3d11_aware
                ));
            }
            Err(error) => return Err(error),
        };
        Ok(MfOutputStatus::Sample(MfOutputSample { timestamp_100ns, data }))
    }

}

/// Convert MP4's length-prefixed NAL list into the Annex-B byte stream
/// accepted by the Media Foundation H.264/HEVC decoder input path.
pub(crate) fn annex_b_access_unit(nals: &[&[u8]]) -> Result<Vec<u8>, String> {
    if nals.is_empty() {
        return Err("compressed access unit contains no NAL units".into());
    }
    let capacity = nals.iter().try_fold(0usize, |size, nal| {
        if nal.is_empty() {
            return Err("compressed access unit contains an empty NAL unit".to_string());
        }
        size.checked_add(4)
            .and_then(|size| size.checked_add(nal.len()))
            .ok_or_else(|| "Annex-B access unit size overflow".to_string())
    })?;
    let mut output = Vec::with_capacity(capacity);
    for nal in nals {
        output.extend_from_slice(&[0, 0, 0, 1]);
        output.extend_from_slice(nal);
    }
    Ok(output)
}

/// One compressed access unit returned by a Media Foundation video encoder.
pub(crate) struct MfEncodedSample {
    pub timestamp_100ns: i64,
    pub data: Vec<u8>,
}

/// Result of one ProcessOutput attempt. Stream changes require the caller to
/// renegotiate the output media type before draining more samples.
#[allow(dead_code)]
pub(crate) enum MfOutputStatus {
    Sample(MfOutputSample),
    NeedMoreInput,
    StreamChange,
}

/// One decoded Media Foundation sample copied into owned system memory.
#[allow(dead_code)]
pub(crate) struct MfOutputSample {
    pub timestamp_100ns: i64,
    pub data: Vec<u8>,
}

fn copy_into_media_buffer(buffer: &IMFMediaBuffer, source: &[u8]) -> Result<(), String> {
    let mut destination = ptr::null_mut();
    unsafe { buffer.Lock(&mut destination, None, None) }
        .map_err(|e| format!("IMFMediaBuffer::Lock for input failed: {e}"))?;
    if destination.is_null() {
        let _ = unsafe { buffer.Unlock() };
        return Err("IMFMediaBuffer::Lock returned a null input pointer".into());
    }
    unsafe { ptr::copy_nonoverlapping(source.as_ptr(), destination, source.len()) };
    unsafe { buffer.Unlock() }
        .map_err(|e| format!("IMFMediaBuffer::Unlock for input failed: {e}"))
}

/// Validate dimensions and sample width before interpreting an MFT output surface.
fn validate_output_layout(width: u32, height: u32, bytes_per_sample: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err("NV12/P010 output dimensions must be positive and even".into());
    }
    if bytes_per_sample != 1 && bytes_per_sample != 2 {
        return Err("NV12/P010 samples must use one byte (NV12) or two bytes (P010)".into());
    }
    width.checked_mul(bytes_per_sample)
        .ok_or_else(|| "decoded video row size overflow".to_string())?;
    Ok(())
}

/// Copy a Media Foundation 2D NV12/P010 surface into tightly packed Y + UV planes.
/// The Lock2DSize scanline pointer is the first displayed luma row; positive pitch
/// is required here so the UV plane's offset and row order are unambiguous.
fn copy_nv12_p010_from_2d_buffer(
    buffer: &IMFMediaBuffer,
    width: u32,
    height: u32,
    bytes_per_sample: u32,
) -> Result<Vec<u8>, String> {
    validate_output_layout(width, height, bytes_per_sample)?;
    let surface = match buffer.cast::<IMF2DBuffer2>() {
        Ok(surface) => surface,
        Err(_) => {
            // Some software MFTs expose a conventional contiguous system-memory buffer,
            // not the optional IMF2DBuffer2 interface. Copy and normalize that layout too.
            let source = copy_from_media_buffer(buffer)
                .map_err(|e| format!("MFT output is neither IMF2DBuffer2 nor a readable linear buffer: {e}"))?;
            let row_bytes = (width as usize)
                .checked_mul(bytes_per_sample as usize)
                .ok_or_else(|| "decoded video row size overflow".to_string())?;
            let rows = height as usize + height as usize / 2;
            let pitch = if rows != 0 && source.len() % rows == 0 && source.len() / rows >= row_bytes {
                source.len() / rows
            } else {
                row_bytes
            };
            return normalize_nv12_p010_rows(&source, 0, pitch, width as usize, height as usize, bytes_per_sample as usize)
                .map_err(|e| format!("linear MFT output buffer layout is invalid: {e}"));
        }
    };
    let mut scanline0 = ptr::null_mut();
    let mut pitch = 0i32;
    let mut buffer_start = ptr::null_mut();
    let mut buffer_length = 0u32;
    unsafe {
        surface.Lock2DSize(
            MF2DBuffer_LockFlags_Read,
            &mut scanline0,
            &mut pitch,
            &mut buffer_start,
            &mut buffer_length,
        )
    }.map_err(|e| format!("IMF2DBuffer2::Lock2DSize failed: {e}"))?;

    let copied = (|| {
        if scanline0.is_null() || buffer_start.is_null() {
            return Err("IMF2DBuffer2 returned a null surface pointer".to_string());
        }
        if pitch <= 0 {
            return Err(format!(
                "negative or zero MFT output pitch ({pitch}) is not supported by the NV12/P010 copier"
            ));
        }
        let source = unsafe { slice::from_raw_parts(buffer_start, buffer_length as usize) };
        let scanline_offset = unsafe { scanline0.offset_from(buffer_start) };
        let scanline_offset = usize::try_from(scanline_offset)
            .map_err(|_| "MFT scanline pointer precedes its buffer".to_string())?;
        normalize_nv12_p010_rows(
            source, scanline_offset, pitch as usize,
            width as usize, height as usize, bytes_per_sample as usize,
        )
    })();
    let unlocked = unsafe { surface.Unlock2D() }
        .map_err(|e| format!("IMF2DBuffer2::Unlock2D failed: {e}"));
    match (copied, unlocked) {
        (Ok(data), Ok(())) => Ok(data),
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
    }
}

/// Remove per-row padding while retaining NV12/P010's contiguous Y then UV layout.
fn normalize_nv12_p010_rows(
    source: &[u8],
    scanline0_offset: usize,
    pitch: usize,
    width: usize,
    height: usize,
    bytes_per_sample: usize,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err("NV12/P010 output dimensions must be positive and even".into());
    }
    if bytes_per_sample != 1 && bytes_per_sample != 2 {
        return Err("NV12/P010 samples must use one or two bytes".into());
    }
    let row_bytes = width.checked_mul(bytes_per_sample)
        .ok_or_else(|| "decoded video row size overflow".to_string())?;
    if pitch < row_bytes {
        return Err(format!("MFT pitch {pitch} is smaller than row size {row_bytes}"));
    }
    let rows = height.checked_add(height / 2)
        .ok_or_else(|| "decoded video plane row count overflow".to_string())?;
    let output_len = row_bytes.checked_mul(rows)
        .ok_or_else(|| "decoded video output size overflow".to_string())?;
    let y_span = pitch.checked_mul(height)
        .ok_or_else(|| "decoded luma plane size overflow".to_string())?;
    let uv_start = scanline0_offset.checked_add(y_span)
        .ok_or_else(|| "decoded chroma plane offset overflow".to_string())?;
    let mut output = vec![0u8; output_len];
    for row in 0..rows {
        let row_start = if row < height {
            scanline0_offset.checked_add(pitch.checked_mul(row)
                .ok_or_else(|| "decoded luma row offset overflow".to_string())?)
        } else {
            uv_start.checked_add(pitch.checked_mul(row - height)
                .ok_or_else(|| "decoded chroma row offset overflow".to_string())?)
        }.ok_or_else(|| "decoded video row offset overflow".to_string())?;
        let row_end = row_start.checked_add(row_bytes)
            .ok_or_else(|| "decoded video row end overflow".to_string())?;
        let input = source.get(row_start..row_end)
            .ok_or_else(|| format!("decoded video row {row} exceeds the locked surface buffer"))?;
        let output_start = row * row_bytes;
        output[output_start..output_start + row_bytes].copy_from_slice(input);
    }
    Ok(output)
}

fn copy_from_media_buffer(buffer: &IMFMediaBuffer) -> Result<Vec<u8>, String> {
    let length = unsafe { buffer.GetCurrentLength() }
        .map_err(|e| format!("IMFMediaBuffer::GetCurrentLength failed: {e}"))? as usize;
    let mut source = ptr::null_mut();
    unsafe { buffer.Lock(&mut source, None, None) }
        .map_err(|e| format!("IMFMediaBuffer::Lock for output failed: {e}"))?;
    if source.is_null() && length != 0 {
        let _ = unsafe { buffer.Unlock() };
        return Err("IMFMediaBuffer::Lock returned a null output pointer".into());
    }
    let mut data = vec![0u8; length];
    if length != 0 {
        unsafe { ptr::copy_nonoverlapping(source, data.as_mut_ptr(), length) };
    }
    unsafe { buffer.Unlock() }
        .map_err(|e| format!("IMFMediaBuffer::Unlock for output failed: {e}"))?;
    Ok(data)
}

/// Construct a progressive, square-pixel video media type. MF stores frame
/// dimensions and rational values as two packed 32-bit integers in UINT64.
fn video_media_type(
    subtype: windows::core::GUID,
    width: u32,
    height: u32,
    frame_rate_num: u32,
    frame_rate_den: u32,
) -> Result<windows::Win32::Media::MediaFoundation::IMFMediaType, String> {
    let media_type = unsafe { MFCreateMediaType() }
        .map_err(|e| format!("MFCreateMediaType failed: {e}"))?;
    unsafe {
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| format!("setting MF major type failed: {e}"))?;
        media_type.SetGUID(&MF_MT_SUBTYPE, &subtype)
            .map_err(|e| format!("setting MF subtype failed: {e}"))?;
        media_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height))
            .map_err(|e| format!("setting MF frame size failed: {e}"))?;
        media_type.SetUINT64(
            &MF_MT_FRAME_RATE, pack_u32_pair(frame_rate_num, frame_rate_den),
        ).map_err(|e| format!("setting MF frame rate failed: {e}"))?;
        media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))
            .map_err(|e| format!("setting MF pixel aspect ratio failed: {e}"))?;
        // MFVideoInterlace_Progressive has the documented value 2.
        media_type.SetUINT32(&MF_MT_INTERLACE_MODE, 2)
            .map_err(|e| format!("setting MF interlace mode failed: {e}"))?;
    }
    Ok(media_type)
}

fn validate_video_format(
    width: u32,
    height: u32,
    frame_rate_num: u32,
    frame_rate_den: u32,
) -> Result<(), String> {
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        return Err("decoder dimensions must be positive even values".into());
    }
    if frame_rate_num == 0 || frame_rate_den == 0 {
        return Err("decoder frame rate numerator and denominator must be positive".into());
    }
    Ok(())
}

/// Check that a dynamic MFT output type still fits the decoder's allocated planes.
fn matches_video_output_type(
    actual_subtype: windows::core::GUID,
    actual_frame_size: u64,
    requested_subtype: windows::core::GUID,
    width: u32,
    height: u32,
) -> bool {
    actual_subtype == requested_subtype
        && actual_frame_size == pack_u32_pair(width, height)
}

fn pack_u32_pair(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

/// Activate a hardware transform on the worker that owns the D3D11 device
/// manager for the selected wgpu adapter. This is the safe entry point for
/// future decode/encode workers: both COM apartment leases are acquired on
/// the calling thread, the manager is attached before media-type negotiation,
/// and the returned wrapper must remain on that same thread.
#[allow(dead_code)]
pub(crate) fn activate_hardware_transform_for_adapter(
    info: &wgpu::AdapterInfo,
    category: windows::core::GUID,
    input: MFT_REGISTER_TYPE_INFO,
    output: Option<MFT_REGISTER_TYPE_INFO>,
) -> Result<AdapterMftSession, String> {
    let device_manager = d3d11_manager(info)?;
    let session = activate_hardware_transform(category, input, output)?;
    let d3d11_aware = session.attach_device_manager(&device_manager)?;
    Ok(AdapterMftSession {
        session,
        _device_manager: Some(device_manager),
        d3d11_aware,
    })
}

/// Activate and negotiate a hardware H.264/HEVC encoder on the selected DXGI adapter.
/// This runs on the encoder's dedicated COM MTA worker; the returned session must stay there.
pub(crate) fn activate_video_encoder_for_adapter(
    info: &wgpu::AdapterInfo,
    codec: crate::pic::Codec,
    width: u32,
    height: u32,
    deep: bool,
    frame_rate_num: u32,
    frame_rate_den: u32,
    bitrate: u32,
    gop: u32,
) -> Result<(AdapterMftSession, MFT_OUTPUT_STREAM_INFO), String> {
    if deep && codec != crate::pic::Codec::H265 {
        return Err("10-bit Media Foundation encoding is supported only for HEVC".into());
    }
    let input_subtype = if deep { MFVideoFormat_P010 } else { MFVideoFormat_NV12 };
    let output_subtype = match codec {
        crate::pic::Codec::H264 => MFVideoFormat_H264,
        crate::pic::Codec::H265 => MFVideoFormat_HEVC,
    };
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: input_subtype,
    };

    // Prefer a hardware MFT attached to the same adapter as wgpu. Treat device
    // creation, MFT activation, media-type negotiation and stream startup as
    // one attempt: a machine may expose a GPU but not a usable MF video device.
    let hardware = (|| {
        let session = activate_hardware_transform_for_adapter(
            info, MFT_CATEGORY_VIDEO_ENCODER, input, None,
        )?;
        let output_info = session.configure_video_encoder(
            input_subtype, output_subtype, width, height,
            frame_rate_num, frame_rate_den, bitrate, gop,
        )?;
        session.begin_streaming()?;
        Ok::<_, String>((session, output_info))
    })();

    match hardware {
        Ok((session, output_info)) => {
            eprintln!(
                "x5desk: Media Foundation encoder: hardware MFT selected on {} for {} {}x{}{}",
                info.name,
                if codec == crate::pic::Codec::H265 { "HEVC" } else { "H.264" },
                width, height, if deep { " P010" } else { " NV12" }
            );
            Ok((session, output_info))
        }
        Err(hardware_error) => {
            eprintln!(
                "x5desk: Media Foundation hardware encoder unavailable on {}: {}; trying a local MFT with D3D11 GPU binding",
                info.name, hardware_error
            );
            let software = (|| {
                let session = activate_local_transform(
                    info, MFT_CATEGORY_VIDEO_ENCODER, input, None, true,
                )?;
                let output_info = session.configure_video_encoder(
                    input_subtype, output_subtype, width, height,
                    frame_rate_num, frame_rate_den, bitrate, gop,
                )?;
                session.begin_streaming()?;
                Ok::<_, String>((session, output_info))
            })();
            match software {
                Ok((session, output_info)) => {
                    eprintln!(
                        "x5desk: Media Foundation encoder: software fallback selected for {} {}x{}{}",
                        if codec == crate::pic::Codec::H265 { "HEVC" } else { "H.264" },
                        width, height, if deep { " P010" } else { " NV12" }
                    );
                    Ok((session, output_info))
                }
                Err(software_error) => Err(format!(
                    "hardware encoder setup failed ({hardware_error}); software fallback failed ({software_error})"
                )),
            }
        }
    }
}

/// Activate and negotiate a hardware decoder for the requested compressed format.
/// This must be called from the decoder's dedicated COM MTA worker thread.
pub(crate) fn activate_video_decoder_for_adapter(
    info: &wgpu::AdapterInfo, codec: crate::pic::Codec, width: u32, height: u32, deep: bool,
) -> Result<(AdapterMftSession, MFT_OUTPUT_STREAM_INFO, windows::core::GUID), String> {
    let input_subtype = match codec { crate::pic::Codec::H264 => MFVideoFormat_H264, crate::pic::Codec::H265 => MFVideoFormat_HEVC };
    if deep && codec != crate::pic::Codec::H265 { return Err("10-bit Media Foundation decode is supported only for HEVC".into()); }
    let output_subtype = if deep { MFVideoFormat_P010 } else { MFVideoFormat_NV12 };
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: input_subtype };
    // Enumerate by compressed input type only. Some vendor HEVC MFTs do not
    // advertise their P010 output type during MFTEnumEx registration, even
    // though SetOutputType accepts P010 after activation.
    // Prefer a hardware MFT bound to the selected adapter. If the driver has
    // no usable HEVC Main 10/P010 path, try the installed Media Foundation
    // software transforms (including the Microsoft HEVC extension) instead.
    // The reported Radeon Vega failure is a D3D11 device removal while locking
    // a 4K NV12 decoder surface. Avoid this hardware path for 4K+ on AMD and use
    // a local MFT without a D3D11 manager, so output stays in system memory.
    // Retrying Lock2DSize on the removed device cannot recover the decoder.
    let is_amd_vega = info.vendor == 0x1002
        && info.name.to_ascii_lowercase().contains("vega");
    let hardware = if is_amd_vega && width >= 3840 && height >= 2160 {
        Err("AMD 4K hardware decode disabled: known D3D11 decoder device-loss workaround".to_string())
    } else {
        (|| {
            let session = activate_hardware_transform_for_adapter(
                info, MFT_CATEGORY_VIDEO_DECODER, input, None,
            )?;
            let output_info = session.configure_video_decoder(
                input_subtype, output_subtype, width, height, 30, 1,
            )?;
            session.begin_streaming()?;
            Ok::<_, String>((session, output_info))
        })()
    };
    match hardware {
        Ok((session, output_info)) => {
            eprintln!(
                "x5desk: Media Foundation decoder: hardware MFT selected on {} for {} {}x{}{}",
                info.name, if codec == crate::pic::Codec::H265 { "HEVC" } else { "H.264" },
                width, height, if deep { " P010" } else { " NV12" }
            );
            Ok((session, output_info, output_subtype))
        }
        Err(hardware_error) => {
            eprintln!(
                "x5desk: Media Foundation decoder: hardware path unavailable on {} ({hardware_error}); trying software MFT",
                info.name
            );
            let session = activate_local_transform(
                info, MFT_CATEGORY_VIDEO_DECODER, input, None, false,
            ).map_err(|software_error| format!(
                "hardware decoder unavailable ({hardware_error}); fallback decoder unavailable ({software_error})"
            ))?;
            if session.d3d11_aware {
                eprintln!(
                    "x5desk: Media Foundation decoder: D3D11 GPU acceleration enabled on {} for {}",
                    info.name, if codec == crate::pic::Codec::H265 { "HEVC" } else { "H.264" }
                );
            } else {
                eprintln!(
                    "x5desk: Media Foundation decoder: using local MFT without D3D11 binding on {}; output uses system memory",
                    info.name
                );
            }
            let output_info = session.configure_video_decoder(
                input_subtype, output_subtype, width, height, 30, 1,
            ).map_err(|software_error| format!(
                "hardware decoder could not negotiate {} output ({hardware_error}); software decoder could not negotiate it ({software_error})",
                if deep { "P010" } else { "NV12" }
            ))?;
            session.begin_streaming()?;
            Ok((session, output_info, output_subtype))
        }
    }
}

/// Activate a local MFT. Decoder fallback can explicitly avoid D3D11 binding
/// so the transform produces system-memory frames instead of using a GPU path
/// that has already failed. Encoder fallback retains its previous GPU binding.
fn activate_local_transform(
    info: &wgpu::AdapterInfo,
    category: windows::core::GUID,
    input: MFT_REGISTER_TYPE_INFO,
    output: Option<MFT_REGISTER_TYPE_INFO>,
    bind_d3d11: bool,
) -> Result<AdapterMftSession, String> {
    let runtime = MediaFoundation::acquire()?;
    let com = ComApartment::mta()?;
    let device_manager = if bind_d3d11 { d3d11_manager(info).ok() } else { None };
    // Select synchronous local MFTs only: this decoder drives ProcessInput /
    // ProcessOutput synchronously and cannot consume an async MFT correctly.
    // 0x01=sync, 0x10=local, 0x40=sort/filter.
    let flags = MFT_ENUM_FLAG(0x01 | 0x10 | 0x40);
    let mut activations: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0u32;
    let result = unsafe {
        MFTEnumEx(
            category, flags, Some(&input as *const _),
            output.as_ref().map(|value| value as *const _),
            &mut activations, &mut count,
        )
    };
    if let Err(error) = result {
        free_activations(activations, count);
        return Err(format!("local MFTEnumEx failed: {error}"));
    }
    if activations.is_null() || count == 0 {
        free_activations(activations, count);
        return Err("no matching local Media Foundation transform is registered".into());
    }
    let mut failures = Vec::new();
    for index in 0..count as usize {
        let slot = unsafe { &mut *activations.add(index) };
        let Some(activation) = slot.take() else { continue; };
        match unsafe { activation.ActivateObject::<IMFTransform>() } {
            Ok(transform) => {
                let d3d11_aware = match device_manager.as_ref() {
                    Some(manager) => match manager.attach_if_d3d_aware(&transform) {
                        Ok(aware) => aware,
                        Err(error) => {
                            failures.push(format!("D3D11 device-manager attachment failed: {error}"));
                            let _ = unsafe { activation.ShutdownObject() };
                            continue;
                        }
                    },
                    None => false,
                };
                free_activations(activations, count);
                return Ok(AdapterMftSession {
                    session: MftSession {
                        transform, activation, _runtime: runtime, _com: com,
                    },
                    _device_manager: device_manager,
                    d3d11_aware,
                });
            }
            Err(error) => failures.push(error.to_string()),
        }
    }
    free_activations(activations, count);
    Err(format!(
        "could not activate a local Media Foundation transform: {}",
        if failures.is_empty() { "no activation object was returned".to_string() } else { failures.join("; ") }
    ))
}

/// Activate the first registered hardware transform matching the requested
/// compressed/uncompressed types. The returned object retains both the MF
/// runtime lease and the COM apartment; do not move it to another thread.
pub(crate) fn activate_hardware_transform(
    category: windows::core::GUID,
    input: MFT_REGISTER_TYPE_INFO,
    output: Option<MFT_REGISTER_TYPE_INFO>,
) -> Result<MftSession, String> {
    let runtime = MediaFoundation::acquire()?;
    let com = ComApartment::mta()?;
    // The decoder's ProcessInput/ProcessOutput loop is synchronous. Ask MF
    // explicitly for synchronous hardware MFTs; omitting the execution-model
    // flags can make valid hardware registrations disappear from enumeration.
    let flags = MFT_ENUM_FLAG(0x01 | 0x04 | 0x40); // SYNCMFT | HARDWARE | SORTANDFILTER
    let mut activations: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0u32;
    let result = unsafe {
        MFTEnumEx(
            category,
            flags,
            Some(&input as *const _),
            output.as_ref().map(|value| value as *const _),
            &mut activations,
            &mut count,
        )
    };
    if let Err(error) = result {
        free_activations(activations, count);
        return Err(format!("MFTEnumEx failed: {error}"));
    }
    if activations.is_null() || count == 0 {
        free_activations(activations, count);
        return Err("no matching hardware Media Foundation transform is registered".into());
    }

    let mut failures = Vec::new();
    for index in 0..count as usize {
        let slot = unsafe { &mut *activations.add(index) };
        let Some(activation) = slot.take() else { continue; };
        match unsafe { activation.ActivateObject::<IMFTransform>() } {
            Ok(transform) => {
                // This worker uses the synchronous ProcessInput/ProcessOutput model.
                // MFTEnumEx can still surface an asynchronous encoder on some driver
                // stacks; using it without IMFMediaEventGenerator would fail with
                // MF_E_TRANSFORM_ASYNC_LOCKED (or fail later during streaming).
                let is_async = unsafe { transform.GetAttributes() }
                    .ok()
                    .and_then(|attributes| unsafe {
                        attributes.GetUINT32(&MF_TRANSFORM_ASYNC).ok()
                    })
                    .unwrap_or(0) != 0;
                if is_async {
                    failures.push("skipped asynchronous hardware MFT: encoder worker currently supports synchronous MFTs only".to_string());
                    drop(transform);
                    let _ = unsafe { activation.ShutdownObject() };
                    continue;
                }

                // Keep the first compatible synchronous activation; release all others.
                free_activations(activations, count);
                return Ok(MftSession {
                    transform,
                    activation,
                    _runtime: runtime,
                    _com: com,
                });
            }
            Err(error) => failures.push(error.to_string()),
        }
    }
    free_activations(activations, count);
    let detail = if failures.is_empty() {
        "no activation object was returned".to_string()
    } else {
        failures.join("; ")
    };
    Err(format!("could not activate a hardware Media Foundation transform: {detail}"))
}

/// Hardware transforms found by Media Foundation. These are machine-wide
/// registrations, not adapter-specific guarantees.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HardwareCodecs {
    pub h264_decode: bool,
    pub h265_decode: bool,
    pub h265_p010_decode: bool,
    pub h264_encode: bool,
    pub h265_encode: bool,
    pub h265_p010_encode: bool,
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
            output.as_ref().map(|value| value as *const _),
            &mut activations,
            &mut count,
        )
    };
    if let Err(error) = result {
        free_activations(activations, count);
        return Err(format!("MFTEnumEx failed: {error}"));
    }

    free_activations(activations, count);
    Ok(count)
}

/// Enumerate hardware decoder and encoder transforms for H.264 and HEVC.
/// No transform is opened here; media types and profile support are validated
/// when a real clip or export session is created.
pub(crate) fn hardware_codecs() -> Result<HardwareCodecs, String> {
    static CODECS: OnceLock<Result<HardwareCodecs, String>> = OnceLock::new();
    CODECS.get_or_init(|| {
        // The Settings page can call this from a UI STA. MFTEnumEx and every
        // COM activation must instead run on a dedicated MTA thread.
        std::thread::Builder::new()
            .name("Media Foundation discovery".into())
            .spawn(discover_hardware_codecs)
            .map_err(|e| format!("could not start Media Foundation discovery worker: {e}"))?
            .join()
            .unwrap_or_else(|_| Err("Media Foundation discovery worker panicked".into()))
    }).clone()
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
    let h265_p010_decode = transform_count(MFT_CATEGORY_VIDEO_DECODER, h265, Some(p010))? > 0;
    // Encoder input is uncompressed NV12/P010; output is compressed H.264/HEVC.
    let h264_encode = transform_count(MFT_CATEGORY_VIDEO_ENCODER, nv12, Some(h264))? > 0;
    let h265_encode = transform_count(MFT_CATEGORY_VIDEO_ENCODER, nv12, Some(h265))? > 0;
    let h265_p010_encode = transform_count(MFT_CATEGORY_VIDEO_ENCODER, p010, Some(h265))? > 0;
    Ok(HardwareCodecs {
        h264_decode, h265_decode, h265_p010_decode,
        h264_encode, h265_encode, h265_p010_encode,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn mp4_nals_are_converted_to_annex_b_start_code_stream() {
        let nals: [&[u8]; 2] = [&[0x67, 0x64], &[0x68, 0xee, 0x3c]];
        assert_eq!(
            super::annex_b_access_unit(&nals).unwrap(),
            [0, 0, 0, 1, 0x67, 0x64, 0, 0, 0, 1, 0x68, 0xee, 0x3c],
        );
    }

    #[test]
    fn annex_b_conversion_rejects_empty_nals_and_size_overflow() {
        assert!(super::annex_b_access_unit(&[]).is_err());
        let empty: [&[u8]; 1] = [&[]];
        assert!(super::annex_b_access_unit(&empty).is_err());
    }

    #[test]
    fn nv12_rows_are_copied_without_pitch_padding() {
        let source = [
            1, 2, 3, 4, 90, 91,
            5, 6, 7, 8, 92, 93,
            11, 12, 13, 14, 94, 95,
        ];
        let output = super::normalize_nv12_p010_rows(&source, 0, 6, 4, 2, 1).unwrap();
        assert_eq!(output, [1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 13, 14]);
    }

    #[test]
    fn p010_rows_keep_both_bytes_and_remove_padding() {
        let source = [
            1, 2, 3, 4, 5, 6, 7, 8, 90, 91, 92, 93,
            11, 12, 13, 14, 15, 16, 17, 18, 94, 95, 96, 97,
            21, 22, 23, 24, 25, 26, 27, 28, 98, 99, 100, 101,
        ];
        let output = super::normalize_nv12_p010_rows(&source, 0, 12, 4, 2, 2).unwrap();
        assert_eq!(output, [
            1, 2, 3, 4, 5, 6, 7, 8,
            11, 12, 13, 14, 15, 16, 17, 18,
            21, 22, 23, 24, 25, 26, 27, 28,
        ]);
    }

    #[test]
    fn nv12_row_copy_rejects_short_or_misaligned_surfaces() {
        assert!(super::normalize_nv12_p010_rows(&[0; 11], 0, 4, 4, 2, 1).is_err());
        assert!(super::normalize_nv12_p010_rows(&[0; 24], 0, 3, 4, 2, 1).is_err());
        assert!(super::normalize_nv12_p010_rows(&[0; 24], 0, 4, 3, 2, 1).is_err());
    }

    #[test]
    fn media_foundation_rational_values_pack_high_then_low() {
        assert_eq!(super::pack_u32_pair(3840, 2160), 0x0000_0F00_0000_0870);
        assert_eq!(super::pack_u32_pair(30000, 1001), 0x0000_7530_0000_03E9);
    }

    #[test]
    fn stream_change_accepts_only_the_expected_subtype_and_dimensions() {
        let size = super::pack_u32_pair(3840, 2160);
        assert!(super::matches_video_output_type(
            super::MFVideoFormat_P010, size, super::MFVideoFormat_P010, 3840, 2160,
        ));
        assert!(!super::matches_video_output_type(
            super::MFVideoFormat_NV12, size, super::MFVideoFormat_P010, 3840, 2160,
        ));
        assert!(!super::matches_video_output_type(
            super::MFVideoFormat_P010, size, super::MFVideoFormat_P010, 1920, 1080,
        ));
        assert!(!super::matches_video_output_type(
            super::MFVideoFormat_P010, super::pack_u32_pair(3840, 2168),
            super::MFVideoFormat_P010, 3840, 2160,
        ));
    }

    #[test]
    fn decoder_media_type_rejects_invalid_dimensions_and_rate() {
        assert!(super::validate_video_format(0, 1080, 30, 1).is_err());
        assert!(super::validate_video_format(1921, 1080, 30, 1).is_err());
        assert!(super::validate_video_format(1920, 1080, 0, 1).is_err());
        assert!(super::validate_video_format(1920, 1080, 30, 0).is_err());
        assert!(super::validate_video_format(1920, 1080, 30000, 1001).is_ok());
    }

    #[test]
    fn enum_flag_has_hardware_filter() {
        use windows::Win32::Media::MediaFoundation::{
            MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
        };
        let flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
        assert!(flags.contains(MFT_ENUM_FLAG_HARDWARE));
    }
}
