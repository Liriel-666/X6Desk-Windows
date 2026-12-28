//! Windows: the frames' shared D3D11 textures, OBS's adapter, and D3D11's event queries, which hold back a replaced
//! frame's release. COM through the `windows` crate (MIT or Apache-2.0), whose calls find their DLLs at load, as ours
//! find obs.dll's (`raw-dylib`): no import library to build against.
use crate::{ffi::*, proto};
use std::{ffi::c_void, mem};
use windows::{
    Win32::{
        Foundation::{LUID, S_OK},
        Graphics::{
            Direct3D11::{
                D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, ID3D11Device,
                ID3D11DeviceContext, ID3D11Query,
            },
            Dxgi::{IDXGIAdapter, IDXGIDevice, IDXGIFactory4},
        },
    },
    core::Interface,
};

/// What a frame must be, and what holds back its release, in the log's words.
pub const KIND: &str = "a shared BGRA texture";
pub const FENCE: &str = "OBS's Direct3D query";

/// A frame's texture: its global (KMT) share handle, a number that holds nothing.
#[derive(Clone, Copy)]
pub struct Surf(u32);

impl Surf {
    /// The texture of frame `f`, which its message says is one of BGRA pixels; [`open`] sees whether it is.
    pub fn of(f: &proto::Frame, planes: &[Option<proto::Handle>; 4]) -> Option<Surf> {
        let h = planes[0].as_ref()?.raw();
        let ok = f.fourcc == crate::AR24 && f.planes == 1 && f.w > 0 && f.h > 0 && h != 0;
        ok.then_some(Surf(h))
    }

    /// The handle; the system may give its number to another texture later, which the frame's `off[2]` tells apart.
    pub fn id(&self) -> u64 {
        self.0 as u64
    }
}

/// OBS's texture on `s`, in its graphics context; null unless it opens there with `f`'s size as BGRA.
pub unsafe fn open(s: Surf, f: &proto::Frame) -> *mut gs_texture_t {
    unsafe {
        let t = gs_texture_open_shared(s.0);
        if !t.is_null()
            && ((gs_texture_get_width(t), gs_texture_get_height(t)) != (f.w, f.h)
                || !matches!(gs_texture_get_color_format(t), GS_BGRA | GS_BGRA_UNORM))
        {
            gs_texture_destroy(t);
            return std::ptr::null_mut();
        }
        t
    }
}

/// The GPU OBS draws on: its adapter's LUID (None: OBS doesn't run on Direct3D 11) and name.
#[derive(Default)]
pub struct Card {
    pub luid: Option<u64>,
    pub name: String,
}

fn luid(l: LUID) -> u64 {
    (l.HighPart as u32 as u64) << 32 | l.LowPart as u64
}

fn name(a: &IDXGIAdapter) -> windows::core::Result<(u64, String)> {
    // SAFETY: a COM call without arguments
    let d = unsafe { a.GetDesc() }?;
    let n = d.Description.iter().position(|&c| c == 0);
    let s = String::from_utf16_lossy(&d.Description[..n.unwrap_or(d.Description.len())]);
    Ok((luid(d.AdapterLuid), s.trim().into()))
}

/// OBS's D3D11 device, in its graphics context: borrowed from libobs.
unsafe fn device(raw: &*mut c_void) -> Option<&ID3D11Device> {
    // SAFETY: gs_get_device_obj's pointer (or null) is an ID3D11Device on GS_DEVICE_DIRECT3D_11, the only caller's case
    unsafe { ID3D11Device::from_raw_borrowed(raw) }
}

impl Card {
    /// OBS's, on device type `dev`, in its graphics context.
    pub unsafe fn obs(dev: i32) -> Card {
        if dev != GS_DEVICE_DIRECT3D_11 {
            return Card::default();
        }
        let raw = unsafe { gs_get_device_obj() };
        let get = |d: &ID3D11Device| unsafe { name(&d.cast::<IDXGIDevice>()?.GetAdapter()?) };
        let (id, name) = unsafe { device(&raw) }
            .and_then(|d| get(d).ok())
            // unknown: every frame is tried, and OBS says what it can't open
            .unwrap_or_else(|| (0, "an unknown GPU".into()));
        Card {
            luid: Some(id),
            name,
        }
    }

    /// Whether a frame on adapter `id` can't reach OBS.
    pub fn refuses(&self, id: u64) -> bool {
        self.luid.is_none_or(|l| l != 0 && l != id)
    }

    /// Why, for the source's properties and the log.
    pub fn why(&self, id: u64) -> String {
        if self.luid.is_none() {
            return "OBS doesn't draw with Direct3D 11, which this source needs: choose it in OBS's Settings > \
                    Advanced > Renderer"
                .into();
        }
        let find = || unsafe {
            let f: IDXGIFactory4 = windows::Win32::Graphics::Dxgi::CreateDXGIFactory1()?;
            let l = LUID {
                LowPart: id as u32,
                HighPart: (id >> 32) as i32,
            };
            name(&f.EnumAdapterByLuid::<IDXGIAdapter>(l)?)
        };
        let theirs = find().map_or("another GPU".into(), |n| n.1);
        format!(
            "OBS runs on {}, X5Desk on {theirs}: frames can't cross from one GPU to another. Give both the same one in \
             Windows' Settings > System > Display > Graphics, then restart them",
            self.name
        )
    }
}

/// D3D11's event queries on OBS's immediate context.
#[derive(Clone, Copy)]
pub struct Fences;

/// A query behind every command given before it, and the context it is read on (OBS makes a new one when it loses its
/// device).
pub struct Fence(ID3D11Query, ID3D11DeviceContext);

// SAFETY: used in OBS's graphics context only, which one thread at a time holds; COM references are thread-safe
unsafe impl Send for Fence {}

impl Fences {
    /// On Direct3D 11.
    pub fn load(dev: i32) -> Option<Fences> {
        (dev == GS_DEVICE_DIRECT3D_11).then_some(Fences)
    }

    /// A query behind every command so far, in OBS's graphics context.
    pub unsafe fn put(self) -> Option<Fence> {
        let raw = unsafe { gs_get_device_obj() };
        let desc = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_EVENT,
            MiscFlags: 0,
        };
        let mut q = None;
        // SAFETY: COM calls with valid arguments on a live device
        unsafe {
            let d = device(&raw)?;
            d.CreateQuery(&desc, Some(&mut q)).ok()?;
            let (q, c) = (q?, d.GetImmediateContext().ok()?);
            c.End(&q);
            Some(Fence(q, c))
        }
    }

    /// Whether the GPU passed `f`: None not yet, Some(false) if that can't be told (a lost device). Doesn't flush: OBS
    /// presents every frame.
    pub unsafe fn read(self, f: &Fence) -> Option<bool> {
        let (mut done, n) = (0i32, mem::size_of::<i32>() as u32);
        // the raw call: S_FALSE (not yet) is a success to `Result`
        // SAFETY: `done` is the BOOL an event query gives
        let hr = unsafe {
            (f.1.vtable().GetData)(
                f.1.as_raw(),
                f.0.as_raw(),
                (&raw mut done).cast(),
                n,
                D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
            )
        };
        match hr {
            S_OK => Some(true),
            h if h.is_ok() => None,
            _ => Some(false),
        }
    }

    pub unsafe fn delete(self, f: Fence) {
        drop(f)
    }
}
