//! What the field holds on the GPU for its kinds. Needs a GPU: run with
//! `cargo test -p sapphire_render --lib -- --ignored`.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};

use super::*;
use crate::shaders::ProbeRead;

/// A bind group holds its textures. A zone without foliage clears the kinds and may never draw the field again, so
/// the groups of the last zone's atlases must go with its kinds.
#[test]
#[ignore = "needs a GPU"]
fn clearing_the_kinds_lets_their_atlases_go() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let device = gpu.device();
    let mut field = FoliageField::new(device, gpu.queue(), &Layouts::new(device, ProbeRead::Faces));
    let meshes = MeshPool::new(device, Arc::new(AtomicBool::new(false)));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: 48, height: 48, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let atlas = FieldImpostor { albedo: view.clone(), surface: view, size: 48, bytes: 0, skipped: 0 };
    field.lists = lists(&[true], vec![kind(1)]);
    field.lists.kinds[0].impostor = Some(atlas.clone());
    let layout =
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[] });
    let group =
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &layout, entries: &[] });

    field.gpu.atlases = vec![Some(group.clone())];
    field.set_atlases(&[Some(atlas)]).expect("the same kinds");
    assert!(field.gpu.atlases.is_empty(), "atlases given again let the last ones go");

    field.gpu.atlases = vec![Some(group)];
    field.set_kinds(&[], &meshes, &[]).expect("no kinds");
    assert!(field.gpu.atlases.is_empty(), "no kinds hold no atlas");
}
