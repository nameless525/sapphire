//! Offline synthetic inputs in leg lengths. A body turns, accelerates,
//! changes cadence and loads, and is sampled at 30 Hz with pre/post-roll.
//! No game clips or animal capture required.
use super::*;
use std::f64::consts::TAU;

/// A small fixed polynomial drives both offline paths. Range reduction keeps
/// |r| <= pi/4 for these angles. No dependency on platform trigonometry.
fn turn(x: f64) -> (f64, f64) {
    let k = (x / std::f64::consts::FRAC_PI_2).round_ties_even();
    let r = x - k * std::f64::consts::FRAC_PI_2;
    let z = r * r;
    let s = r
        * (1.
            + z * (-1. / 6.
                + z * (1. / 120.
                    + z * (-1. / 5040.
                        + z * (1. / 362880. + z * (-1. / 39916800. + z / 6227020800.))))));
    let c = 1.
        + z * (-1. / 2.
            + z * (1. / 24.
                + z * (-1. / 720. + z * (1. / 40320. + z * (-1. / 3628800. + z / 479001600.)))));
    match (k as i32).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// Twelve-leg trial searches pairs 1, 3, 4 and 6 (one-based).
/// The four other feet retain their own support bits.
pub fn endpoint(legs: usize, channel: usize) -> usize {
    if legs == 12 {
        [0, 1, 4, 5, 6, 7, 10, 11][channel]
    } else {
        channel
    }
}

#[derive(Clone, Copy, Default)]
struct Body {
    x: f64,
    z: f64,
    yaw: f64,
    phase: f64,
}

impl Body {
    fn relative(&self, x: f64, z: f64) -> (f64, f64) {
        let dx = x - self.x;
        let dz = z - self.z;
        let (s, c) = turn(self.yaw);
        (c * dx - s * dz, s * dx + c * dz)
    }
    fn world(&self, x: f64, z: f64) -> (f64, f64) {
        let (s, c) = turn(self.yaw);
        (self.x + c * x + s * z, self.z - s * x + c * z)
    }
}

pub fn generate(legs: usize, count: usize, trial: usize) -> Vec<Source> {
    assert!(matches!(legs, 4 | 6 | 8 | 12));
    assert_eq!(count % 60, 0);
    assert!(count >= 600);
    let mut rows = Vec::with_capacity(count);
    let scale = scales(legs).map(f64::from);
    let frames = count / 60;
    for clip in 0..60 {
        let variant = clip / 4;
        let band = clip % 4;
        let speed = [0.9, 2.0, 3.8, 6.0][band];
        let freq = 60. / [84., 42., 34., 26.][band];
        let height = [0.067, 0.091, 0.152, 0.219][band];
        let duty = [0.69, 0.58, 0.45, 0.32][band];
        let lag = match (legs, band) {
            (4, 0 | 1) => 0.25,
            (4, 2) => 0.5,
            (4, _) => 0.32,
            (6, 0 | 1) => 1. / 3.,
            (6, _) => 0.5,
            (8, 0 | 1) => 0.25,
            (12, 0 | 1) => 1. / 6.,
            (_, _) => 0.5,
        };
        let dir = if variant % 5 == 0 { -1. } else { 1. };
        let side = variant as f64 * 0.563 + trial as f64 * 0.281;
        let id = (1u64 << 50) + (clip as u64 * 47 % 61) * 314159;
        let base_tick = u32::MAX - 1_000_000 - clip as u32 * 9791;
        let tags = Tag {
            style: 1 << (variant % 3),
            load: 1 << ((variant / 3) % 2),
            direction: 1 << ((variant / 5) % 3),
            rig: legs as u8,
        };
        let mut body = Body::default();
        let mut path = Vec::new();
        // Integrate in small steps to let load times straddle output samples.
        let subdivisions = 4;
        let pad = 120 * subdivisions;
        let hz = 30. * subdivisions as f64;
        for k in 0..frames * subdivisions + 2 * pad {
            path.push(body);
            let t = (k as f64 - pad as f64) / hz;
            let ctrl = 1. + 0.18 * turn(1.71 * t + side).0 + 0.09 * turn(0.81 * t - 0.9 * side).1;
            let v = speed * ctrl;
            let yaw_rate = (0.72 * turn(1.07 * t + side).0
                + 0.46 * turn(0.73 * t - side).1
                + 0.31 * ((variant % 3) as f64 - 1.))
                * dir;
            let drift = 0.24 * turn(2.07 * t + side).0 + 0.13 * turn(side * 2.2).1;
            body.yaw += yaw_rate / hz;
            let (s, c) = turn(body.yaw + drift);
            body.x += v * s / hz;
            body.z += v * c / hz;
            body.phase += (freq * (0.65 + 0.35 * ctrl)) / hz;
        }
        let pose = |i: usize| {
            let b = path[i];
            let mut f = [0.; 24];
            let mut support = 0u16;
            let axes = legs.min(8);
            let mut channel = 0;
            for leg in 0..legs {
                let sign = if leg % 2 == 0 { -1. } else { 1. };
                let lateral = sign * (0.22 + 0.017 * legs as f64);
                let longitudinal = 0.46 - 0.92 * (leg / 2) as f64 / (legs / 2 - 1) as f64;
                let phase = b.phase
                    + (leg / 2) as f64 * lag
                    + (leg % 2) as f64 * 0.5
                    + 0.041 * turn(side + leg as f64).0;
                let u = phase - phase.floor();
                let center = b.phase - u + duty * 0.5;
                let anchor = |p: f64| {
                    let j = path.partition_point(|b| b.phase < p);
                    path[j].world(lateral, longitudinal)
                };
                let (ax, az) = anchor(center);
                let (x, z, lift) = if u < duty {
                    support |= 1 << leg;
                    (ax, az, 0.)
                } else {
                    let (bx, bz) = anchor(center + 1.);
                    let v = (u - duty) / (1. - duty);
                    let w = v * v * (3. - 2. * v);
                    let h = 16.
                        * v
                        * v
                        * (1. - v)
                        * (1. - v)
                        * height
                        * (1. + 0.19 * turn(side + leg as f64 * TAU / legs as f64).1);
                    (ax + (bx - ax) * w, az + (bz - az) * w, h)
                };
                let (x, z) = b.relative(x, z);
                if legs == 12 && matches!(leg / 2, 1 | 4) {
                    continue;
                }
                assert_eq!(leg, endpoint(legs, channel));
                let leg = channel;
                channel += 1;
                let legs = axes;
                f[leg] = z - longitudinal;
                f[legs + leg] = lift;
                let spare = 16 - 2 * legs;
                if leg < spare {
                    f[2 * legs + leg] = x - lateral;
                }
                if 3 * legs + leg < 16 {
                    // Horizontal velocity relative to the body over this local interval.
                    let prev = path[i - subdivisions];
                    let p = prev.phase - b.phase + u;
                    let p = p - p.floor();
                    let (px, pz) = if p < duty {
                        (ax, az)
                    } else {
                        let mid = prev.phase - p + duty * 0.5;
                        let (a, b) = anchor(mid);
                        let (c, d) = anchor(mid + 1.);
                        let v = (p - duty) / (1. - duty);
                        let w = v * v * (3. - 2. * v);
                        (a + w * (c - a), b + w * (d - b))
                    };
                    f[3 * legs + leg] = z - prev.relative(px, pz).1;
                }
            }
            for (j, step) in [6, 12, 18].into_iter().enumerate() {
                let bk = path[i + step * subdivisions];
                let (x, z) = b.relative(bk.x, bk.z);
                f[16 + 2 * j] = x;
                f[17 + 2 * j] = z;
                if j == 2 {
                    let (s, c) = turn(bk.yaw - b.yaw);
                    f[22] = s;
                    f[23] = c;
                }
            }
            (f, support)
        };
        for tick in 0..frames {
            let (pose, support) = pose(pad + tick * subdivisions);
            let weighted: [f64; 24] = std::array::from_fn(|d| pose[d] * scale[d]);
            let features = weighted.map(|x| x.round_ties_even().clamp(-64., 63.) as i8);
            let sets = (1u64 << band)
                | (1u64 << (4 + variant))
                | if tick >= frames.saturating_sub(20) {
                    1u64 << 63
                } else {
                    0
                };
            let valid = tick > 1 && tick + 2 < frames && (tick * 13 + clip) % 101 != 0;
            let lead = ((support & 1) + 1) as u8;
            let predicate = Pred {
                sets,
                support,
                valid,
                lead,
                stance: 1 << band,
            };
            rows.push(Source {
                key: (id, base_tick + tick as u32 * 2),
                features,
                weighted,
                predicate,
                tags,
                penalty: 5 * ((tick / 29 + clip) % 8) as u8,
            });
        }
    }
    rows
}
