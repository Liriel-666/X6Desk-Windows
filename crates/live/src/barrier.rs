//! A frame's hand-over to another API's reader: the barrier that wgpu's own tracking can't express.
use ash::vk;
use std::iter;
use wgpu_hal::api::Vulkan as Vk;

const RANGE: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

/// A wgpu encoder that moves wgpu's view of `tex` to `RESOURCE` (from whatever it last did), then a raw one with the
/// barrier `lay[0]` → `lay[1]`, `fam[0]` → `fam[1]` on its image `img`: PLAN.md §2.1 rule 5.
pub(crate) fn barrier(
    device: &wgpu::Device,
    dev: &ash::Device,
    tex: &wgpu::Texture,
    img: vk::Image,
    lay: [vk::ImageLayout; 2],
    fam: [u32; 2],
) -> [wgpu::CommandBuffer; 2] {
    let mut t = device.create_command_encoder(&Default::default());
    t.transition_resources(
        iter::empty(),
        iter::once(wgpu::TextureTransition {
            texture: tex,
            selector: None,
            state: wgpu::TextureUses::RESOURCE,
        }),
    );
    let mut e = device.create_command_encoder(&Default::default());
    let b = vk::ImageMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
        .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
        .old_layout(lay[0])
        .new_layout(lay[1])
        .src_queue_family_index(fam[0])
        .dst_queue_family_index(fam[1])
        .image(img)
        .subresource_range(RANGE);
    unsafe {
        e.as_hal_mut::<Vk, _, _>(|e| {
            if let Some(e) = e {
                dev.cmd_pipeline_barrier(
                    e.raw_handle(),
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[b],
                );
            }
        })
    };
    [t.finish(), e.finish()]
}
