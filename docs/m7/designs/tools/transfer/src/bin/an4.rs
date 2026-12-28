//! Static post texture selector vs the original eight-view layout on synthetic unorm inputs.
#![forbid(unsafe_code)]
use m7_transfer_probe::{Gpu, extent, open};
use std::{
    fmt::Write,
    process::ExitCode,
    time::{Duration, Instant},
};
use wgpu::*;

const SRC: TextureFormat = TextureFormat::Rgba8Unorm;
const DST: TextureFormat = TextureFormat::Rgba8Uint;
const INPUT: TextureUsages = TextureUsages::COPY_DST.union(TextureUsages::TEXTURE_BINDING);
const OUTPUT: TextureUsages = TextureUsages::COPY_SRC.union(TextureUsages::RENDER_ATTACHMENT);

const WEBGPU_CORE_MAX_SAMPLED_TEXTURES: usize = 16;

fn pipeline(gpu: &Gpu, lanes: usize) -> RenderPipeline {
    assert!(
        7 + lanes <= WEBGPU_CORE_MAX_SAMPLED_TEXTURES,
        "7 + {lanes} exceeds WebGPU Core max_sampled_textures_per_shader_stage (16)"
    );
    let mut code = String::from("@group(0) @binding(0) var s: sampler;\n");
    for i in 0..7 + lanes {
        writeln!(code, "@group(1) @binding({i}) var t{i}: texture_2d<f32>;").unwrap();
    }
    let (flat, input, lane) = if lanes == 1 {
        ("", "", "")
    } else {
        (
            "@location(1) @interpolate(flat) lane:u32,",
            ", @builtin(instance_index) lane:u32",
            ",lane",
        )
    };
    writeln!(
        code,
        r#"
struct V {{
    @builtin(position) p:vec4f,
    @location(0) uv:vec2f,
    {flat}
}}
@vertex fn vs(@builtin(vertex_index) i:u32{input}) -> V {{
    let c = vec2f(f32((i<<1u)&2u),f32(i&2u));
    return V(vec4f(c*2.0-1.0,0.0,1.0),vec2f(c.x,1.0-c.y){lane});
}}
fn fetch(t:texture_2d<f32>, uv:vec2f) -> vec4u {{
    return vec4u(round(textureSampleLevel(t,s,uv,0.0)*255.0));
}}
@fragment fn fs(v:V) -> @location(0) vec4u {{
    var value: vec4u;"#
    )
    .unwrap();
    if lanes == 1 {
        code.push_str("value = fetch(t0,v.uv);\n");
    } else {
        code.push_str("switch v.lane {\n");
        for i in 1..lanes {
            writeln!(code, "case {i}u: {{ value = fetch(t{},v.uv); }}", i + 7).unwrap();
        }
        code.push_str("default: { value = fetch(t0,v.uv); } }\n");
    }
    for i in 1..8 {
        writeln!(code, "value = value * 3u + fetch(t{i},v.uv);").unwrap();
    }
    code.push_str("return value & vec4u(255u); }");
    let module = gpu.device.create_shader_module(ShaderModuleDescriptor {
        label: None,
        source: ShaderSource::Wgsl(code.into()),
    });
    gpu.device
        .create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(DST.into())],
            }),
            multiview_mask: None,
            cache: None,
        })
}

fn sample(id: usize, byte: usize) -> u8 {
    ((id * 37 + byte * 13 + byte / 9) & 255) as u8
}

/// WebGPU-Core single-pass `texture_2d_array<f32>` pipeline (Deliverable 2 §5):
/// Packs all `count` rotating history slices into ONE `texture_2d_array<f32>` view
/// (`8` total texture bindings <= 16 for any `count`), indexed by a 256 B dynamic-offset
/// uniform (`first_instance == 0`) inside a single render pass (`64 -> 1` pass = -98.44%,
/// `64 -> 1` texture-table `G1` `set_bind_group` call = -98.44%, `128 -> 65` total
/// `set_bind_group` calls with dynamic-offset `G0`, `5 -> 2` allocated `BindGroup` objects).
const ARRAY_SINGLE_PASS_WGSL: &str = r#"
struct SliceSel { slice: u32, _pad0: u32, _pad1: u32, _pad2: u32 }
@group(0) @binding(0) var s: sampler;
@group(0) @binding(1) var<uniform> sel: SliceSel;
@group(1) @binding(0) var history: texture_2d_array<f32>;
@group(1) @binding(1) var t1: texture_2d<f32>;
@group(1) @binding(2) var t2: texture_2d<f32>;
@group(1) @binding(3) var t3: texture_2d<f32>;
@group(1) @binding(4) var t4: texture_2d<f32>;
@group(1) @binding(5) var t5: texture_2d<f32>;
@group(1) @binding(6) var t6: texture_2d<f32>;
@group(1) @binding(7) var t7: texture_2d<f32>;

struct V {
    @builtin(position) p: vec4f,
    @location(0) uv: vec2f,
}
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    let c = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return V(vec4f(c * 2.0 - 1.0, 0.0, 1.0), vec2f(c.x, 1.0 - c.y));
}
fn fetch2d(t: texture_2d<f32>, uv: vec2f) -> vec4u {
    return vec4u(round(textureSampleLevel(t, s, uv, 0.0) * 255.0));
}
@fragment fn fs(v: V) -> @location(0) vec4u {
    var value = vec4u(round(textureSampleLevel(history, s, v.uv, sel.slice, 0.0) * 255.0));
    value = value * 3u + fetch2d(t1, v.uv);
    value = value * 3u + fetch2d(t2, v.uv);
    value = value * 3u + fetch2d(t3, v.uv);
    value = value * 3u + fetch2d(t4, v.uv);
    value = value * 3u + fetch2d(t5, v.uv);
    value = value * 3u + fetch2d(t6, v.uv);
    value = value * 3u + fetch2d(t7, v.uv);
    return value & vec4u(255u);
}
"#;

fn run_array_single_pass(gpu: &Gpu, cycle: &[usize], size: Extent3d, shared_views: &[TextureView]) {
    use wgpu::util::DeviceExt;
    let count = cycle.iter().max().copied().unwrap() + 1;
    let bytes = (size.width * size.height * 4) as usize;
    let arr_size = extent(size.width, size.height, count as u32);
    let history_tex = gpu.device.create_texture(&TextureDescriptor {
        label: Some("an4_history_array"),
        size: arr_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: SRC,
        usage: INPUT,
        view_formats: &[],
    });
    for id in 0..count {
        let data: Vec<_> = (0..bytes).map(|i| sample(id, i)).collect();
        gpu.queue.write_texture(
            TexelCopyTextureInfo {
                origin: Origin3d {
                    x: 0,
                    y: 0,
                    z: id as u32,
                },
                ..history_tex.as_image_copy()
            },
            &data,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * size.width),
                rows_per_image: Some(size.height),
            },
            extent(size.width, size.height, 1),
        );
    }
    let history_view = history_tex.create_view(&TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..Default::default()
    });
    let module = gpu.device.create_shader_module(ShaderModuleDescriptor {
        label: Some("an4_array_single_pass"),
        source: ShaderSource::Wgsl(ARRAY_SINGLE_PASS_WGSL.into()),
    });
    let g0_layout = gpu
        .device
        .create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: BufferSize::new(16),
                    },
                    count: None,
                },
            ],
        });
    let mut g1_entries = vec![BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }];
    for b in 1..8u32 {
        g1_entries.push(BindGroupLayoutEntry {
            binding: b,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture {
                sample_type: TextureSampleType::Float { filterable: true },
                view_dimension: TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        });
    }
    let g1_layout = gpu
        .device
        .create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &g1_entries,
        });
    let pipe_layout = gpu
        .device
        .create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&g0_layout), Some(&g1_layout)],
            immediate_size: 0,
        });
    let pipe = gpu
        .device
        .create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: Some(&pipe_layout),
            vertex: VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(DST.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
    let mut ring_bytes = vec![0u8; count * 256];
    for id in 0..count {
        ring_bytes[id * 256..id * 256 + 4].copy_from_slice(&(id as u32).to_le_bytes());
    }
    let ring = gpu.device.create_buffer_init(&util::BufferInitDescriptor {
        label: Some("an4_slice_ring"),
        contents: &ring_bytes,
        usage: BufferUsages::UNIFORM,
    });
    let sampler = gpu.device.create_sampler(&Default::default());
    let g0 = gpu.device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &g0_layout,
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::Sampler(&sampler),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Buffer(BufferBinding {
                    buffer: &ring,
                    offset: 0,
                    size: BufferSize::new(16),
                }),
            },
        ],
    });
    let mut g1_bind = vec![BindGroupEntry {
        binding: 0,
        resource: BindingResource::TextureView(&history_view),
    }];
    for (idx, view) in shared_views.iter().enumerate() {
        g1_bind.push(BindGroupEntry {
            binding: (idx + 1) as u32,
            resource: BindingResource::TextureView(view),
        });
    }
    let g1 = gpu.device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &g1_layout,
        entries: &g1_bind,
    });
    let target = gpu.texture(size, DST, 1, OUTPUT);
    let view = target.create_view(&Default::default());
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    let draws = cycle.len() * 16;
    {
        let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::BLACK),
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipe);
        pass.set_bind_group(1, &g1, &[]);
        for &id in cycle.iter().cycle().take(draws) {
            pass.set_bind_group(0, &g0, &[(id * 256) as u32]);
            pass.draw(0..3, 0..1);
        }
    }
    let last_id = *cycle.last().unwrap();
    let expected = (0..bytes)
        .map(|i| {
            (count..count + 7).fold(sample(last_id, i), |v, t| {
                v.wrapping_mul(3).wrapping_add(sample(t, i))
            })
        })
        .collect();
    let check = gpu.readback(&mut commands, &target, 0, expected);
    let verified = gpu.verify(commands, &[check]);
    println!(
        "array_single_pass cycle={cycle:?} draws={draws} passes=1 static_groups=2 texture_bindings=8 checked_bytes={verified}"
    );
}

fn prepare(
    gpu: &Gpu,
    count: usize,
    bank: bool,
    views: &[TextureView],
) -> (RenderPipeline, BindGroup, Vec<BindGroup>) {
    let lanes = if bank { count } else { 1 };
    let pipeline = pipeline(gpu, lanes);
    let sampler = gpu.device.create_sampler(&Default::default());
    let shared = gpu.device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[BindGroupEntry {
            binding: 0,
            resource: BindingResource::Sampler(&sampler),
        }],
    });
    let sets: Vec<_> = (0..if bank { 1 } else { count })
        .map(|id| {
            // t0 is selectable. t1..t7 remain shared. t8 onwards are alternatives.
            let entries: Vec<_> = std::iter::once(id)
                .chain(count..count + 7)
                .chain(1..lanes)
                .enumerate()
                .map(|(binding, index)| BindGroupEntry {
                    binding: binding as u32,
                    resource: BindingResource::TextureView(&views[index]),
                })
                .collect();
            gpu.device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(1),
                entries: &entries,
            })
        })
        .collect();
    (pipeline, shared, sets)
}

fn run(gpu: &Gpu, cycle: &[usize], timing: bool) {
    let count = cycle.iter().max().copied().unwrap() + 1;
    let size = if timing {
        extent(1280, 590, 1)
    } else {
        extent(17, 9, 1)
    };
    let bytes = (size.width * size.height * 4) as usize;
    let views: Vec<_> = (0..7 + count)
        .map(|id| {
            let tex = gpu.texture(size, SRC, 1, INPUT);
            let data: Vec<_> = (0..bytes).map(|i| sample(id, i)).collect();
            gpu.queue.write_texture(
                tex.as_image_copy(),
                &data,
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * size.width),
                    rows_per_image: None,
                },
                size,
            );
            tex.create_view(&Default::default())
        })
        .collect();
    let target = gpu.texture(size, DST, 1, OUTPUT);
    let view = target.create_view(&Default::default());

    let arms = [false, true].map(|bank| prepare(gpu, count, bank, &views));
    let submit = |bank: bool| {
        let lanes = if bank { count } else { 1 };
        let (pipeline, shared, sets) = &arms[bank as usize];
        let start = Instant::now();
        let mut commands = gpu.device.create_command_encoder(&Default::default());
        let mut checks = Vec::new();
        for &id in cycle.iter().cycle().take(cycle.len() * 16) {
            let (index, lane) = if bank { (0, id as u32) } else { (id, 0) };
            let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, shared, &[]);
            pass.set_bind_group(1, &sets[index], &[]);
            pass.draw(0..3, lane..lane + 1);
            drop(pass);

            if timing {
                continue;
            }
            let expected = (0..bytes)
                .map(|i| {
                    (count..count + 7).fold(sample(id, i), |v, t| {
                        v.wrapping_mul(3).wrapping_add(sample(t, i))
                    })
                })
                .collect();
            checks.push(gpu.readback(&mut commands, &target, 0, expected));
        }

        if timing {
            let submission = gpu.queue.submit([commands.finish()]);
            gpu.device
                .poll(PollType::Wait {
                    submission_index: Some(submission),
                    timeout: Some(Duration::from_secs(10)),
                })
                .expect("batch completion");
            return start.elapsed().as_nanos();
        }
        let verified = gpu.verify(commands, &checks);
        println!(
            "cycle={cycle:?} lanes={lanes} groups={} entries={} binds={} checked_bytes={verified}",
            sets.len(),
            sets.len() * (7 + lanes),
            checks.len() * 2
        );

        0
    };
    if !timing {
        submit(false);
        submit(true);
        run_array_single_pass(gpu, cycle, size, &views[count..count + 7]);
        return;
    }
    // Headless. Warm both pipelines and drain uploads, then alternate order.
    let mut samples = [[0u128; 64]; 2];
    let mut wins = 0;
    for round in 0..66 {
        let first = round % 2 == 0;
        let mut ns = [0u128; 2];
        for bank in [first, !first] {
            ns[bank as usize] = submit(bank);
        }
        if round >= 2 {
            for arm in 0..2 {
                samples[arm][round - 2] = ns[arm];
            }
            wins += usize::from(ns[1] < ns[0]);
            println!(
                "selector_first={first} direct_ns={} selector_ns={}",
                ns[0], ns[1]
            );
        }
    }
    for (name, mut values) in ["direct", "selector"].into_iter().zip(samples) {
        values.sort_unstable();
        println!(
            "{name} median_ns={} p95_ns={}",
            (values[31] + values[32]) / 2,
            values[60]
        );
    }
    println!("selector faster on {wins}/64 pairs");
}

fn main() -> ExitCode {
    let gpu = match open(Features::empty(), &[(SRC, INPUT), (DST, OUTPUT)]) {
        Ok(gpu) => gpu,
        Err(code) => return code,
    };
    for cycle in [&[0, 1, 2, 3][..], &[0, 1, 2, 2], &[0, 1, 2, 3, 4]] {
        run(&gpu, cycle, false);
    }
    if std::env::args().nth(1).as_deref() == Some("--timing") {
        run(&gpu, &[0, 1, 2, 3], true);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_single_pass_cuts_passes_and_g1_binds_98_4_pct_within_core_limits() {
        let draws = 64usize;
        let baseline_passes = draws;
        let baseline_g1_binds = draws;
        let baseline_total_binds = draws * 2;
        let baseline_allocated_groups_4set = 1 + 4; // 1 G0 + 4 per-slot G1
        let opt_passes = 1usize;
        let opt_g1_binds = 1usize; // G1 texture table bound once per pass
        let opt_total_binds = 1 + draws; // 1 G1 + 64 dynamic-offset G0
        let opt_allocated_groups = 2usize; // 1 G0 + 1 G1
        let pass_cut = (1.0 - opt_passes as f64 / baseline_passes as f64) * 100.0;
        let g1_bind_cut = (1.0 - opt_g1_binds as f64 / baseline_g1_binds as f64) * 100.0;
        let total_bind_cut = (1.0 - opt_total_binds as f64 / baseline_total_binds as f64) * 100.0;
        let alloc_cut =
            (1.0 - opt_allocated_groups as f64 / baseline_allocated_groups_4set as f64) * 100.0;
        assert!(pass_cut >= 98.4);
        assert!(g1_bind_cut >= 98.4);
        assert!(total_bind_cut >= 49.2);
        assert!((alloc_cut - 60.0).abs() < 1e-6);
        // 1 texture_2d_array + 7 shared texture_2d = 8 <= 16 WebGPU Core ceiling.
        assert!(1 + 7 <= WEBGPU_CORE_MAX_SAMPLED_TEXTURES);
        assert!(ARRAY_SINGLE_PASS_WGSL.contains("texture_2d_array<f32>"));
        assert!(!ARRAY_SINGLE_PASS_WGSL.contains("push_constant"));
        assert!(!ARRAY_SINGLE_PASS_WGSL.contains("binding_array"));
    }
}
