//! Direct3D 12 adapter discovery and device creation through wgpu.
//!
//! This module deliberately uses wgpu's public API: it does not reach into
//! wgpu-hal or assume that a particular vendor's driver exposes video codecs.
//! The caller can select the Vega 64 by adapter name; automatic selection
//! prefers a discrete adapter and then falls back to the integrated GPU.
use crate::{Error, Result};

/// One D3D12 adapter and its basic properties, suitable for a GPU picker.
#[derive(Clone, Debug)]
pub struct Adapter {
    pub index: usize, pub name: String, pub vendor: u32, pub device: u32,
    pub kind: wgpu::DeviceType, pub driver: String, pub driver_info: String,
}
impl Adapter {
    fn from(index: usize, adapter: &wgpu::Adapter) -> Self {
        let info = adapter.get_info();
        Self { index, name: info.name, vendor: info.vendor, device: info.device,
            kind: info.device_type, driver: info.driver, driver_info: info.driver_info }
    }
}

/// Creates a D3D12-only wgpu instance and lists adapters without opening devices.
pub fn adapters() -> Vec<Adapter> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backends = wgpu::Backends::DX12;
    let instance = wgpu::Instance::new(desc);
    pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12))
        .iter().enumerate().map(|(i, a)| Adapter::from(i, a)).collect()
}

/// Opens a D3D12 device. A preferred name can be a full or partial adapter name.
/// Without a name, discrete GPUs are preferred over integrated GPUs.
pub fn open(preferred: Option<&str>) -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backends = wgpu::Backends::DX12;
    let instance = wgpu::Instance::new(desc);
    let mut found = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12));
    if let Some(name) = preferred {
        let needle = name.to_lowercase();
        let matches: Vec<_> = found.iter().enumerate()
            .filter(|(_, a)| a.get_info().name.to_lowercase().contains(&needle))
            .map(|(i, _)| i).collect();
        let index = match matches.as_slice() {
            [index] => *index,
            [] => return Err(Error::Gpu(format!("no D3D12 adapter matches {name:?}"))),
            _ => return Err(Error::Gpu(format!("adapter name {name:?} is ambiguous; use a more specific name"))),
        };
        return device(instance, found.swap_remove(index));
    }
    found.sort_by_key(|a| match a.get_info().device_type {
        wgpu::DeviceType::DiscreteGpu => 0, wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::Other => 2, wgpu::DeviceType::VirtualGpu => 3, wgpu::DeviceType::Cpu => 4,
    });
    let mut failures = Vec::new();
    for adapter in found {
        let name = adapter.get_info().name;
        match device(instance.clone(), adapter) {
            Ok(opened) => return Ok(opened), Err(error) => failures.push(format!("{name}: {error}")),
        }
    }
    Err(Error::Gpu(if failures.is_empty() { "no D3D12 adapters found".into() } else { failures.join("; ") }))
}

fn device(instance: wgpu::Instance, adapter: wgpu::Adapter) -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let features = adapter.features();
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("x5desk"), required_features: features, required_limits: limits,
        experimental_features: unsafe { wgpu::ExperimentalFeatures::enabled() },
        memory_hints: wgpu::MemoryHints::Performance, ..Default::default()
    })).map_err(|error| Error::Gpu(error.to_string()))?;
    Ok((instance, adapter, device, queue))
}

#[cfg(test)] mod tests {
    #[test] fn adapter_kind_order_is_discrete_first() {
        use wgpu::DeviceType as D;
        let rank = |kind| match kind { D::DiscreteGpu => 0, D::IntegratedGpu => 1, D::Other => 2, D::VirtualGpu => 3, D::Cpu => 4 };
        assert!(rank(D::DiscreteGpu) < rank(D::IntegratedGpu));
        assert!(rank(D::IntegratedGpu) < rank(D::Cpu));
    }
}
