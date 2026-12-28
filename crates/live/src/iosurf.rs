//! macOS: the IOSurfaces the app renders the OBS plugin's frames into. A [`Ring`] holds `n` BGRA IOSurfaces, each as a
//! `Bgra8Unorm` wgpu texture (a Metal texture on the surface, as decode.rs's `plane()` but without CoreVideo) and with
//! its Mach port, sent with every frame of that slot.
//!
//! No fence crosses processes (an IOSurface carries none), so a frame goes out only once its GPU work is done:
//! [`Image::release`] commits a command buffer on wgpu's Metal queue, after the submits that wrote the slot, which
//! copies one texel of the surface into a small buffer. Metal's hazard tracking orders that read after those writes;
//! its completed handler wakes the output thread, and [`Done::ready`] polls its status (and its error).
use crate::obs::{self, Port};
use block2::RcBlock;
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString};
use objc2_io_surface::{
    IOSurfaceLockOptions, IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight,
    kIOSurfacePixelFormat, kIOSurfaceWidth,
};
use objc2_metal::{
    MTLBlitCommandEncoder, MTLBuffer, MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandEncoder,
    MTLCommandQueue, MTLDevice, MTLOrigin, MTLPixelFormat, MTLResourceOptions, MTLSize,
    MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureType, MTLTextureUsage,
};
use std::{ptr::NonNull, thread::Thread};
use video::Gpu;
use wgpu_hal::api::Metal as Mtl;

/// 'BGRA' (kCVPixelFormatType_32BGRA): what OBS imports on both of its renderers.
pub const BGRA: u32 = 0x4247_5241;

/// `n` BGRA IOSurfaces as `Bgra8Unorm` wgpu textures, for OBS clients.
pub struct Ring {
    pub imgs: Vec<Image>,
    next: usize,
}

pub struct Image {
    /// RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC | COPY_DST
    pub tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub surf: CFRetained<IOSurfaceRef>,
    /// the surface's send right (`IOSurfaceCreateMachPort`, made once): sent COPY_SEND with every frame
    pub port: Port,
    /// `IOSurfaceGetBytesPerRow`
    pub stride: u32,
    mtl: Retained<ProtocolObject<dyn MTLTexture>>,
    /// 4 bytes, shared: what the completion blit writes
    probe: Retained<ProtocolObject<dyn MTLBuffer>>,
}

// SAFETY: IOSurface is a kernel object and its ref is thread-safe; Metal textures and buffers may be used from any one
// thread at a time. Outs (which owns these) moves into the output thread.
unsafe impl Send for Image {}

/// Keeps the surface while wgpu holds the texture on it. IOSurfaceRef is thread-safe.
struct Keep(#[allow(dead_code)] CFRetained<IOSurfaceRef>);
unsafe impl Send for Keep {}
unsafe impl Sync for Keep {}

impl Ring {
    /// `n` surfaces: `w` × `h`, 4 bytes per element, pixel format 'BGRA', not global.
    pub fn new(g: &Gpu, w: u32, h: u32, n: usize) -> Result<Ring, String> {
        let imgs = (0..n)
            .map(|_| Image::new(g, w, h))
            .collect::<Result<_, _>>()?;
        Ok(Ring { imgs, next: 0 })
    }

    /// The next image, round robin, that is not `busy(i)` (held by a client, or its frame not yet sent); None when
    /// all are. As `dmabuf::Ring::next`.
    pub fn next(&mut self, busy: impl Fn(usize) -> bool) -> Option<usize> {
        let n = self.imgs.len();
        let i = (0..n).map(|k| (self.next + k) % n).find(|&i| !busy(i))?;
        self.next = i + 1;
        Some(i)
    }
}

impl Image {
    fn new(g: &Gpu, w: u32, h: u32) -> Result<Image, String> {
        let no = || format!("IOSurface: no {w} × {h} BGRA surface");
        let surf = surface(w, h).ok_or_else(no)?;
        let raw = autoreleasepool(|_| {
            let d = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    MTLPixelFormat::BGRA8Unorm,
                    w as usize,
                    h as usize,
                    false,
                )
            };
            let u = MTLTextureUsage::ShaderRead
                | MTLTextureUsage::ShaderWrite
                | MTLTextureUsage::RenderTarget;
            d.setUsage(u);
            d.setStorageMode(MTLStorageMode::Shared);
            g.mtl.newTextureWithDescriptor_iosurface_plane(&d, &surf, 0)
        });
        let raw = raw.ok_or("IOSurface: no Metal texture on it")?;
        let keep = Keep(surf.clone());
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let hal = unsafe {
            wgpu_hal::metal::Device::texture_from_raw(
                raw.clone(),
                wgpu::TextureFormat::Bgra8Unorm,
                MTLTextureType::Type2D,
                1,
                1,
                wgpu_hal::CopyExtent {
                    width: w,
                    height: h,
                    depth: 1,
                },
                Some(Box::new(move || drop(keep))),
            )
        };
        let tex = unsafe {
            g.device.create_texture_from_hal::<Mtl>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("OBS IOSurface"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::TextureUses::RESOURCE,
            )
        };
        let p = surf.create_mach_port();
        if p == 0 {
            return Err("IOSurface: no Mach port".into());
        }
        // SAFETY: IOSurfaceCreateMachPort gives a new send right, ours to release
        let port = unsafe { Port::from_raw(p) };
        let probe = g
            .mtl
            .newBufferWithLength_options(4, MTLResourceOptions::StorageModeShared)
            .ok_or("GPU: no buffer")?;
        Ok(Image {
            view: tex.create_view(&Default::default()),
            tex,
            stride: surf.bytes_per_row() as u32,
            surf,
            port,
            mtl: raw,
            probe,
        })
    }

    /// The surface's port, sent with every frame of this image.
    pub fn handle(&self) -> obs::Ref<'_> {
        self.port.as_ref()
    }

    /// The image's part of its frames: its row pitch.
    pub fn layout(&self) -> obs::Frame {
        obs::Frame {
            stride: [self.stride, 0, 0, 0],
            ..Default::default()
        }
    }

    /// Call after the last submit that writes `tex`, on the thread that made those submits. Commits a command buffer
    /// on wgpu's queue that copies one texel of the surface into `probe`, so Metal's hazard tracking orders it after
    /// those writes; its completed handler unparks `wake`.
    pub fn release(&self, g: &Gpu, wake: &Thread) -> Result<Done, String> {
        autoreleasepool(|_| {
            // no wgpu call while the guard is held
            let q = unsafe { g.queue.as_hal::<Mtl>() }.ok_or("GPU: not a Metal queue")?;
            // retains what it uses until it has run
            let cb = q.as_raw().commandBuffer().ok_or("GPU: no command buffer")?;
            let b = cb.blitCommandEncoder().ok_or("GPU: no blit encoder")?;
            unsafe {
                b.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                    &self.mtl,
                    0,
                    0,
                    MTLOrigin { x: 0, y: 0, z: 0 },
                    MTLSize {
                        width: 1,
                        height: 1,
                        depth: 1,
                    },
                    &self.probe,
                    0,
                    4,
                    4,
                )
            };
            b.endEncoding();
            let wake = wake.clone();
            // on Metal's completion thread; Metal copies the block
            let h =
                RcBlock::new(move |_: NonNull<ProtocolObject<dyn MTLCommandBuffer>>| wake.unpark());
            unsafe { cb.addCompletedHandler(RcBlock::as_ptr(&h)) };
            cb.commit();
            Ok(Done(cb))
        })
    }
}

/// A frame's completion: the command buffer of [`Image::release`].
pub struct Done(Retained<ProtocolObject<dyn MTLCommandBuffer>>);

// SAFETY: a committed command buffer's status and error may be read from any thread
unsafe impl Send for Done {}

impl Done {
    /// Ok(true): the frame is written; Ok(false): not yet; Err: the command buffer failed (its error's text).
    pub fn ready(&self) -> Result<bool, String> {
        match self.0.status() {
            MTLCommandBufferStatus::Completed => Ok(true),
            MTLCommandBufferStatus::Error => Err(autoreleasepool(|_| {
                let e = self.0.error();
                let e = e.map(|e| e.localizedDescription().to_string());
                format!(
                    "GPU: {}",
                    e.as_deref().unwrap_or("the command buffer failed")
                )
            })),
            _ => Ok(false),
        }
    }
}

/// A `w` × `h` BGRA IOSurface, 4 bytes per element; IOSurface picks the row pitch. Not global (no
/// `kIOSurfaceIsGlobal`; tests/obs_mac.rs's child checks it): other processes get it through its port only.
fn surface(w: u32, h: u32) -> Option<CFRetained<IOSurfaceRef>> {
    let keys: [&CFString; 4] = unsafe {
        [
            kIOSurfaceWidth,
            kIOSurfaceHeight,
            kIOSurfaceBytesPerElement,
            kIOSurfacePixelFormat,
        ]
    };
    let vals = [w as i32, h as i32, 4, BGRA as i32].map(CFNumber::new_i32);
    let vals: Vec<&CFNumber> = vals.iter().map(|v| &**v).collect();
    let d = CFDictionary::<CFString, CFNumber>::from_slices(&keys, &vals);
    unsafe { IOSurfaceRef::new(d.as_opaque()) }
}

/// The surface `port` names (`IOSurfaceLookupFromMachPort`; the right stays the caller's). Tests and the e2e sender.
pub fn lookup(port: libc::mach_port_t) -> Option<CFRetained<IOSurfaceRef>> {
    IOSurfaceRef::lookup_from_mach_port(port)
}

/// The surface's bytes (BGRA rows `stride` apart: the second argument) under a read-only lock. Tests. The lock waits
/// for another process's GPU writes (measured), not for this process's in-flight ones: read after [`Done::ready`].
pub fn read<T>(s: &IOSurfaceRef, f: impl FnOnce(&[u8], usize) -> T) -> T {
    let o = IOSurfaceLockOptions::ReadOnly;
    let r = unsafe { s.lock(o, std::ptr::null_mut()) };
    assert_eq!(r, 0, "IOSurfaceLock");
    let stride = s.bytes_per_row();
    let b = s.base_address().as_ptr().cast::<u8>();
    // SAFETY: locked, the surface's memory is `stride` × height bytes at its base address
    let v = f(
        unsafe { std::slice::from_raw_parts(b, stride * s.height()) },
        stride,
    );
    unsafe { s.unlock(o, std::ptr::null_mut()) };
    v
}

/// A copy of the surface's bytes as they are now, taken without the lock, which would wait for another process's GPU
/// writes (and `AvoidSync` refuses to lock while a GPU write is unsynced, even a finished one): what another GPU client
/// such as OBS's import gets. Tests that check when a frame is written. Rows `stride` apart: the second argument.
pub fn peek<T>(s: &IOSurfaceRef, f: impl FnOnce(&[u8], usize) -> T) -> T {
    let (stride, n) = (s.bytes_per_row(), s.bytes_per_row() * s.height());
    let b = s.base_address().as_ptr().cast::<u64>();
    // SAFETY: the surface's memory is `stride` × height bytes at its base address, 8-aligned (a page); the GPU may
    // still write it, hence volatile reads
    let v: Vec<u8> = (0..n / 8)
        .flat_map(|i| unsafe { b.add(i).read_volatile() }.to_ne_bytes())
        .collect();
    f(&v, stride)
}

#[cfg(test)]
mod tests;
