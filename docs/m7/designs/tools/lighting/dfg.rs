//! R11 isotropic split sum. Only the two f32 mappings have shader counterparts.
//! Integration, table construction, controls and quality tests run offline.
use super::{det_sqrt_f32, det_sqrt_f64, f16_bits_to_f32, f32_to_f16_bits};
use std::io::{self, BufWriter, Write};
use std::path::Path;

/// Fit loss L = 1 - E and conditional Fresnel C = B / E, so A and B share energy.
/// Two divisions. For finite inputs on the clamped domain the denominators are
/// positive (see the Bernstein certificate in test_m7_pbr_workflows.py).
#[inline]
pub(super) fn dfg_analytic_ml_v2(nov: f32, roughness: f32) -> [f32; 2] {
    let v = nov.clamp(0.0, 1.0);
    let r = roughness.clamp(0.045, 1.0);
    let a = r * r;
    let a2 = a * a;
    let v2 = v * v;
    let ne = v * a2 * (0.628696292 + 4.25187708 * a2);
    let de = v2 * v * (1.0 + v * (-1.41552736 + 0.94125358 * v) + a * (4.80014699 - 4.08310985 * v))
        + a2 * (v * (2.36061426 + v * (-9.76254794 + 5.00126168 * v) + 7.00964889 * a)
            + a * (2.62160206 + a * (-3.29315308 + 1.84232923 * a)));
    let e = 1.0 - ne / de;
    let x = 1.0 - v;
    let x2 = x * x;
    let nc = v2 * (1.00654361 - 0.997710497 * v)
        + a * (0.00051479184 + v * (3.30815090 + v * (-6.33318454 + 5.66634840 * v))
            + a * (5.43379139 + a * (-4.31367415 + 2.36432023 * a) + 15.8455387 * v2));
    let dc = v2 + a * (3.33479612 * v + a * (5.79895817 + 69.93591135 * a));
    let b = e * (x2 * x2 * nc / dc).clamp(0.0, 1.0);
    [e - b, b]
}

/// Averages a broad view coordinate with one resolving v ~ alpha at every r.
/// The y parabola spends extra rows near polished surfaces. Both ends are knots.
#[inline]
fn warped_xy(nov: f32, roughness: f32) -> [f32; 2] {
    let r = roughness.clamp(0.045, 1.0);
    let s = det_sqrt_f32(nov.clamp(0.0, 1.0));
    let t = (r - 0.045) * (1.0 / 0.955);
    let x = 0.5 * s * (1.0 + (1.0 + r) / (s + r));
    let y = 0.5 * t * (3.0 - t);
    [x, y]
}

fn unwarp(x: f64, y: f64) -> (f64, f64) {
    let t = 4.0 * y / (3.0 + det_sqrt_f64(9.0 - 8.0 * y));
    let r = 0.045 + 0.955 * t;
    let d = 1.0 + 2.0 * r - 2.0 * x;
    let s = 0.5 * (det_sqrt_f64(d * d + 8.0 * x * r) - d);
    ((s * s).clamp(0.0, 1.0), r)
}

// Gauss-Legendre nodes and weights on [0,1].
const GL16: [(f64, f64); 16] = [
    (0.005299532504175031, 0.013576229705877027),
    (0.0277124884633837, 0.031126761969323805),
    (0.06718439880608418, 0.0475792558412465),
    (0.12229779582249845, 0.06231448562776697),
    (0.19106187779867811, 0.07479799440828833),
    (0.2709916111713863, 0.08457825969750131),
    (0.35919822461037054, 0.0913017075224618),
    (0.4524937450811813, 0.09472530522753429),
    (0.5475062549188188, 0.09472530522753429),
    (0.6408017753896295, 0.0913017075224618),
    (0.7290083888286136, 0.08457825969750131),
    (0.8089381222013219, 0.07479799440828833),
    (0.8777022041775016, 0.06231448562776697),
    (0.9328156011939158, 0.0475792558412465),
    (0.9722875115366163, 0.031126761969323805),
    (0.994700467495825, 0.013576229705877027),
];

/// Integrate (E, B) with height-correlated Smith visibility over reflected light
/// directions via GGX half-vector slopes. The radial PDF is 2t(1-t)/(t²+(1-t)²)²
/// for slope rho = alpha*t/(1-t). Only Lz > 0 contributes. This form never divides
/// by NoV and integrates the one-sided limit at the horizon without an epsilon.
pub(super) fn reference(v: f64, r: f64) -> [f64; 2] {
    let vx = det_sqrt_f64(1.0 - v * v);
    let a = r * r;
    let tv = det_sqrt_f64(a * a + (1.0 - a * a) * v * v);
    // Full azimuth up to first, clipped from first to last. Also split at
    // slopes alpha and 1 to keep the radial peak and Fresnel tail resolved.
    let first = v / (v + a * (1.0 + vx));
    let last = (1.0 + vx) / (1.0 + vx + a * v);
    let (mut e, mut b, mut start) = (0.0, 0.0, 0.0);
    for end in [first.min(0.5), first.max(0.5), 1.0 / (1.0 + a), last] {
        let len = end - start;
        if len <= 0.0 {
            continue;
        }
        for (x, w) in GL16 {
            // Quadratic endpoint clustering on both axes resolves near-tangent rays.
            let t = start + len * x * (2.0 - x);
            let q = 1.0 - t;
            let rho = a * t / q;
            let radial = t * t + q * q;
            let c = v * (1.0 - rho * rho);
            let d = 2.0 * vx * rho;
            // z = tan(phi/4), with cos(phi) > -c/d and dphi = 4 dz/(1+z²).
            let zmax = if c >= d {
                1.0
            } else {
                det_sqrt_f64((d + c).max(0.0)) / (det_sqrt_f64(2.0 * d) + det_sqrt_f64(d - c))
            };
            let scale = (64.0 / std::f64::consts::PI) * w * (1.0 - x) * len * zmax * t * q / (radial * radial);
            let hz = 1.0 / det_sqrt_f64(1.0 + rho * rho);
            for (y, u) in GL16 {
                let z = zmax * y * (2.0 - y);
                let az = 1.0 / (1.0 + z * z);
                let p = v + vx * rho * (1.0 - 8.0 * z * z * az * az); // VoH / NoH
                let l = 2.0 * p * hz * hz - v;
                if l <= 0.0 {
                    continue;
                }
                let denom = l * tv + v * det_sqrt_f64(a * a + (1.0 - a * a) * l * l);
                let weight = scale * u * (1.0 - y) * az * p * l / denom;
                let f = 1.0 - p * hz;
                let f2 = f * f;
                e += weight;
                b += weight * f2 * f2 * f;
            }
        }
        start = end;
    }
    [e, b]
}

type Lut = [[u16; 2]; 32 * 32];
const _: () = assert!(std::mem::size_of::<Lut>() == 4096);

/// Same encodings and precision for the uniform control, warped control and candidate.
/// Linear interpolation of a quadratic adds f'' * u*(1-u)/2 in texel units.
/// Subtract its cell mean f''/12 on each axis with two available neighbours.
fn bake(warp: bool, correct: bool) -> Lut {
    let raw: [[f64; 2]; 1024] = std::array::from_fn(|i| {
        let (x, y) = ((i % 32) as f64 / 31.0, (i / 32) as f64 / 31.0);
        let (v, r) = if warp { unwarp(x, y) } else { (x, 0.045 + 0.955 * y) };
        reference(v, r)
    });
    std::array::from_fn(|i| {
        let mut eb = raw[i];
        if correct {
            for (j, stride) in [(i % 32, 1), (i / 32, 32)] {
                if j > 0 && j < 31 {
                    for c in 0..2 {
                        eb[c] -= (raw[i - stride][c] - 2.0 * raw[i][c] + raw[i + stride][c]) / 12.0;
                    }
                }
            }
        }
        let e = eb[0].clamp(0.0, 1.0);
        [f32_to_f16_bits(e as f32), f32_to_f16_bits(eb[1].clamp(0.0, e) as f32)]
    })
}

/// Emulate ideal bilinear filtering of the actual quantized red (E) and green (B)
/// channels. The shader passes normalized texture coordinates (31*xy + 0.5)/32.
fn sample(lut: &Lut, xy: [f32; 2]) -> [f32; 2] {
    let [x, y] = xy.map(|s| s.clamp(0.0, 1.0) * 31.0);
    let i = (x as usize).min(30);
    let j = (y as usize).min(30);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let channel = |c: usize| {
        let at = |x: usize, y: usize| f16_bits_to_f32(lut[32 * y + x][c]);
        let row = |k| lerp(at(i, k), at(i + 1, k), x - i as f32);
        lerp(row(j), row(j + 1), y - j as f32)
    };
    let (e, b) = (channel(0), channel(1));
    [e - b, b]
}

/// Boundaries, half-cell offsets and a separate grazing stress sweep. Each path gets
/// exactly the same physical (NoV, roughness) pairs and the same independent reference.
pub(super) fn audit(dir: Option<&Path>) -> io::Result<[f64; 2]> {
    let lut = bake(true, true);
    for [e, b] in lut {
        let (e, b) = (f16_bits_to_f32(e), f16_bits_to_f32(b));
        assert!((0.25..=1.0).contains(&e) && (0.0..=e).contains(&b));
    }
    let mut dump = if let Some(dir) = dir {
        std::fs::create_dir_all(dir)?;
        let mut rom = BufWriter::new(std::fs::File::create(dir.join("dfg.rg16f"))?);
        for word in lut.iter().flatten() {
            rom.write_all(&word.to_le_bytes())?;
        }
        rom.flush()?;
        let mut csv = BufWriter::new(std::fs::File::create(dir.join("dfg.csv"))?);
        writeln!(csv, "grid,v,r,a,b,ml_a,ml_b,lut_a,lut_b,prior_a,prior_b,uniform_a,uniform_b,warp_a,warp_b")?;
        Some((csv, bake(false, false), bake(true, false)))
    } else {
        None
    };
    let mut sum = [0.0; 2];
    let mut count = 0;
    for grid in ["edges", "offset", "grazing"] {
        let n = if grid == "offset" { 32 } else { 33 };
        for ir in 0..n {
            let offset = if grid == "offset" { 0.5 } else { 0.0 };
            let t = (ir as f32 + offset) / 32.0;
            let r = 0.045 + 0.955 * t;
            for iv in 0..if grid == "edges" { 33 } else { 32 } {
                let v = if grid == "grazing" {
                    let u = (iv as f32 + 0.5) / 32.0;
                    (u * u) * (u * u)
                } else {
                    (iv as f32 + offset) / 32.0
                };
                let [e, b] = reference(f64::from(v), f64::from(r));
                let a = e - b;
                let xy = warped_xy(v, r);
                let ml = dfg_analytic_ml_v2(v, r);
                let dt = sample(&lut, xy);
                for (i, [aa, bb]) in [ml, dt].into_iter().enumerate() {
                    let (aa, bb) = (f64::from(aa), f64::from(bb));
                    assert!(aa >= 0.0 && bb >= 0.0 && (0.25..=1.0000001).contains(&(aa + bb)));
                    let (da, db) = (aa - a, bb - b);
                    sum[i] += da * da + db * db;
                    let peak = da.abs().max(db.abs());
                    let direct = (e / (aa + bb) - 1.0).abs();
                    assert!(peak < [0.009, 0.003][i] && direct < [0.009, 0.003][i],
                        "R11 DFG path {i}: v={v} r={r} peak={peak} metal={direct}");
                }
                count += 2;
                if let Some((csv, uniform, warp)) = &mut dump {
                    write!(csv, "{grid},{v:.10e},{r:.10e},{a:.12e},{b:.12e}")?;
                    for [pa, pb] in [ml, dt, prior_ml(v, r), sample(uniform, [v, t]), sample(warp, xy)] {
                        write!(csv, ",{pa:.10e},{pb:.10e}")?;
                    }
                    writeln!(csv)?;
                }
            }
        }
    }
    if let Some((mut csv, _, _)) = dump {
        csv.flush()?;
    }
    let rms = sum.map(|s| det_sqrt_f64(s / f64::from(count)));
    assert!(rms[0] < 0.002 && rms[1] < 0.0003, "R11 DFG pooled channel RMSE {rms:?}");
    Ok(rms)
}

/// Historical [3/2] control fitted to separable Schlick visibility over NoV >= 0.05.
#[inline]
fn prior_ml(nov: f32, roughness: f32) -> [f32; 2] {
    let r = roughness.clamp(0.045, 1.0);
    let s = det_sqrt_f32(nov.clamp(0.05, 1.0));
    let a = r * r;
    let s2 = s * s;
    let s3 = s2 * s;
    let a2 = a * a;
    let a3 = a2 * a;

    let num0 = 0.442_494_2
        + (-3.563_298_3) * s
        + 6.791_761_2 * a
        + 10.439_167_5 * s2
        + (-20.329_401_7) * (s * a)
        + 31.314_281_2 * a2
        + (-2.174_819_4) * s3
        + 4.705_647_9 * (s2 * a)
        + (-7.637_867_4) * (s * a2)
        + (-12.404_895_1) * a3;
    let den0 = (1.0
        + (-2.951_485_1) * s
        + 10.233_224_9 * a
        + 7.102_893_8 * s2
        + (-18.862_478_6) * (s * a)
        + 27.668_033_9 * a2)
        .max(0.2);

    let num1 = 0.184_782_6
        + 2.499_452_8 * s
        + 5.828_681_9 * a
        + (-6.370_436_5) * s2
        + (-11.492_919_7) * (s * a)
        + (-1.925_311_6) * a2
        + 3.727_211_1 * s3
        + 5.467_323_3 * (s2 * a)
        + 2.718_274_0 * (s * a2)
        + (-0.429_483_6) * a3;
    let den1 = (1.0
        + (-3.374_247_8) * s
        + 25.351_304_3 * a
        + 8.061_755_5 * s2
        + (-32.265_798_4) * (s * a)
        + 105.934_465_8 * a2)
        .max(0.2);

    [(num0 / den0).clamp(0.0, 1.0), (num1 / den1).clamp(0.0, 1.0)]
}
