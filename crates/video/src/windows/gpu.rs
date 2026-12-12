//! Direct3D 12 GPU device shared by the Windows app, stitcher and wgpu compute pipeline.
//!
//! This deliberately does not claim to implement video decode/encode. Those APIs
//! remain unavailable on Windows until the Media Foundation backend is complete.
use crate::{Error, Result};

/// One D3D12 adapter, in the order shown by `--gpu list`.
#[derive(Clone, Debug)]
pub struct Adapter {
    pub index: usize,
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub kind: wgpu::DeviceType,
    pub driver: String,
    pub driver_info: String,
}
impl Adapter {
    fn from(index: usize, adapter: &wgpu::Adapter) -> Self {
        let i = adapter.get_info();
        Self { index, name: i.name, vendor: i.vendor, device: i.device,
            kind: i.device_type, driver: i.driver, driver_info: i.driver_info }
    }
}

/// The shared Windows graphics/compute device. Media Foundation surfaces will
/// be attached to this device in a later backend; no codec support is implied.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// Why adapters tried before this one failed.
    pub passed_over: Option<String>,
}

/// A D3D12-only wgpu instance.
pub(crate) fn instance() -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backends = wgpu::Backends::DX12;
    wgpu::Instance::new(desc)
}

/// Every available D3D12 adapter in wgpu's enumeration order.
pub fn adapters() -> Vec<Adapter> {
    let i = instance();
    pollster::block_on(i.enumerate_adapters(wgpu::Backends::DX12))
        .iter().enumerate().map(|(n, a)| Adapter::from(n, a)).collect()
}

fn rank(kind: wgpu::DeviceType) -> u8 {
    use wgpu::DeviceType::*;
    match kind {
        DiscreteGpu => 0,
        IntegratedGpu => 1,
        Other => 2,
        VirtualGpu => 3,
        Cpu => 4,
    }
}

fn open_device(instance: wgpu::Instance, adapter: wgpu::Adapter) -> Result<Gpu> {
    let info = adapter.get_info();
    let features = adapter.features();
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("x5desk"),
        required_features: features,
        required_limits: limits,
        experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
        memory_hints: wgpu::MemoryHints::Performance,
        ..Default::default()
    })).map_err(|e| Error::Gpu(format!("{}: {e}", info.name)))?;
    Ok(Gpu { instance, adapter, device, queue, passed_over: None })
}

impl Gpu {
    /// Open the default high-performance D3D12 adapter.
    pub fn new() -> Result<Gpu> {
        let (g, ()) = Self::first(|_, _| true, |_, _| Ok::<_, Error>(()))?;
        Ok(g)
    }

    /// Try adapters in order, preserving the app's cross-platform fallback API.
    /// A Settings preference is first but may fall back; an explicit `--gpu`
    /// selection is filtered by the caller and therefore remains strict.
    pub fn first<T, E: From<Error> + std::fmt::Display>(
        take: impl Fn(usize, &wgpu::AdapterInfo) -> bool,
        mut ok: impl FnMut(usize, &Gpu) -> std::result::Result<T, E>,
    ) -> std::result::Result<(Gpu, T), E> {
        let instance = instance();
        let mut adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12));
        let selected = if let Some(pick) = crate::PICK.get() {
            let names: Vec<_> = adapters.iter().map(|a| a.get_info().name).collect();
            match crate::pick(&names, pick) {
                Ok(index) => Some(index),
                Err(error) if !crate::PREFER.load(std::sync::atomic::Ordering::Relaxed) => {
                    return Err(Error::Gpu(format!("--gpu: {error}")).into());
                }
                Err(_) => None,
            }
        } else {
            None
        };
        if let Some(index) = selected {
            let selected = adapters.remove(index);
            adapters.insert(0, selected);
            if !crate::PREFER.load(std::sync::atomic::Ordering::Relaxed) {
                adapters.truncate(1);
            } else {
                adapters[1..].sort_by_key(|a| rank(a.get_info().device_type));
            }
        } else {
            adapters.sort_by_key(|a| rank(a.get_info().device_type));
        }
        let mut failures = Vec::new();
        for (index, adapter) in adapters.into_iter().enumerate() {
            let info = adapter.get_info();
            if !take(index, &info) { continue; }
            match open_device(instance.clone(), adapter) {
                Ok(mut gpu) => match ok(index, &gpu) {
                    Ok(value) => {
                        gpu.passed_over = (!failures.is_empty()).then(|| failures.join("; "));
                        return Ok((gpu, value));
                    }
                    Err(error) => failures.push(format!("{}: {error}", info.name)),
                },
                Err(error) => failures.push(format!("{}: {error}", info.name)),
            }
        }
        let message = if failures.is_empty() { "no usable D3D12 adapter found".into() } else { failures.join("; ") };
        Err(Error::Gpu(message).into())
    }

    /// No cached Windows video-engine allocations yet.
    pub fn trim(&self) {}
}
