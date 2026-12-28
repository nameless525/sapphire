//! BI5b precision diagnostic. Keep the same signed march and input guards,
//! including the 65504 ceiling. Only the Integrated format changes.
#![forbid(unsafe_code)]

pub mod fog;
use fog::{EDGES, H, Mode, W, control};
use m7_transfer_probe::open;
use std::process::ExitCode;
use wgpu::{Features, ShaderModuleDescriptor, ShaderSource, TextureFormat};

const FORMAT: TextureFormat = TextureFormat::Rgba32Float;
const ENERGY: f64 = 0.00005;
const TRANSMITTANCE: f64 = 0.00251;

fn main() -> ExitCode {
    let gpu = match open(Features::empty(), &[(FORMAT, EDGES)]) {
        Ok(gpu) => gpu,
        Err(skip) => return skip,
    };
    let rays = control::fixtures();
    let input = fog::inputs(&gpu, &rays);
    let source = include_str!("fog.wgsl").replace("rgba16float", "rgba32float");
    let shader = gpu.device.create_shader_module(ShaderModuleDescriptor {
        label: Some("dense RGBA32F diagnostic"),
        source: ShaderSource::Wgsl(source.into()),
    });
    // Logical bytes for one view. This format cannot borrow RGBA16F DoF T0.
    println!(
        "RGBA32F extent={}x{} integrated_bytes={} extra_vs_half={} full_view_max_evals={}",
        W * 7,
        H * 7,
        W * H * 49 * 16,
        W * H * 49 * 8,
        W * H * 48
    );
    let observed = fog::run(&gpu, &shader, &rays, &input, Mode::Dense, FORMAT);
    let mut peak = [0f64; 4];
    let mut accepted = 0;
    for (ray, edges) in rays.iter().zip(observed.as_chunks::<49>().0) {
        let reference = control::reference(Mode::Dense, ray);
        if reference.fault != 0 {
            continue;
        }
        accepted += 1;
        for (z, (stored, exact)) in edges.iter().zip(reference.edges).enumerate() {
            for k in 0..4 {
                let error = if k == 3 {
                    (stored[k] - exact[k]).abs()
                } else if exact[k] == 0. {
                    assert_eq!(stored[k], 0., "{} edge {z} channel {k}", ray.0);
                    0.
                } else {
                    (stored[k] / exact[k] - 1.).abs()
                };
                peak[k] = peak[k].max(error);
                assert!(
                    error <= if k == 3 { TRANSMITTANCE } else { ENERGY },
                    "{} edge {z} channel {k} error {error}",
                    ray.0
                );
            }
        }
        // The green-only fixtures have one active slice and a constant tail.
        let (key, k) = match ray.0 {
            "haze" | "weak" => (ray.0, 0),
            "amplified" => ("green_0.10", 1),
            "lost" => ("green_0.09", 1),
            _ => continue,
        };
        let exact = reference.edges[48][k];
        let got = edges[48][k];
        println!(
            "  {key} stored={got} f64={exact} relative={:+.9}%",
            (got / exact - 1.) * 100.
        );
    }
    println!(
        "PASS direct_precision accepted_inputs={accepted} edges_per_input=49 peak_relative_rgb_pct={:.9?} limit_pct={} peak_abs_T={:.10} limit_T={TRANSMITTANCE}",
        peak[..3].iter().map(|e| 100. * e).collect::<Vec<_>>(),
        ENERGY * 100.,
        peak[3]
    );
    ExitCode::SUCCESS
}

#[test]
fn recorded_dense_endpoints_and_storage() {
    // Compare the same shader and f32 fixture inputs on this device. Neither
    // the sign of half rounding nor the measured f32 error is portable.
    let half = include_str!("../../fog_m5.txt")
        .split("PASS dense ")
        .nth(1)
        .unwrap();
    let full = include_str!("../../fog_float_m5.txt");
    let value = |text: &str, label: &str| -> f64 {
        text.split_once(label)
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    };
    let bytes = W * H * 49 * FORMAT.block_copy_size(None).unwrap() as usize;
    assert_eq!(value(full, "integrated_bytes="), bytes as f64);
    assert_eq!(value(full, "extra_vs_half="), (bytes / 2) as f64);
    let rays = control::fixtures();
    for (key, field, channel) in [
        ("haze", "haze rgb=", 0),
        ("weak", "weak=", 0),
        ("amplified", "green_0.10=", 1),
        ("lost", "green_0.09=", 1),
    ] {
        let ray = rays.iter().find(|r| r.0 == key).unwrap();
        let exact = control::reference(Mode::Dense, ray).edges[48][channel];
        assert!((value(half, field) / exact - 1.).abs() > ENERGY);
        assert!((value(full, field) / exact - 1.).abs() <= ENERGY);
    }
    assert!(value(full, "peak_abs_T=") <= TRANSMITTANCE);
}
