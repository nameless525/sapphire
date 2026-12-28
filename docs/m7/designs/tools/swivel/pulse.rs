//! A separate uniform-rod control. At tick ten the player may let go.
//! The force and ball paths are identical until that decision.
use crate::inn::{BALL, POSITIVE};
use crate::solve::*;

const CUT: usize = 10;
const N: usize = 36;
const AFTER: usize = N - CUT;
type Path = [State; N + 1];

pub fn rig() -> Arm {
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

fn at(t: usize, cancel: bool, peak: f64) -> (Vec3, Drive) {
    let u = t as f64;
    let x = if cancel && t > CUT {
        0.08 + 0.010 * (t - CUT) as f64
    } else {
        0.010 * (18. - u).abs()
    };
    let f = if cancel && t > CUT {
        (1. - (t - CUT) as f64 / 6.).max(0.)
    } else {
        1.
    };
    let amount = 30. + (peak - 30.) * (3. - (u - 5.5).abs()).clamp(0., 1.);
    (
        [0.120 + x, -0.018, 0.332],
        Drive {
            moment: [0.; 3],
            g: [-9.81, 0., 0.],
            f: [amount * f, 0., 0.],
        },
    )
}

fn span<const LEN: usize, const SEARCH: bool, const REUSE: bool>(
    model: Model,
    start: usize,
    cancel: bool,
    peak: f64,
) -> [Edges; LEN] {
    let mut compiler = model.compiler();
    std::array::from_fn(|i| {
        let (a, x) = at(i + start, cancel, peak);
        let (b, y) = at(i + start + 1, cancel, peak);
        compiler
            .compile::<SEARCH, REUSE>(&Tick {
                load: [x, y],
                obstacles: &[Ball { a, b, radius: BALL }],
                legal_cells: POSITIVE,
            })
            .unwrap()
    })
}

pub fn branches<const SEARCH: bool, const REUSE: bool>(peak: f64) -> Result<[Path; 2], Error> {
    if !(0.0..=600.).contains(&peak) {
        return Err(Error::Load);
    }
    let model = rig().bind()?;
    let common = span::<CUT, SEARCH, REUSE>(model, 0, false, peak);
    let tails = [false, true].map(|cancel| span::<AFTER, SEARCH, REUSE>(model, CUT, cancel, peak));

    let mut suffix = [[Budget::default(); AFTER + 1]; 2];
    for (edges, rows) in tails.iter().zip(suffix.iter_mut()) {
        backward(edges, Budget::rest(0)?, rows)?;
    }
    // At the cut both continuations must be available from the SAME
    // angle and velocity under the SAME remaining effort budget.
    let goal = suffix[0][0].both(suffix[1][0]);
    let mut shared = [Budget::default(); CUT + 1];
    let mut paths = [[HOME; N + 1]; 2];
    let cost = plan(&common, HOME, goal, &mut shared, &mut paths[0][..=CUT])?;
    let [a, b] = &mut paths;
    b[..=CUT].copy_from_slice(&a[..=CUT]);
    for ((path, edges), history) in paths.iter_mut().zip(tails).zip(suffix.iter()) {
        for (i, edge) in edges.iter().enumerate() {
            path[CUT + i + 1] = edge.step(path[CUT + i], Some(&history[i + 1])).unwrap()
        }
    }
    let spent = |p: &Path| {
        p.windows(2)
            .filter(|w| w[0].speed() != w[1].speed())
            .count()
    };
    assert_eq!(paths.iter().map(spent).max(), Some(cost));
    Ok(paths)
}

pub fn check() -> [[[i32; N + 1]; 2]; 2] {
    let out = [30., 45.].map(|peak| {
        let paths = branches::<false, true>(peak).unwrap();
        assert_eq!(paths, branches::<true, true>(peak).unwrap());
        assert_eq!(paths, branches::<true, false>(peak).unwrap());
        assert_eq!(paths, branches::<false, false>(peak).unwrap());
        paths.map(|p| p.map(State::angle))
    });
    assert_eq!(branches::<false, true>(55.), Err(Error::Unknown));
    assert_eq!(out[0][0].iter().position(|&a| a > 0), Some(6));
    assert_eq!(out[1][0].iter().position(|&a| a > 0), Some(3));
    assert_eq!(out[1].map(|p| p.into_iter().max().unwrap()), [20, 16]);
    out
}
