//! Offline coverage check for the existing K5 code. Keep candidate tests
//! private and advance bend history once per actual steering knot.
use crate::inn::{propose, Inn, BALL, N, START};
use crate::math::V;
use crate::scene::{sample, Route};
use crate::solve::State;
const PARTS: usize = 1024;

fn narrow(v: V) -> [f32; 3] {
    v.array().map(|x| x as f32)
}
fn history() -> [i16; 3] {
    let mut bend = [0; 3];
    for t in 0..START {
        let j = sample(t, Route::Direct).unwrap().actors[1].joint;
        let (s, e, w) = (j[7], j[8], j[9]);
        let axis = (w - s).unit();
        let pole = (e - s - axis * axis.dot(e - s)).unit();
        bend = k5::warm_bend(narrow(s), narrow(w), narrow(pole), bend).unwrap()
    }
    assert_ne!(bend, [0; 3]);
    bend
}

fn cover(p: V, guard: f64, mut test: impl FnMut([i16; 2])) -> bool {
    // Lower hemisphere only, as checked here. Bound numerator and
    // denominator separately. Preserve both signs when x crosses zero.
    let span = p.array().map(|x| ((x - guard) as f32, (x + guard) as f32));
    assert!(span[1].1 < 0. && span[2].1 < 0.);
    let lower = span.map(|(lo, hi)| {
        if lo <= 0. && hi >= 0. {
            0.
        } else {
            lo.abs().min(hi.abs())
        }
    });
    let upper = span.map(|(lo, hi)| lo.abs().max(hi.abs()));
    let low = (lower[0] + lower[1]) + lower[2];
    let high = (upper[0] + upper[1]) + upper[2];
    assert!(low >= 0.99 && high < 2.);
    let magnitude = |i: usize| {
        let encode = |v: f32| k5::det_round_rne_fast_i32((1. - v) * 32767.) as i16;
        let lo = encode(upper[i] / low);
        let hi = encode(lower[i] / high);
        assert!(lo > 0 && hi >= lo && hi - lo <= 16);
        lo..=hi
    };
    let (x, y) = (magnitude(1), magnitude(0));
    let mut hit = false;
    let expected = k5::code_for(narrow(p));
    for sign in [-1, 1] {
        if (sign > 0 && span[0].1 < 0.) || (sign < 0 && span[0].0 > 0.) {
            continue;
        }
        for a in x.clone() {
            for b in y.clone() {
                let code = [a * sign, -b];
                hit |= code == expected;
                test(code)
            }
        }
    }
    assert!(hit);
    span[0].0 <= 0. && span[0].1 >= 0.
}

pub fn check() {
    let control = Inn::bind();
    let (path, _) = propose(&control.edges::<false, true>()).unwrap();
    let (s, w, u, v) = (control.s, control.wrist, control.u, control.v);
    assert!((0..3).all(|i| u.array()[i].abs() + v.array()[i].abs() <= 1.5));
    let root = narrow(s);
    let wrist = narrow(w);
    let mut bend = history();
    let mut cases = 0;
    let mut seam = 0;
    let mut peak = [0f64; 4];
    let mut gap_low = f64::INFINITY;
    let mut neutral = f64::INFINITY;
    let pole = |(x, y)| u * x + v * y;
    let radius = (control.neutral - s).cross(control.n).norm();
    let knot = |state: State, bend| {
        k5::sample_code(root, wrist, k5::code_for(narrow(pole(state.pole()))), bend).unwrap()
    };
    for (i, pair) in path.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        // The largest speed over a subinterval times half its duration
        // bounds angular travel from its center. Add a component guard.
        let speed = a.speed().abs().max(b.speed().abs());
        let delta = f64::from(speed).to_radians() / PARTS as f64;
        let guard = 1.5 * delta + 2.5e-7;
        let (ca, cb) = (control.ball(i), control.ball(i + 1));
        let movement = (cb - ca).norm() / (2. * PARTS as f64);
        for index in 0..PARTS {
            let f = (index as f64 + 0.5) / PARTS as f64;
            let cs = a.interpolate(b, f).unwrap();
            let target = control.elbow(cs);
            let ball = ca + (cb - ca) * f;
            let gap = |a: V, b: V, r: f64| {
                let d = b - a;
                let t = (d.dot(ball - a) / d.norm2()).clamp(0., 1.);
                (ball - (a + d * t)).norm() - BALL - r
            };
            neutral =
                neutral
                    .min(gap(s, control.neutral, 0.043))
                    .min(gap(control.neutral, w, 0.038));
            seam += usize::from(cover(pole(cs), guard, |code| {
                let (out, _) = k5::sample_code(root, wrist, code, bend).unwrap();
                let [actual, tip, packed] = out.map(V::from);
                let errors = [
                    (actual - target).norm() + radius * delta,
                    (tip - w).norm(),
                    (packed - w).norm(),
                    (tip - packed).norm(),
                ];
                for (m, x) in peak.iter_mut().zip(errors) {
                    assert!(x.is_finite());
                    *m = m.max((x + 1e-9) * 1000.);
                }
                let clear = gap(V::from(root), actual, 0.043).min(gap(actual, tip, 0.038));
                assert!(clear > movement + 1e-9);
                gap_low = gap_low.min(clear - movement - 1e-9);
                cases += 1;
            }));
        }
        bend = knot(a, bend).1;
    }
    knot(path[N], bend);
    assert!(peak.iter().all(|x| *x < 0.5));
    assert!(gap_low > 0.011 && neutral < -0.019 && seam > 0);
    println!(
        concat!(
            "{{\"bins\":{},\"fits\":{},\"seams\":{},\"max_mm\":{:?},",
            "\"min_gap_mm\":{},\"neutral_sample_mm\":{}}}"
        ),
        N * PARTS,
        cases,
        seam,
        peak,
        gap_low * 1000.,
        neutral * 1000.
    );
}
