//! GPU comparison harness for upper-sky irradiance. Probe only.
#![forbid(unsafe_code)]
use std::time::Instant;
mod device;
use device::{buffer, destination, draw, extent, strip_digest, texture, Gpu};

use wgpu::{self as w, BufferUsages as B, TextureFormat as F, TextureUsages as U};
mod checks;
mod project;
#[allow(dead_code)]
mod r8;
use checks::ARMS;
use project::{project, spectral, Packed, Sky};
struct Payload {
    sky: w::Buffer,
    view: w::Buffer,
    group: w::BindGroup,
}
impl Payload {
    fn new(gpu: &Gpu, pipe: &w::RenderPipeline) -> Self {
        let uniform = |size| buffer(&gpu.device, size, B::COPY_DST | B::UNIFORM);
        let sky = uniform(112);
        let view = uniform(16);
        let group = gpu.device.create_bind_group(&w::BindGroupDescriptor {
            label: None,
            layout: &pipe.get_bind_group_layout(0),
            entries: &[
                w::BindGroupEntry {
                    binding: 0,
                    resource: sky.as_entire_binding(),
                },
                w::BindGroupEntry {
                    binding: 1,
                    resource: view.as_entire_binding(),
                },
            ],
        });
        Self { sky, view, group }
    }
    fn write(&self, gpu: &Gpu, p: &Packed, w: u32, h: u32, axis: [f64; 2]) {
        let mut bytes = [0u8; 112];
        for (s, c) in bytes.chunks_exact_mut(4).zip(p) {
            s.copy_from_slice(&c.to_le_bytes());
        }
        gpu.queue.write_buffer(&self.sky, 0, &bytes);
        let view = [2. / w as f32, 2. / h as f32, axis[0] as f32, axis[1] as f32];
        for (s, c) in bytes.chunks_exact_mut(4).zip(view) {
            s.copy_from_slice(&c.to_le_bytes());
        }
        gpu.queue.write_buffer(&self.view, 0, &bytes[..16]);
    }
}
fn direction(i: u32, j: u32, w: u32, h: u32) -> [f64; 3] {
    let mut x = (2 * i) as f64 / w as f64 - 1.;
    let mut z = (2 * j) as f64 / h as f64 - 1.;
    let y = 1. - x.abs() - z.abs();
    if y < 0. {
        x += x.signum() * y;
        z += z.signum() * y;
    }
    let r = (x * x + y * y + z * z).sqrt();
    [x / r, y / r, z / r]
}
fn capture(gpu: &Gpu) {
    let fmt = F::Rgba32Float;
    let (w, h) = (128, 128);
    let target = texture(&gpu.device, w, h, fmt, U::COPY_SRC);
    let view = target.create_view(&Default::default());
    let dst = buffer(
        &gpu.device,
        w as u64 * h as u64 * 16,
        B::MAP_READ | B::COPY_DST,
    );
    for arm in ARMS {
        let pipe = gpu.pipeline(arm.ep(), fmt);
        let u = Payload::new(gpu, &pipe);
        let mut worst = 0f64;
        let mut lowest = 0f64;
        let mut count = 0usize;
        let mut sq = 0.;
        for y in [0., 2500., 8000.] {
            for s in [0., 0.01, 0.4, 0.99, 1.] {
                for axis in [[1., 0.], [0.6, -0.8], [-0.8, 0.6]] {
                    let p = project(Sky::new(y, s), arm.basis(), axis, spectral);
                    u.write(gpu, &p, w, h, axis);
                    let mut enc = gpu.device.create_command_encoder(&Default::default());
                    enc.clear_buffer(&dst, 0, None);
                    draw(&u.group, &mut enc, &pipe, &view);
                    enc.copy_texture_to_buffer(
                        target.as_image_copy(),
                        destination(&dst, 0, w * 16),
                        extent(w, h),
                    );
                    gpu.queue.submit([enc.finish()]);
                    let bytes = gpu.read(&dst);
                    assert_eq!(bytes.len(), (16 * w * h) as usize);
                    for (j, pixel) in bytes.chunks_exact(16).enumerate() {
                        let n = direction(j as u32 % w, j as u32 / w, w, h);
                        let t = arm.eval(&p, n, axis);
                        let f = |c: usize| {
                            f32::from_le_bytes(pixel[c * 4..c * 4 + 4].try_into().unwrap()) as f64
                        };
                        assert_eq!(f(3), 1.);
                        for (k, v) in t.into_iter().enumerate() {
                            let e = f(k) - v;
                            assert!(e.is_finite());
                            worst = worst.max(e.abs());
                            lowest = lowest.min(f(k));
                            count += 1;
                            sq += e * e;
                        }
                    }
                }
            }
        }
        println!(
            "{} readings {count} peak {worst:.9} rms {:.9} min {lowest:.9}",
            arm.ep(),
            (sq / count as f64).sqrt()
        );
        assert_eq!(count, 45 * 3 * (w * h) as usize);
        assert!(worst < 0.00001 && lowest >= -0.00001);
    }
}
fn bench(gpu: &Gpu) {
    let fmt = F::Rgba16Float;
    println!("width,height,round,slot,arm,batch,write_ns,encode_ns,submit_wait_ns,digest");
    for (w, h, n) in [(2560, 1440, 24), (1600, 740, 48)] {
        let target = texture(&gpu.device, w, h, fmt, U::COPY_SRC);
        let view = target.create_view(&Default::default());
        let dst = buffer(&gpu.device, 256 * n as u64, B::MAP_READ | B::COPY_DST);
        let pipes = ARMS.map(|a| gpu.pipeline(a.ep(), fmt));
        let params = pipes
            .each_ref()
            .map(|p| (0..n).map(|_| Payload::new(gpu, p)).collect::<Vec<_>>());
        let mut previous = [0; ARMS.len()];
        let rounds = 60;
        let last = (n - 1 + 3 * (rounds - 1)) as f64;
        for r in 0..rounds {
            let frames = (0..n)
                .map(|i| {
                    let t = (i + 3 * r) as f64;
                    let (s, c) = (0.053 * t).sin_cos();
                    let z = Sky::new((r % 3) as f64 * 2200. + 2.5 * i as f64, t / last);
                    (
                        [c, s],
                        ARMS.map(|a| project(z, a.basis(), [c, s], spectral)),
                    )
                })
                .collect::<Vec<_>>();
            for slot in 0..ARMS.len() {
                let k = (r / 2
                    + if r % 2 == 0 {
                        slot
                    } else {
                        ARMS.len() - 1 - slot
                    })
                    % ARMS.len();
                let arm = ARMS[k];
                let t = Instant::now();
                for (u, (axis, v)) in params[k].iter().zip(&frames) {
                    u.write(gpu, &v[k], w, h, *axis);
                }
                let write = t.elapsed().as_nanos();
                let t = Instant::now();
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                enc.clear_buffer(&dst, 0, None);
                for (i, u) in params[k].iter().enumerate() {
                    draw(&u.group, &mut enc, &pipes[k], &view);
                    let mut src = target.as_image_copy();
                    src.origin.x = w / 2 - 16;
                    src.origin.y = h / 3 + i as u32;
                    enc.copy_texture_to_buffer(
                        src,
                        destination(&dst, i as u64 * 256, 256),
                        extent(32, 1),
                    );
                }
                let buf = enc.finish();
                let encode = t.elapsed().as_nanos();
                let t = Instant::now();
                gpu.queue.submit([buf]);
                gpu.wait();
                let wait = t.elapsed().as_nanos();
                let digest = strip_digest(&gpu.read(&dst), n, true);
                assert_ne!(digest, previous[k]);
                previous[k] = digest;
                println!(
                    "{w},{h},{r},{slot},{},{n},{write},{encode},{wait},{digest:016x}",
                    arm.ep()
                );
            }
        }
    }
}
fn main() {
    let gpu = Gpu::open("D39 diffuse", include_str!("diffuse.wgsl"));
    match std::env::args().nth(1).as_deref() {
        Some("capture") => capture(&gpu),
        Some("bench") => bench(&gpu),
        _ => panic!("pass capture or bench"),
    }
}
