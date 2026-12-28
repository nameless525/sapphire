//! Skinning tests that read GPU buffers and depth back. They need a GPU: run them with
//! `cargo test -p sapphire_render --tests -- --ignored`.

use glam::{Affine3A, Mat4, Quat, Vec3};
use sapphire_assets::material::{AnimeCharacterMaterial, Material, Outline, Rim};
use sapphire_assets::mesh::{
    Influences, MaterialSlot, Mesh, MorphDelta, MorphTarget, PositionFormat, Skin, SkinBind, Submesh,
    VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags, VertexInfluence, VertexShading, quantize_weights,
};
use sapphire_assets::texture::Swizzle;
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

use super::reference;
use crate::graph::{FrameGraph, GraphExecutor, TextureId};
use crate::{
    CameraData, CharacterBody, CharacterFace, CharacterInstance, CharacterLighting, CullingMode,
    FramePacketRing, InstanceId, MaterialDrive, MeshHandle, MeshInstance, Msaa, RenderSettings, Renderer,
    SkinningStats, ViewData,
};

/// `material` embedded in a mesh's material slot, as the glTF importer embeds one.
fn slot(material: &AnimeCharacterMaterial) -> MaterialSlot {
    let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    MaterialSlot::embedded(
        "material",
        Material::from_document(material, &swizzles).expect("a valid material"),
    )
}

/// Cooks `mesh` and uploads it the way the runtime loads one, with the materials it embeds.
fn upload(renderer: &mut Renderer, mesh: &Mesh) -> MeshHandle {
    let bytes = mesh.to_cooked().expect("cook");
    let mesh = Mesh::read(&bytes).expect("valid");
    let materials = renderer.upload_embedded_materials(mesh).expect("materials");
    renderer.upload_mesh(mesh, &materials).expect("upload")
}

/// A deterministic generator (PCG-style LCG), so failures reproduce.
struct Rng(u64);

impl Rng {
    /// Uniform in [0, 1).
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.next()
    }

    fn index(&mut self, len: usize) -> usize {
        ((self.next() * len as f32) as usize).min(len - 1)
    }

    fn direction(&mut self) -> Vec3 {
        loop {
            let v = Vec3::new(self.range(-1.0, 1.0), self.range(-1.0, 1.0), self.range(-1.0, 1.0));
            if (0.01..=1.0).contains(&v.length_squared()) {
                return v.normalize();
            }
        }
    }

    /// A rotation, a uniform scale in [0.5, 2] and a translation within a meter.
    fn affine(&mut self) -> Affine3A {
        let rotation = Quat::from_axis_angle(self.direction(), self.range(0.0, std::f32::consts::TAU));
        let translation = Vec3::new(self.range(-1.0, 1.0), self.range(-1.0, 1.0), self.range(-1.0, 1.0));
        Affine3A::from_scale_rotation_translation(Vec3::splat(self.range(0.5, 2.0)), rotation, translation)
    }
}

/// A mesh of `vertices` random vertices (as one triangle list, which the skinning pass doesn't
/// care about), skinned to a palette of `palette` entries with one to four random influences each,
/// and with three sparse morph targets.
fn random_mesh(rng: &mut Rng, vertices: usize, palette: usize, format: PositionFormat) -> Mesh {
    let vertex_data: Vec<Vertex> = (0..vertices)
        .map(|_| {
            let normal = rng.direction();
            Vertex {
                position: [rng.range(-1.0, 1.0), rng.range(0.0, 2.0), rng.range(-0.5, 0.5)],
                normal: normal.to_array(),
                outline_normal: (normal + 0.3 * rng.direction()).normalize().to_array(),
                uv: [rng.next(), rng.next()],
                color: VERTEX_COLOR_NEUTRAL,
                flags: VertexFlags::NONE,
            }
        })
        .collect();
    let indices: Vec<u32> = (0..(vertices as u32 / 3) * 3).collect();
    let submeshes = vec![Submesh { first_index: 0, index_count: indices.len() as u32, material: 0 }];
    let slots = vec![slot(&AnimeCharacterMaterial::default())];
    let mut mesh = Mesh::from_vertices(&vertex_data, indices, submeshes, slots, format);
    let influences: Vec<VertexInfluence> = (0..vertices)
        .map(|_| {
            let count = 1 + rng.index(4);
            let mut binds = [0u16; 4];
            let mut weights = [0.0f32; 4];
            for slot in 0..count {
                binds[slot] = rng.index(palette) as u16;
                weights[slot] = rng.range(0.05, 1.0);
            }
            VertexInfluence { binds, weights: quantize_weights(weights) }
        })
        .collect();
    mesh.skin = Some(Skin {
        skeleton: None,
        joint_count: 1,
        binds: (0..palette)
            .map(|_| SkinBind { joint: 0, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
            .collect(),
        influences: Influences::pack(&influences, palette),
    });
    for target in 0..3 {
        let first_delta = mesh.morph_deltas.len() as u32;
        // About a third of the vertices, in increasing order.
        for vertex in 0..vertices as u32 {
            if rng.next() >= 0.35 {
                continue;
            }
            let position = (rng.direction() * rng.range(0.0, 0.2)).to_array();
            mesh.morph_deltas.push(MorphDelta::new(vertex, position, (rng.direction() * 0.3).to_array()));
        }
        let delta_count = mesh.morph_deltas.len() as u32 - first_delta;
        mesh.morph_targets.push(MorphTarget {
            name: format!("target {target}"),
            default_weight: 0.0,
            first_delta,
            delta_count,
        });
    }
    mesh
}

fn gpu() -> GpuContext {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device")
}

#[test]
#[ignore = "needs a GPU"]
fn moved_sources_release_the_old_skinning_binding_before_another_pose() {
    let gpu = gpu();
    let device = gpu.device();
    let mut skinning = super::Skinning::new(device);
    let layout =
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[] });
    skinning.bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &[],
    }));
    skinning.sources_moved();
    assert!(skinning.bind_group.is_none(), "a dormant instance must not retain moved source buffers");
}

fn target(gpu: &GpuContext, (width, height): (u32, u32)) -> wgpu::Texture {
    gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    })
}

fn readback(gpu: &GpuContext, size: u64) -> wgpu::Buffer {
    gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn read_words(gpu: &GpuContext, buffer: &wgpu::Buffer) -> Vec<u32> {
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
    gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let words = bytemuck::cast_slice(&buffer.get_mapped_range(..).expect("mapped")).to_vec();
    buffer.unmap();
    words
}

/// The settings of the tests that read back every pose's outputs: no view culls, so every
/// instance is drawn and skinning poses each, wherever its random pose takes it (M5 D3).
fn every_pose() -> RenderSettings {
    RenderSettings { view_culling: CullingMode::Off, ..RenderSettings::default() }
}

fn camera(aspect: f32) -> CameraData {
    CameraData::look_at(Vec3::new(0.0, 1.0, 6.0), Vec3::new(0.0, 1.0, 0.0), Vec3::Y, 0.8, aspect, 0.05)
}

#[test]
#[ignore = "needs a GPU"]
fn gpu_skinning_matches_the_cpu_reference() {
    let gpu = gpu();
    let mut rng = Rng(11);
    // u8 influences with quantized positions, u16 influences (a palette over 256) with f32 ones.
    let meshes = [
        random_mesh(&mut rng, 3000, 40, PositionFormat::Unorm16),
        random_mesh(&mut rng, 1500, 300, PositionFormat::Float32),
    ];
    let mut renderer =
        Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, every_pose()).expect("renderer");
    let handles: Vec<_> = meshes.iter().map(|mesh| upload(&mut renderer, mesh)).collect();
    let texture = target(&gpu, (64, 64));
    let view = texture.create_view(&Default::default());
    let mut packets = FramePacketRing::new();
    let mut executor = GraphExecutor::new();

    // Three poses per mesh, the last with every weight zero: morphs off, skin on.
    for round in 0..3 {
        let poses: Vec<(Vec<Affine3A>, Vec<f32>)> = meshes
            .iter()
            .map(|mesh| {
                let palette =
                    (0..mesh.skin.as_ref().expect("skinned").binds.len()).map(|_| rng.affine()).collect();
                let weights =
                    if round == 2 { vec![0.0; 3] } else { vec![rng.range(-0.5, 1.5), 0.0, rng.next()] };
                (palette, weights)
            })
            .collect();
        let packet = packets.begin();
        packet.views.push(ViewData::new(camera(1.0)));
        for (index, (handle, (palette, weights))) in handles.iter().zip(&poses).enumerate() {
            let id = InstanceId(index as u64);
            if round == 0 {
                packet.instances.changed.push(MeshInstance { id, mesh: *handle, transform: Mat4::IDENTITY });
            }
            packet.push_skinned(id, palette.iter().copied(), weights.iter().copied());
        }
        renderer.prepare(&gpu, packets.current());
        let stats = renderer.stats().skinning;
        assert_eq!((stats.instances, stats.skinned, stats.vertices, stats.ignored_poses), (2, 2, 4500, 0));
        assert_eq!(stats.palette_bytes, 48 * 340);

        let outputs = renderer.skinning().outputs().buffer().clone();
        let copy = readback(&gpu, outputs.size());
        let scope = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        let mut graph = FrameGraph::new();
        let target_id = graph.import_texture("target", &view);
        renderer.record(&mut graph, target_id);
        let (outputs, copy_ref) = (&outputs, &copy);
        graph.add_pass("read outputs").side_effect().record(move |ctx| {
            ctx.encoder.copy_buffer_to_buffer(outputs, 0, copy_ref, 0, outputs.size());
        });
        executor.execute(&gpu, graph).expect("a valid graph");
        assert!(pollster::block_on(scope.pop()).is_none());
        let words = read_words(&gpu, &copy);

        for (slot, (mesh, (palette, weights))) in meshes.iter().zip(&poses).enumerate() {
            let expected = reference::deform(mesh, palette, weights);
            let found = renderer.skinning().outputs().get(slot as u32).expect("deformed");
            let (positions, shading) = ((found.positions / 4) as usize, (found.shading / 4) as usize);
            let (mut worst_position, mut worst_normal) = (0.0f32, 1.0f32);
            for (v, vertex) in expected.iter().enumerate() {
                let p = Vec3::from_array(std::array::from_fn(|axis| {
                    f32::from_bits(words[positions + 3 * v + axis])
                }));
                let error = (p - Vec3::from(vertex.position)).abs().max_element();
                worst_position = worst_position.max(error / (1.0 + Vec3::from(vertex.position).length()));
                let shading_words = [words[shading + 2 * v], words[shading + 2 * v + 1]];
                let gpu_shading = VertexShading::from_bytes(bytemuck::cast(shading_words));
                for (gpu_normal, cpu_normal) in [
                    (gpu_shading.normal(), vertex.normal),
                    (gpu_shading.outline_normal(), vertex.outline_normal),
                ] {
                    worst_normal = worst_normal.min(Vec3::from(gpu_normal).dot(Vec3::from(cpu_normal)));
                }
            }
            eprintln!(
                "round {round}, mesh {slot}: worst position error {worst_position:.2e} (relative), worst normal {:.4}°",
                worst_normal.min(1.0).acos().to_degrees()
            );
            assert!(worst_position < 2e-6, "positions within float rounding: {worst_position}");
            // The GPU rounds octahedral encodings to the nearest snorm16 and the CPU to the closest
            // of four, a step apart (about 0.003°); and blending unrelated random rotations makes
            // some vertices' matrices nearly singular, which magnifies rounding in the normal's
            // direction. 0.06° at worst on an M5.
            assert!(worst_normal > 0.99999, "normals within 0.26°: {worst_normal}");
        }
    }
}

/// Skins and morphs `mesh` once with `palette` and `weights`, and returns its output vertices'
/// shading as the passes after decode it.
fn deformed_shading(mesh: &Mesh, palette: Vec<Affine3A>, weights: Vec<f32>) -> Vec<VertexShading> {
    let gpu = gpu();
    let mut renderer =
        Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, every_pose()).expect("renderer");
    let handle = upload(&mut renderer, mesh);
    let texture = target(&gpu, (64, 64));
    let view = texture.create_view(&Default::default());
    let mut packets = FramePacketRing::new();
    let packet = packets.begin();
    packet.views.push(ViewData::new(camera(1.0)));
    packet.instances.changed.push(MeshInstance {
        id: InstanceId(1),
        mesh: handle,
        transform: Mat4::IDENTITY,
    });
    packet.push_skinned(InstanceId(1), palette, weights);
    renderer.prepare(&gpu, packets.current());
    let outputs = renderer.skinning().outputs().buffer().clone();
    let copy = readback(&gpu, outputs.size());
    let mut graph = FrameGraph::new();
    let target_id = graph.import_texture("target", &view);
    renderer.record(&mut graph, target_id);
    let (outputs_ref, copy_ref) = (&outputs, &copy);
    graph.add_pass("read outputs").side_effect().record(move |ctx| {
        ctx.encoder.copy_buffer_to_buffer(outputs_ref, 0, copy_ref, 0, outputs_ref.size());
    });
    GraphExecutor::new().execute(&gpu, graph).expect("a valid graph");
    let words = read_words(&gpu, &copy);
    let shading = (renderer.skinning().outputs().get(0).expect("deformed").shading / 4) as usize;
    (0..mesh.streams.len())
        .map(|v| {
            VertexShading::from_bytes(bytemuck::cast([words[shading + 2 * v], words[shading + 2 * v + 1]]))
        })
        .collect()
}

#[test]
#[ignore = "needs a GPU"]
fn outline_normals_stay_shared_by_split_vertices_and_turn_with_morphs() {
    // Groups of three split vertices, as at a hard-edged corner: one position, one set of
    // influences, one welded outline normal, three shading normals. Linear blend skinning of
    // random palettes is no rotation, yet each group keeps one outline normal (M1 C4): the pass
    // transforms the outline normal itself, not the deformed normals' frames.
    let mut rng = Rng(23);
    let mut vertices = Vec::new();
    let mut influences = Vec::new();
    for _ in 0..400 {
        let position = [rng.range(-1.0, 1.0), rng.range(0.0, 2.0), rng.range(-0.5, 0.5)];
        let outline = rng.direction();
        let count = 1 + rng.index(4);
        let mut binds = [0u16; 4];
        let mut weights = [0.0f32; 4];
        for slot in 0..count {
            binds[slot] = rng.index(8) as u16;
            weights[slot] = rng.range(0.05, 1.0);
        }
        for _ in 0..3 {
            vertices.push(Vertex {
                position,
                normal: (outline + 0.8 * rng.direction()).normalize().to_array(),
                outline_normal: outline.to_array(),
                uv: [0.0; 2],
                color: VERTEX_COLOR_NEUTRAL,
                flags: VertexFlags::NONE,
            });
            influences.push(VertexInfluence { binds, weights: quantize_weights(weights) });
        }
    }
    let indices: Vec<u32> = (0..vertices.len() as u32).collect();
    let submeshes = vec![Submesh { first_index: 0, index_count: indices.len() as u32, material: 0 }];
    let mut mesh = Mesh::from_vertices(
        &vertices,
        indices,
        submeshes,
        vec![slot(&AnimeCharacterMaterial::default())],
        PositionFormat::Unorm16,
    );
    mesh.skin = Some(Skin {
        skeleton: None,
        joint_count: 1,
        binds: (0..8)
            .map(|_| SkinBind { joint: 0, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() })
            .collect(),
        influences: Influences::pack(&influences, 8),
    });
    let palette = (0..8).map(|_| rng.affine()).collect();
    let shading = deformed_shading(&mesh, palette, Vec::new());
    let mut worst = 0.0f32;
    for group in shading.as_chunks::<3>().0 {
        let first = Vec3::from(group[0].outline_normal());
        for other in &group[1..] {
            worst = worst.max(first.angle_between(Vec3::from(other.outline_normal())).to_degrees());
        }
    }
    eprintln!("split vertices' outline normals after skinning: {worst:.4}° apart at worst");
    assert!(worst < 0.05, "{worst}°");

    // A morph that turns a smooth vertex's normal turns its outline normal with it.
    let smooth = |normal: Vec3| Vertex {
        position: [0.0, 1.0, 0.0],
        normal: normal.to_array(),
        outline_normal: normal.to_array(),
        uv: [0.0; 2],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let normals = [Vec3::Z, Vec3::new(0.3, 0.5, 0.8).normalize(), Vec3::NEG_X];
    let vertices: Vec<Vertex> = normals.iter().map(|&n| smooth(n)).collect();
    let submeshes = vec![Submesh { first_index: 0, index_count: 3, material: 0 }];
    let mut morphed = Mesh::from_vertices(
        &vertices,
        vec![0, 1, 2],
        submeshes,
        vec![slot(&AnimeCharacterMaterial::default())],
        PositionFormat::Unorm16,
    );
    // Each normal turns 35° about a different axis at full weight.
    let turned: Vec<Vec3> = normals
        .iter()
        .zip([Vec3::X, Vec3::Y, Vec3::Z])
        .map(|(&n, axis)| Quat::from_axis_angle(axis, 35f32.to_radians()) * n)
        .collect();
    morphed.morph_deltas =
        (0..3).map(|v| MorphDelta::new(v as u32, [0.0; 3], (turned[v] - normals[v]).to_array())).collect();
    morphed.morph_targets =
        vec![MorphTarget { name: "turn".into(), default_weight: 0.0, first_delta: 0, delta_count: 3 }];
    for (v, shading) in deformed_shading(&morphed, Vec::new(), vec![1.0]).iter().enumerate() {
        let (normal, outline) = (Vec3::from(shading.normal()), Vec3::from(shading.outline_normal()));
        let off = normal.angle_between(outline).to_degrees();
        eprintln!("morphed vertex {v}: outline normal {off:.4}° from the morphed normal");
        assert!(normal.angle_between(turned[v]).to_degrees() < 0.05 && off < 0.05, "vertex {v}: {off}°");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn prepass_depth_equals_the_main_pass_depth() {
    let gpu = gpu();
    let size = (161, 97);
    // Outlined: the hulls draw into the scene prepass too, at the main pass's depths (M1 C4).
    let material = slot(&AnimeCharacterMaterial {
        rim: Rim { strength: 0.3, ..Rim::default() },
        outline: Outline { width: 8.0, ..Outline::default() },
        ..AnimeCharacterMaterial::default()
    });
    let sphere = |center: Vec3, radius: f32| {
        let mut vertices = Vec::new();
        let (rings, segments) = (24u32, 32u32);
        for ring in 0..=rings {
            let theta = std::f32::consts::PI * ring as f32 / rings as f32;
            for segment in 0..=segments {
                let phi = std::f32::consts::TAU * segment as f32 / segments as f32;
                let n = Vec3::new(theta.sin() * phi.cos(), theta.cos(), theta.sin() * phi.sin());
                vertices.push(Vertex {
                    position: (center + n * radius).to_array(),
                    normal: n.to_array(),
                    outline_normal: n.to_array(),
                    uv: [0.0; 2],
                    color: VERTEX_COLOR_NEUTRAL,
                    flags: VertexFlags::NONE,
                });
            }
        }
        let mut indices = Vec::new();
        for ring in 0..rings {
            for segment in 0..segments {
                let a = ring * (segments + 1) + segment;
                let (b, c, d) = (a + segments + 1, a + 1, a + segments + 2);
                indices.extend([a, c, b, c, d, b]);
            }
        }
        (vertices, indices)
    };
    let (vertices, indices) = sphere(Vec3::new(-0.6, 1.0, 0.0), 0.7);
    let count = indices.len() as u32;
    let submeshes = vec![Submesh { first_index: 0, index_count: count, material: 0 }];
    let mut character = Mesh::from_vertices(
        &vertices,
        indices.clone(),
        submeshes.clone(),
        vec![material.clone()],
        PositionFormat::Unorm16,
    );
    // Every vertex follows the second palette entry.
    let influences = vec![VertexInfluence { binds: [1, 0, 0, 0], weights: [255, 0, 0, 0] }; vertices.len()];
    let bind = SkinBind { joint: 0, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() };
    character.skin = Some(Skin {
        skeleton: None,
        joint_count: 1,
        binds: vec![bind; 2],
        influences: Influences::pack(&influences, 2),
    });
    // In front of the character, hiding part of it.
    let (vertices, _) = sphere(Vec3::new(0.3, 1.0, 1.5), 0.5);
    let prop = Mesh::from_vertices(&vertices, indices, submeshes, vec![material], PositionFormat::Unorm16);

    let settings = RenderSettings { msaa: Msaa::Off, ..RenderSettings::default() };
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, settings).expect("renderer");
    renderer.readable_depth = true;
    // This reads the scene prepass's depth.
    renderer.keep_scene_prepass();
    let (character, prop) = (upload(&mut renderer, &character), upload(&mut renderer, &prop));
    let mut packets = FramePacketRing::new();
    let packet = packets.begin();
    packet.views.push(ViewData::new(camera(size.0 as f32 / size.1 as f32)));
    let tilt = Mat4::from_rotation_z(0.3);
    packet.instances.changed.push(MeshInstance { id: InstanceId(1), mesh: character, transform: tilt });
    packet.instances.changed.push(MeshInstance { id: InstanceId(2), mesh: prop, transform: Mat4::IDENTITY });
    // Leans the character into the prop's way, so the two overlap on screen.
    let lean = Affine3A::from_rotation_translation(Quat::from_rotation_y(0.4), Vec3::new(0.5, 0.1, 0.2));
    packet.push_skinned(InstanceId(1), [Affine3A::IDENTITY, lean], []);
    // Listed as a character, so the character prepass draws it (M1 C5); the prop isn't.
    packet.characters.push(CharacterInstance {
        id: InstanceId(1),
        lighting: CharacterLighting::unstyled(packet.sun),
        face: CharacterFace::default(),
        body: CharacterBody::default(),
        opacity: 1.0,
        drive: MaterialDrive::NONE,
    });
    renderer.prepare(&gpu, packets.current());

    let texture = target(&gpu, size);
    let view = texture.create_view(&Default::default());
    let padded = (size.0 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffers: Vec<wgpu::Buffer> = (0..3).map(|_| readback(&gpu, u64::from(padded * size.1))).collect();
    let scope = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
    let mut graph = FrameGraph::new();
    let target_id = graph.import_texture("target", &view);
    let targets = renderer.record(&mut graph, target_id).expect("a view and a target");
    let read: [(TextureId, &wgpu::Buffer); 3] = [
        (targets.main_depth, &buffers[0]),
        (targets.character_depth, &buffers[1]),
        (targets.depth, &buffers[2]),
    ];
    let mut readback_pass = graph.add_pass("read depths").side_effect();
    for (texture, _) in read {
        readback_pass = readback_pass.read(texture);
    }
    readback_pass.record(move |ctx| {
        for (texture, buffer) in read {
            let texture = ctx.texture(texture);
            ctx.encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    aspect: wgpu::TextureAspect::DepthOnly,
                    ..texture.as_image_copy()
                },
                wgpu::TexelCopyBufferInfo {
                    buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(size.1),
                    },
                },
                texture.size(),
            );
        }
    });
    let mut executor = GraphExecutor::new();
    executor.execute(&gpu, graph).expect("a valid graph");
    assert!(pollster::block_on(scope.pop()).is_none());
    let depths: Vec<Vec<f32>> = buffers
        .iter()
        .map(|buffer| {
            read_words(&gpu, buffer)
                .chunks_exact(padded as usize / 4)
                .flat_map(|row| row[..size.0 as usize].iter().map(|&bits| f32::from_bits(bits)))
                .collect()
        })
        .collect();
    let [main, character, scene] = [&depths[0], &depths[1], &depths[2]];

    assert_eq!(
        scene, main,
        "the scene prepass's depth is the main pass's, bit for bit, outline hulls included"
    );
    let covered = character.iter().filter(|&&depth| depth > 0.0).count();
    let (mut equal, mut behind_prop) = (0, 0);
    for (&character, &main) in character.iter().zip(main) {
        if character > 0.0 {
            if character == main {
                equal += 1;
            } else {
                assert!(main > character, "only nearer geometry hides a character");
                behind_prop += 1;
            }
        }
    }
    eprintln!("{covered} character pixels: {equal} equal to the main depth, {behind_prop} behind the prop");
    assert!(covered > 400 && behind_prop > 50, "the character fills part of the image, partly hidden");
    assert_eq!(equal + behind_prop, covered);
}

/// A palette and morph weights.
type Pose = (Vec<Affine3A>, Vec<f32>);

/// A random pose of `mesh`.
fn random_pose(rng: &mut Rng, mesh: &Mesh) -> Pose {
    let joints = mesh.skin.as_ref().expect("skinned").binds.len();
    ((0..joints).map(|_| rng.affine()).collect(), vec![rng.next(), 0.0, rng.range(-0.5, 1.5)])
}

/// A renderer whose frame data for skinning holds `limit` bytes, skinning frames of poses and
/// reading its outputs back.
struct Skinner {
    gpu: GpuContext,
    renderer: Renderer,
    packets: FramePacketRing,
    executor: GraphExecutor,
    view: wgpu::TextureView,
}

impl Skinner {
    fn new(limit: u64) -> Self {
        Self::with_settings(limit, every_pose())
    }

    fn with_settings(limit: u64, settings: RenderSettings) -> Self {
        let gpu = gpu();
        let mut renderer =
            Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb, settings).expect("renderer");
        renderer.limit_buffers(1024, 1024, None, Some(limit));
        let view = target(&gpu, (64, 64)).create_view(&Default::default());
        Self { gpu, renderer, packets: FramePacketRing::new(), executor: GraphExecutor::new(), view }
    }

    /// Prepares a frame that adds `added` instances (ID, mesh) and poses `poses` (ID, pose).
    fn prepare(&mut self, added: &[(u64, MeshHandle)], poses: &[(u64, &Pose)]) {
        let packet = self.packets.begin();
        packet.views.push(ViewData::new(camera(1.0)));
        for &(id, mesh) in added {
            packet.instances.changed.push(MeshInstance {
                id: InstanceId(id),
                mesh,
                transform: Mat4::IDENTITY,
            });
        }
        for &(id, (palette, weights)) in poses {
            packet.push_skinned(InstanceId(id), palette.iter().copied(), weights.iter().copied());
        }
        self.renderer.prepare(&self.gpu, self.packets.current());
    }

    /// Prepares a frame as [`Self::prepare`] does and records it into a graph that is dropped.
    fn lost_frame(&mut self, added: &[(u64, MeshHandle)], poses: &[(u64, &Pose)]) {
        self.prepare(added, poses);
        let mut graph = FrameGraph::new();
        let target_id = graph.import_texture("target", &self.view);
        self.renderer.record(&mut graph, target_id);
    }

    /// Prepares and records a frame as [`Self::prepare`] does, and runs it: the skinning stats its
    /// `prepare` gave, and the outputs' words once it ran.
    fn frame(&mut self, added: &[(u64, MeshHandle)], poses: &[(u64, &Pose)]) -> (SkinningStats, Vec<u32>) {
        self.prepare(added, poses);
        self.run()
    }

    /// Records the frame prepared and runs it, as [`Self::frame`] does.
    fn run(&mut self) -> (SkinningStats, Vec<u32>) {
        let stats = self.renderer.stats().skinning;
        let outputs = self.renderer.skinning().outputs().buffer().clone();
        let copy = readback(&self.gpu, outputs.size());
        let scope = self.gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
        let mut graph = FrameGraph::new();
        let target_id = graph.import_texture("target", &self.view);
        self.renderer.record(&mut graph, target_id);
        let (outputs, copy_ref) = (&outputs, &copy);
        graph.add_pass("read outputs").side_effect().record(move |ctx| {
            ctx.encoder.copy_buffer_to_buffer(outputs, 0, copy_ref, 0, outputs.size());
        });
        self.executor.execute(&self.gpu, graph).expect("a valid graph");
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        (stats, read_words(&self.gpu, &copy))
    }

    /// The largest relative error of the positions the instance in `slot` holds in `words`
    /// against `mesh` in `pose`, skinned and morphed on the CPU; `None` if it has nothing to draw.
    fn error(&self, words: &[u32], slot: u32, mesh: &Mesh, pose: &Pose) -> Option<f32> {
        let positions = (self.renderer.skinning().outputs().get(slot)?.positions / 4) as usize;
        let expected = reference::deform(mesh, &pose.0, &pose.1);
        Some(expected.iter().enumerate().fold(0.0f32, |worst, (v, vertex)| {
            let p =
                Vec3::from_array(std::array::from_fn(|axis| f32::from_bits(words[positions + 3 * v + axis])));
            let expected = Vec3::from(vertex.position);
            worst.max((p - expected).abs().max_element() / (1.0 + expected.length()))
        }))
    }
}

#[test]
#[ignore = "needs a GPU"]
fn poses_past_the_frame_limit_wait_for_the_next_frame() {
    // A frame's jobs, palettes and weights go up as one storage buffer (review RA-004). Two
    // instances posed in one packet need 16 bytes of header, two 80-byte jobs, 340 palette
    // matrices of 48 bytes and six weights, rounded up to 16 bytes: 16 528 bytes. With room for
    // that or more both are skinned at once; with less, the second waits for the next recorded
    // frame, its pose kept, and has nothing to draw until then.
    const WHOLE: u64 = 16_528;
    let mut rng = Rng(31);
    let meshes = [
        random_mesh(&mut rng, 600, 40, PositionFormat::Unorm16),
        random_mesh(&mut rng, 300, 300, PositionFormat::Float32),
    ];
    for (limit, deferred) in [(WHOLE + 16, 0), (WHOLE, 0), (WHOLE - 1, 1), (WHOLE - 16, 1)] {
        let mut skinner = Skinner::new(limit);
        let added: Vec<_> = meshes
            .iter()
            .enumerate()
            .map(|(id, mesh)| (id as u64, upload(&mut skinner.renderer, mesh)))
            .collect();
        let poses: Vec<Pose> = meshes.iter().map(|mesh| random_pose(&mut rng, mesh)).collect();
        let posed: Vec<_> = poses.iter().enumerate().map(|(id, pose)| (id as u64, pose)).collect();
        // The first frame poses both.
        let (stats, words) = skinner.frame(&added, &posed);
        assert_eq!((stats.skinned, stats.deferred_poses), (2, 0));
        let first = skinner.error(&words, 0, &meshes[0], &poses[0]).expect("skinned");
        assert!(first < 2e-6, "limit {limit}: {first}");
        let second = skinner.error(&words, 1, &meshes[1], &poses[1]);
        if deferred == 1 {
            assert_eq!(second, None, "limit {limit}: nothing to draw before its first skin");
        } else {
            assert!(second.is_some_and(|error| error < 2e-6), "limit {limit}: {second:?}");
        }
        // The second poses nothing: a waiting pose is skinned now.
        let (stats, words) = skinner.frame(&[], &[]);
        assert_eq!((stats.skinned, stats.deferred_poses), (deferred, deferred));
        for (slot, (mesh, pose)) in meshes.iter().zip(&poses).enumerate() {
            let error = skinner.error(&words, slot as u32, mesh, pose).expect("skinned");
            assert!(error < 2e-6, "limit {limit}, instance {slot}: {error}");
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_deferred_or_lost_shrink_keeps_the_bounds_of_the_pose_still_drawn() {
    let mut rng = Rng(53);
    let mesh = random_mesh(&mut rng, 200, 40, PositionFormat::Unorm16);
    let mut skinner = Skinner::new(2032); // One 40-joint pose fits; two must take turns.
    let handle = upload(&mut skinner.renderer, &mesh);
    let compact: Pose = (vec![Affine3A::IDENTITY; 40], vec![0.0; 3]);
    let extended: Pose = (vec![Affine3A::from_translation(Vec3::X * 100.0); 40], vec![0.0; 3]);
    // Independent scalar skinning confirms that the compact pose fits the cooked box.
    let cooked = mesh.streams.bounds;
    for vertex in reference::deform(&mesh, &compact.0, &compact.1) {
        for axis in 0..3 {
            assert!(vertex.position[axis] >= cooked.min[axis] - 1e-6);
            assert!(vertex.position[axis] <= cooked.max[axis] + 1e-6);
        }
    }
    skinner.frame(&[(0, handle), (1, handle)], &[(0, &compact), (1, &extended)]);
    skinner.frame(&[], &[]);
    skinner.prepare(&[], &[(0, &compact), (1, &compact)]);
    let bounds = |skinner: &Skinner| {
        let state = skinner.renderer.skinning().instances[1].as_ref().expect("instance 1");
        (state.drawn_bounds, state.pending_bounds, state.pending.is_some())
    };
    let (old, pending, queued) = bounds(&skinner);
    assert!(queued, "the compact pose is pending despite needing no expanded bound");
    // The production bound grows from the cooked sphere, so its center need not follow
    // the translated geometry. Check its actual containment against scalar-deformed vertices.
    let drawn = old.expect("the extended pose needs a bound beyond the cooked box");
    for vertex in reference::deform(&mesh, &extended.0, &extended.1) {
        let position = Vec3::from(vertex.position);
        assert!(position.x > cooked.max[0] + 90.0, "the fixture leaves the cooked box");
        assert!(
            position.distance(drawn.center) <= drawn.radius + 1e-4 * (1.0 + drawn.radius),
            "the drawn bound {drawn:?} must contain extended vertex {position:?}"
        );
    }
    assert_eq!(pending, None, "None selects the independently checked cooked bound");
    let (_, words) = skinner.run();
    assert!(skinner.error(&words, 1, &mesh, &extended).is_some_and(|error| error < 2e-6));
    skinner.prepare(&[], &[]);
    assert_eq!(bounds(&skinner).0, old, "the deferred shrink has not run");
    assert!(bounds(&skinner).2, "the deferred compact pose is still pending");

    // Admission into a graph that is dropped still cannot claim the smaller bounds.
    skinner.lost_frame(&[], &[]);
    skinner.prepare(&[], &[]);
    assert_eq!(bounds(&skinner).0, old, "the lost shrink has not run");
    assert!(bounds(&skinner).2, "the lost compact pose is pending again");
    let (_, words) = skinner.run();
    assert!(skinner.error(&words, 1, &mesh, &compact).is_some_and(|error| error < 2e-6));
    skinner.prepare(&[], &[]);
    assert_eq!(bounds(&skinner).0, pending, "the executed shrink commits at the next prepare");
}

#[test]
#[ignore = "needs a GPU"]
fn a_lost_frame_gives_its_skins_back_and_poses_keep_their_turns() {
    // Room for one pose a frame, as below: a lost frame takes none of them, whichever it took, and
    // the instances' turns and poses are as they were.
    const ONE: u64 = 2032;
    let mut rng = Rng(41);
    let mesh = random_mesh(&mut rng, 200, 40, PositionFormat::Unorm16);
    let mut skinner = Skinner::new(ONE);
    let handle = upload(&mut skinner.renderer, &mesh);
    let added = [(0, handle), (1, handle)];
    let first: Vec<Pose> = (0..2).map(|_| random_pose(&mut rng, &mesh)).collect();
    let second = random_pose(&mut rng, &mesh);
    let close = |error: Option<f32>| error.is_some_and(|error| error < 2e-6);

    // Both posed, and the frame lost, which would have skinned the first. The first frame that
    // runs skins it, its pose kept, and the second waits, with the pose it has since.
    skinner.lost_frame(&added, &[(0, &first[0]), (1, &first[1])]);
    let (stats, words) = skinner.frame(&[], &[(1, &second)]);
    assert_eq!(stats.skinned, 2);
    assert!(close(skinner.error(&words, 0, &mesh, &first[0])));
    assert_eq!(skinner.error(&words, 1, &mesh, &second), None);
    let held = skinner.renderer.skinning().outputs().get(0);
    // The frame that would skin the second is lost too: it still waits, and the frame after skins
    // it, the first drawing from the half it has.
    skinner.lost_frame(&[], &[]);
    let (stats, words) = skinner.frame(&[], &[]);
    assert_eq!(stats.skinned, 1);
    assert!(close(skinner.error(&words, 1, &mesh, &second)));
    assert!(close(skinner.error(&words, 0, &mesh, &first[0])));
    assert_eq!(skinner.renderer.skinning().outputs().get(0), held);
}

#[test]
#[ignore = "needs a GPU"]
fn a_mesh_replaced_after_prepare_is_left_out_of_a_full_frame() {
    // Past the frame's limit the record copies each pose's palette by its mesh's length (review
    // RA-004): a mesh with more joints since `prepare` must not read past the last pose's, nor one
    // with none panic.
    const ONE: u64 = 2032;
    let mut rng = Rng(43);
    let mesh = random_mesh(&mut rng, 200, 40, PositionFormat::Unorm16);
    let longer = random_mesh(&mut rng, 200, 41, PositionFormat::Unorm16);
    let unskinned =
        Mesh { skin: None, morph_targets: Vec::new(), morph_deltas: Vec::new(), ..longer.clone() };
    for replacement in [&longer, &unskinned] {
        let mut skinner = Skinner::new(ONE);
        let (handle, other) = (upload(&mut skinner.renderer, &mesh), upload(&mut skinner.renderer, &mesh));
        let poses: Vec<Pose> = (0..2).map(|_| random_pose(&mut rng, &mesh)).collect();
        skinner.frame(&[(0, handle), (1, other)], &[]);
        skinner.frame(&[], &[]);
        skinner.frame(&[], &[]);
        let bytes = replacement.to_cooked().expect("cook");
        let replacement = Mesh::read(&bytes).expect("valid");
        skinner.prepare(&[], &[(0, &poses[0]), (1, &poses[1])]);
        skinner.renderer.update_mesh(other, replacement, |_| None).expect("the mesh fits");
        let (_, words) = skinner.run();
        assert!(skinner.error(&words, 0, &mesh, &poses[0]).is_some_and(|error| error < 2e-6));
        skinner.frame(&[], &[]);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn waiting_poses_take_turns_and_keep_their_latest_pose() {
    // Room for one pose a frame: a 16-byte header, an 80-byte job, 40 palette matrices and three
    // weights, rounded up to 16 bytes. Three instances wait in turn, in the order they were
    // queued, and a waiting instance posed again is skinned with its latest pose.
    const ONE: u64 = 2032;
    let mut rng = Rng(37);
    let mesh = random_mesh(&mut rng, 200, 40, PositionFormat::Unorm16);
    let mut skinner = Skinner::new(ONE);
    let handle = upload(&mut skinner.renderer, &mesh);
    let added = [(0, handle), (1, handle), (2, handle)];
    let first: Vec<Pose> = (0..3).map(|_| random_pose(&mut rng, &mesh)).collect();
    let second: Vec<Pose> = (0..2).map(|_| random_pose(&mut rng, &mesh)).collect();
    let error =
        |skinner: &Skinner, words: &[u32], slot: u32, pose: &Pose| skinner.error(words, slot, &mesh, pose);
    let close = |error: Option<f32>| error.is_some_and(|error| error < 2e-6);

    // All three posed: the first is skinned, the others wait.
    let (stats, words) = skinner.frame(&added, &[(0, &first[0]), (1, &first[1]), (2, &first[2])]);
    assert_eq!((stats.skinned, stats.deferred_poses), (3, 0));
    assert!(close(error(&skinner, &words, 0, &first[0])));
    assert_eq!((error(&skinner, &words, 1, &first[1]), error(&skinner, &words, 2, &first[2])), (None, None));
    // The first and second posed again: the second, first in line, takes its new pose.
    let (stats, words) = skinner.frame(&[], &[(0, &second[0]), (1, &second[1])]);
    assert_eq!((stats.skinned, stats.deferred_poses), (3, 2));
    assert!(close(error(&skinner, &words, 1, &second[1])), "the latest pose");
    assert!(close(error(&skinner, &words, 0, &first[0])), "still its first pose");
    assert_eq!(error(&skinner, &words, 2, &first[2]), None);
    // Nothing posed: the third, then the first with its second pose.
    let (stats, words) = skinner.frame(&[], &[]);
    assert_eq!((stats.skinned, stats.deferred_poses), (2, 2));
    assert!(close(error(&skinner, &words, 2, &first[2])));
    assert!(close(error(&skinner, &words, 0, &first[0])));
    let (stats, words) = skinner.frame(&[], &[]);
    assert_eq!((stats.skinned, stats.deferred_poses), (1, 1));
    assert!(close(error(&skinner, &words, 0, &second[0])));
    assert!(close(error(&skinner, &words, 1, &second[1])) && close(error(&skinner, &words, 2, &first[2])));
    let (stats, _) = skinner.frame(&[], &[]);
    assert_eq!((stats.skinned, stats.deferred_poses), (0, 0));
}

/// The counts of what a pose skinned again kept of the last (M6 B8): the instances whose every joint and
/// morph weight held, and the vertices whose joints held and, where a morph target moves them, whose
/// weights did too. A talking face whose joints held keeps only the vertices no morph target moves, never
/// its mouth's; the same pose again keeps everything; a joint nudged by one bit keeps exactly the vertices
/// that don't follow it; a first pose counts nothing, and a lost frame takes nothing from what the next
/// compares with. Counting changes nothing skinned. That telling allocates nothing is the unit tests'
/// (`stillness`, `fingerprint`).
#[test]
#[ignore = "needs a GPU"]
fn instances_skinned_again_with_the_same_pose_and_still_vertices_are_counted() {
    let mut rng = Rng(59);
    let mesh = random_mesh(&mut rng, 200, 40, PositionFormat::Unorm16);
    let vertices = mesh.streams.len() as u32;
    let mut skinner = Skinner::new(1 << 20);
    let handle = upload(&mut skinner.renderer, &mesh);
    let close = |error: Option<f32>| error.is_some_and(|error| error < 2e-6);
    // The whole-pose count, then the still one: instances and their vertices, vertices and their instances.
    let counted = |skinner: &Skinner| {
        let stats = skinner.renderer.stats().skinning;
        ((stats.same_pose, stats.same_pose_vertices), (stats.still_vertices, stats.still_instances))
    };
    // The vertices no morph target moves, and those that don't follow joint 7.
    let mut morphed = vec![false; vertices as usize];
    for delta in &mesh.morph_deltas {
        morphed[delta.vertex() as usize] = true;
    }
    let unmorphed = morphed.iter().filter(|&&morphed| !morphed).count() as u32;
    let skin = mesh.skin.as_ref().expect("skinned");
    let off_seven = (0..mesh.streams.len())
        .filter(|&vertex| {
            let influence = skin.influences.get(vertex).expect("every vertex has influences");
            !influence.binds.iter().zip(&influence.weights).any(|(&joint, &weight)| joint == 7 && weight > 0)
        })
        .count() as u32;
    assert!(0 < unmorphed && unmorphed < vertices, "some vertices are morphed and some aren't: {unmorphed}");
    assert!(0 < off_seven && off_seven < vertices, "some follow joint 7 and some don't: {off_seven}");

    // The bind poses, then the first poses: no pose before to compare with.
    skinner.frame(&[(0, handle), (1, handle)], &[]);
    assert_eq!(counted(&skinner), ((0, 0), (0, 0)));
    let face = random_pose(&mut rng, &mesh);
    let body = random_pose(&mut rng, &mesh);
    skinner.frame(&[], &[(0, &face), (1, &body)]);
    assert_eq!(counted(&skinner), ((0, 0), (0, 0)));

    // The first's face talks, its joints held and its weights moved: its unmorphed vertices are still and
    // its mouth's aren't. The second's body moved whole.
    let talking: Pose = (face.0.clone(), vec![0.9, 0.0, 0.1]);
    let moved = random_pose(&mut rng, &mesh);
    let (_, words) = skinner.frame(&[], &[(0, &talking), (1, &moved)]);
    assert_eq!(counted(&skinner), ((0, 0), (unmorphed, 1)));
    assert_eq!(skinner.renderer.stats().skinning.skinned, 2, "both skinned whole, as before");
    assert!(close(skinner.error(&words, 0, &mesh, &talking)));
    assert!(close(skinner.error(&words, 1, &mesh, &moved)));

    // The same poses again: both whole.
    let (_, words) = skinner.frame(&[], &[(0, &talking), (1, &moved)]);
    assert_eq!(counted(&skinner), ((2, 2 * vertices), (2 * vertices, 2)));
    assert!(close(skinner.error(&words, 0, &mesh, &talking)));
    assert!(close(skinner.error(&words, 1, &mesh, &moved)));

    // A frame lost after taking new poses for both: the next compares with the poses it last ran. The
    // first's face talks on; the second is posed as it was.
    let again: Pose = (face.0.clone(), vec![0.2, 0.0, 0.7]);
    let lost = random_pose(&mut rng, &mesh);
    skinner.lost_frame(&[], &[(0, &again), (1, &lost)]);
    let (_, words) = skinner.frame(&[], &[(1, &moved)]);
    assert_eq!(counted(&skinner), ((1, vertices), (unmorphed + vertices, 2)));
    assert!(close(skinner.error(&words, 0, &mesh, &again)));
    assert!(close(skinner.error(&words, 1, &mesh, &moved)));

    // One bit of joint 7, the weights as they were: the vertices that don't follow it are still.
    let mut nudged = again.clone();
    let x = &mut nudged.0[7].translation.x;
    *x = f32::from_bits(x.to_bits() ^ 1);
    let (_, words) = skinner.frame(&[], &[(0, &nudged)]);
    assert_eq!(counted(&skinner), ((0, 0), (off_seven, 1)));
    assert!(close(skinner.error(&words, 0, &mesh, &nudged)));

    // Nothing posed: nothing skinned, nothing counted.
    skinner.frame(&[], &[]);
    assert_eq!(skinner.renderer.stats().skinning.skinned, 0);
    assert_eq!(counted(&skinner), ((0, 0), (0, 0)));
}

/// A mesh's sets, read at upload (M6 B8), count each level's prefix apart: every vertex of a level's
/// prefix in one set of that level and in its total, and the morphed ones, some past the coarser
/// prefix, in its morphed total. No GPU needed.
#[test]
fn a_meshs_sets_count_each_levels_prefix() {
    let mut rng = Rng(61);
    let mut mesh = random_mesh(&mut rng, 200, 40, PositionFormat::Unorm16);
    // A second level over the first 120 vertices' 40 triangles.
    let first_index = mesh.indices.len() as u32;
    mesh.indices.extend(0..120);
    let submeshes = vec![Submesh { first_index, index_count: 120, material: 0 }];
    mesh.lods.push(sapphire_assets::mesh::Lod { vertex_count: 120, error: 0.01, submeshes });
    let mut morphed = [false; 200];
    for delta in &mesh.morph_deltas {
        morphed[delta.vertex() as usize] = true;
    }
    let morphed_below = |prefix: usize| morphed[..prefix].iter().filter(|&&morphed| morphed).count() as u32;
    assert!(morphed[120..].contains(&true), "a morphed vertex past the coarser prefix");
    let bytes = mesh.to_cooked().expect("cook");
    let sets = super::JointSets::of_mesh(Mesh::read(&bytes).expect("valid"), &[200, 120]);
    assert_eq!(sets.levels, 2);
    assert_eq!(sets.totals, [200, 120]);
    assert_eq!(sets.morphed_totals, [morphed_below(200), morphed_below(120)]);
    for level in 0..2 {
        let in_sets: u32 = sets.vertices.chunks(2).map(|counts| counts[level]).sum();
        assert_eq!(in_sets, sets.totals[level], "level {level}: every vertex in one set");
    }
    // Every joint held and a weight moved: each level's unmorphed vertices, the coarsest's past the last.
    let joints = [7u64; 40];
    for (level, prefix) in [(0, 200), (1, 120), (5, 120)] {
        let still = sets.stillness(level, &joints, &joints, false);
        assert_eq!(still.vertices, prefix as u32 - morphed_below(prefix), "level {level}");
    }
}

/// An instance whose outputs didn't fit, removed while the scene is held under a modal screen (M6 F7): the frame
/// after the hold doesn't look for the mesh of a slot that's free, nor do the outputs keep room for one that left.
#[test]
#[ignore = "needs a GPU"]
fn an_unplaced_instance_removed_under_a_hold_is_forgotten() {
    let mut rng = Rng(83);
    let mesh = random_mesh(&mut rng, 300, 12, PositionFormat::Unorm16);
    let mut skinner = Skinner::new(1 << 20);
    let Skinner { gpu, renderer, .. } = &mut skinner;
    let room = mesh.streams.len() as u64 * super::OUTPUT_VERTEX_BYTES;
    renderer.skinning_mut().limit_outputs(gpu.device(), room + room / 2);
    let handle = upload(renderer, &mesh);
    let atlas = sapphire_ui::Atlas::paint();
    let mut ui = crate::UiDrawList {
        viewport: [64.0, 64.0],
        atlas: Some(atlas.image.clone()),
        ..crate::UiDrawList::default()
    };
    let mut painter = sapphire_ui::Painter::new(&mut ui.quads, &atlas.sprites);
    let (disc, fill) = (painter.sprites().disc, sapphire_ui::Paint::fill([255; 4]));
    painter.sprite(disc, glam::Vec2::splat(32.0), glam::Vec2::splat(20.0), 0.0, fill);
    let mut frame = |hold: bool, changed: &[u64], removed: &[u64]| {
        let packet = skinner.packets.begin();
        packet.views.push(ViewData::new(camera(1.0)));
        packet.ui.clone_from(&ui);
        packet.hold_scene = hold;
        packet.instances.removed.extend(removed.iter().copied().map(InstanceId));
        packet.instances.changed.extend(changed.iter().map(|&id| MeshInstance {
            id: InstanceId(id),
            mesh: handle,
            transform: Mat4::IDENTITY,
        }));
        skinner.renderer.prepare(&skinner.gpu, skinner.packets.current());
        let mut graph = FrameGraph::new();
        let target_id = graph.import_texture("target", &skinner.view);
        skinner.renderer.record(&mut graph, target_id);
        skinner.executor.execute(&skinner.gpu, graph).expect("a valid graph");
        let stats = skinner.renderer.stats();
        (stats.hold.held, stats.skinning.instances, stats.skinning.unplaced)
    };
    assert_eq!(frame(false, &[0, 1], &[]), (false, 1, 1), "room for one");
    frame(true, &[], &[]);
    assert!(frame(true, &[], &[1]).0, "the one waiting leaves under the hold");
    assert!(frame(true, &[2], &[0]).0, "and the one placed, for another");
    assert_eq!(frame(false, &[], &[]), (false, 1, 0), "which has its room");
}

#[test]
#[ignore = "needs a GPU"]
fn hidden_poses_survive_lost_compaction_and_return_within_the_frame_limit() {
    let mut rng = Rng(71);
    let mesh = random_mesh(&mut rng, 200, 40, PositionFormat::Unorm16);
    let settings = RenderSettings { view_culling: CullingMode::FrustumOnly, ..every_pose() };
    let mut skinner = Skinner::with_settings(2032, settings);
    let handle = upload(&mut skinner.renderer, &mesh);
    let poses = [random_pose(&mut rng, &mesh), random_pose(&mut rng, &mesh)];
    let place = |skinner: &mut Skinner, hidden: bool, pose: bool| {
        let packet = skinner.packets.begin();
        packet.views.push(ViewData::new(camera(1.0)));
        for (slot, (palette, weights)) in poses.iter().enumerate() {
            let id = InstanceId(slot as u64);
            let transform = if hidden { Mat4::from_translation(Vec3::X * 10000.0) } else { Mat4::IDENTITY };
            packet.instances.changed.push(MeshInstance { id, mesh: handle, transform });
            if pose {
                packet.push_skinned(id, palette.iter().copied(), weights.iter().copied());
            }
        }
        skinner.renderer.prepare(&skinner.gpu, skinner.packets.current());
    };
    // The two hidden poses alone overflow the limit. No uploaded palette
    // survives compaction. Dropping the graph must give both back.
    place(&mut skinner, true, true);
    {
        let mut graph = FrameGraph::new();
        let target = graph.import_texture("target", &skinner.view);
        skinner.renderer.record(&mut graph, target);
    }
    place(&mut skinner, true, false);
    skinner.run();
    assert_eq!(skinner.renderer.skinning().stats().skinned, 0);
    place(&mut skinner, false, false);
    let (_, words) = skinner.run();
    assert!(skinner.error(&words, 0, &mesh, &poses[0]).is_some_and(|error| error < 2e-6));
    assert!(skinner.renderer.skinning().outputs().get(1).is_none(), "no uninitialized draw");
    let (stats, words) = skinner.frame(&[], &[]);
    assert_eq!(stats.deferred_poses, 1);
    assert!(skinner.error(&words, 1, &mesh, &poses[1]).is_some_and(|error| error < 2e-6));
}

#[test]
#[ignore = "needs a GPU"]
fn viewless_removals_release_queued_skin_data_without_a_record() {
    let mut rng = Rng(79);
    let mesh = random_mesh(&mut rng, 200, 40, PositionFormat::Unorm16);
    let mut skinner = Skinner::new(2032);
    let handle = upload(&mut skinner.renderer, &mesh);
    let pose = random_pose(&mut rng, &mesh);
    for id in 0..20 {
        let packet = skinner.packets.begin();
        if id > 1 {
            packet.instances.removed.push(InstanceId(id - 1));
        }
        packet.instances.changed.push(MeshInstance {
            id: InstanceId(id),
            mesh: handle,
            transform: Mat4::IDENTITY,
        });
        packet.push_skinned(InstanceId(id), pose.0.iter().copied(), pose.1.iter().copied());
        skinner.renderer.prepare(&skinner.gpu, skinner.packets.current());
        let skins = skinner.renderer.skinning();
        assert!(skins.queued.len() <= 4 && skins.palettes.len() <= 4 * pose.0.len());
        assert!(skins.weights.len() <= 4 * pose.1.len());
    }
    let packet = skinner.packets.begin();
    packet.instances.removed.push(InstanceId(19));
    skinner.renderer.prepare(&skinner.gpu, skinner.packets.current());
    let (_, words) = skinner.frame(&[], &[]);
    assert!(skinner.error(&words, 0, &mesh, &pose).is_some_and(|error| error < 2e-6));
}
