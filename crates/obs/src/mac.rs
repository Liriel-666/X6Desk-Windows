//! The IOSurfaces of the frames (macOS): looked up from the port that came with a frame, checked, and handed to OBS's
//! texture import; and OpenGL's fences, which hold back a replaced frame's release. Hand-declared, so the plugin needs
//! no crate beyond libc and mach2.
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::{ffi::c_void, ptr::NonNull};

/// 'BGRA' (kCVPixelFormatType_32BGRA): what the app sends and OBS imports on both of its renderers.
pub const BGRA: u32 = 0x4247_5241;

/// An IOSurfaceRef we hold one reference of. Drop: CFRelease. IOSurface is a kernel object; its refs are thread-safe.
pub struct Surf(NonNull<c_void>);

unsafe impl Send for Surf {}

/// Surf values alive, in tests: each frame's references must go again.
#[cfg(test)]
pub static LIVE: AtomicUsize = AtomicUsize::new(0);

impl Surf {
    /// The surface `port` names (IOSurfaceLookupFromMachPort); the port right stays the caller's.
    pub fn lookup(port: u32) -> Option<Surf> {
        let s = NonNull::new(unsafe { IOSurfaceLookupFromMachPort(port) }).map(Surf);
        #[cfg(test)]
        LIVE.fetch_add(s.is_some() as usize, Relaxed);
        s
    }

    /// IOSurfaceGetID: the same in every process for one surface.
    pub fn id(&self) -> u32 {
        unsafe { IOSurfaceGetID(self.raw()) }
    }

    /// IOSurfaceGetPixelFormat
    pub fn format(&self) -> u32 {
        unsafe { IOSurfaceGetPixelFormat(self.raw()) }
    }

    /// (width, height)
    pub fn size(&self) -> (u32, u32) {
        let (w, h) = unsafe {
            (
                IOSurfaceGetWidth(self.raw()),
                IOSurfaceGetHeight(self.raw()),
            )
        };
        (
            w.try_into().unwrap_or(u32::MAX),
            h.try_into().unwrap_or(u32::MAX),
        )
    }

    pub fn raw(&self) -> *mut c_void {
        self.0.as_ptr()
    }
}

impl Clone for Surf {
    fn clone(&self) -> Surf {
        #[cfg(test)]
        LIVE.fetch_add(1, Relaxed);
        Surf(NonNull::new(unsafe { CFRetain(self.raw()) }).expect("CFRetain"))
    }
}

impl Drop for Surf {
    fn drop(&mut self) {
        #[cfg(test)]
        LIVE.fetch_sub(1, Relaxed);
        unsafe { CFRelease(self.raw()) }
    }
}

pub type GLsync = *const c_void;
pub const GL_SYNC_GPU_COMMANDS_COMPLETE: u32 = 0x9117;
pub const GL_TIMEOUT_EXPIRED: u32 = 0x911B;
pub const GL_WAIT_FAILED: u32 = 0x911D;

pub type FenceSync = unsafe extern "C" fn(u32, u32) -> GLsync;
pub type ClientWaitSync = unsafe extern "C" fn(GLsync, u32, u64) -> u32;
pub type DeleteSync = unsafe extern "C" fn(GLsync);

/// OpenGL's fences (core in the 3.2 core context OBS makes on macOS), from the OpenGL.framework OBS's OpenGL renderer
/// loaded: looked up, not linked, so the plugin links no OpenGL and a Metal OBS loads none. By that path, not by name
/// alone: OBS.app also carries Chromium's ANGLE, which exports the same names.
#[derive(Clone, Copy)]
pub struct Gl {
    pub fence: FenceSync,
    pub wait: ClientWaitSync,
    pub delete: DeleteSync,
}

impl Gl {
    /// None unless OpenGL.framework is loaded and has all three.
    pub fn load() -> Option<Gl> {
        let h = unsafe {
            libc::dlopen(
                c"/System/Library/Frameworks/OpenGL.framework/OpenGL".as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_NOLOAD,
            )
        };
        if h.is_null() {
            return None;
        }
        let f = |n: &std::ffi::CStr| NonNull::new(unsafe { libc::dlsym(h, n.as_ptr()) });
        let (a, b, c) = (
            f(c"glFenceSync")?,
            f(c"glClientWaitSync")?,
            f(c"glDeleteSync")?,
        );
        // the C signatures of these three
        unsafe {
            Some(Gl {
                fence: std::mem::transmute::<*mut c_void, FenceSync>(a.as_ptr()),
                wait: std::mem::transmute::<*mut c_void, ClientWaitSync>(b.as_ptr()),
                delete: std::mem::transmute::<*mut c_void, DeleteSync>(c.as_ptr()),
            })
        }
    }
}

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceLookupFromMachPort(port: u32) -> *mut c_void;
    fn IOSurfaceGetID(s: *mut c_void) -> u32;
    fn IOSurfaceGetPixelFormat(s: *mut c_void) -> u32;
    fn IOSurfaceGetWidth(s: *mut c_void) -> usize;
    fn IOSurfaceGetHeight(s: *mut c_void) -> usize;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRetain(cf: *mut c_void) -> *mut c_void;
    fn CFRelease(cf: *mut c_void);
}
