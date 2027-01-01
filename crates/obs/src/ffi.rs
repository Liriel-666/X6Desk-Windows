//! Hand-written libobs 32.x (Linux, Windows) and 33.x (macOS) declarations: only what the plugin
//! uses. Every layout and constant here is checked against libobs's headers by `tests::layout`, which compiles a C
//! program with `offsetof` / `sizeof` (Linux: the installed headers; macOS: obs-studio's source, `X5_OBS_SRC`).
//! Windows' own constants are checked on Linux: the headers are the same.
#![allow(non_camel_case_types)]
use std::ffi::{c_char, c_int, c_void};

pub enum obs_module_t {}
pub enum obs_source_t {}
pub enum obs_data_t {}
pub enum obs_properties_t {}
pub enum obs_property_t {}
pub enum gs_texture_t {}
pub enum gs_effect_t {}
pub enum gs_eparam_t {}
/// `typedef void gs_sync_t`
#[cfg(target_os = "linux")]
pub type gs_sync_t = c_void;

pub type Cb = unsafe extern "C" fn(*mut c_void);

/// `struct obs_source_info` up to `icon_type`; `obs_register_source_s` takes the size and zeroes the rest.
#[repr(C)]
pub struct SourceInfo {
    pub id: *const c_char,
    pub ty: c_int,
    pub output_flags: u32,
    pub get_name: Option<unsafe extern "C" fn(*mut c_void) -> *const c_char>,
    pub create: Option<unsafe extern "C" fn(*mut obs_data_t, *mut obs_source_t) -> *mut c_void>,
    pub destroy: Option<Cb>,
    pub get_width: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub get_height: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub get_defaults: Option<unsafe extern "C" fn(*mut obs_data_t)>,
    pub get_properties: Option<unsafe extern "C" fn(*mut c_void) -> *mut obs_properties_t>,
    pub update: Option<unsafe extern "C" fn(*mut c_void, *mut obs_data_t)>,
    pub activate: Option<Cb>,
    pub deactivate: Option<Cb>,
    pub show: Option<Cb>,
    pub hide: Option<Cb>,
    pub video_tick: Option<unsafe extern "C" fn(*mut c_void, f32)>,
    pub video_render: Option<unsafe extern "C" fn(*mut c_void, *mut gs_effect_t)>,
    /// filter_video … filter_remove
    pub _b: [Option<Cb>; 11],
    /// passed to `get_name`; `obs_shutdown` calls `free_type_data(type_data)` first, when both are set
    pub type_data: *mut c_void,
    pub free_type_data: Option<Cb>,
    /// audio_render … audio_mix
    pub _c: [Option<Cb>; 7],
    pub icon_type: c_int,
}

/// `struct obs_source_audio`
#[repr(C)]
pub struct Audio {
    pub data: [*const u8; 8],
    pub frames: u32,
    pub speakers: c_int,
    pub format: c_int,
    pub samples_per_sec: u32,
    pub timestamp: u64,
}

/// `struct vec4`
#[cfg(target_os = "linux")]
#[repr(C, align(16))]
pub struct Vec4(pub [f32; 4]);

pub const OBS_SOURCE_TYPE_INPUT: c_int = 0;
pub const OBS_SOURCE_VIDEO: u32 = 1 << 0;
pub const OBS_SOURCE_AUDIO: u32 = 1 << 1;
pub const OBS_SOURCE_CUSTOM_DRAW: u32 = 1 << 3;
pub const OBS_ICON_TYPE_CAMERA: c_int = 9;
pub const OBS_COMBO_TYPE_LIST: c_int = 2;
pub const OBS_COMBO_FORMAT_STRING: c_int = 3;
pub const OBS_TEXT_DEFAULT: c_int = 0;
pub const OBS_TEXT_INFO: c_int = 3;
pub const OBS_EFFECT_DEFAULT: c_int = 0;
#[cfg(not(target_os = "linux"))]
pub const OBS_EFFECT_DEFAULT_RECT: c_int = 1;
pub const AUDIO_FORMAT_FLOAT: c_int = 4;
#[cfg(target_os = "linux")]
pub const GS_R8: c_int = 2;
#[cfg(target_os = "linux")]
pub const GS_RGBA: c_int = 3;
#[cfg(not(target_os = "macos"))]
pub const GS_BGRA: c_int = 5;
#[cfg(any(windows, test))]
pub const GS_BGRA_UNORM: c_int = 21;
#[cfg(target_os = "linux")]
pub const GS_R8G8: c_int = 18;
#[cfg(not(target_os = "linux"))]
pub const GS_DEVICE_OPENGL: c_int = 1;
#[cfg(any(windows, test))]
pub const GS_DEVICE_DIRECT3D_11: c_int = 2;
#[cfg(target_os = "macos")]
pub const GS_DEVICE_METAL: c_int = 3;
pub const LOG_WARNING: c_int = 200;
pub const LOG_INFO: c_int = 300;
/// The libobs API the FFI is written against, which `obs_module_ver` declares: libobs refuses a module whose major.minor
/// is newer than its own and loads older ones, so this is the oldest OBS the plugin loads in (macOS: OBS 33, the oldest
/// there; Windows: 32.0).
#[cfg(target_os = "linux")]
pub const LIBOBS_API_VER: u32 = 32 << 24 | 2 << 16 | 2;
#[cfg(target_os = "macos")]
pub const LIBOBS_API_VER: u32 = 33 << 24;
#[cfg(windows)]
pub const LIBOBS_API_VER: u32 = 32 << 24;

// macOS: no libobs to link; its symbols resolve in OBS at load (build.rs)
// Windows: from obs.dll, without its import library; the tests play libobs themselves (`fake`)
#[cfg_attr(target_os = "linux", link(name = "obs"))]
#[cfg_attr(windows, link(name = "obs", kind = "raw-dylib"))]
#[cfg(not(all(windows, test)))]
unsafe extern "C" {
    pub fn obs_register_source_s(info: *const SourceInfo, size: usize);
    // tests log and take the audio without libobs
    #[cfg_attr(test, allow(dead_code))]
    pub fn blog(level: c_int, format: *const c_char, ...);
    pub fn os_gettime_ns() -> u64;

    pub fn obs_data_get_string(d: *mut obs_data_t, name: *const c_char) -> *const c_char;
    pub fn obs_data_set_default_string(d: *mut obs_data_t, name: *const c_char, v: *const c_char);
    pub fn obs_properties_create() -> *mut obs_properties_t;
    pub fn obs_properties_add_list(
        p: *mut obs_properties_t,
        name: *const c_char,
        desc: *const c_char,
        ty: c_int,
        format: c_int,
    ) -> *mut obs_property_t;
    pub fn obs_property_list_add_string(
        p: *mut obs_property_t,
        name: *const c_char,
        v: *const c_char,
    ) -> usize;
    pub fn obs_properties_add_text(
        p: *mut obs_properties_t,
        name: *const c_char,
        desc: *const c_char,
        ty: c_int,
    ) -> *mut obs_property_t;
    pub fn obs_properties_add_button2(
        p: *mut obs_properties_t,
        name: *const c_char,
        text: *const c_char,
        cb: unsafe extern "C" fn(*mut obs_properties_t, *mut obs_property_t, *mut c_void) -> bool,
        data: *mut c_void,
    ) -> *mut obs_property_t;
    // tests log and take the audio without libobs
    #[cfg_attr(test, allow(dead_code))]
    pub fn obs_source_output_audio(s: *mut obs_source_t, a: *const Audio);

    pub fn obs_enter_graphics();
    pub fn obs_leave_graphics();
    pub fn obs_get_base_effect(e: c_int) -> *mut gs_effect_t;
    pub fn gs_effect_get_param_by_name(
        e: *const gs_effect_t,
        name: *const c_char,
    ) -> *mut gs_eparam_t;
    pub fn gs_effect_set_texture(p: *mut gs_eparam_t, t: *mut gs_texture_t);
    pub fn gs_effect_loop(e: *mut gs_effect_t, technique: *const c_char) -> bool;
    pub fn gs_draw_sprite(t: *mut gs_texture_t, flip: u32, w: u32, h: u32);
    pub fn gs_texture_destroy(t: *mut gs_texture_t);
}

#[cfg(all(windows, test))]
pub use crate::tests::win::fake::*;

// Linux only: the NV12 effect, the modifier lists, the DMA-BUF import and the sync objects (graphics.h has the last
// three only under `__linux__` and the BSDs: OBS on macOS lacks them)
#[cfg(target_os = "linux")]
#[link(name = "obs")]
unsafe extern "C" {
    pub fn bfree(p: *mut c_void);
    pub fn gs_effect_create(
        src: *const c_char,
        file: *const c_char,
        err: *mut *mut c_char,
    ) -> *mut gs_effect_t;
    pub fn gs_effect_destroy(e: *mut gs_effect_t);
    pub fn gs_effect_set_vec4(p: *mut gs_eparam_t, v: *const Vec4);
    pub fn gs_flush();
    pub fn gs_texture_create_from_dmabuf(
        w: u32,
        h: u32,
        drm_format: u32,
        color_format: c_int,
        n_planes: u32,
        fds: *const c_int,
        strides: *const u32,
        offsets: *const u32,
        modifiers: *const u64,
    ) -> *mut gs_texture_t;
    pub fn gs_query_dmabuf_modifiers_for_format(
        drm_format: u32,
        modifiers: *mut *mut u64,
        n: *mut usize,
    ) -> bool;
    pub fn gs_query_sync_capabilities() -> bool;
    pub fn gs_sync_create() -> *mut gs_sync_t;
    pub fn gs_sync_destroy(s: *mut gs_sync_t);
    pub fn gs_sync_export_syncobj_timeline_point(s: *mut gs_sync_t, fd: c_int, point: u64) -> bool;
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    pub fn gs_get_device_type() -> c_int;
    /// An IOSurfaceRef; the texture does not retain it.
    pub fn gs_texture_create_from_iosurface(iosurf: *mut c_void) -> *mut gs_texture_t;
}

#[cfg(all(windows, not(test)))]
#[link(name = "obs", kind = "raw-dylib")]
unsafe extern "C" {
    pub fn gs_get_device_type() -> c_int;
    /// The ID3D11Device (on GS_DEVICE_DIRECT3D_11), not a new reference.
    pub fn gs_get_device_obj() -> *mut c_void;
    /// A global (KMT) share handle.
    pub fn gs_texture_open_shared(handle: u32) -> *mut gs_texture_t;
    pub fn gs_texture_get_width(t: *const gs_texture_t) -> u32;
    pub fn gs_texture_get_height(t: *const gs_texture_t) -> u32;
    pub fn gs_texture_get_color_format(t: *const gs_texture_t) -> c_int;
}
