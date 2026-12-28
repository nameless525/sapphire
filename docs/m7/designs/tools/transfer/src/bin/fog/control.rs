//! BI5b fixture inputs and CPU oracle. No shader packing tricks or Morton
//! addressing here. Synthetic inputs are already shaded, including beam split.
use super::Mode;

#[derive(Default, Clone, Copy)]
struct Sample {
    tau: f32,
    b: [f32; 3],
    l: [f32; 3],
    j: [f32; 3],
    share: f32,
    phase: f32,
    visibility: f32,
}

fn lamp(tau: f32, value: f32) -> Sample {
    Sample {
        tau,
        j: [value; 3],
        visibility: 1.,
        phase: 1.,
        ..Sample::default()
    }
}

pub struct Ray(pub &'static str, Vec<Sample>);

pub fn fixtures() -> Vec<Ray> {
    let mut rays = vec![
        Ray("clear", vec![]),
        Ray("neg_zero", vec![lamp(-0.0, 1.0)]),
        Ray(
            "neutral",
            (0..48)
                .map(|z| Sample {
                    b: [0.013, 0.509, 1.34],
                    l: [0.17, 0.2, 0.03],
                    ..lamp([0., 1. / 4096., 0.0231, 0.113, 0.67, 1.1][z % 6], 0.)
                })
                .collect(),
        ),
        Ray(
            "shadow",
            vec![Sample {
                b: [0., 2., 0.],
                l: [1., 0., 0.],
                j: [0., 0., 1.],
                share: 0.5,
                visibility: 0.,
                ..lamp(1., 0.)
            }],
        ),
        Ray(
            "foreground",
            vec![
                Sample {
                    b: [600.; 3],
                    ..lamp(0.25, 0.)
                },
                lamp(0.5, 0.001),
            ],
        ),
        Ray(
            "weak",
            vec![
                Sample {
                    b: [1.; 3],
                    ..lamp(1., 0.001)
                };
                48
            ],
        ),
        Ray("haze", vec![lamp(1. / 2048., 1.); 48]),
        Ray("tiny", vec![lamp(1. / 67108864., 16384.)]),
        Ray(
            "amplified",
            vec![Sample {
                b: [100., 0., 0.],
                j: [0., 0.1, 0.],
                ..lamp(1., 0.)
            }],
        ),
        Ray(
            "lost",
            vec![Sample {
                b: [100., 0., 0.],
                j: [0., 0.09, 0.],
                ..lamp(1., 0.)
            }],
        ),
        Ray(
            "mixed",
            (0..47)
                .map(|z| Sample {
                    b: [2., 0., 0.],
                    l: [0., 1., 0.],
                    j: [0., 0., 1.],
                    share: 0.5,
                    phase: 2.,
                    visibility: 0.25,
                    ..lamp([1. / 2048., 0.13, 0.5][z % 3], 0.)
                })
                .collect(),
        ),
        Ray("scatter overflow", vec![lamp(1., 250000.)]),
        Ray("prefix overflow", vec![lamp(0.25, 250000.); 2]),
    ];
    for bad in [-1., 497., f32::NAN, f32::INFINITY] {
        rays.push(Ray("bad depth", vec![lamp(bad, 1.)]));
    }
    // Every e4m4 midpoint and one value on either side. Black scatter
    // isolates depth packing, including a final partial group of four bytes.
    let steps: Vec<_> = (0..255)
        .flat_map(|i| {
            let (a, b) = (depth(i), depth(i + 1));
            let m = (a + b) / 2.;
            let eps = (b - a) / 1024.;
            [m - eps, m, m + eps].map(|tau| lamp(tau as f32, 0.))
        })
        .collect();
    rays.extend(steps.chunks(48).map(|c| Ray("e4m4", c.to_vec())));
    rays
}

pub fn inputs(rays: &[Ray]) -> Vec<u8> {
    let mut data = vec![];
    for Ray(_, cells) in rays {
        data.extend((cells.len() as u32).to_le_bytes());
        data.extend([0; 12]);
        for i in 0..48 {
            // Invalid padding makes accidental marches beyond the cutoff visible.
            let a = cells.get(i).copied().unwrap_or(lamp(-1., 0.));
            for x in
                a.b.into_iter()
                    .chain([a.tau])
                    .chain(a.l)
                    .chain([a.visibility])
                    .chain(a.j)
                    .chain([a.share, a.phase, 0., 0., 0.])
            {
                data.extend(x.to_le_bytes());
            }
        }
    }
    data
}

fn depth(code: u32) -> f64 {
    let (e, m) = (code / 16, code % 16);
    if e == 0 {
        m as f64 / 1024.
    } else {
        (16 + m) as f64 * 2f64.powi(e as i32 - 11)
    }
}

fn nearest(tau: f64) -> u32 {
    (0..=255)
        .min_by(|&a, &b| {
            (depth(a) - tau)
                .abs()
                .total_cmp(&(depth(b) - tau).abs())
                .then((a % 2).cmp(&(b % 2)))
        })
        .unwrap()
}

// Try every shared exponent until all three rounded mantissas fit.
fn pack(c: [f64; 3]) -> (u32, [f64; 3]) {
    for e in 0..32 {
        let step = 2f64.powi(e - 24);
        let [r, g, b] = c.map(|x| ((x as f32 as f64) / step).round() as u32);
        if r.max(g).max(b) < 512 {
            return (
                (e as u32) << 27 | b << 18 | g << 9 | r,
                [r, g, b].map(|x| x as f64 * step),
            );
        }
    }
    unreachable!()
}

pub struct Reference {
    pub edges: [[f64; 4]; 49],
    pub words: [u32; 60],
    pub fault: u32,
}

fn cleared(fault: u32) -> Reference {
    Reference {
        edges: [[0., 0., 0., 1.]; 49],
        words: [0; 60],
        fault,
    }
}

pub fn reference(mode: Mode, ray: &Ray) -> Reference {
    let mut out = cleared(0);
    let (mut lit, mut base) = ([0.; 3], [0.; 3]);
    let mut trans = 1.;
    for (z, a) in ray.1.iter().enumerate() {
        if !(0.0..=496.).contains(&a.tau) {
            return cleared(1);
        }
        let mut tau = f64::from(a.tau);
        if mode == Mode::Matched {
            let code = nearest(tau);
            out.words[48 + z / 4] |= code << (8 * (z % 4));
            tau = depth(code);
        }
        let (s, p, v) = (a.share as f64, a.phase as f64, a.visibility as f64);
        let mut c = [0.; 3];
        let mut b = [0.; 3];
        // Two separately lit rays in f64, including for the signed control.
        for k in 0..3 {
            let (even, lobe) = (a.b[k] as f64, a.l[k] as f64);
            c[k] = -(-tau).exp_m1() * (even * (1. - s + s * p * v) + lobe * v + a.j[k] as f64);
            b[k] = -(-tau).exp_m1() * (even + lobe);
        }
        if mode != Mode::Dense {
            if c.into_iter().chain(b).any(|x| x > 65408.) {
                return cleared(2);
            }
            (out.words[z], c) = pack(c);
            b = pack(b).1;
        }
        let mut edge = [0.; 4];
        for k in 0..3 {
            lit[k] += trans * c[k];
            base[k] += trans * b[k];
            edge[k] = lit[k] - base[k];
            if edge[k].abs() > 65504. {
                return cleared(3);
            }
        }
        trans *= (-tau).exp();
        edge[3] = trans;
        out.edges[z + 1] = edge;
    }
    let tail = out.edges[ray.1.len()];
    out.edges[ray.1.len() + 1..].fill(tail);
    out
}
