// Reference paths share no producer approximation with the fragment programs.
use super::{r8, Frame, ARMS};
use std::f32::consts::{FRAC_PI_2, PI};

type Rgb = [f64; 3];

// f64 nested midpoints in distance, full Beer weight of each piecewise-constant
// camera segment. Accumulate the sources before multiplying by the original
// phase functions so all azimuths of a row can share this slow integral.
struct Sources {
    ray: Rgb,
    haze: Rgb,
    ambient: Rgb,
}
impl Sources {
    fn integrate(frame: Frame, e: f32, n: usize, m: usize) -> Self {
        let r = [5.802e-6, 13.558e-6, 33.1e-6];
        let haze = 3.996e-6;
        let ozone = [0.650e-6, 1.881e-6, 0.085e-6];
        let profile = |h: f64| {
            [
                (-h / 8000.).exp(),
                (-h / 1200.).exp(),
                (1. - ((h - 25000.) / 15000.).abs()).max(0.),
            ]
        };
        let v = (e as f64).sin();
        let s = (frame.sun as f64).sin();
        let dt = 45000. / n as f64;
        let ds = 28000. / m as f64;
        let mut tr = [1.; 3];
        let mut out = Self {
            ray: [0.; 3],
            haze: [0.; 3],
            ambient: [0.; 3],
        };
        for i in 0..n {
            let h = (frame.altitude as f64 + v * dt * (i as f64 + 0.5)).max(0.);
            let [dr, dm, d_o] = profile(h);
            let mut sun = [0.; 3];
            for j in 0..m {
                let d = profile(h + s * ds * (j as f64 + 0.5));
                for k in 0..3 {
                    sun[k] += d[k];
                }
            }
            for k in 0..3 {
                let light =
                    (-ds * (sun[0] * r[k] + sun[1] * haze * 1.11 + sun[2] * ozone[k])).exp();
                let ext = r[k] * dr + haze * 1.11 * dm + ozone[k] * d_o;
                let weight = tr[k] * -(-dt * ext).exp_m1() / ext * 14.;
                out.ray[k] += weight * dr * light * r[k];
                out.haze[k] += weight * dm * light * haze;
                out.ambient[k] += weight * dr * r[k] * 0.08;
                tr[k] *= (-dt * ext).exp();
            }
        }
        out
    }
    fn eval(&self, cosine: f64) -> Rgb {
        use std::f64::consts::PI;
        let g = 0.8;
        let c = cosine.clamp(-1., 1.);
        let ray = 3. * (1. + c * c) / (16. * PI);
        let haze = 3. * (1. - g * g) * (1. + c * c)
            / (8. * PI * (2. + g * g) * (1. + g * g - 2. * g * c).powf(1.5));
        std::array::from_fn(|k| self.ray[k] * ray + self.haze[k] * haze + self.ambient[k])
    }
}

fn pq(v: f64) -> f64 {
    let x = (v * 203. / 10000.).powf(2610. / 16384.);
    ((3424. / 4096. + 2413. / 128. * x) / (1. + 2392. / 128. * x)).powf(2523. / 32.) * 1023.
}

#[derive(Default, Clone, Copy)]
struct Error {
    count: u64,
    square: f64,
    peak: f64,
}
impl Error {
    fn add(&mut self, x: f64) {
        assert!(x.is_finite());
        self.count += 1;
        self.square += x * x;
        self.peak = self.peak.max(x.abs());
    }
    fn rms(self) -> f64 {
        (self.square / self.count as f64).sqrt()
    }
}
#[derive(Default, Clone, Copy)]
struct Score {
    linear: Error,
    relative: Error,
    vs_air: Error,
    codes: Error,
    delta: Error,
}
impl Score {
    fn sample(&mut self, actual: f64, truth: f64, air: f64, display: bool) -> f64 {
        assert!(truth > 0.01);
        let error = actual - truth;
        self.linear.add(error);
        self.relative.add(error / truth);
        self.vs_air.add(actual - air);
        if display {
            let residual = pq(actual) - pq(truth);
            self.codes.add(residual);
            residual
        } else {
            0.
        }
    }
}

fn reference(frame: Frame, e: f32, az: f32) -> (Rgb, f64) {
    let discrete = r8::exact(frame.altitude, e, az, frame.sun).map(f64::from);
    let (dy, dx) = (e as f64).sin_cos();
    let (sy, sx) = (frame.sun as f64).sin_cos();
    (discrete, dy * sy + dx * sx * (az as f64).cos())
}

pub fn grid(run: impl Fn(Frame) -> Vec<Rgb>) {
    let mut scores = [Score::default(); ARMS.len()];
    let mut convergence = Error::default();
    for altitude in [0., 50., 2500., 4500., 8000.] {
        for sun in [
            0.,
            1e-7,
            0.01,
            0.35,
            std::f32::consts::FRAC_PI_4,
            1.4,
            FRAC_PI_2,
        ] {
            let f = Frame {
                altitude,
                sun,
                yaw: 0.,
                pitch: sun,
            };
            let pixels = run(f);
            assert_eq!(pixels.len(), ARMS.len() * 256 * 192);
            for j in 0..192 {
                let e = if j < 128 {
                    (j as f32 / 127. - 0.5) * PI
                } else {
                    (sun + (j as f32 - 160.) * 0.001).clamp(-FRAC_PI_2, FRAC_PI_2)
                };
                let row = Sources::integrate(f, e, 512, 128);
                let finer = (j % 31 == 0).then(|| Sources::integrate(f, e, 2048, 512));
                for i in 0..256 {
                    let az = if i < 192 {
                        (i as f32 / 191. - 0.5) * 2. * PI
                    } else {
                        (i as f32 - 224.) * 0.001
                    };
                    let (discrete, c) = reference(f, e, az);
                    let air = row.eval(c);
                    if let Some(fine) = &finer {
                        for (expected, tested) in fine.eval(c).into_iter().zip(air) {
                            convergence.add(expected - tested);
                        }
                    }
                    for (a, arm) in ARMS.iter().enumerate() {
                        let observed = pixels[(192 * a + j) * 256 + i];
                        let truth = if arm.continuous { air } else { discrete };
                        for k in 0..3 {
                            scores[a].sample(observed[k], truth[k], air[k], i < 192 && j < 128);
                        }
                    }
                }
            }
        }
    }
    println!(
        "512x128 vs 2048x512, {} channels RMS {:.8} peak {:.8}",
        convergence.count,
        convergence.rms(),
        convergence.peak
    );
    assert!(convergence.rms() < 2e-5 && convergence.peak < 1e-4);
    println!("arm           linear RMS     peak  peak rel    vs air RMS   PQ RMS   PQ max");
    for (arm, s) in ARMS.into_iter().zip(scores) {
        assert_eq!(s.linear.count, 35 * 256 * 192 * 3);
        assert_eq!(s.codes.count, 35 * 192 * 128 * 3);
        println!(
            "{:12}  {:.7}  {:.7}   {:6.3}%    {:.7}  {:7.4}  {:7.4}",
            arm.name,
            s.linear.rms(),
            s.linear.peak,
            s.relative.peak * 100.,
            s.vs_air.rms(),
            s.codes.rms(),
            s.codes.peak
        );
        if arm.width == 256 {
            assert!(
                s.linear.rms() < 0.001 && s.relative.peak < 0.005 && s.codes.peak < 0.5,
                "{}",
                arm.name
            );
        } else if arm.reader == "show_remap" {
            assert!(
                s.linear.rms() < 0.002 && s.relative.peak < 0.02,
                "{}",
                arm.name
            );
        } else {
            // The old angular map really must hit the pole failure on this grid.
            assert!(
                s.linear.rms() < 0.01 && s.relative.peak > 0.20,
                "{}",
                arm.name
            );
        }
    }
}

fn shot_frame(shot: usize, r: usize) -> Frame {
    let t = r as f32;
    let (altitude, sun, yaw, pitch) = match shot {
        0 => (t * 2.5, 0.005, 0., 0.),
        1 => (2420. + 2.5 * t, 0.003, (t - 32.) * 0.001, -0.055),
        2 => (4340. + 2.5 * t, 1.4, PI * t / 32., 1.5607),
        3 if r % 32 < 16 => (5., 0.005, 0., 0.),
        3 => (4500., 1.5, 0., 0.),
        _ => unreachable!(),
    };
    Frame {
        altitude,
        sun,
        yaw,
        pitch,
    }
}

pub fn flight(run: impl Fn(Frame) -> Vec<Rgb>) {
    let mut stale = Error::default();
    for shot in 0..4 {
        let mut prev = vec![[0.; 3]; ARMS.len() * 128 * 40];
        let mut old_image = vec![[0.; 3]; 128 * 40];
        let mut scores = [Score::default(); ARMS.len()];
        for r in 0..64 {
            let f = shot_frame(shot, r);
            let pixels = run(f);
            assert_eq!(pixels.len(), prev.len());
            for j in 0..40 {
                let e = f.pitch + (j as f32 - 19.5) * 0.0005;
                let row = Sources::integrate(f, e, 512, 128);
                for i in 0..128 {
                    let az = f.yaw + (i as f32 - 63.5) * 0.0008;
                    let (discrete, c) = reference(f, e, az);
                    let air = row.eval(c);
                    for (a, arm) in ARMS.iter().enumerate() {
                        let idx = (a * 40 + j) * 128 + i;
                        let truth = if arm.continuous { air } else { discrete };
                        for k in 0..3 {
                            let sample = pixels[idx][k];
                            let residual = scores[a].sample(sample, truth[k], air[k], true);
                            if r > 0 {
                                scores[a].delta.add(residual - prev[idx][k]);
                            }
                            prev[idx][k] = residual;
                            if shot == 3 && arm.name == "air_pack" {
                                let last = &mut old_image[j * 128 + i][k];
                                if r > 0 && r % 16 == 0 {
                                    stale.add(*last - pq(air[k]));
                                }
                                *last = pq(sample);
                            }
                        }
                    }
                }
            }
        }
        println!("shot {shot}        linear RMS   PQ RMS    PQ max  delta RMS delta max");
        for (arm, s) in ARMS.into_iter().zip(scores) {
            assert_eq!(s.delta.count, 63 * 128 * 40 * 3);
            println!(
                "{:12}    {:.7}  {:7.4}   {:7.4}   {:7.4}   {:7.4}",
                arm.name,
                s.linear.rms(),
                s.codes.rms(),
                s.codes.peak,
                s.delta.rms(),
                s.delta.peak
            );
            if arm.width == 256 {
                assert!(s.codes.peak < 0.5 && s.delta.peak < 0.4, "{}", arm.name);
            }
        }
    }
    assert_eq!(stale.count, 3 * 128 * 40 * 3);
    println!(
        "stale image at cuts PQ RMS {:.4} peak {:.4}",
        stale.rms(),
        stale.peak
    );
    assert!(stale.peak > 300.);
}

// A deliberately separate pressure distribution. Exclude impossible crossings.
pub fn floor(run: impl Fn(Frame) -> Vec<Rgb>) {
    let mut scores = [Score::default(); ARMS.len()];
    let mut rays = 0;
    for height in 1..=40 {
        for sun in [0., 0.01, 0.35] {
            let f = Frame {
                altitude: height as f32 * 200.,
                sun,
                yaw: 0.,
                pitch: 0.,
            };
            let pixels = run(f);
            assert_eq!(pixels.len(), ARMS.len() * 128 * 16);
            for j in 0..16 {
                let v = -f.altitude / ((j as f32 + 0.5) * 2812.5);
                if v < -1. {
                    continue;
                }
                let e = v.asin();
                let row = Sources::integrate(f, e, 512, 128);
                for i in 0..128 {
                    let az = (i as f32 - 64.) * 0.002;
                    let (discrete, c) = reference(f, e, az);
                    let air = row.eval(c);
                    rays += 1;
                    for (a, arm) in ARMS.iter().enumerate() {
                        let observed = pixels[(16 * a + j) * 128 + i];
                        let truth = if arm.continuous { air } else { discrete };
                        for k in 0..3 {
                            scores[a].sample(observed[k], truth[k], air[k], true);
                        }
                    }
                }
            }
        }
    }
    println!("{rays} floor crossing rays per arm");
    println!("arm           linear RMS    peak rel    PQ max");
    for (arm, s) in ARMS.into_iter().zip(scores) {
        assert_eq!(s.linear.count, 3 * rays);
        println!(
            "{:12}   {:.7}    {:6.3}%   {:7.4}",
            arm.name,
            s.linear.rms(),
            s.relative.peak * 100.,
            s.codes.peak
        );
        if arm.name == "floor_pack" {
            assert!(s.relative.peak < 0.003);
        }
        if arm.name == "dual_pack" {
            assert!(s.relative.peak > 0.005);
        }
    }
}
