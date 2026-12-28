// Optional, display-only D39 control. See probe.py for the temporary locked build.
#![forbid(unsafe_code)]
use std::time::Instant;
mod device;
use device::{buffer, destination, draw, extent, strip_digest, texture, Gpu};

use wgpu::{self as w, BufferUsages as B, TextureFormat as F, TextureUsages as U};

#[allow(dead_code)]
mod r8;
mod score;

#[derive(Clone, Copy)]
struct Arm {
    name: &'static str,
    reader: &'static str,
    width: u32,
    height: u32,
    continuous: bool,
}
const fn arm(name: &'static str, reader: &'static str, small: bool, continuous: bool) -> Arm {
    let (width, height) = if small { (256, 3) } else { (200, 100) };
    Arm {
        name,
        reader,
        width,
        height,
        continuous,
    }
}
const ARMS: [Arm; 10] = [
    arm("original", "show_angular", false, false),
    arm("fast_sun", "show_angular", false, false),
    arm("remap", "show_remap", false, false),
    arm("abc", "show_abc", true, false),
    arm("dual", "show_dual", true, false),
    arm("dual_pack", "show_dual", true, false),
    arm("floor_pack", "show_floor", true, false),
    arm("air_remap", "show_remap", false, true),
    arm("air", "show_dual", true, true),
    arm("air_pack", "show_dual", true, true),
];

#[derive(Clone, Copy)]
struct Frame {
    altitude: f32,
    sun: f32,
    yaw: f32,
    pitch: f32,
}
impl Frame {
    fn uniform(self, width: f32, height: u32) -> [u8; 48] {
        assert!((0.0..=8000.0).contains(&self.altitude));
        assert!((0.0..=std::f32::consts::FRAC_PI_2).contains(&self.sun));
        assert!(self.yaw.is_finite() && self.pitch.is_finite());
        let (sn, cs) = self.sun.sin_cos();
        let step = sn * 3500.;
        let sum = |h: f32| {
            (0..8)
                .map(|i| (-(i as f32 + 0.5) * step / h).exp())
                .sum::<f32>()
        };
        let mean = |h: f64| {
            let rise = step as f64 * 8. / h;
            if rise == 0. {
                1.
            } else {
                (-(-rise).exp_m1() / rise) as f32
            }
        };
        let values = [
            self.altitude,
            sn,
            cs,
            step,
            sum(8000.),
            sum(1200.),
            mean(8000.),
            mean(1200.),
            width,
            height as f32,
            self.yaw,
            self.pitch,
        ];
        let mut bytes = [0; 48];
        for (dst, v) in bytes.chunks_exact_mut(4).zip(values) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        bytes
    }
}

fn sampler(gpu: &Gpu) -> w::Sampler {
    gpu.device.create_sampler(&w::SamplerDescriptor {
        min_filter: w::FilterMode::Linear,
        mag_filter: w::FilterMode::Linear,
        ..Default::default()
    })
}
struct Pair {
    table: w::TextureView,
    bake: w::RenderPipeline,
    show: w::RenderPipeline,
}
impl Pair {
    fn new(gpu: &Gpu, arm: Arm, format: F) -> Self {
        let table = texture(
            &gpu.device,
            arm.width,
            arm.height,
            F::Rgba16Float,
            U::TEXTURE_BINDING,
        );
        Self {
            table: table.create_view(&Default::default()),
            bake: gpu.pipeline(arm.name, F::Rgba16Float),
            show: gpu.pipeline(arm.reader, format),
        }
    }
    fn bindings(&self, gpu: &Gpu, sampler: &w::Sampler, uniform: &w::Buffer) -> [w::BindGroup; 2] {
        let bind = |p: &w::RenderPipeline, n: usize| {
            gpu.device.create_bind_group(&w::BindGroupDescriptor {
                label: None,
                layout: &p.get_bind_group_layout(0),
                entries: &[
                    w::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    w::BindGroupEntry {
                        binding: 1,
                        resource: w::BindingResource::Sampler(sampler),
                    },
                    w::BindGroupEntry {
                        binding: 2,
                        resource: w::BindingResource::TextureView(&self.table),
                    },
                ][..n],
            })
        };
        [bind(&self.bake, 1), bind(&self.show, 3)]
    }
    fn draw(
        &self,
        enc: &mut w::CommandEncoder,
        output: &w::TextureView,
        groups: &[w::BindGroup; 2],
        refresh: bool,
    ) {
        if refresh {
            draw(&groups[0], enc, &self.bake, &self.table);
        }
        draw(&groups[1], enc, &self.show, output);
    }
}

// Full RGBA32F captures in memory. Same RGBA16F tables as in the timed path.
enum Scene {
    Grid,
    Flight,
    Floor,
}
fn capture(gpu: &Gpu, scene: Scene) {
    let (w, h, mode) = match scene {
        Scene::Grid => (256, 192, -1.),
        Scene::Flight => (128, 40, -2.),
        Scene::Floor => (128, 16, -3.),
    };
    let linear = sampler(gpu);
    let pairs = ARMS.map(|a| Pair::new(gpu, a, F::Rgba32Float));
    let uniform = buffer(&gpu.device, 48, B::COPY_DST | B::UNIFORM);
    let groups = pairs.each_ref().map(|p| p.bindings(gpu, &linear, &uniform));
    let output = texture(&gpu.device, w, h, F::Rgba32Float, U::COPY_SRC);
    let view = output.create_view(&Default::default());
    let len = (w * h * 16) as u64;
    let dst = buffer(
        &gpu.device,
        len * ARMS.len() as u64,
        B::COPY_DST | B::MAP_READ,
    );
    let run = |frame: Frame| {
        gpu.queue.write_buffer(&uniform, 0, &frame.uniform(mode, h));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.clear_buffer(&dst, 0, None);
        for (i, pair) in pairs.iter().enumerate() {
            pair.draw(&mut enc, &view, &groups[i], true);
            enc.copy_texture_to_buffer(
                output.as_image_copy(),
                destination(&dst, i as u64 * len, w * 16),
                output.size(),
            );
        }
        gpu.queue.submit([enc.finish()]);
        gpu.read(&dst)
            .chunks_exact(16)
            .map(|pixel| {
                let [r, g, b, a]: [f32; 4] = std::array::from_fn(|i| {
                    f32::from_le_bytes(pixel[4 * i..4 * i + 4].try_into().unwrap())
                });
                assert_eq!(a, 1.);
                assert!([r, g, b].iter().all(|&v| v > 0. && v.is_finite()));
                [r as f64, g as f64, b as f64]
            })
            .collect::<Vec<_>>()
    };
    match scene {
        Scene::Grid => score::grid(run),
        Scene::Flight => score::flight(run),
        Scene::Floor => score::floor(run),
    }
}

// Fenced batch time. The verification strip includes an alpha sentinel per pixel.
fn bench(gpu: &Gpu) {
    let fmt = F::Rgba16Float;
    let linear = sampler(gpu);
    let pairs = ARMS.map(|a| Pair::new(gpu, a, fmt));
    println!("width,height,dynamic,round,slot,arm,batch,setup_ns,encode_ns,submit_wait_ns,digest");
    for (w, h, dynamic) in [
        (2560, 1440, true),
        (1600, 740, true),
        (512, 288, true),
        (2560, 1440, false),
        (1600, 740, false),
    ] {
        let n = if w > 1600 { 24 } else { 48 };
        let output = texture(&gpu.device, w, h, fmt, U::COPY_SRC);
        let view = output.create_view(&Default::default());
        let dst = buffer(&gpu.device, n as u64 * 256, B::COPY_DST | B::MAP_READ);
        let uniforms = (0..n)
            .map(|_| buffer(&gpu.device, 48, B::COPY_DST | B::UNIFORM))
            .collect::<Vec<_>>();
        let groups = pairs.each_ref().map(|p| {
            uniforms
                .iter()
                .map(|u| p.bindings(gpu, &linear, u))
                .collect::<Vec<_>>()
        });
        let mut prior = [None; ARMS.len()];
        for r in 0..6 * ARMS.len() {
            for slot in 0..ARMS.len() {
                let idx = (r / 2
                    + if r % 2 == 0 {
                        slot
                    } else {
                        ARMS.len() - 1 - slot
                    })
                    % ARMS.len();
                let begin = Instant::now();
                for (i, uniform) in uniforms.iter().enumerate() {
                    let yaw = ((8 * r + i) % 250) as f32 * 0.005;
                    let altitude = if dynamic {
                        (r % 3) as f32 * 2200. + i as f32 * 2.5
                    } else {
                        50.
                    };
                    let sun = if dynamic { yaw } else { 0.35 };
                    let frame = Frame {
                        altitude,
                        sun,
                        yaw,
                        pitch: yaw * 0.66,
                    };
                    gpu.queue
                        .write_buffer(uniform, 0, &frame.uniform(w as f32, h));
                }
                let ready = Instant::now();
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                enc.clear_buffer(&dst, 0, None);
                for (i, bind) in groups[idx].iter().enumerate() {
                    pairs[idx].draw(&mut enc, &view, bind, dynamic || i == 0);
                    let src = w::TexelCopyTextureInfo {
                        origin: w::Origin3d {
                            x: w / 2 + (i as u32 * 241) % (w / 3),
                            y: h / 2,
                            z: 0,
                        },
                        ..output.as_image_copy()
                    };
                    enc.copy_texture_to_buffer(
                        src,
                        destination(&dst, i as u64 * 256, 256),
                        extent(32, 1),
                    );
                }
                let command = enc.finish();
                let encoded = Instant::now();
                gpu.queue.submit([command]);
                gpu.wait();
                let waited = encoded.elapsed().as_nanos();
                let setup = (ready - begin).as_nanos();
                let encode = (encoded - ready).as_nanos();
                let digest = strip_digest(&gpu.read(&dst), n, false);
                assert_ne!(prior[idx].replace(digest), Some(digest), "stale readback");
                println!(
                    "{w},{h},{dynamic},{r},{slot},{},{n},{setup},{encode},{waited},{digest:016x}",
                    ARMS[idx].name
                );
            }
        }
    }
}

fn main() {
    let command = std::env::args().nth(1).expect("quality | flight | bench");
    let gpu = Gpu::open("D39 daylight", include_str!("sky.wgsl"));
    match command.as_str() {
        "quality" => {
            capture(&gpu, Scene::Grid);
            capture(&gpu, Scene::Floor);
        }
        "flight" => capture(&gpu, Scene::Flight),
        "bench" => bench(&gpu),
        _ => panic!("quality | flight | bench"),
    }
}
