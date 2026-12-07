//! Whether an adapter runs a depth-killed fragment whole for its quad's derivatives: a probe draw, by
//! behaviour, never by an adapter's name. A 2 × 2 target (one quad) with a depth buffer: a near occluder
//! over exactly one of its pixels, then a far surface over all four, testing depth, whose fragment stage
//! computes `x` in a loop that runs longest in the occluded pixel and writes `x`'s derivatives. Drawn with
//! and without the occluder, the three pixels it leaves must hold the same values: their derivatives read
//! the killed pixel's `x`, and a GPU that runs it whole for them computes the same `x` there whether or not
//! it is drawn. The killed pixel takes each of the quad's four corners in turn (one corner alone can miss
//! it, as (0, 0) does below).
//!
//! As measured (M5 D10): on Metal (Apple M5) every shape is whole at every corner. On CI's lavapipe
//! (llvmpipe, LLVM 18) both looped shapes are not whole with the killed pixel at (1, 0), (0, 1) and (1, 1),
//! and whole at (0, 0); straight code is whole at all four. Our reading, not something the probe shows: its
//! derivatives read the killed pixel's `x` as its loops left it, not run to their end. M6 F5b added the
//! stored and textured shapes, the light walk's and a material map's: on Metal (Apple M5) both are whole at
//! every corner too, so on Apple a depth-equal main pass's killed lanes leave a quad's derivatives as they
//! were in these four shapes. Off Metal, F5b's two shapes and its after and loaded kills haven't run yet:
//! their verdict on lavapipe is read from the line's `GPU tests` job, and on WARP from the first run
//! after landing.

use super::*;

/// The probe's target: one quad.
const SIZE: (u32, u32) = (2, 2);

/// The looped shapes of `x`'s computation the probe draws, by fragment entry point: a plain counted loop;
/// a loop that continues and returns from inside a called function around a depth compare (the shape of the
/// cascades' lookup, frame.wgsl's `cascade_visibility`); a loop whose count and terms are read from storage
/// buffers, skipping some with `continue` (the shape of the local lights' walk, `local_lighting` over
/// lights.wgsl's lists, M6 F5b); and a texture sampled at a coordinate the counted loop computes, by the
/// quad's own derivatives, so its level reads the killed pixel's coordinate (the shape of a material's
/// maps, M6 F5b). Its verdict is theirs.
pub(super) const LOOPED: [&str; 4] = ["counted", "shadowed", "stored", "textured"];

/// Straight code: a control, with nothing for a killed fragment to leave unfinished, whole on any adapter.
pub(super) const STRAIGHT: &str = "straight";

/// The stored shape's lists (`probe_lists`): each of the quad's pixels may walk all nine entries (its trips
/// stop it first), and the entries name the terms, two past the last of [`STORED_TERMS`] (skipped).
const STORED_LISTS: [u32; 13] = [9, 9, 9, 9, 0, 1, 7, 2, 3, 9, 4, 5, 6];

/// The stored shape's terms (`probe_terms`): a weight on the plain term, a weight on a counted loop of
/// that many trips, and an offset.
const STORED_TERMS: [[f32; 4]; 8] = [
    [0.5, 0.25, 1.0, 0.01],
    [0.75, 0.125, 3.0, 0.02],
    [1.25, 0.5, 2.0, 0.03],
    [0.375, 0.0625, 4.0, 0.04],
    [1.0, 0.25, 1.0, 0.05],
    [0.625, 0.375, 2.0, 0.06],
    [0.875, 0.125, 3.0, 0.07],
    [1.5, 0.5, 1.0, 0.08],
];

/// The textured shape's map: 16 × 16 texels in five levels, each level a pattern of its own, so a pixel's
/// color depends on the level its quad's derivatives pick.
const TEXTURED_LEVELS: u32 = 5;

/// The textured shape's level `level` (`16 >> level` texels a side), RGBA8: a pattern no other level has.
fn textured_level(level: u32) -> Vec<u8> {
    let side = 16 >> level;
    (0..side * side)
        .flat_map(|texel| {
            let (x, y) = (texel % side, texel / side);
            [(x * 37 + level * 53) % 256, (y * 59 + level * 17) % 256, ((x ^ y) * 23 + level * 71) % 256, 255]
                .map(|channel| channel as u8)
        })
        .collect()
}

/// The probe's shader, with the killed pixel at `killed`.
fn source(killed: (u32, u32)) -> String {
    format!(
        "const KILLED: vec2<u32> = vec2<u32>({}u, {}u);
@group(0) @binding(0) var probe_map: texture_depth_2d;
@group(0) @binding(1) var probe_sampler: sampler_comparison;
// The stored shape's lists: each pixel's count of terms, then the terms (`STORED_TERMS`).
@group(0) @binding(2) var<storage, read> probe_lists: array<u32>;
@group(0) @binding(3) var<storage, read> probe_terms: array<vec4<f32>>;
// The textured shape's map, a level a power of two finer than the last (`TEXTURED_LEVELS`), and its sampler.
@group(0) @binding(4) var probe_texture: texture_2d<f32>;
@group(0) @binding(5) var probe_filter: sampler;

fn corner(i: u32, depth: f32) -> vec4<f32> {{
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, depth, 1.0);
}}
@vertex fn vs_near(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{ return corner(i, 0.25); }}
@vertex fn vs_far(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{ return corner(i, 0.75); }}
@fragment fn fs_near() -> @location(0) vec4<f32> {{ return vec4<f32>(-1.0); }}

// How many times the pixel at `pixel` loops: the killed one longest, by far.
fn trips(pixel: vec2<u32>) -> u32 {{
    if all(pixel == KILLED) {{
        return 9u;
    }}
    return 1u + (pixel.x + pixel.y) % 2u;
}}
fn term(i: u32, p: vec2<f32>) -> f32 {{
    return 0.37 + 0.11 * f32(i) + 0.013 * p.x + 0.029 * p.y;
}}

fn counted(n: u32, p: vec2<f32>) -> f32 {{
    var x = 0.0;
    for (var i = 0u; i < n; i++) {{
        x += term(i, p);
    }}
    return x;
}}
// One lookup's visibility and how far it reaches, as `cascade_lookup` returns them.
fn lookup(index: u32, p: vec2<f32>) -> vec2<f32> {{
    let lit = textureSampleCompareLevel(probe_map, probe_sampler, vec2<f32>(0.5), 0.3 + 0.05 * f32(index));
    return vec2<f32>(0.25 + 0.5 * lit + term(index, p), f32(index));
}}
// The first lookup that holds the point, as `cascade_visibility` takes it.
fn shadowed(n: u32, p: vec2<f32>) -> f32 {{
    for (var index = 0u; index < 12u; index++) {{
        let found = lookup(index, p);
        if found.y + 1.0 < f32(n) {{
            continue;
        }}
        return found.x;
    }}
    return 1.0;
}}
// The terms a pixel's list names, as `local_lighting` walks its lights: the count from the list (a pixel's
// trips), each index unpacked from the list, terms past the last skipped, and the rest summed by a term
// that is itself a loop's.
fn stored(n: u32, p: vec2<f32>) -> f32 {{
    let pixel = vec2<u32>(p);
    let count = min(probe_lists[pixel.y * 2u + pixel.x], n);
    var x = 0.0;
    for (var i = 0u; i < count; i++) {{
        let index = probe_lists[4u + i];
        if index >= arrayLength(&probe_terms) {{
            continue;
        }}
        let entry = probe_terms[index];
        x += entry.x * term(i, p) + entry.y * counted(u32(entry.z), p) + entry.w;
    }}
    return x;
}}
// The map sampled where the counted loop's value points, its level by the quad's derivatives of that
// coordinate, which read the killed pixel's.
fn textured(n: u32, p: vec2<f32>) -> f32 {{
    let along = counted(n, p);
    let sampled = textureSample(probe_texture, probe_filter, vec2<f32>(0.13 * along, 0.07 * along + 0.002 * p.y));
    return dot(sampled, vec4<f32>(0.3, 0.5, 0.2, 0.1)) + along;
}}
fn straight(n: u32, p: vec2<f32>) -> f32 {{
    return term(n, p);
}}

fn derivatives(x: f32) -> vec4<f32> {{
    return vec4<f32>(dpdx(x), dpdy(x), fwidth(x), x);
}}
@fragment fn fs_counted(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{
    return derivatives(counted(trips(vec2<u32>(at.xy)), at.xy));
}}
@fragment fn fs_shadowed(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{
    return derivatives(shadowed(trips(vec2<u32>(at.xy)), at.xy));
}}
@fragment fn fs_stored(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{
    return derivatives(stored(trips(vec2<u32>(at.xy)), at.xy));
}}
@fragment fn fs_textured(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{
    return derivatives(textured(trips(vec2<u32>(at.xy)), at.xy));
}}
@fragment fn fs_straight(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{
    return derivatives(straight(trips(vec2<u32>(at.xy)), at.xy));
}}
",
        killed.0, killed.1
    )
}

/// How the probe kills the far surface's fragment at the killed pixel (M6 F5b), as each way of drawing the
/// main pass kills an occluded one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kill {
    /// The near occluder drawn first in the pass, the far surface testing `Less` behind it: the main pass's
    /// own depth where the occluder is drawn first.
    Before,
    /// The near occluder drawn after the far surface in the pass: the main pass's own depth where the
    /// occluder is drawn later, which shades the far fragment, then covers it (unless the GPU's own hidden
    /// surface removal takes it first).
    After,
    /// Both depths written by a pass before, the far surface testing `Equal` against them, writing none: the
    /// depth-equal main pass.
    Loaded,
}

impl Kill {
    pub(super) const ALL: [Self; 3] = [Self::Before, Self::After, Self::Loaded];
}

/// One shape's verdict with the killed pixel at one corner: whether the three pixels left held the same
/// values with the far fragment killed each way as with no occluder, and each draw's values (`x`'s dpdx,
/// dpdy, fwidth and `x`).
pub(super) struct Verdict {
    pub(super) shape: &'static str,
    pub(super) killed: (u32, u32),
    pub(super) whole: bool,
    /// Each way of killing it, whether it left the three pixels whole, and its values.
    pub(super) kills: Vec<(Kill, bool, Vec<[f32; 4]>)>,
    pub(super) open: Vec<[f32; 4]>,
}

/// Every shape's verdict with the killed pixel at each of the quad's four corners.
pub(super) fn verdicts(gpu: &GpuContext) -> Vec<Verdict> {
    let device = gpu.device();
    let color_format = wgpu::TextureFormat::Rgba32Float;
    let depth_format = wgpu::TextureFormat::Depth32Float;
    let extent = wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 };
    let texture = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    // The map the shadow-like shape compares against: cleared to 0.5 once.
    let map =
        texture(depth_format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
    let map_view = map.create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &map_view,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.5), store: wgpu::StoreOp::Store }),
            stencil_ops: None,
        }),
        ..Default::default()
    });
    gpu.queue().submit([encoder.finish()]);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    });
    // The stored shape's buffers.
    let storage = |contents: &[u8]| {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: contents.len() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue().write_buffer(&buffer, 0, contents);
        buffer
    };
    let lists = storage(&STORED_LISTS.iter().flat_map(|entry| entry.to_le_bytes()).collect::<Vec<_>>());
    let terms =
        storage(&STORED_TERMS.iter().flatten().flat_map(|value| value.to_le_bytes()).collect::<Vec<_>>());
    // The textured shape's map, every level written, and a sampler that filters between levels.
    let map_texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
        mip_level_count: TEXTURED_LEVELS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for level in 0..TEXTURED_LEVELS {
        let side = 16 >> level;
        gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo { mip_level: level, ..map_texture.as_image_copy() },
            &textured_level(level),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(side * 4),
                rows_per_image: Some(side),
            },
            wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        );
    }
    let map_texture_view = map_texture.create_view(&Default::default());
    let filter = device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        ..Default::default()
    });
    let read_only = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
            read_only(2),
            read_only(3),
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&map_view) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            wgpu::BindGroupEntry { binding: 2, resource: lists.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: terms.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&map_texture_view),
            },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&filter) },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    // A pipeline that writes depth by `Less`, or one that tests `Equal` and writes none; without a fragment
    // stage, one that writes depth alone (the depth-equal kill's earlier pass).
    let pipeline = |module: &wgpu::ShaderModule, vertex: &str, fragment: Option<&str>, equal: bool| {
        let targets = [Some(color_format.into())];
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(vertex),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(!equal),
                depth_compare: Some(if equal {
                    wgpu::CompareFunction::Equal
                } else {
                    wgpu::CompareFunction::Less
                }),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: fragment.map(|fragment| wgpu::FragmentState {
                module,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let color = texture(color_format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
    let depth = texture(depth_format, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let (color_view, depth_view) =
        (color.create_view(&Default::default()), depth.create_view(&Default::default()));
    let padded = (SIZE.0 * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(padded * SIZE.1),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut verdicts = Vec::new();
    for killed in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("killed fragments probe"),
            source: wgpu::ShaderSource::Wgsl(source(killed).into()),
        });
        let near = pipeline(&module, "vs_near", Some("fs_near"), false);
        let (near_depth, far_depth) =
            (pipeline(&module, "vs_near", None, false), pipeline(&module, "vs_far", None, false));
        for shape in LOOPED.into_iter().chain([STRAIGHT]) {
            let fragment = format!("fs_{shape}");
            let (far, far_equal) = (
                pipeline(&module, "vs_far", Some(&fragment), false),
                pipeline(&module, "vs_far", Some(&fragment), true),
            );
            let draw = |kill: Option<Kill>| -> Vec<[f32; 4]> {
                let mut encoder = device.create_command_encoder(&Default::default());
                let occlude = |pass: &mut wgpu::RenderPass<'_>, pipeline| {
                    pass.set_pipeline(pipeline);
                    pass.set_scissor_rect(killed.0, killed.1, 1, 1);
                    pass.draw(0..3, 0..1);
                    pass.set_scissor_rect(0, 0, SIZE.0, SIZE.1);
                };
                if kill == Some(Kill::Loaded) {
                    // The earlier pass: the near depth at the killed pixel, the far one at the rest.
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &depth_view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    });
                    pass.set_bind_group(0, &group, &[]);
                    occlude(&mut pass, &near_depth);
                    pass.set_pipeline(&far_depth);
                    pass.draw(0..3, 0..1);
                }
                {
                    let depth_load = if kill == Some(Kill::Loaded) {
                        wgpu::LoadOp::Load
                    } else {
                        wgpu::LoadOp::Clear(1.0)
                    };
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &color_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &depth_view,
                            depth_ops: Some(wgpu::Operations {
                                load: depth_load,
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    });
                    pass.set_bind_group(0, &group, &[]);
                    match kill {
                        Some(Kill::Before) => {
                            occlude(&mut pass, &near);
                            pass.set_pipeline(&far);
                            pass.draw(0..3, 0..1);
                        }
                        Some(Kill::After) => {
                            pass.set_pipeline(&far);
                            pass.draw(0..3, 0..1);
                            occlude(&mut pass, &near);
                        }
                        Some(Kill::Loaded) => {
                            pass.set_pipeline(&far_equal);
                            pass.draw(0..3, 0..1);
                        }
                        None => {
                            pass.set_pipeline(&far);
                            pass.draw(0..3, 0..1);
                        }
                    }
                }
                encoder.copy_texture_to_buffer(
                    color.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: &buffer,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(padded),
                            rows_per_image: Some(SIZE.1),
                        },
                    },
                    extent,
                );
                gpu.queue().submit([encoder.finish()]);
                buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                let texels = {
                    let mapped = buffer.get_mapped_range(..).expect("mapped");
                    mapped
                        .chunks_exact(padded as usize)
                        .flat_map(|row| {
                            row[..SIZE.0 as usize * 16].as_chunks::<16>().0.iter().map(|texel| {
                                let channels = texel.as_chunks::<4>().0;
                                [channels[0], channels[1], channels[2], channels[3]].map(f32::from_le_bytes)
                            })
                        })
                        .collect::<Vec<_>>()
                };
                buffer.unmap();
                texels
            };
            let open = draw(None);
            let killed_index = (killed.1 * SIZE.0 + killed.0) as usize;
            let left = |texels: &[[f32; 4]]| -> Vec<[u32; 4]> {
                let bits = |texel: &[f32; 4]| texel.map(f32::to_bits);
                texels
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| *index != killed_index)
                    .map(|(_, t)| bits(t))
                    .collect()
            };
            let kills: Vec<_> = Kill::ALL
                .into_iter()
                .map(|kill| {
                    let texels = draw(Some(kill));
                    (kill, left(&texels) == left(&open), texels)
                })
                .collect();
            let whole = kills.iter().all(|(_, whole, _)| *whole);
            verdicts.push(Verdict { shape, killed, whole, kills, open });
        }
    }
    verdicts
}

/// Whether the adapter runs a depth-killed fragment whole for its quad's derivatives: every looped shape, the
/// killed pixel at every corner and killed every way ([`Kill`]), leaves the other three pixels as they are
/// without the occluder.
pub(super) fn derivatives_read_a_killed_fragment_whole(gpu: &GpuContext) -> bool {
    verdicts(gpu).iter().filter(|verdict| LOOPED.contains(&verdict.shape)).all(|verdict| verdict.whole)
}
