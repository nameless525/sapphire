//! CPU quality, adverse cases and timings. Standard library only.
#![forbid(unsafe_code)]
mod checks;
mod project;
#[allow(dead_code)]
mod r8;
use checks::{Arm, ARMS};
use project::{project, spectral, Basis, Moments, Sky, RGB};
use std::array::from_fn;
use std::f64::consts::PI;
use std::hint::black_box;
use std::time::Instant;

fn legendre(n: usize) -> Vec<(f64, f64)> {
    let value = |x: f64| {
        let (mut p, mut q) = (1., x);
        for j in 2..=n {
            let f = j as f64;
            (p, q) = (q, ((2. * f - 1.) * x * q - (f - 1.) * p) / f);
        }
        (q, n as f64 * (x * q - p) / (x * x - 1.))
    };
    (1..=n)
        .rev()
        .map(|j| {
            let mut x = (PI * (j as f64 - 0.25) / (n as f64 + 0.5)).cos();
            for _ in 0..10 {
                let (v, d) = value(x);
                x -= v / d;
            }
            let d = value(x).1;
            (0.5 * (1. + x), 1. / ((1. - x * x) * d * d))
        })
        .collect()
}
fn ring(n: usize) -> Vec<f64> {
    (0..n)
        .map(|j| (PI * (j as f64 + 0.5) / n as f64).cos())
        .collect()
}

// Strong direct comparator. Only the Mie factor needs a loop. Samples
// are mirrored across the sun plane. Native sqrt strengthens this control.
fn direct(a: f64, b: f64, [r, m, c]: Moments, phi: &[f64]) -> Moments {
    let mut p = [0.; 3];
    for &x in phi {
        let u = a + b * x;
        let d = 1. + 40. * (1. - u);
        let g = (1. + u * u) / (d * d.sqrt());
        p[0] += g;
        p[1] += g * x;
        p[2] += g * (2. * x * x - 1.);
    }
    let y = [1. + a * a + 0.5 * b * b, a * b, 0.25 * b * b];
    from_fn(|j| {
        from_fn(|k| y[j] * r[k] + m[k] * p[j] / phi.len() as f64 + if j == 0 { c[k] } else { 0. })
    })
}
fn angular() {
    let grids = [16, 32, 40, 256].map(ring);
    let mut peak = [0f64; 4];
    for i in 0..=128 {
        for j in 0..=128 {
            let s = i as f64 / 128.;
            let v = j as f64 / 128.;
            let a = s * v;
            let b = ((1. - s * s) * (1. - v * v)).sqrt();
            let c = [[0.; 3], [1.; 3], [0.; 3]];
            let t = direct(a, b, c, &grids[3]);
            for k in 0..4 {
                let val = if k == 3 {
                    spectral(a, b, c)
                } else {
                    direct(a, b, c, &grids[k])
                };
                for j in 0..3 {
                    peak[k] = peak[k].max((t[j][0] - val[j][0]).abs());
                }
            }
        }
    }
    println!("Mie cosine moment peak vs half-ring 256 (16,32,40,series) {peak:?}");
    assert!(peak[0] > 0.0005 && peak[3] < 0.00000005);
}
// Unwarped f64 rays. Full Beer weight per camera segment. No ozone
// primitives, Fourier moments, pre-evaluated sun means or GL source nodes.
fn reference(y: f64, v: f64, s: f64, n: usize) -> Moments {
    let r = [5.802e-6, 13.558e-6, 33.1e-6];
    let mie = 3.996e-6;
    let o = [0.650e-6, 1.881e-6, 0.085e-6];
    let density = |h: f64| {
        [
            (-h / 8000.).exp(),
            (-h / 1200.).exp(),
            (1. - ((h - 25000.) / 15000.).abs()).max(0.),
        ]
    };
    let dt = 45000. / n as f64;
    let ds = 28000. / (n / 4) as f64;
    let mut tr = [1.; 3];
    let mut coeff = [[0.; 3]; 3];
    for i in 0..n {
        let h = y + v * dt * (i as f64 + 0.5);
        let [dr, dm, do3] = density(h);
        let mut sun = [0.; 3];
        for j in 0..n / 4 {
            let d = density(h + s * ds * (j as f64 + 0.5));
            for c in 0..3 {
                sun[c] += d[c];
            }
        }
        for k in 0..3 {
            let solar = (-ds * (sun[0] * r[k] + sun[1] * mie * 1.11 + sun[2] * o[k])).exp();
            let ext = r[k] * dr + mie * 1.11 * dm + o[k] * do3;
            let seg = (-dt * ext).exp();
            let weight = tr[k] * (1. - seg) / ext * 14.;
            coeff[0][k] += weight * dr * solar * r[k] * 3. / (16. * PI);
            coeff[1][k] += weight * dm * solar * mie * 3. * 0.36 / (8. * PI * 2.64);
            coeff[2][k] += weight * dr * r[k] * 0.08;
            tr[k] *= seg;
        }
    }
    coeff
}
// Simultaneous clamped cosine, pure L2 and all L4 orders with reflection
// symmetry. L3 of max(0,x) vanishes, as do all higher odd terms.
fn irradiance(sky: Sky, dirs: &[RGB], level: usize) -> Vec<[RGB; 3]> {
    let lat = legendre(96 * level);
    let phi = ring(256 * level);
    let mut dst = vec![[[0.; 3]; 3]; dirs.len()];
    for &(v, w) in &lat {
        let rho = (1. - v * v).sqrt();
        let [r, m, p] = reference(sky.h, v, sky.s, 512 * level);
        let set = phi
            .iter()
            .map(|&x| {
                let u = v * sky.s + rho * (1. - sky.s * sky.s).sqrt() * x;
                let g = (1.64 - 1.6 * u).powf(-1.5);
                let l: RGB = from_fn(|i| (r[i] + m[i] * g) * (1. + u * u) + p[i]);
                (x, (1. - x * x).sqrt(), l)
            })
            .collect::<Vec<_>>();
        for (row, &[nx, ny, nz]) in dst.iter_mut().zip(dirs) {
            let x = nx * rho;
            let y = ny * v;
            let z = nz * rho;
            let mut val = [[0.; 3]; 3];
            for &(c, s, l) in &set {
                let p = x * c + y;
                let q = z * s;
                let b = (p + q).max(0.) + (p - q).max(0.);
                let t = p * p + q * q;
                let a = 3. / 16. + p + 15. / 16. * t;
                let d = a - 3. / 128. * (3. - 30. * t + 35. * (t * t + 4. * p * p * q * q));
                for k in 0..3 {
                    val[0][k] += b * l[k];
                    val[1][k] += a * l[k];
                    val[2][k] += d * l[k];
                }
            }
            for i in 0..3 {
                for k in 0..3 {
                    row[i][k] += w * PI / phi.len() as f64 * val[i][k];
                }
            }
        }
    }
    dst
}
#[derive(Default, Clone, Copy)]
struct Error {
    n: usize,
    sq: f64,
    worst: f64,
    negative: usize,
    lowest: f64,
}
impl Error {
    fn add(&mut self, x: f64, y: f64) {
        assert!(x.is_finite() && y.is_finite());
        let e = x - y;
        self.n += 1;
        self.sq += e * e;
        self.worst = self.worst.max(e.abs());
        self.lowest = self.lowest.min(x);
        if x < -1e-7 {
            self.negative += 1;
        }
    }
    fn rms(self) -> f64 {
        (self.sq / self.n as f64).sqrt()
    }
    fn show(self, name: &str) {
        println!(
            "{name:16} {:7} RMS {:.8} max {:.8} min {:.8} negatives {}",
            self.n,
            self.rms(),
            self.worst,
            self.lowest,
            self.negative
        );
    }
}
fn directions(test: bool) -> (Vec<RGB>, usize) {
    let mut v = vec![];
    let phi = ring(if test { 17 } else { 16 });
    for i in 0..=32 {
        let y = if test {
            (i as f64 + 0.37) / 16.5 - 1.
        } else {
            i as f64 / 16. - 1.
        };
        let r = (1. - y * y).sqrt();
        for &x in phi.iter().chain([-1., 1.].iter()) {
            v.push([r * x, y, r * (1. - x * x).sqrt()]);
        }
    }
    let count = v.len();
    for i in 1..=48 {
        let r = if test {
            (i as f64 - 0.5) * 0.005
        } else {
            i as f64 * 0.005
        };
        for x in [-1., -0.5, 0., 0.5, 1.] {
            v.push([r * x, -(1. - r * r).sqrt(), r * (1. - x * x).sqrt()]);
        }
    }
    (v, count)
}
fn quality(test: bool) {
    let (dirs, count) = directions(test);
    let mut skies = vec![];
    if test {
        for i in 0..24 {
            let h = 8000. * (((71 * i + 13) % 137) as f64 + 0.5) / 137.;
            let s = (((113 * i + 11) % 131) as f64 + 0.5) / 131.;
            skies.push(Sky::new(h, if i % 2 == 0 { s } else { s * 0.1 }));
        }
    } else {
        for h in [0., 50., 2500., 4500., 8000.] {
            for s in [0., 1e-7, 0.01, 0.2, 0.4, 0.8, 0.97, 0.99, 1.] {
                skies.push(Sky::new(h, s));
            }
        }
    }
    let mut stats = [[Error::default(); 8]; 2];
    let mut reference = Error::default();
    let mut verify = Error::default();
    for (idx, sky) in skies.iter().copied().enumerate() {
        let gold = irradiance(sky, &dirs, 1);
        if !test && [2, 40].contains(&idx) {
            let fine = irradiance(sky, &dirs, 2);
            for (a, b) in gold.iter().zip(&fine) {
                for k in 0..3 {
                    reference.add(a[0][k], b[0][k]);
                }
            }
        }
        let axis = if idx % 2 == 0 {
            [0.6, 0.8]
        } else {
            [-0.8, 0.6]
        };
        let packed = ARMS.map(|a| project(sky, a.basis(), axis, spectral));
        for (i, &[x, y, z]) in dirs.iter().enumerate() {
            let n = [x * axis[0] - z * axis[1], y, x * axis[1] + z * axis[0]];
            let score = &mut stats[usize::from(i >= count)];
            let [t, l2, l4] = gold[i];
            let values: [RGB; ARMS.len()] = from_fn(|j| ARMS[j].eval(&packed[j], n, axis));
            for k in 0..3 {
                assert!((values[0][k] - values[1][k]).abs() < 1e-6);
                assert!((values[2][k] - values[5][k]).abs() < 1e-6);
                assert!((values[3][k] - values[4][k]).abs() < 1e-6);
                verify.add(values[0][k], l2[k]);
                let down = packed[0][9 * k] - packed[0][9 * k + 2] + packed[0][9 * k + 5];
                let bad = values[0][k] - down as f64 * (3. - 30. * y * y + 35. * y.powi(4)) / 8.;
                for j in 0..ARMS.len() {
                    score[j].add(values[j][k], t[k]);
                }
                score[6].add(l4[k], t[k]);
                score[7].add(bad, t[k]);
            }
        }
    }
    println!("{} setups held_out={test}", skies.len());
    if !test {
        reference.show("refinement");
        assert!(reference.worst < 0.00015);
    }
    verify.show("projection_l2");
    assert!(verify.worst < 0.0002);
    let names = [
        Arm::World.ep(),
        Arm::Sun.ep(),
        Arm::Low.ep(),
        Arm::Endpoint.ep(),
        Arm::Rebased.ep(),
        Arm::Monomial.ep(),
        "full_l4",
        "naive_p4",
    ];
    for (bucket, rows) in stats.into_iter().enumerate() {
        println!("bucket {bucket}");
        for (name, e) in names.into_iter().zip(rows) {
            e.show(name);
        }
        for candidate in &rows[3..5] {
            assert!(candidate.negative == 0 && candidate.worst < 0.015);
            assert!(candidate.rms() < 0.5 * rows[0].rms() && candidate.rms() < rows[2].rms());
        }
        if bucket == 1 {
            assert!(rows[7].negative > 0);
        }
    }
}
fn bench() {
    let grids = [16, 32, 40].map(ring);
    let names = [
        "world_l2", "sun_l2", "extended", "rebased", "monomial", "direct16", "direct32", "direct40",
    ];
    let mut times = [[0.; 48]; 8];
    for r in 0..64 {
        for slot in 0..8 {
            let k = (r / 2 + if r % 2 == 0 { slot } else { 7 - slot }) % 8;
            let start = Instant::now();
            for i in 0..64 {
                let h = black_box((i * 118) as f64);
                let s = black_box(((i + r) % 64) as f64 / 63.);
                let sky = Sky::new(h, s);
                let axis = black_box([0.6, 0.8]);
                let p = match k {
                    0 => project(sky, Basis::World, axis, spectral),
                    1 => project(sky, Basis::Sun, axis, spectral),
                    2 => project(sky, Basis::Extended, axis, spectral),
                    3 => project(sky, Basis::Rebased, axis, spectral),
                    4 => project(sky, Basis::Monomial, axis, spectral),
                    _ => project(sky, Basis::Extended, axis, |a, b, c| {
                        direct(a, b, c, &grids[k - 5])
                    }),
                };
                black_box(p);
            }
            if r >= 16 {
                times[k][r - 16] = start.elapsed().as_secs_f64() * 1e6 / 64.;
            }
        }
    }
    println!("CPU microseconds per setup and projection, median p95");
    for (name, mut samples) in names.into_iter().zip(times) {
        samples.sort_by(f64::total_cmp);
        println!(
            "{name:10} {:.3} {:.3}",
            (samples[23] + samples[24]) / 2.,
            samples[45]
        );
    }
}
fn invalid_cases() {
    for &(h, s) in &[
        (-1., 0.),
        (8001., 1.),
        (0., -0.01),
        (0., 1.01),
        (f64::NAN, 0.),
    ] {
        assert!(!Sky::accepts(h, s));
    }
    // A constant environment over the whole sphere has a nonzero response
    // under the horizon. An endpoint repair there produces an impossible zero.
    let mut p = [0.; 28];
    for k in 0..3 {
        p[k * 9] = PI as f32;
    }
    let down = [0., -1., 0.];
    assert!((Arm::Sun.eval(&p, down, [1., 0.])[0] - PI).abs() < 1e-6);
    assert_eq!(Arm::Endpoint.eval(&p, down, [1., 0.])[0], 0.);
    // Isolated unit directional source overhead. This is a poor fit even
    // though it obeys the vertical support constraint.
    let mut u = [0.; 28];
    for k in 0..3 {
        u[k * 9] = 3. / 32.;
        u[k * 9 + 2] = 0.5;
        u[k * 9 + 4] = 15. / 32.;
        u[k * 9 + 6] = -3. / 32.;
    }
    let mut peak = 0f64;
    let mut minimum = 0f64;
    for i in 0..=1000 {
        let y = i as f64 / 500. - 1.;
        let found = Arm::Endpoint.eval(&u, [(1. - y * y).sqrt(), y, 0.], [1., 0.])[0];
        peak = peak.max((found - y.max(0.)).abs());
        minimum = minimum.min(found);
    }
    println!("excluded overhead point, peak {peak:.6}, minimum {minimum:.6}");
    assert!(peak > 0.05 && minimum < -0.001);
}
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("cpu-bench") => bench(),
        Some("quality") => {
            invariants();
            invalid_cases();
            angular();
            quality(false);
            quality(true);
        }
        _ => panic!("pass quality or cpu-bench"),
    }
}

fn invariants() {
    let axis = [1., 0.];
    // F and xG preserve every component up through degree four.
    // The z-odd and parity terms vanish. Test what remains in x,y.
    let mut p = [0.; 28];
    p[0] = 1.;
    p[10] = 1.;
    let mut projections = [0.; 5];
    for (y, w) in legendre(48) {
        let x = (1. - y * y).sqrt();
        let [f, g, _] = Arm::Endpoint.eval(&p, [x, y, 0.], axis);
        for (z, b) in projections.iter_mut().zip([
            (f - 1.),
            (f - 1.) * y * y,
            (f - 1.) * y.powi(4),
            (g - x) * x * y,
            (g - x) * x * y.powi(3),
        ]) {
            *z += w * b;
        }
    }
    assert!(projections.into_iter().all(|z| z.abs() < 1e-12));
    let sky = Sky::new(0., 0.01);
    let p = project(sky, Basis::Extended, axis, spectral);
    assert_eq!(Arm::Endpoint.eval(&p, [0., -1., 0.], axis), [0.; 3]);
    let up = Arm::Endpoint.eval(&p, [0., 1., 0.], axis);
    let h = 1e-5;
    let y = f64::sqrt(1. - h * h);
    let a = Arm::Endpoint.eval(&p, [h, -y, 0.], axis);
    let b = Arm::Endpoint.eval(&p, [-h, -y, 0.], axis);
    for k in 0..3 {
        assert!((up[k] - 2. * p[9 * k + 2] as f64).abs() < 1e-12);
        assert!((a[k] - b[k]).abs() < 1e-11);
    }
}
