//! macOS helpers for the OBS transport tests: test service names, the send urefs and type of a name, the names that
//! hold a receive right or are dead (a whole-space leak count), plain ports and BGRA IOSurfaces as frame handles.
#![allow(dead_code)]

use live::obs::Port;
use mach2::{
    bootstrap::{bootstrap_look_up, bootstrap_port},
    kern_return::kern_return_t,
    mach_port::{mach_port_construct, mach_port_mod_refs},
    mach_types::ipc_space_t,
    port::{
        MACH_PORT_RIGHT_RECEIVE, MACH_PORT_RIGHT_SEND, MPO_INSERT_SEND_RIGHT, MPO_QLIMIT,
        mach_port_limits_t, mach_port_name_t, mach_port_options_t,
    },
    traps::mach_task_self,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString};
use objc2_io_surface::{
    IOSurfaceLockOptions, IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight,
    kIOSurfacePixelFormat, kIOSurfaceWidth,
};
use std::{ffi::CString, os::unix::ffi::OsStrExt, path::Path, path::PathBuf};

unsafe extern "C" {
    fn mach_port_get_refs(
        task: ipc_space_t,
        name: mach_port_name_t,
        right: u32,
        refs: *mut u32,
    ) -> kern_return_t;
    fn mach_port_type(task: ipc_space_t, name: mach_port_name_t, ptype: *mut u32) -> kern_return_t;
    fn mach_port_names(
        task: ipc_space_t,
        names: *mut *mut mach_port_name_t,
        names_count: *mut u32,
        types: *mut *mut u32,
        types_count: *mut u32,
    ) -> kern_return_t;
}
pub const KERN_INVALID_NAME: kern_return_t = 15;
pub const BOOTSTRAP_UNKNOWN_SERVICE: kern_return_t = 1102;
pub const TYPE_RECEIVE: u32 = 1 << 17;
pub const TYPE_DEAD_NAME: u32 = 1 << 20;
/// 'BGRA'
pub const BGRA: u32 = 0x4247_5241;

fn task() -> ipc_space_t {
    unsafe { mach_task_self() }
}

/// `io.github.anlumo.x5desk.test.<what>.<pid>`: never the user's name.
pub fn svc(what: &str) -> PathBuf {
    format!("io.github.anlumo.x5desk.test.{what}.{}", std::process::id()).into()
}

/// The send urefs of `n`.
pub fn refs(n: mach_port_name_t) -> u32 {
    let mut r = 0;
    let kr = unsafe { mach_port_get_refs(task(), n, MACH_PORT_RIGHT_SEND, &mut r) };
    assert_eq!(kr, 0, "mach_port_get_refs {n:#x}");
    r
}

/// The rights `n` names, or the error (`KERN_INVALID_NAME` once it is gone).
pub fn kind(n: mach_port_name_t) -> Result<u32, kern_return_t> {
    let mut t = 0;
    match unsafe { mach_port_type(task(), n, &mut t) } {
        0 => Ok(t),
        kr => Err(kr),
    }
}

/// How many names in this task hold a receive right or are dead names. Send-only names (thread ports, IOKit
/// connections) are left out: they come and go for other reasons.
pub fn held() -> usize {
    let (mut n, mut nc, mut t, mut tc) = (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
    let kr = unsafe { mach_port_names(task(), &mut n, &mut nc, &mut t, &mut tc) };
    assert_eq!(kr, 0, "mach_port_names");
    let types = unsafe { std::slice::from_raw_parts(t, tc as usize) };
    let c = types
        .iter()
        .filter(|&&t| t & (TYPE_RECEIVE | TYPE_DEAD_NAME) != 0)
        .count();
    unsafe {
        mach2::vm::mach_vm_deallocate(task(), n as u64, nc as u64 * 4);
        mach2::vm::mach_vm_deallocate(task(), t as u64, tc as u64 * 4);
    }
    c
}

/// `bootstrap_look_up` of `p`: the result and the port (its uref released).
pub fn look_up(p: &Path) -> (kern_return_t, mach_port_name_t) {
    let (n, mut s) = (CString::new(p.as_os_str().as_bytes()).unwrap(), 0);
    let kr = unsafe { bootstrap_look_up(bootstrap_port, n.as_ptr(), &mut s) };
    if kr == 0 {
        drop(unsafe { Port::from_raw(s) });
    }
    (kr, s)
}

/// A plain port (the sync stand-in): its send right in `port`; dropped, the receive right goes too.
pub struct Plain {
    pub port: Port,
    recv: mach_port_name_t,
}

impl Drop for Plain {
    fn drop(&mut self) {
        unsafe { mach_port_mod_refs(task(), self.recv, MACH_PORT_RIGHT_RECEIVE, -1) };
    }
}

pub fn plain() -> Plain {
    let mut o = mach_port_options_t {
        flags: MPO_QLIMIT | MPO_INSERT_SEND_RIGHT,
        mpl: mach_port_limits_t { mpl_qlimit: 8 },
        reserved: [0; 2],
    };
    let mut n = 0;
    assert_eq!(unsafe { mach_port_construct(task(), &mut o, 0, &mut n) }, 0);
    Plain {
        port: unsafe { Port::from_raw(n) },
        recv: n,
    }
}

/// A `w` × `h` IOSurface of `fourcc` (4 bytes per element) and its port (`IOSurfaceCreateMachPort`).
pub fn surface(w: u32, h: u32, fourcc: u32) -> (CFRetained<IOSurfaceRef>, Port) {
    let keys: [&CFString; 4] = unsafe {
        [
            kIOSurfaceWidth,
            kIOSurfaceHeight,
            kIOSurfaceBytesPerElement,
            kIOSurfacePixelFormat,
        ]
    };
    let vals = [w as i32, h as i32, 4, fourcc as i32].map(CFNumber::new_i32);
    let vals: Vec<&CFNumber> = vals.iter().map(|v| &**v).collect();
    let d = CFDictionary::<CFString, CFNumber>::from_slices(&keys, &vals);
    let s = unsafe { IOSurfaceRef::new(d.as_opaque()) }.expect("IOSurfaceCreate");
    let p = s.create_mach_port();
    assert_ne!(p, 0, "IOSurfaceCreateMachPort");
    (s, unsafe { Port::from_raw(p) })
}

/// `s`'s bytes (rows `bytes_per_row` apart) under a read-only lock.
pub fn read<T>(s: &IOSurfaceRef, f: impl FnOnce(&[u8]) -> T) -> T {
    let o = IOSurfaceLockOptions::ReadOnly;
    assert_eq!(
        unsafe { s.lock(o, std::ptr::null_mut()) },
        0,
        "IOSurfaceLock"
    );
    let n = s.bytes_per_row() * s.height();
    let r = f(unsafe { std::slice::from_raw_parts(s.base_address().as_ptr().cast(), n) });
    unsafe { s.unlock(o, std::ptr::null_mut()) };
    r
}

/// Writes `b` at the start of `s`'s bytes, under a lock.
pub fn write(s: &IOSurfaceRef, b: &[u8]) {
    let o = IOSurfaceLockOptions::empty();
    assert_eq!(
        unsafe { s.lock(o, std::ptr::null_mut()) },
        0,
        "IOSurfaceLock"
    );
    assert!(b.len() <= s.bytes_per_row() * s.height());
    unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), s.base_address().as_ptr().cast(), b.len()) };
    unsafe { s.unlock(o, std::ptr::null_mut()) };
}
