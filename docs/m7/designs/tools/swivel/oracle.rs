//! Differential controls in test builds only. Evaluate forces directly
//! in the fixed frame, without the planner's angular expansion.
use super::*;
fn arm() -> Arm {
    Arm {
        midpoint_mass: false,
        a: 0.32,
        b: 0.27,
        d: 0.495,
        radii: [0.06, 0.041, 0.032],
        m: [1.7, 1.25],
        limit: [18., 11.],
    }
}
struct Generator(u64);
impl Generator {
    fn bits(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn f(&mut self) -> f64 {
        ((self.bits() >> 11) as f64) * (1. / ((1u64 << 53) as f64))
    }
    fn u(&mut self) -> f64 {
        self.f() * 2. - 1.
    }
    fn v(&mut self, r: f64) -> Vec3 {
        std::array::from_fn(|_| self.u() * r)
    }
}
fn add(a: Vec3, b: Vec3) -> Vec3 {
    [0, 1, 2].map(|j| a[j] + b[j])
}
fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [0, 1, 2].map(|j| a[j] - b[j])
}
fn mul(a: Vec3, b: f64) -> Vec3 {
    a.map(|x| x * b)
}
fn blend(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    add(mul(a, 1. - t), mul(b, t))
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [0, 1, 2].map(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3])
}
fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn joints(a: Arm, theta: f64) -> [Vec3; 3] {
    let h = (a.a * a.a - a.b * a.b + a.d * a.d) / (2. * a.d);
    let r = (a.a * a.a - h * h).sqrt();
    [
        [0.; 3],
        [r * theta.cos(), r * theta.sin(), h],
        [0., 0., a.d],
    ]
}
fn torque(a: Arm, load: Drive, theta: f64, v: f64, alpha: f64) -> [f64; 2] {
    // World-space rod integration using Gauss-Legendre points. No angular-frame algebra.
    let [s, e, w] = joints(a, theta);
    let acc = [
        -e[0] * v * v - e[1] * alpha,
        -e[1] * v * v + e[0] * alpha,
        0.,
    ];
    let mut result = [0.; 2];
    for (idx, joint) in [s, e].into_iter().enumerate() {
        let mut net = load.moment;
        net = add(net, cross(sub(w, joint), load.f));
        let offset = if a.midpoint_mass {
            0.
        } else {
            (1.0 / 12.0f64).sqrt()
        };
        for (part, origin) in [s, w].into_iter().enumerate().skip(idx) {
            for x in [0.5 - offset, 0.5 + offset] {
                let r = sub(blend(origin, e, x), joint);
                let f = mul(sub(load.g, mul(acc, x)), a.m[part] * 0.5);
                net = add(net, cross(r, f));
            }
        }
        result[idx] = dot(net, net);
    }
    result
}
fn gap2(a: Arm, theta: f64, p: Vec3, r: f64) -> f64 {
    // Minimize the squared distance deficit on the actual taper.
    let j = joints(a, theta);
    let mut min = f64::INFINITY;
    for i in 0..2 {
        let x = sub(j[i], p);
        let y = sub(j[i + 1], j[i]);
        let u = a.radii[i] + r;
        let v = a.radii[i + 1] - a.radii[i];
        let c = dot(y, y) - v * v;
        let b = dot(x, y) - u * v;
        let t = if c > 0. { (-b / c).clamp(0., 1.) } else { 0. };
        for w in [0., t, 1.] {
            let q = add(x, mul(y, w));
            let z = u + v * w;
            min = min.min(dot(q, q) - z * z);
        }
    }
    min
}
#[test]
fn signed_search() {
    let mut rng = Generator(0xd8d1);
    for i in 0..250_000 {
        let x = rng.u() * 10.;
        let y = if i % 13 == 0 { 0. } else { rng.u() * 10. };
        let th = ((i % 64) as f64 - 32.) * DELTA;
        let special = x * th.cos() + y * th.sin() + 0.008727 * (x * x + y * y).sqrt() + 1e-9;
        let z = match i % 4 {
            0 => special,
            1 => special.next_up(),
            2 => special.next_down(),
            _ => rng.u() * 12.,
        };
        assert_eq!(
            mask::<true>(x, y, z),
            mask::<false>(x, y, z),
            "{i} {x} {y} {z}"
        );
    }
}
#[test]
fn moments() {
    let mut rng = Generator(0xacf);
    let mut err = 0f64;
    for _ in 0..50_000 {
        let mut a = arm();
        a.a = 0.2 + 0.25 * rng.f();
        a.b = 0.2 + 0.25 * rng.f();
        a.d = a.a.max(a.b) + rng.f() * a.a.min(a.b) * 0.95;
        a.midpoint_mass = rng.bits() & 1 != 0;
        a.m = [0.4 + 2. * rng.f(), 0.4 + 2. * rng.f()];
        let m = a.bind().unwrap();
        let load = Drive {
            g: rng.v(20.),
            f: rng.v(75.),
            moment: rng.v(10.),
        };
        let alpha = rng.u() * 1.5 * ALPHA;
        let v = rng.u() * 2. * W;
        let t = rng.u() * std::f64::consts::PI;
        for (j, (b, y)) in m
            .bounds(load, alpha, v * v)
            .iter()
            .zip(torque(a, load, t, v, alpha))
            .enumerate()
        {
            let z = b.z[0] * t.cos() + b.z[1] * t.sin();
            let val = b.c + b.b[0] * t.cos() + b.b[1] * t.sin() - z * z + a.limit[j] * a.limit[j];
            err = err.max((val - y).abs());
        }
    }
    println!("100000 joint norm² max diff {err:e}");
    assert!(err < 2e-9);
}
#[test]
fn accepted_edges() {
    let mut rng = Generator(0x125);
    let mut all = 0usize;
    let mut checked = 0usize;
    let mut tight = 0usize;
    for k in 0..4096 {
        let mut a = arm();
        a.midpoint_mass = k % 2 == 0;
        a.radii = [
            0.06 + 0.015 * rng.u(),
            0.041 + 0.015 * rng.u(),
            0.032 + 0.015 * rng.u(),
        ];
        a.d += 0.075 * rng.u();
        let l0 = Drive {
            g: rng.v(9.),
            f: rng.v(40.),
            moment: rng.v(3.),
        };
        let l1 = Drive {
            g: add(l0.g, rng.v(2.)),
            f: add(l0.f, rng.v(4.)),
            moment: add(l0.moment, rng.v(1.)),
        };
        let p = [
            0.15 + 0.07 * rng.u(),
            0.085 * rng.u(),
            0.25 + 0.20 * rng.u(),
        ];
        let bl = Ball {
            a: p,
            b: add(p, rng.v(0.02)),
            radius: 0.017,
        };
        let t = Tick {
            load: [l0, l1],
            obstacles: &[bl],
            legal_cells: !0,
        };
        let m = a.bind().unwrap();
        let fast = m.compiler().compile::<true, true>(&t).unwrap();
        assert_eq!(fast, m.compiler().compile::<false, false>(&t).unwrap());
        for (idx, (i, j)) in TRANS.into_iter().enumerate() {
            let bits = fast.0[idx];
            if bits == 0 {
                continue;
            }
            all += bits.count_ones() as usize;
            let code = if k & 1 != 0 {
                bits.trailing_zeros()
            } else {
                63 - bits.leading_zeros()
            };
            for x in 0..=16 {
                let u = x as f64 / 16.;
                let load = Drive {
                    g: blend(l0.g, l1.g, u),
                    f: blend(l0.f, l1.f, u),
                    moment: blend(l0.moment, l1.moment, u),
                };
                let d = j as f64 - i as f64;
                let v = (i as f64 - 2. + d * u * u * (3. - 2. * u)) * W;
                let alpha = d * 6. * u * (1. - u) * ALPHA;
                let ang = (code as f64 - 32. + 2. * (i as f64 - 2.) * u + d * u * u * u * (2. - u))
                    * DELTA;
                let q = gap2(a, ang, blend(bl.a, bl.b, u), bl.radius);
                assert!(q > 0.);
                if q < 1e-3 {
                    tight += 1;
                }
                let val = torque(a, load, ang, v, alpha);
                for (z, limit) in val.into_iter().zip(a.limit) {
                    assert!(z < limit * limit)
                }
                checked += 1;
            }
        }
    }
    println!("4096 scenes {all} accepted edge origins, {checked} direct substep checks, {tight} within 1e-3 gap²");
    assert!(checked > 100000 && tight > 1000);
}
