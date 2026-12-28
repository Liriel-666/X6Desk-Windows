//! Windows: the Direct3D 11 textures the app renders the OBS plugin's frames into. A [`Ring`] holds `n` BGRA textures,
//! made by a D3D11 device of its own on the GPU that wgpu's Vulkan device runs on, shared, and imported into Vulkan
//! (VK_KHR_external_memory_win32) as `Bgra8Unorm` wgpu textures. OBS opens them by their global (KMT) share handles
//! ([`Kmt`]): numbers valid in every process, so nothing is duplicated into OBS's. `gs_texture_open_shared` takes
//! them, and OBS's own Vulkan game capture shares by them. An NT handle would have to be duplicated into each client's
//! process, with the rights that takes, and closed there.
//!
//! No fence crosses to OBS (libobs opens none), so a frame goes out only once its GPU work is done, as on macOS
//! (`iosurf.rs`): [`Image::release`] hands the image to the external queue family, then a timeline semaphore signals;
//! [`Done::ready`] reads its counter, and a thread of the ring's that waits for it wakes the output thread. Not
//! `Device::poll`: wgpu waits for a submission under a lock that every submit needs.
use crate::{barrier::barrier, obs};
use ash::{khr, vk};
use obs::Kmt;
use std::{
    iter,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread::{self, Thread},
};
use video::Gpu;
use wgpu_hal::api::Vulkan as Vk;
use windows::{
    Win32::{
        Foundation::{HANDLE, HMODULE, LUID},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
                D3D11_RESOURCE_MISC_SHARED, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
                ID3D11DeviceContext, ID3D11Texture2D,
            },
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4, IDXGIResource,
            },
        },
    },
    core::Interface,
};

const KMT: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::D3D11_TEXTURE_KMT;
const FORMAT: vk::Format = vk::Format::B8G8R8A8_UNORM;
/// A waiter gives a frame up after this long (ns): the output thread has by then (2 s).
const LATE: u64 = 3_000_000_000;

/// The images' numbers ([`obs::Frame`]'s `off[2]`): none twice in a process.
static SERIAL: AtomicU32 = AtomicU32::new(1);

/// `n` shared BGRA textures as `Bgra8Unorm` wgpu textures, for OBS clients.
pub struct Ring {
    pub imgs: Vec<Image>,
    next: usize,
}

pub struct Image {
    /// RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_SRC | COPY_DST
    pub tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    kmt: Kmt,
    luid: u64,
    serial: u32,
    img: vk::Image,
    gfx: u32,
    sem: Arc<Sem>,
    /// to the ring's waiter: the value to wait for, and whom to wake then
    tx: mpsc::Sender<(u64, Thread)>,
}

/// What the wgpu texture stands on, freed once wgpu is done with it. The memory imported from a KMT handle holds no
/// reference on the D3D11 texture, so that goes last.
struct Keep {
    dev: ash::Device,
    img: vk::Image,
    mem: vk::DeviceMemory,
    _d3d: ID3D11Texture2D,
}

// SAFETY: a D3D11 texture's reference count is thread-safe (its device isn't single-threaded); the rest are handles
unsafe impl Send for Keep {}
unsafe impl Sync for Keep {}

impl Drop for Keep {
    fn drop(&mut self) {
        // SAFETY: ours alone, and no longer used: wgpu calls back once the texture's last submission ran
        unsafe {
            self.dev.destroy_image(self.img, None);
            self.dev.free_memory(self.mem, None);
        }
    }
}

/// A ring's timeline semaphore: value `v` signals once its `v`-th release's GPU work is done.
struct Sem {
    s: vk::Semaphore,
    last: AtomicU64,
    dev: ash::Device,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

impl Drop for Sem {
    fn drop(&mut self) {
        // SAFETY: no operation on it is left: none staged, and the submitted ones ran
        unsafe {
            if let Some(q) = self.queue.as_hal::<Vk>() {
                while q.remove_signal_semaphore(self.s) {}
            }
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            self.dev.destroy_semaphore(self.s, None);
        }
    }
}

/// The LUID of the adapter `g` runs on, if the driver shares textures between it and Direct3D 11 as the ring needs it;
/// else why not.
pub fn check(g: &Gpu) -> Result<u64, String> {
    if !g.ext.contains(&khr::external_memory_win32::NAME) {
        return Err("this GPU's driver lacks VK_KHR_external_memory_win32".into());
    }
    let mut id = vk::PhysicalDeviceIDProperties::default();
    let mut p = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
    // SAFETY: `pd` is `inst`'s; the driver only fills the structs in
    unsafe { g.inst.get_physical_device_properties2(g.pd, &mut p) };
    if p.properties.api_version < vk::API_VERSION_1_2 {
        return Err("this GPU's driver is older than Vulkan 1.2".into());
    }
    if id.device_luid_valid == 0 {
        return Err("this GPU has no Direct3D adapter".into());
    }
    let mut ei = vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(KMT);
    let i = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(FORMAT)
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(USAGE)
        .push_next(&mut ei);
    let mut ep = vk::ExternalImageFormatProperties::default();
    let mut fp = vk::ImageFormatProperties2::default().push_next(&mut ep);
    // SAFETY: as above
    let r = unsafe {
        g.inst
            .get_physical_device_image_format_properties2(g.pd, &i, &mut fp)
    };
    let f = ep.external_memory_properties.external_memory_features;
    if r.is_err() || !f.contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE) {
        return Err("this GPU's driver doesn't share Direct3D 11 textures with Vulkan".into());
    }
    Ok(u64::from_ne_bytes(id.device_luid))
}

const USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw()
        | vk::ImageUsageFlags::SAMPLED.as_raw()
        | vk::ImageUsageFlags::TRANSFER_SRC.as_raw()
        | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
);

/// A D3D11 device on the adapter `luid` names, and its context.
fn device(luid: u64) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let id = LUID {
        LowPart: luid as u32,
        HighPart: (luid >> 32) as i32,
    };
    let (mut d, mut c) = (None, None);
    // SAFETY: COM calls with valid arguments; the out pointers live through them
    unsafe {
        let f: IDXGIFactory4 = CreateDXGIFactory1()?;
        let a: IDXGIAdapter = f.EnumAdapterByLuid(id)?;
        D3D11CreateDevice(
            &a,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut d),
            None,
            Some(&mut c),
        )?;
    }
    // both are set on success
    d.zip(c)
        .ok_or_else(|| windows::Win32::Foundation::E_POINTER.into())
}

impl Ring {
    /// `n` textures of `w` × `h` on `g`'s adapter.
    pub fn new(g: &Gpu, w: u32, h: u32, n: usize) -> Result<Ring, String> {
        let luid = check(g)?;
        let d3d = |e: windows::core::Error| format!("Direct3D 11: {e}");
        let (d, c) = device(luid).map_err(d3d)?;
        let mut ty = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut ty);
        // SAFETY: a semaphore of `g`'s device, destroyed by `Sem`
        let s = unsafe { g.dev.create_semaphore(&info, None) }.map_err(vkerr)?;
        let sem = Arc::new(Sem {
            s,
            last: AtomicU64::new(0),
            dev: g.dev.clone(),
            device: g.device.clone(),
            queue: g.queue.clone(),
        });
        let (tx, rx) = mpsc::channel::<(u64, Thread)>();
        let sm = sem.clone();
        // ends with the last sender: the ring
        thread::Builder::new()
            .name("obs frames".into())
            .spawn(move || {
                for (v, wake) in rx {
                    let (s, v) = ([sm.s], [v]);
                    let i = vk::SemaphoreWaitInfo::default().semaphores(&s).values(&v);
                    // SAFETY: `sm` keeps semaphore and device; a failure wakes too, and `ready` tells it
                    let _ = unsafe { sm.dev.wait_semaphores(&i, LATE) };
                    wake.unpark();
                }
            })
            .map_err(|e| e.to_string())?;
        let mut imgs = vec![];
        for _ in 0..n {
            let t = shared(&d, w, h).map_err(d3d)?;
            imgs.push(Image::new(g, w, h, luid, t, sem.clone(), tx.clone())?);
        }
        // the textures' creation reaches the GPU before another device opens them.
        // SAFETY: the context is this thread's alone
        unsafe { c.Flush() };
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

fn vkerr(e: vk::Result) -> String {
    format!("GPU: {e}")
}

/// A shared BGRA texture and its global share handle.
fn shared(d: &ID3D11Device, w: u32, h: u32) -> windows::core::Result<(ID3D11Texture2D, Kmt)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
        CPUAccessFlags: 0,
        // no keyed mutex: libobs opens the texture without one, and a frame is sent once written
        MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
    };
    let mut t = None;
    // SAFETY: COM calls with valid arguments; `t` lives through the first
    unsafe {
        d.CreateTexture2D(&desc, None, Some(&mut t))?;
        let t: ID3D11Texture2D = t.ok_or(windows::Win32::Foundation::E_POINTER)?;
        // a global handle's value fits 32 bits; it isn't closed
        let k = t.cast::<IDXGIResource>()?.GetSharedHandle()?;
        Ok((t, Kmt::from_raw(k.0 as usize as u32)))
    }
}

impl Image {
    fn new(
        g: &Gpu,
        w: u32,
        h: u32,
        luid: u64,
        (d3d, kmt): (ID3D11Texture2D, Kmt),
        sem: Arc<Sem>,
        tx: mpsc::Sender<(u64, Thread)>,
    ) -> Result<Image, String> {
        let (img, mem) = import(g, w, h, kmt).map_err(vkerr)?;
        let keep = Keep {
            dev: g.dev.clone(),
            img,
            mem,
            _d3d: d3d,
        };
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        use wgpu::{TextureUsages as W, TextureUses as H};
        // SAFETY: the image is `g`'s, made with these properties, and lives until the callback
        let hal = unsafe { g.device.as_hal::<Vk>() }
            .map(|d| unsafe {
                d.texture_from_raw(
                    img,
                    &wgpu_hal::TextureDescriptor {
                        label: Some("OBS texture"),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Bgra8Unorm,
                        usage: H::COLOR_TARGET | H::RESOURCE | H::COPY_SRC | H::COPY_DST,
                        memory_flags: wgpu_hal::MemoryFlags::empty(),
                        view_formats: vec![],
                    },
                    Some(Box::new(move || drop(keep))),
                    wgpu_hal::vulkan::TextureMemory::External,
                )
            })
            .ok_or("GPU: not a Vulkan device")?;
        // SAFETY: as above
        let tex = unsafe {
            g.device.create_texture_from_hal::<Vk>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("OBS texture"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Bgra8Unorm,
                    usage: W::RENDER_ATTACHMENT | W::TEXTURE_BINDING | W::COPY_SRC | W::COPY_DST,
                    view_formats: &[],
                },
                H::RESOURCE,
            )
        };
        Ok(Image {
            view: tex.create_view(&Default::default()),
            tex,
            kmt,
            luid,
            serial: SERIAL.fetch_add(1, Relaxed),
            img,
            gfx: g.gfx,
            sem,
            tx,
        })
    }

    /// The share handle, sent with every frame of this image.
    pub fn handle(&self) -> obs::Ref<'_> {
        self.kmt.as_ref()
    }

    /// The share handle's number.
    pub fn handle_raw(&self) -> u32 {
        self.kmt.raw()
    }

    /// The image's part of its frames: its adapter and number.
    pub fn layout(&self) -> obs::Frame {
        obs::Frame {
            off: [self.luid as u32, (self.luid >> 32) as u32, self.serial, 0],
            ..Default::default()
        }
    }

    /// Call before the first submit that writes `tex`, once no client holds it: takes the image back from the external
    /// queue family, its content discarded.
    pub fn acquire(&self, g: &Gpu) {
        use vk::ImageLayout as L;
        let lay = [L::UNDEFINED, L::SHADER_READ_ONLY_OPTIMAL];
        let fam = [vk::QUEUE_FAMILY_IGNORED; 2];
        g.queue
            .submit(barrier(&g.device, &g.dev, &self.tex, self.img, lay, fam));
    }

    /// Call after the last submit that writes `tex`: hands the image over; `wake` is unparked once the GPU is done.
    pub fn release(&self, g: &Gpu, wake: &Thread) -> Result<Done, String> {
        use vk::ImageLayout as L;
        let lay = [L::SHADER_READ_ONLY_OPTIMAL, L::GENERAL];
        let fam = [self.gfx, vk::QUEUE_FAMILY_EXTERNAL];
        g.queue
            .submit(barrier(&g.device, &g.dev, &self.tex, self.img, lay, fam));
        let v = self.sem.last.fetch_add(1, Relaxed) + 1;
        // staged only now: whichever submit takes it, ours below or another thread's, follows the barrier
        // (`dmabuf::Image::release`)
        unsafe { g.queue.as_hal::<Vk>() }
            .ok_or("GPU: not a Vulkan queue")?
            .add_signal_semaphore(self.sem.s, Some(v));
        g.queue.submit(iter::empty());
        // without its waiter (it can't have ended) the output thread's next pass sees it
        let _ = self.tx.send((v, wake.clone()));
        Ok(Done(self.sem.clone(), v))
    }
}

/// A Vulkan image on the D3D11 texture `kmt` names.
fn import(g: &Gpu, w: u32, h: u32, kmt: Kmt) -> Result<(vk::Image, vk::DeviceMemory), vk::Result> {
    let mut em = vk::ExternalMemoryImageCreateInfo::default().handle_types(KMT);
    let info = vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(FORMAT)
        .extent(vk::Extent3D {
            width: w,
            height: h,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(USAGE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .push_next(&mut em);
    // SAFETY: `check` found the format importable; what is made is destroyed on each error
    unsafe {
        let img = g.dev.create_image(&info, None)?;
        let req = g.dev.get_image_memory_requirements(img);
        let mut de = vk::MemoryDedicatedAllocateInfo::default().image(img);
        // no `push_next` for this one in ash 0.38
        let mut im = vk::ImportMemoryWin32HandleInfoKHR::default()
            .handle_type(KMT)
            .handle(kmt.raw() as usize as isize);
        im.p_next = (&raw mut de).cast();
        let mut r = Err(vk::Result::ERROR_FEATURE_NOT_PRESENT);
        // the types the image may be in, device-local first; the driver may refuse one for the import
        let m = &g.mem;
        let local = |i: &u32| {
            let f = m.memory_types[*i as usize].property_flags;
            !f.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
        };
        let mut ty: Vec<u32> = (0..m.memory_type_count)
            .filter(|i| req.memory_type_bits >> i & 1 == 1)
            .collect();
        ty.sort_by_key(local);
        for t in ty {
            let a = vk::MemoryAllocateInfo::default()
                .allocation_size(req.size)
                .memory_type_index(t)
                .push_next(&mut im);
            r = g.dev.allocate_memory(&a, None);
            if r.is_ok() {
                break;
            }
        }
        let mem = r.inspect_err(|_| g.dev.destroy_image(img, None))?;
        if let Err(e) = g.dev.bind_image_memory(img, mem, 0) {
            g.dev.destroy_image(img, None);
            g.dev.free_memory(mem, None);
            return Err(e);
        }
        Ok((img, mem))
    }
}

/// A frame's completion: the value its ring's semaphore reaches.
pub struct Done(Arc<Sem>, u64);

impl Done {
    /// Ok(true): the frame is written; Ok(false): not yet; Err: the device is lost.
    pub fn ready(&self) -> Result<bool, String> {
        // SAFETY: `Sem` keeps the semaphore and its device
        unsafe { self.0.dev.get_semaphore_counter_value(self.0.s) }
            .map(|v| v >= self.1)
            .map_err(vkerr)
    }
}

/// A D3D11 device of its own on `g`'s adapter that opens a frame's texture by its share handle and reads it, as
/// another process's would. Tests.
pub struct Reader(ID3D11Device, ID3D11DeviceContext);

impl Reader {
    pub fn new(g: &Gpu) -> Result<Reader, String> {
        let (d, c) = device(check(g)?).map_err(|e| e.to_string())?;
        Ok(Reader(d, c))
    }

    /// The BGRA rows, without padding, of the texture that `kmt` names, and its width.
    pub fn read(&self, kmt: u32) -> Result<(Vec<u8>, u32), String> {
        self.get(kmt).map_err(|e| e.to_string())
    }

    fn get(&self, kmt: u32) -> windows::core::Result<(Vec<u8>, u32)> {
        let Reader(d, c) = self;
        let (mut t, mut s) = (None::<ID3D11Texture2D>, None);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        let none = windows::Win32::Foundation::E_POINTER;
        // SAFETY: COM calls with valid arguments; the mapped rows are read before the unmap
        unsafe {
            d.OpenSharedResource(HANDLE(kmt as usize as _), &mut t)?;
            let t = t.ok_or(none)?;
            t.GetDesc(&mut desc);
            let st = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            };
            d.CreateTexture2D(&st, None, Some(&mut s))?;
            let s: ID3D11Texture2D = s.ok_or(none)?;
            c.CopyResource(&s, &t);
            c.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let row = |y: u32| {
                let p = m.pData.cast::<u8>().add(y as usize * m.RowPitch as usize);
                std::slice::from_raw_parts(p, desc.Width as usize * 4)
            };
            let b = (0..desc.Height).flat_map(row).copied().collect();
            c.Unmap(&s, 0);
            Ok((b, desc.Width))
        }
    }
}

#[cfg(test)]
mod tests;
