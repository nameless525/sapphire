//! BI5b direct column readback. No temporal reuse, receiver or timing.
#![forbid(unsafe_code)]

#[path = "fog/control.rs"]
pub mod control;
use control::{Ray, Reference};
use m7_transfer_probe::{Gpu, extent, open};
use std::process::ExitCode;
use wgpu::{util::DeviceExt, *};

pub const W: usize = 128;
pub const H: usize = 72;
const USAGE: TextureUsages = TextureUsages::STORAGE_BINDING
    .union(TextureUsages::TEXTURE_BINDING)
    .union(TextureUsages::COPY_SRC)
    .union(TextureUsages::COPY_DST);
pub const EDGES: TextureUsages = USAGE.union(TextureUsages::RENDER_ATTACHMENT);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Matched,
    Fresh,
    Dense,
}

fn atlas(
    gpu: &Gpu,
    cols: usize,
    rows: usize,
    format: TextureFormat,
    usage: TextureUsages,
) -> Texture {
    let size = extent((W * cols) as u32, (H * rows) as u32, 1);
    let tex = gpu.texture(size, format, 1, usage);
    let pitch = size.width * format.block_copy_size(None).unwrap();
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &vec![0xff; (pitch * size.height) as usize],
        TexelCopyBufferLayout {
            bytes_per_row: Some(pitch),
            ..Default::default()
        },
        size,
    );
    tex
}

fn diagnostic(x: usize, y: usize, fault: u32) -> u32 {
    let mut morton = 0;
    for bit in 0..4 {
        morton |= ((x >> bit) & 1) << (2 * bit);
        morton |= ((y >> bit) & 1) << (2 * bit + 1);
    }
    let lane = ((x ^ y) & 1) * 64 + ((morton & 127) >> 1);
    ((lane as u32 + 1) << 8) | fault
}

fn half(bits: u16) -> f64 {
    let e = (bits >> 10) & 31;
    assert_ne!(e, 31, "nonfinite or untouched RGBA16F channel");
    let m = f64::from(bits & 1023);
    let magnitude = if e == 0 {
        m / 16777216.
    } else {
        (1024. + m) * 2f64.powi(i32::from(e) - 25)
    };
    if bits & 32768 == 0 {
        magnitude
    } else {
        -magnitude
    }
}

// WGSL Trace has 16-byte alignment and 32-byte stride. The first row
// captures one f32 prefix and explicit half encoding per distinct input.
const TRACE: usize = 32;
const STATUS: usize = W * H * 4;

fn halves(bytes: &[u8]) -> [f64; 4] {
    std::array::from_fn(|i| half(u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]])))
}

fn floats(bytes: &[u8]) -> [f64; 4] {
    std::array::from_fn(|k| f32::from_le_bytes(bytes[4 * k..4 * k + 4].try_into().unwrap()) as f64)
}

// Storage and explicit packing need not choose the same neighbor. Require
// exact matches on representable values, including neutral RGB and tail T.
fn adjacent(raw: f64, stored: f64) -> bool {
    let step = 2f64.powi((raw.abs().log2().floor() as i32).max(-14) - 10);
    stored == (raw / step).floor() * step || stored == (raw / step).ceil() * step
}

fn validate_traces(
    bytes: &[u8],
    rays: &[Ray],
    refs: &[Reference],
    mode: Mode,
) -> Vec<([f64; 4], [f64; 4])> {
    bytes
        .as_chunks::<TRACE>()
        .0
        .iter()
        .enumerate()
        .map(|(i, trace)| {
            let (id, z) = (i / 49, i % 49);
            let raw = floats(trace);
            let encoded = halves(&trace[16..]);
            for (k, e) in refs[id].edges[z].into_iter().enumerate() {
                // Fixture check for f32 arithmetic before storage. Allow 100
                // single-rounding units over 48 steps, and flush of subnormals.
                let mut limit = if e == 0. {
                    0.
                } else {
                    e.abs() * 0.000006 + f32::MIN_POSITIVE as f64
                };
                // Adding the second slice to the packed foreground rounds the
                // pair at 132.5 before subtraction. Half an f32 step is 2^-17.
                if rays[id].0 == "foreground" && mode != Mode::Dense && k != 3 && z >= 2 {
                    limit += 1. / 131072.;
                }
                assert!(
                    (raw[k] - e).abs() <= limit,
                    "{mode:?} {} edge {z} channel {k}: {} vs {e}, f32 limit {limit}",
                    rays[id].0,
                    raw[k]
                );
                assert!(adjacent(raw[k], encoded[k]));
            }
            (raw, encoded)
        })
        .collect()
}

pub fn run(
    gpu: &Gpu,
    shader: &ShaderModule,
    rays: &[Ray],
    input: &Buffer,
    mode: Mode,
    format: TextureFormat,
) -> Vec<[f64; 4]> {
    let (name, tiles) = match mode {
        Mode::Matched => ("matched", 60),
        Mode::Fresh => ("fresh", 48),
        Mode::Dense => ("dense", 0),
    };
    let pipeline = gpu
        .device
        .create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some(name),
            layout: None,
            module: shader,
            entry_point: Some(name),
            compilation_options: Default::default(),
            cache: None,
        });
    let integrated = atlas(gpu, 7, 7, format, EDGES);
    let stride = format.block_copy_size(None).unwrap() as usize;
    let history = (tiles != 0).then(|| atlas(gpu, 4, tiles / 4, TextureFormat::R32Uint, USAGE));
    let status = gpu.device.create_buffer(&BufferDescriptor {
        label: None,
        size: (STATUS + TRACE * rays.len() * 49) as u64,
        mapped_at_creation: false,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
    });
    let iv = integrated.create_view(&Default::default());
    let hv = history.as_ref().map(|t| t.create_view(&Default::default()));
    let mut entries = vec![
        BindGroupEntry {
            binding: 0,
            resource: input.as_entire_binding(),
        },
        BindGroupEntry {
            binding: 1,
            resource: status.as_entire_binding(),
        },
        BindGroupEntry {
            binding: 2,
            resource: BindingResource::TextureView(&iv),
        },
    ];
    if let Some(view) = &hv {
        entries.push(BindGroupEntry {
            binding: 3,
            resource: BindingResource::TextureView(view),
        });
    }
    let group = gpu.device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = commands.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((W / 16) as u32, (H / 8) as u32, 1);
    }
    let refs: Vec<Reference> = rays.iter().map(|r| control::reference(mode, r)).collect();
    let case = |x: usize, y: usize| ((y % H) * (W + 1) + x % W) % rays.len();
    let mut diagnostics = Vec::new();
    let mut guards = [0usize; 4];
    for y in 0..H {
        for x in 0..W {
            let fault = refs[case(x, y)].fault;
            guards[fault as usize] += 1;
            diagnostics.extend(diagnostic(x, y, fault).to_le_bytes());
        }
    }
    diagnostics.resize(status.size() as usize, 0);
    let mut checks = vec![
        gpu.read_buffer(&mut commands, &status, diagnostics),
        gpu.readback(&mut commands, &integrated, 0, vec![0; W * H * 49 * stride]),
    ];
    if let Some(h) = history {
        let mut expected = Vec::with_capacity(W * H * tiles * 4);
        for y in 0..H * (tiles / 4) {
            for x in 0..W * 4 {
                let tile = (y / H) * 4 + x / W;
                expected.extend(refs[case(x, y)].words[tile].to_le_bytes());
            }
        }
        checks.push(gpu.readback(&mut commands, &h, 0, expected));
    }
    let mut observed = vec![None; rays.len() * 49];
    let mut max_error = 0f64;
    let mut count = 0;
    let mut traces = Vec::new();
    let mut differing = 0;
    gpu.compare_rows(commands, &checks, |check, y, actual, expected| {
        if check != 1 {
            let n = if check == 0 {
                traces = validate_traces(&actual[STATUS..], rays, &refs, mode);
                STATUS
            } else {
                actual.len()
            };
            if let Some(i) = actual[..n].iter().zip(expected).position(|(a, b)| a != b) {
                panic!(
                    "{name} check {check}, row {y} byte {i}: got {}, expected {}",
                    actual[i], expected[i]
                );
            }
            return;
        }
        for (x, bytes) in actual.chunks_exact(stride).enumerate() {
            let id = case(x, y);
            let z = (y / H) * 7 + x / W;
            let edge = refs[id].edges[z];
            let got = match format {
                TextureFormat::Rgba16Float => halves(bytes),
                TextureFormat::Rgba32Float => floats(bytes),
                _ => unreachable!(),
            };
            let (raw, explicit) = traces[id * 49 + z];
            for k in 0..4 {
                assert!(
                    if format == TextureFormat::Rgba32Float {
                        got[k] == raw[k]
                    } else {
                        adjacent(raw[k], got[k])
                    },
                    "{name} {} ({x},{y}) edge {z} channel {k}: stored {} vs raw {}",
                    rays[id].0,
                    got[k],
                    raw[k]
                );
                max_error = max_error.max((got[k] - edge[k]).abs());
                differing += usize::from(got[k] != explicit[k]);
            }
            // Repeated columns must agree, even across groups.
            assert_eq!(*observed[id * 49 + z].get_or_insert(got), got);
            count += 1;
        }
    });
    assert_eq!(count, W * H * 49);
    let last = |key| rays.iter().position(|r| r.0 == key).unwrap() * 49 + 48;
    let sample = |key| observed[last(key)].unwrap();
    let neutral = last("neutral");
    assert!(
        observed[neutral - 48..=neutral]
            .iter()
            .all(|v| v.unwrap()[..3] == [0.; 3])
    );
    let [haze, _, _, t] = sample("haze");
    let exact = (-48f64 / 2048.).exp();
    let (raw, packed) = traces[last("haze")];
    let [accepted, depth, scatter, prefix] = guards;
    let rejected = W * H - accepted;
    println!(
        "PASS {name} columns={} rejected={rejected} edges={count} seed_words={} max_abs_vs_mode_f64={max_error:.9}",
        W * H,
        W * H * tiles
    );
    println!(
        "  guards depth={depth} scatter={scatter} prefix={prefix} traces={}",
        traces.len()
    );
    println!(
        "  neutral_rgb=0 all_edges=49 storage_vs_pack_different_channels={differing}/{}",
        count * 4
    );
    println!(
        "  haze_f32 rgb={} T={} pack2x16float rgb={} T={}",
        raw[0], raw[3], packed[0], packed[3]
    );
    println!(
        "  haze rgb={haze} T={t} relative_rgb={:+.5}% abs_T={:.7}",
        (haze / (1. - exact) - 1.) * 100.,
        (t - exact).abs()
    );
    println!(
        "  shadow={:?} foreground={} weak={} tiny={} green_0.10={} green_0.09={}",
        &sample("shadow")[..3],
        sample("foreground")[0],
        sample("weak")[0],
        sample("tiny")[0],
        sample("amplified")[1],
        sample("lost")[1]
    );
    observed.into_iter().map(Option::unwrap).collect()
}

pub fn inputs(gpu: &Gpu, rays: &[Ray]) -> Buffer {
    assert!(rays.len() <= W);
    gpu.device.create_buffer_init(&util::BufferInitDescriptor {
        label: None,
        contents: &control::inputs(rays),
        usage: BufferUsages::STORAGE,
    })
}

pub fn main() -> ExitCode {
    let gpu = match open(
        Features::empty(),
        &[
            (TextureFormat::Rgba16Float, EDGES),
            (TextureFormat::R32Uint, USAGE),
        ],
    ) {
        Ok(gpu) => gpu,
        Err(skip) => return skip,
    };
    let rays = control::fixtures();
    let input = inputs(&gpu, &rays);
    let shader = gpu.device.create_shader_module(include_wgsl!("fog.wgsl"));
    for mode in [Mode::Matched, Mode::Fresh, Mode::Dense] {
        run(
            &gpu,
            &shader,
            &rays,
            &input,
            mode,
            TextureFormat::Rgba16Float,
        );
    }
    ExitCode::SUCCESS
}

#[test]
fn morton_bijection_and_half_neighbors() {
    let mut seen = [false; 128];
    for y in 0..8 {
        for x in 0..16 {
            let lane = (diagnostic(x, y, 0) as usize >> 8) - 1;
            assert_eq!(lane / 64, (x + y) % 2);
            assert!(!seen[lane]);
            seen[lane] = true;
        }
    }
    for bits in 0..=0x7bff {
        let v = half(bits);
        assert!(adjacent(v, v) && adjacent(-v, -v));
        if bits > 0 {
            let lower = half(bits - 1);
            assert!(!adjacent(v, lower));
            assert!(adjacent((v + lower) / 2., lower));
            assert!(adjacent(-(v + lower) / 2., -v));
        }
    }
}

#[test]
fn fixture_contract_and_recorded_storage_witness() {
    let rays = control::fixtures();
    assert_eq!(rays.len(), 33);
    assert_eq!(control::inputs(&rays).len(), rays.len() * (16 + 48 * 64));
    let capture = include_str!("../../fog_m5.txt");
    for mode in [Mode::Matched, Mode::Fresh, Mode::Dense] {
        let mut counts = [0; 4];
        for ray in &rays {
            let result = control::reference(mode, ray);
            counts[result.fault as usize] += 1;
            match ray.0 {
                "shadow" => assert!(result.edges[1][0] < 0. && result.edges[1][2] > 0.),
                "neutral" => assert!(result.edges.iter().all(|v| v[..3] == [0.; 3])),
                "haze" => assert_eq!(result.edges[48][3] == 1., mode == Mode::Matched),
                "lost" => assert_eq!(result.edges[1][1] > 0., mode == Mode::Dense),
                _ => {}
            }
        }
        assert_eq!(
            counts,
            if mode == Mode::Dense {
                [27, 4, 0, 2]
            } else {
                [27, 4, 1, 1]
            }
        );
    }
    // The checked-in device result is evidence for this run only. Another
    // Metal implementation may select another adjacent representable value.
    assert_eq!(
        capture
            .matches("columns=9216 rejected=1677 edges=451584")
            .count(),
        3
    );
    assert_eq!(
        capture
            .matches("  haze rgb=0.023162841796875 T=0.9765625 ")
            .count(),
        2
    );
    assert!(capture.contains("pack2x16float rgb=0.0231781005859375 T=0.97705078125"));
}

#[test]
fn neg_zero_tau_canonicalized_without_lane_overflow_or_fault() {
    // Mirrors fog.wgsl PROTO-C01 & PROTO-H01 fixes:
    // - bad_depth() and bad_scatter() compare words, so no float fold can undo them
    // - encode() uses round_ties_even() matching WGSL round()
    // - rgb9e5() uses round_ties_even() clamped to 511 avoiding 0.49999997 + 0.5 == 1.0
    let bad = |x: f32, limit: f32| -> bool {
        let magnitude = x.to_bits() & 0x7fff_ffff;
        magnitude > limit.to_bits() || ((x.to_bits() as i32) < 0 && magnitude != 0)
    };
    let bad_depth = |tau: f32| bad(tau, 496.0);
    let encode = |tau: f32| -> u32 {
        let bits = tau.to_bits() & 0x7fff_ffff;
        let e = 1i32.max((bits >> 23) as i32 - 120);
        let pow2 = f32::from_bits(((11 - e + 127) as u32) << 23);
        255u32.min(((e - 1) as u32) * 16 + (tau * pow2).round_ties_even() as u32)
    };
    let neg_zero = -0.0f32;
    assert_eq!(neg_zero.to_bits(), 0x8000_0000);
    assert!(!bad_depth(neg_zero));
    assert!(!bad_depth(0.0));
    assert!(!bad_depth(496.0));
    assert!(bad_depth(-1e-30));
    assert!(bad_depth(497.0));
    assert!(bad_depth(f32::NAN));
    assert!(bad_depth(f32::INFINITY));
    assert_eq!(encode(neg_zero), 0);
    assert_eq!(encode(0.0), 0);
    assert_eq!(encode(496.0), 255);
    assert_eq!(encode(16.5 / 1024.0), 16); // ties-to-even matches WGSL round()
    assert!(encode(neg_zero) <= 255);
    assert!(!bad(neg_zero, 65408.0));
    assert!(!bad(65408.0, 65408.0));
    assert!(bad(-1.0, 65408.0));
    assert!(bad(f32::NAN, 65408.0));
    // Every float fold of the old `x + 0.0` cure must stay out of the shader.
    let source = include_str!("fog.wgsl");
    let code: String = source.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
    assert!(!code.contains("+ 0.0") && !code.contains("+ vec3f(0.0)"));
    // 0.5 - 1 ULP must round to 0, not 1 (the + 0.5 bug)
    let below_half = f32::from_bits(0.5f32.to_bits() - 1);
    assert_eq!(below_half.round_ties_even() as u32, 0);
}
