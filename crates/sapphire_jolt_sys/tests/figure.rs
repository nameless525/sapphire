//! A figure falls, holds together, stays on every kind of ground, and does the same again.

mod common;

use std::ptr::{null, null_mut};

use common::figure::{
    LINKS, STEP, fall, figure, floor, joints, leading, lying, made, parts, piece, sheet, slab, world,
};
use common::{UPRIGHT, World, at, body};
use sapphire_jolt_sys::*;

type V = [f32; 3];

fn turn(q: [f32; 4], v: V) -> V {
    let cross =
        |a: V, b: V| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let u = [q[0], q[1], q[2]];
    let t = cross(u, v).map(|x| 2.0 * x);
    let again = cross(u, t);
    std::array::from_fn(|i| v[i] + q[3] * t[i] + again[i])
}

fn point(state: &PartState, local: V) -> V {
    let turned = turn(state.rotation, local);
    std::array::from_fn(|i| state.position[i] + turned[i])
}

fn distance(a: V, b: V) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// The widest gap between a joint's anchors.
fn gap(states: &[PartState]) -> f32 {
    let each = joints().into_iter().map(|joint| {
        let [a, b] = [joint.parent, joint.child].map(|part| &states[part as usize]);
        distance(point(a, joint.anchor[0]), point(b, joint.anchor[1]))
    });
    each.fold(0.0, f32::max)
}

/// How far the parts are from a solid at the least, by a point's own distance from it: along each capsule's middle, and
/// along each box's edges.
fn clearance(states: &[PartState], from: impl Fn(V) -> f32) -> f32 {
    let along = || (0..=8).map(|step| step as f32 / 4.0 - 1.0);
    let mut low = f32::INFINITY;
    for (part, state) in parts().iter().zip(states) {
        let size = part.size;
        if part.shape == SHAPE_BOX {
            for (axis, t, corner) in
                (0..3).flat_map(|axis| along().flat_map(move |t| (0..4).map(move |corner| (axis, t, corner))))
            {
                let mut local = [t; 3];
                local[(axis + 1) % 3] = if corner & 1 == 0 { -1.0 } else { 1.0 };
                local[(axis + 2) % 3] = if corner & 2 == 0 { -1.0 } else { 1.0 };
                low = low.min(from(point(state, std::array::from_fn(|i| local[i] * size[i]))));
            }
        } else {
            low = along().map(|t| from(point(state, [0.0, t * size[0], 0.0])) - size[1]).fold(low, f32::min);
        }
    }
    low
}

fn bits(states: &[PartState]) -> Vec<u32> {
    let each = |s: &PartState| [&s.position[..], &s.rotation, &s.linear, &s.angular].concat();
    states.iter().flat_map(each).map(f32::to_bits).collect()
}

#[test]
fn a_figure_rests_on_every_kind_of_ground_and_holds_together() {
    /// Its name, its pieces, and a point's distance from it.
    type Bed = (&'static str, Vec<Piece>, fn(V) -> f32);
    let grounds: [Bed; 5] = [
        ("a plane", vec![floor()], |p| p[1]),
        ("a wide box", vec![slab(100.0)], |p| p[1]),
        ("triangles", sheet(8), |p| p[1]),
        ("a sphere", vec![piece(SHAPE_SPHERE, &[0.75, -50.0, 0.0, 50.0])], |p| {
            distance(p, [0.75, -50.0, 0.0]) - 50.0
        }),
        ("a capsule", vec![piece(SHAPE_CAPSULE, &[-9.0, -5.0, 0.0, 9.0, -5.0, 0.0, 5.0])], |p| {
            distance(p, [p[0], -5.0, 0.0]) - 5.0
        }),
    ];
    for (name, ground, from) in grounds {
        let states = fall(&made(&ground), 0.6, 300);
        let clear = clearance(&states, from);
        // A round piece meets a box at one point, and the box rocks on it.
        let sunk =
            if ground[0].shape == SHAPE_SPHERE || ground[0].shape == SHAPE_CAPSULE { 0.02 } else { 0.006 };
        assert!(clear.abs() < sunk, "on {name}: {clear}");
        assert!(gap(&states) < 0.01, "on {name}: {}", gap(&states));
    }
}

/// A head 32 mm into the edge of a table, askew: Jolt's own contact points are 3 mm deep there, which is less than a
/// figure may overlap, so by them alone it would stay. (The edge is rounded: that's 4 mm of the depth.)
#[test]
fn a_part_deep_in_an_edge_is_pushed_out() {
    let head = [Part { size: [0.0195, 0.0978, 0.0], shape: SHAPE_CAPSULE, mass: 4.0, inertia: [0.02; 3] }];
    let table = piece(SHAPE_BOX, &[3.05, 0.09, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 0.09, 3.0]);
    // `move_figure` wants room for a chain's states, and reads and writes the first alone.
    let mut states = lying(0.0);
    states[0] = PartState {
        position: [0.0167, 0.2446, 0.0],
        rotation: [-0.78378, 0.27216, 0.54749, 0.10895],
        ..PartState::default()
    };
    let depth = |state: &PartState| {
        let ends = [-0.0195, 0.0, 0.0195].map(|y| {
            let at = point(state, [0.0, y, 0.0]);
            (0.05 - at[0]).max(0.0).hypot((at[1] - 0.18).max(0.0))
        });
        0.0978 - ends.into_iter().fold(f32::INFINITY, f32::min)
    };
    assert!((0.032..0.033).contains(&depth(&states[0])), "{}", depth(&states[0]));

    let world = world();
    assert_eq!(world.figure(&figure(&head, &[]), &states[..1]), Status::OK);
    assert_eq!(world.ground(&[table]), Status::OK);
    assert_eq!(world.start(&figure(&head, &[]), &states[..1]), Status::OK);
    for _ in 0..30 {
        assert_eq!(world.move_figure(&FigureStep { gravity: [0.0; 3], ..STEP }, &mut states).0, Status::OK);
    }
    assert!(depth(&states[0]) < 0.011, "{}", depth(&states[0]));
}

/// A foot's lowest corner.
fn low_corner(foot: &Part, state: &PartState) -> f32 {
    let corner =
        |i: usize| std::array::from_fn(|a| if i >> a & 1 == 0 { foot.size[a] } else { -foot.size[a] });
    (0..8).map(|i| point(state, corner(i))[1]).fold(f32::INFINITY, f32::min)
}

const FOOT: Part = Part { size: [0.04, 0.035, 0.13], shape: SHAPE_BOX, mass: 1.0, inertia: [0.01; 3] };

/// A foot toe down in the ground at `[x, y, z]`, its middle just over it, and driven down at 0.5 m/s for ten steps: how
/// far its lowest corner is over the ground after each.
fn driven_down(ground: &[Piece], [x, y, z]: V) -> [f32; 10] {
    let toe_down = std::f32::consts::FRAC_1_SQRT_2;
    let (position, rotation) = ([x, y + 0.001, z], [toe_down, 0.0, 0.0, toe_down]);
    let mut states = lying(0.0);
    states[0] = PartState { position, rotation, ..PartState::default() };
    let (world, alone) = (world(), [FOOT]);
    assert_eq!(world.figure(&figure(&alone, &[]), &states[..1]), Status::OK);
    assert_eq!(world.ground(ground), Status::OK);
    assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
    let step = FigureStep { gravity: [0.0; 3], ..STEP };
    std::array::from_fn(|_| {
        (states[0].linear, states[0].angular) = ([0.0, -0.5, 0.0], [0.0; 3]);
        assert_eq!(world.move_figure(&step, &mut states).0, Status::OK);
        low_corner(&FOOT, &states[0]) - y
    })
}

/// The shortest way out of each of two triangles is sideways, over the seam they share and into the other. A part across
/// it goes up all the same, wherever the ground is. Jolt's own hits cancel, and the foot goes on down.
#[test]
fn a_part_deep_in_a_seam_is_pushed_up() {
    for at in [[0.6, 0.0, 0.6], [30.6, 4.0, 0.6]] {
        let corner = |i: f32, j: f32| [at[0] - 0.6 + i, at[1], j];
        let [a, b, c, d] = [corner(-5.0, -5.0), corner(-5.0, 5.0), corner(5.0, 5.0), corner(5.0, -5.0)];
        let ground = [[a, b, c], [a, c, d]].map(|corners| piece(SHAPE_TRIANGLE, corners.as_flattened()));
        let under = driven_down(&ground, at);
        assert!(under[9] > -0.008, "still under it: {under:?}");
    }
}

const LIMB: Part = Part { size: [0.2, 0.05, 0.05], shape: SHAPE_BOX, mass: 2.0, inertia: [0.02; 3] };

/// A limb lies on two triangles that bend down where they meet, one end at the seam or a little over it. The plane of the
/// triangle behind is over the one it lies on, and isn't what holds it: it lies along the slope.
#[test]
fn a_part_past_a_seam_lies_on_the_slope() {
    for degrees in [2.0_f32, 4.0, 4.8] {
        let slope = degrees.to_radians();
        let [near, far] = [[0.0, 0.0, -2.0], [0.0, 0.0, 2.0]];
        let ground = [[near, [-4.0, 0.0, 0.0], far], [near, far, [4.0, -4.0 * slope.tan(), 0.0]]]
            .map(|corners| piece(SHAPE_TRIANGLE, corners.as_flattened()));
        for end in [0.01, -0.004] {
            let (along, up) = (end + LIMB.size[0], LIMB.size[1] - 0.004);
            let mut states = lying(0.0);
            states[0] = PartState {
                position: [
                    along * slope.cos() + up * slope.sin(),
                    up * slope.cos() - along * slope.sin(),
                    0.0,
                ],
                rotation: [0.0, 0.0, -(0.5 * slope).sin(), (0.5 * slope).cos()],
                ..PartState::default()
            };
            let (world, alone) = (world(), [LIMB]);
            assert_eq!(world.figure(&figure(&alone, &[]), &states[..1]), Status::OK);
            assert_eq!(world.ground(&ground), Status::OK);
            assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
            for _ in 0..240 {
                assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK);
            }
            let lies = -2.0 * states[0].rotation[2].atan2(states[0].rotation[3]).to_degrees();
            assert!((lies - degrees).abs() < 0.5, "{degrees}° down, its end at {end} m: it lies at {lies}°");
        }
    }
}

/// A limb over the rim of a wall of triangles, 6 mm into the top and its middle just off the face. The face's lower
/// triangle has no part of the rim, and must not push it off the wall.
#[test]
fn a_part_over_a_rim_is_not_thrown_off() {
    let [low, high, back] = [[0.0, 0.0], [0.0, 0.1], [2.0, 0.1]].map(|[x, y]| [-3.0, 3.0].map(|z| [x, y, z]));
    let ground = [
        [low[0], low[1], high[1]],
        [low[0], high[1], high[0]],
        [high[0], high[1], back[1]],
        [high[0], back[1], back[0]],
    ]
    .map(|corners: [V; 3]| piece(SHAPE_TRIANGLE, corners.as_flattened()));
    for (speed, z) in [-0.5, 0.0, 1.0, 2.0].into_iter().flat_map(|speed| [-2.7, 0.0, 2.7].map(|z| (speed, z)))
    {
        let mut states = lying(0.0);
        states[0] = PartState {
            position: [-0.02, 0.144, z],
            rotation: UPRIGHT,
            linear: [speed, -0.3, 0.0],
            ..PartState::default()
        };
        let (world, alone) = (world(), [LIMB]);
        assert_eq!(world.figure(&figure(&alone, &[]), &states[..1]), Status::OK);
        assert_eq!(world.ground(&ground), Status::OK);
        assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
        assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK);
        let went = states[0].position[0] + 0.02;
        assert!((went - speed / 120.0).abs() < 0.01, "at {speed} m/s, {z} m along: it went {went} m");
    }
}

/// An upright box a little over the seam of two flat triangles and a little in the ground, turned by next to nothing: its
/// side faces the seam, and it's still its bottom that's in the ground.
#[test]
fn a_part_on_a_seam_does_not_hop() {
    let ground = [
        [[0.0, 0.0, -2.0], [-4.0, 0.0, 0.0], [0.0, 0.0, 2.0_f32]],
        [[0.0, 0.0, -2.0], [0.0, 0.0, 2.0], [4.0, 0.0, 0.0]],
    ]
    .map(|corners| piece(SHAPE_TRIANGLE, corners.as_flattened()));
    let (world, alone) = (world(), [LIMB]);
    let mut states = lying(0.0);
    let still = FigureStep { gravity: [0.0; 3], ..STEP };
    let upright = PartState { rotation: UPRIGHT, position: [0.0, 1.0, 0.0], ..PartState::default() };
    assert_eq!(world.figure(&figure(&alone, &[]), &[upright]), Status::OK);
    assert_eq!(world.ground(&ground), Status::OK);
    for tilt in [0.0, 1.0e-7, 3.0e-7, 1.0e-6, 1.0e-5, 1.0e-3] {
        for number in 0..400 {
            let [over, deep] = [number % 20, number / 20].map(|i| 0.001 * (1 + i) as f32);
            let lean = |by: i32| tilt * ((number * by) % 7 - 3) as f32 / 3.0;
            let position = [LIMB.size[0] - over, LIMB.size[1] - deep, 0.01 * (number % 11) as f32];
            let turned = PartState { rotation: [lean(1), lean(2), lean(3), 1.0], position, ..upright };
            states[0] = turned;
            assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
            assert_eq!(world.move_figure(&still, &mut states).0, Status::OK);
            let up = states[0].position[1] - LIMB.size[1];
            assert!(
                up < 0.002,
                "tilted {tilt}, {over} m over and {deep} m in: it went to {up} m over the ground"
            );
        }
    }
}

/// A capsule lands along a ridge of 4 degrees. The ridge is nearest to both triangles, and they both see it come.
#[test]
fn a_part_landing_on_a_low_ridge_is_stopped() {
    let fall = 4.0 * 2.0_f32.to_radians().tan();
    let ground = [
        [[0.0, 0.0, -2.0], [-4.0, -fall, 0.0], [0.0, 0.0, 2.0]],
        [[0.0, 0.0, -2.0], [0.0, 0.0, 2.0], [4.0, -fall, 0.0]],
    ]
    .map(|corners| piece(SHAPE_TRIANGLE, corners.as_flattened()));
    let alone = [Part { size: [0.2, 0.05, 0.0], shape: SHAPE_CAPSULE, ..LIMB }];
    let along = std::f32::consts::FRAC_1_SQRT_2;
    let world = world();
    let mut deepest = 0.0_f32;
    for number in 0..40 {
        let mut states = lying(0.0);
        states[0] = PartState {
            position: [0.0, 0.07 + 0.001 * number as f32, 0.0],
            rotation: [along, 0.0, 0.0, along],
            linear: [0.0, -4.0, 0.0],
            ..PartState::default()
        };
        if number == 0 {
            assert_eq!(world.figure(&figure(&alone, &[]), &states[..1]), Status::OK);
            assert_eq!(world.ground(&ground), Status::OK);
        }
        assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
        for _ in 0..12 {
            assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK);
            deepest = deepest.max(0.05 - states[0].position[1]);
        }
    }
    assert!(deepest < 0.018, "{deepest} m into the ridge");
}

/// A part with its middle behind a triangle, though no more than 5 cm further than it's thick, is lifted out in front: on a
/// sheet, and under a valley's seam, where its middle is behind neither side's own face.
#[test]
fn a_part_a_little_behind_a_triangle_is_lifted_out() {
    let rise = 4.0 * 20.0_f32.to_radians().tan();
    let valley = [
        [[0.0, 0.0, -2.0], [-4.0, rise, 0.0], [0.0, 0.0, 2.0]],
        [[0.0, 0.0, -2.0], [0.0, 0.0, 2.0], [4.0, rise, 0.0]],
    ]
    .map(|corners| piece(SHAPE_TRIANGLE, corners.as_flattened()));
    for (name, ground) in [("sheet", sheet(8)), ("valley", valley.to_vec())] {
        for (x, behind) in [0.0, 0.3].into_iter().flat_map(|x| [0.001, 0.04, 0.08].map(|behind| (x, behind)))
        {
            let x = if name == "valley" { 0.0 } else { x };
            let ball = [Part { size: [0.05, 0.0, 0.0], shape: SHAPE_SPHERE, ..LIMB }];
            for alone in [[LIMB], ball] {
                let mut states = lying(0.0);
                states[0] =
                    PartState { position: [x, -behind, 0.1], rotation: UPRIGHT, ..PartState::default() };
                let world = world();
                assert_eq!(world.figure(&figure(&alone, &[]), &states[..1]), Status::OK);
                assert_eq!(world.ground(&ground), Status::OK);
                assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
                for _ in 0..120 {
                    assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK);
                }
                let up = states[0].position[1];
                assert!(up > 0.043, "{name}, {behind} m behind at {x}: its middle is at {up} m");
            }
        }
    }
}

/// A wall of one side is passed from behind and holds from in front, and a part on a closed block 8 cm thick isn't pulled
/// out of its bottom.
#[test]
fn a_part_far_behind_a_triangle_is_let_by() {
    let still = FigureStep { gravity: [0.0; 3], ..STEP };
    let wall = [[0.0, -2.0, -2.0], [0.0, -2.0, 2.0], [0.0, 4.0, 0.0]]; // faces -X
    for (from, held) in [(0.5, false), (-0.5, true)] {
        let (world, alone) = (world(), [LIMB]);
        let mut states = lying(0.0);
        states[0] = PartState {
            position: [from, 0.0, 0.0],
            rotation: UPRIGHT,
            linear: [-6.0 * from, 0.0, 0.0],
            ..PartState::default()
        };
        assert_eq!(world.figure(&figure(&alone, &[]), &states[..1]), Status::OK);
        assert_eq!(world.ground(&[piece(SHAPE_TRIANGLE, wall.as_flattened())]), Status::OK);
        assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
        for _ in 0..60 {
            assert_eq!(world.move_figure(&still, &mut states).0, Status::OK);
        }
        let x = states[0].position[0];
        assert!(x < -0.19, "held {held}: it went from {from} to {x}");
    }

    let (top, bottom) = (sheet(2), sheet(2));
    let turned = bottom.into_iter().map(|mut piece| {
        let [a, b, c] = [0, 3, 6].map(|at| [piece.values[at], -0.08, piece.values[at + 2]]);
        piece.values[..9].copy_from_slice([a, c, b].as_flattened());
        piece
    });
    let block: Vec<Piece> = top.into_iter().chain(turned).collect();
    let (world, alone) = (world(), [LIMB]);
    let mut states = lying(0.0);
    states[0] = PartState { position: [0.1, 0.3, 0.1], rotation: UPRIGHT, ..PartState::default() };
    assert_eq!(world.figure(&figure(&alone, &[]), &states[..1]), Status::OK);
    assert_eq!(world.ground(&block), Status::OK);
    assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
    for _ in 0..240 {
        assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK);
    }
    assert!((states[0].position[1] - 0.05).abs() < 0.007, "{:?}", states[0]);
}

/// A part beside a thin wall is behind the wall's other side, and one on a ridge's slope behind the other slope. Neither is
/// in the ground, so nothing moves it over.
#[test]
fn a_part_beside_a_thin_wall_is_not_pulled_through_it() {
    // A block under the line, 2 m to either side of z = 0.
    let block = |line: &[[f32; 2]]| -> Vec<Piece> {
        let quad = |from: [f32; 2], to: [f32; 2], z: [f32; 2]| {
            let [a, b, c, d] =
                [(from, z[0]), (from, z[1]), (to, z[1]), (to, z[0])].map(|([x, y], z)| [x, y, z]);
            [[a, b, c], [a, c, d]]
        };
        let strips = [[-2.0, -0.5], [-0.5, 0.5], [0.5, 2.0]];
        line.windows(2)
            .flat_map(|ends| strips.map(|z| quad(ends[0], ends[1], z)))
            .flatten()
            .map(|corners| piece(SHAPE_TRIANGLE, corners.as_flattened()))
            .collect()
    };
    let wall = |thick: f32| {
        let x = 0.5 * thick;
        block(&[[-2.0, 0.0], [-x, 0.0], [-x, 0.5], [x, 0.5], [x, 0.0], [2.0, 0.0]])
    };
    let ridge = block(&[[-2.0, -2.0], [0.0, 0.0], [2.0, -2.0]]);
    let left = block(&[[0.0, 0.0], [0.0, 0.5]]);
    let right = block(&[[0.0, 0.5], [0.0, 0.0]]);
    let still = FigureStep { gravity: [0.0; 3], ..STEP };
    // Each just clear of what's beside it.
    for (name, ground, [x, y]) in [
        ("a 2 cm wall", wall(0.02), [-0.061, 0.25]),
        ("a 5 cm wall", wall(0.05), [-0.076, 0.25]),
        ("a sheet of two sides", [left.clone(), right.clone()].concat(), [-0.051, 0.25]),
        ("a sheet of two sides, the far one first", [right, left].concat(), [-0.051, 0.25]),
        ("a ridge", ridge, [-0.1, -0.02]),
    ] {
        for z in [-0.4, 0.0, 0.1, 0.45] {
            let (world, alone) = (world(), [Part { size: [0.05, 0.0, 0.0], shape: SHAPE_SPHERE, ..LIMB }]);
            let mut states = lying(0.0);
            states[0] = PartState { position: [x, y, z], rotation: UPRIGHT, ..PartState::default() };
            assert_eq!(world.figure(&figure(&alone, &[]), &states[..1]), Status::OK);
            assert_eq!(world.ground(&ground), Status::OK);
            assert_eq!(world.start(&figure(&alone, &[]), &states[..1]), Status::OK);
            for _ in 0..30 {
                assert_eq!(world.move_figure(&still, &mut states).0, Status::OK);
            }
            let moved = distance(states[0].position, [x, y, z]);
            assert!(moved < 0.002, "{name} at {z}: it moved {moved} m to {:?}", states[0].position);
        }
    }
}

/// Two flat tiles meet along a line, but at no corner of each other's. A part under the line comes up all the same,
/// whichever tile's triangles come first.
#[test]
fn a_part_behind_tiles_whose_corners_do_not_match_is_lifted_out() {
    let mut tiles = vec![[[-2.0, 0.0, -2.0], [-2.0, 0.0, 2.0], [0.0, 0.0, 2.0]]];
    tiles.push([[-2.0, 0.0, -2.0], [0.0, 0.0, 2.0], [0.0, 0.0, -2.0]]);
    for [from, to] in [[-2.0, -0.7], [-0.7, 0.4], [0.4, 2.0]] {
        tiles.push([[0.0, 0.0, from], [0.0, 0.0, to], [2.0, 0.0, to]]);
        tiles.push([[0.0, 0.0, from], [2.0, 0.0, to], [2.0, 0.0, from]]);
    }
    let mut ground: Vec<Piece> =
        tiles.iter().map(|corners| piece(SHAPE_TRIANGLE, corners.as_flattened())).collect();
    let ball = [Part { size: [0.05, 0.0, 0.0], shape: SHAPE_SPHERE, ..LIMB }];
    for order in ["as they are", "the other way round"] {
        for x in [-0.005, -0.003, -0.001, -0.000_05, 0.0, 0.000_05, 0.001, 0.003, 0.005] {
            for (behind, z) in [0.01, 0.05, 0.08].into_iter().flat_map(|b| [0.0, 0.17, 0.4].map(|z| (b, z))) {
                let world = world();
                let mut states = lying(0.0);
                states[0] =
                    PartState { position: [x, -behind, z], rotation: UPRIGHT, ..PartState::default() };
                assert_eq!(world.figure(&figure(&ball, &[]), &states[..1]), Status::OK);
                assert_eq!(world.ground(&ground), Status::OK);
                assert_eq!(world.start(&figure(&ball, &[]), &states[..1]), Status::OK);
                for _ in 0..120 {
                    assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK);
                }
                let up = states[0].position[1];
                assert!(up > 0.043, "tiles {order}, {behind} m behind at {x}, {z}: its middle is at {up} m");
            }
        }
        ground.reverse();
    }
}

/// A sheet of two sides, as thick as two corners may be apart and still be one: a ball laid on it stays there and one just
/// under it falls, whichever side comes first.
#[test]
fn a_sheet_holds_a_part_by_the_side_it_is_on() {
    let ball = [Part { size: [0.05, 0.0, 0.0], shape: SHAPE_SPHERE, ..LIMB }];
    for thick in [0.000_05, 0.000_099, 0.000_1, 0.000_101, 0.000_2] {
        // Off the origin by a little and by metres, where the thickness rounds one way or the other.
        for i in 0..40 {
            let at = |step: f32, by: f32| ((i as f32 * step).fract() - 0.5) * by;
            let [x, y, z] = [at(0.618, 10.0), at(0.414, 10.0), at(0.732, 10.0)];
            let corners =
                [[x - 1.0, y, z - 1.0], [x - 1.0, y, z + 1.0], [x + 1.0, y, z + 1.0], [x + 1.0, y, z - 1.0]];
            let mut ground = Vec::new();
            for [a, b, c] in
                [[0, 1, 2], [0, 2, 3]].map(|triangle| triangle.map(|corner: usize| corners[corner]))
            {
                let under = |[x, y, z]: V| [x, y - thick, z];
                ground.push(piece(SHAPE_TRIANGLE, [a, b, c].as_flattened()));
                ground.push(piece(SHAPE_TRIANGLE, [under(a), under(c), under(b)].as_flattened()));
            }
            for order in ["as they are", "the other way round"] {
                for (from, stays) in [(0.06, true), (-0.06, false)] {
                    let world = world();
                    let mut states = lying(0.0);
                    let position = [x + at(0.271, 1.0), y + from, z + at(0.577, 1.0)];
                    states[0] = PartState { position, rotation: UPRIGHT, ..PartState::default() };
                    assert_eq!(world.figure(&figure(&ball, &[]), &states[..1]), Status::OK);
                    assert_eq!(world.ground(&ground), Status::OK);
                    assert_eq!(world.start(&figure(&ball, &[]), &states[..1]), Status::OK);
                    for _ in 0..120 {
                        assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK);
                    }
                    let up = states[0].position[1] - y;
                    let right = if stays { (0.04..0.06).contains(&up) } else { up < -0.5 };
                    assert!(right, "{thick} m thick, sides {order}, from {from} m at {i}: it ends at {up} m");
                }
                ground.reverse();
            }
        }
    }
}

/// Four corners in the ground are put right as one would be: together they don't send the part up out of it.
#[test]
fn a_part_put_right_does_not_hop() {
    for ground in [floor(), slab(100.0)] {
        let under = driven_down(&[ground], [0.0; 3]);
        assert!(under.iter().all(|&at| at < 0.0) && under[9] > -0.008, "{under:?}");
    }
}

/// Links thrown at a small table, over its edges and all: none is sent through it, or left in it.
#[test]
fn limbs_across_an_edge_are_held_out_of_it() {
    const HALF: V = [0.35, 0.09, 0.3];
    let table = piece(SHAPE_BOX, &[0.7, 0.6, 0.0, 0.0, 0.0, 0.0, 1.0, HALF[0], HALF[1], HALF[2]]);
    let from = |p: V| {
        let out: V = std::array::from_fn(|i| (p[i] - [0.7, 0.6, 0.0][i]).abs() - HALF[i]);
        out.map(|x| x.max(0.0)).iter().map(|x| x * x).sum::<f32>().sqrt()
            + out.into_iter().fold(f32::NEG_INFINITY, f32::max).min(0.0)
    };
    let world = made(&[floor(), table]);
    let (parts, joints) = (parts(), joints());
    let mut worst = (0.0_f32, 0);
    for fall in 0..200 {
        let mut states = lying(1.0);
        for state in &mut states {
            state.position[0] += 0.01 * (fall % 40) as f32 - 0.2;
            state.position[2] += 0.05 * (fall / 40) as f32 - 0.1;
            state.linear[1] = -0.02 * fall as f32;
        }
        assert_eq!(world.start(&figure(&parts, &joints), &states), Status::OK);
        for step in 0..360 {
            assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK);
            for state in &mut states {
                state.linear = state.linear.map(|v| v * 0.99);
                state.angular = state.angular.map(|v| v * 0.98);
            }
            if step >= 240 {
                let deep = -clearance(&states, from);
                if deep > worst.0 {
                    worst = (deep, fall);
                }
            }
        }
    }
    assert!(worst.0 < 0.012, "{} m deep in the table in fall {}", worst.0, worst.1);
}

#[test]
fn a_figure_with_no_ground_falls_and_a_held_part_is_where_it_was_put() {
    let world = made(&[]);
    let states = fall(&world, 0.0, 60);
    assert!(states.iter().all(|state| state.position[1] < -0.5), "{states:?}");

    let place = Place { position: [0.1, 2.0, -0.3], rotation: [0.0, 0.6, 0.0, 0.8] };
    let mut states = lying(2.0);
    let (parts, joints) = (parts(), joints());
    assert_eq!(world.start(&figure(&parts, &joints), &states), Status::OK);
    for _ in 0..120 {
        assert_eq!(world.move_figure(&leading(&[Led { part: 0, place }]), &mut states).0, Status::OK);
        assert!(distance(states[0].position, place.position) < 1e-4, "{:?}", states[0]);
    }
    assert!(gap(&states) < 0.02, "it hangs from the part held: {}", gap(&states));
    assert!(states[1..].iter().any(|state| state.position[1] < 2.0), "{states:?}");
}

/// A limb a joint may turn from -0.2 to 2 rad goes to neither side of it: limits that aren't either side of 0 alike.
#[test]
fn a_hinge_stops_at_both_of_its_limits() {
    let mut parts = parts();
    parts.truncate(2);
    let mut joint = joints()[1];
    (joint.parent, joint.child) = (0, 1);
    for (way, limit) in [(1.0_f32, 2.0_f32), (-1.0, -0.2)] {
        let world = world();
        let mut states = lying(0.0)[..2].to_vec();
        states.iter_mut().for_each(|state| (state.linear, state.angular) = ([0.0; 3], [0.0; 3]));
        let joints = [joint];
        let desc = figure(&parts, &joints);
        assert_eq!(world.figure(&desc, &states), Status::OK);
        assert_eq!(world.start(&desc, &states), Status::OK);
        let mut report = FigureReport::default();
        let place = Place { position: states[0].position, rotation: states[0].rotation };
        let led = [Led { part: 0, place }];
        let step = FigureStep { gravity: [0.0; 3], ..leading(&led) };
        for _ in 0..240 {
            states[1].angular = [0.0, 0.0, 4.0 * way];
            // SAFETY: a state for each of the two parts, one part led, and a report.
            let status =
                unsafe { sj_figure_step(world.0, &step, states.as_mut_ptr(), None, null_mut(), &mut report) };
            assert_eq!(status, Status::OK);
        }
        // Both lay turned -90° about Z.
        let [_, _, z, w] = states[1].rotation;
        let angle = 2.0 * z.atan2(w) + std::f32::consts::FRAC_PI_2;
        assert!((angle - limit).abs() < 0.04, "pushed to {limit}, it is at {angle}");
    }
}

#[test]
fn a_start_forgets_what_came_before() {
    let ground = [floor(), slab(1.0)];
    let first = bits(&fall(&made(&ground), 0.6, 200));
    let world = made(&sheet(4));
    // Other falls on other grounds, left moving, in contact and mid-air.
    for steps in [3, 90, 200] {
        fall(&world, 0.3, steps);
        let limit = [-0.1, 0.1, -0.1, 0.1, 0.0, 0.0];
        assert_eq!(world.hold(2, &Joint { limit, ..joints()[2] }), Status::OK);
        assert_eq!(world.ground(&[floor()]), Status::OK);
        fall(&world, 0.2, steps);
        assert_eq!(world.ground(&ground), Status::OK);
        assert!(bits(&fall(&world, 0.6, 200)) == first, "after a fall of {steps} steps");
    }
}

/// Loose boxes in a heap on rough ground, with room for half of what they touch: which contacts are dropped is the same
/// whatever fell before. It was by the tree of the fall before.
#[test]
fn a_fall_with_no_room_for_its_contacts_forgets_what_came_before() {
    const BOXES: usize = 15;
    let mut seed = 0x9e37_79b9_u32;
    let mut any = |most: f32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        most * ((seed >> 8) as f32 / (1 << 23) as f32 - 1.0)
    };
    let heights: [[f32; 9]; 9] = std::array::from_fn(|_| std::array::from_fn(|_| any(0.03)));
    let corner = |i: usize, j: usize| [0.15 * i as f32 - 0.6, heights[i][j], 0.15 * j as f32 - 0.6];
    let mut ground = Vec::new();
    for (i, j) in (0..64).map(|square| (square % 8, square / 8)) {
        let [a, b, c, d] = [corner(i, j), corner(i, j + 1), corner(i + 1, j + 1), corner(i + 1, j)];
        ground.extend([[a, b, c], [a, c, d]].map(|corners| piece(SHAPE_TRIANGLE, corners.as_flattened())));
    }
    let boxes = [Part { size: [0.1, 0.08, 0.1], shape: SHAPE_BOX, mass: 2.0, inertia: [0.02; 3] }; BOXES];
    let mut heap = || -> Vec<PartState> {
        let each = |i: usize| {
            let turn = [0.0; 4].map(|_| any(1.0));
            let length = turn.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
            PartState {
                position: [0.24 * (i % 4) as f32 - 0.36, 0.25, 0.24 * (i / 4) as f32 - 0.36],
                rotation: turn.map(|x| x / length),
                linear: [any(1.0), any(1.5) - 1.5, any(1.0)],
                angular: [any(5.0), any(5.0), any(5.0)],
            }
        };
        (0..BOXES).map(each).collect()
    };
    let figure = figure(&boxes, &[]);
    // Boxes that overlap at first never meet: these are all apart.
    let apart: Vec<PartState> = (0..BOXES)
        .map(|i| PartState { position: [i as f32, 0.0, 0.0], rotation: UPRIGHT, ..PartState::default() })
        .collect();
    let make = || {
        let world = World::try_new(&WorldConfig {
            max_bodies: BOXES as u32 + 1,
            max_body_pairs: 120,
            max_contact_constraints: 64,
            gravity: [0.0; 3],
        })
        .unwrap();
        assert_eq!(world.figure(&figure, &apart), Status::OK);
        assert_eq!(world.ground(&ground), Status::OK);
        world
    };
    // Every step's states, and how many steps ran out of room.
    let fall = |world: &World, from: &[PartState], steps: usize| {
        let mut states = from.to_vec();
        assert_eq!(world.start(&figure, &states), Status::OK);
        let (mut all, mut over, mut report) = (Vec::new(), 0, FigureReport::default());
        for _ in 0..steps {
            // SAFETY: a state for each part, and a report.
            let status =
                unsafe { sj_figure_step(world.0, &STEP, states.as_mut_ptr(), None, null_mut(), &mut report) };
            assert!(status == Status::OK || status == Status::STEP_OVERFLOW, "{status:?}");
            over += usize::from(status == Status::STEP_OVERFLOW);
            all.extend(bits(&states));
        }
        (all, over)
    };
    let used = make();
    let mut ran_out = 0;
    for number in 0..40 {
        let from = heap();
        let (first, over) = fall(&make(), &from, 120);
        ran_out += usize::from(over > 0);
        fall(&used, &heap(), 37);
        assert!(fall(&used, &from, 120).0 == first, "heap {number}, {over} steps with no room");
    }
    assert!(ran_out > 20, "{ran_out} of 40 ran out of room");
}

#[test]
fn a_bad_figure_is_refused_and_changes_nothing() {
    let (good_parts, good_joints, rest) = (parts(), joints(), lying(0.0));
    let world = world();
    let mut states = rest.clone();
    assert_eq!(world.move_figure(&STEP, &mut states).0, Status::NO_FIGURE);
    assert_eq!(world.ground(&[]), Status::NO_FIGURE);
    assert_eq!(world.hold(0, &good_joints[0]), Status::NO_FIGURE);
    assert_eq!(world.start(&figure(&good_parts, &good_joints), &rest), Status::NO_FIGURE);

    type Change = fn(&mut Vec<Part>, &mut Vec<Joint>, &mut Vec<PartState>, &mut Figure);
    let bad: [(&str, Change); 19] = [
        ("no mass", |p, _, _, _| p[1].mass = 0.0),
        ("no inertia about an axis", |p, _, _, _| p[1].inertia[2] = 0.0),
        ("an inertia Jolt would replace", |p, _, _, _| p[1].inertia = [5e-7; 3]),
        ("a flat box", |p, _, _, _| p[1].size[0] = 0.0),
        ("a size its shape hasn't", |p, _, _, _| p[0].size[2] = 1.0),
        ("no such shape", |p, _, _, _| p[0].shape = SHAPE_PLANE),
        ("a joint to itself", |_, j, _, _| j[0].child = 0),
        ("a joint to no part", |_, j, _, _| j[0].child = LINKS as u32),
        ("an axis that isn't a unit", |_, j, _, _| j[0].axis[1] = [0.0, 2.0, 0.0]),
        ("a reference along its axis", |_, j, _, _| j[0].reference[0] = j[0].axis[0]),
        ("limits the wrong way round", |_, j, _, _| j[1].limit = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        ("a swing that leaves out straight on", |_, j, _, _| j[0].limit[0] = 0.1),
        ("a hinge with a loose one's limits", |_, j, _, _| j[1].limit = [0.0, 1.0, 0.1, 0.0, 0.0, 0.0]),
        ("a loose hinge that isn't loose", |_, j, _, _| j[1].kind = JOINT_LOOSE_HINGE),
        ("no such joint", |_, j, _, _| j[0].kind = 3),
        ("a state that isn't a number", |_, _, s, _| s[2].linear[1] = f32::NAN),
        ("a turn that isn't one", |_, _, s, _| s[2].rotation = [0.0; 4]),
        ("friction below 0", |_, _, _, f| f.friction = -0.1),
        ("a bounce over 1", |_, _, _, f| f.restitution = 1.1),
    ];
    for made in [false, true] {
        if made {
            assert_eq!(world.figure(&figure(&good_parts, &good_joints), &rest), Status::OK);
            assert_eq!(world.figure(&figure(&good_parts, &good_joints), &rest), Status::WORLD_FULL);
        }
        let before = world.state();
        for (name, change) in &bad {
            let (mut parts, mut joints, mut states) = (good_parts.clone(), good_joints.clone(), rest.clone());
            // The pointers stay as they are: a change writes in place.
            let mut desc = figure(&parts, &joints);
            change(&mut parts, &mut joints, &mut states, &mut desc);
            let status = if made { world.start(&desc, &states) } else { world.figure(&desc, &states) };
            assert_eq!(status, Status::INVALID_VALUE, "{name}");
            assert!(world.state() == before, "{name} changed the world");
        }
    }

    let before = world.state();
    let held: [(&str, u32, Joint); 5] = [
        ("no such joint", LINKS as u32 - 1, good_joints[4]),
        ("another two parts", 0, good_joints[2]),
        ("a kind it wasn't made with", 0, Joint { kind: JOINT_HINGE, limit: [0.0; 6], ..good_joints[0] }),
        ("limits the wrong way round", 1, Joint { limit: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0], ..good_joints[1] }),
        ("an anchor that isn't a number", 0, Joint { anchor: [[f32::NAN; 3]; 2], ..good_joints[0] }),
    ];
    for (name, index, joint) in held {
        assert_eq!(world.hold(index, &joint), Status::INVALID_VALUE, "{name}");
    }
    let pieces = [
        piece(SHAPE_PLANE, &[0.0, 2.0, 0.0, 0.0]),
        piece(SHAPE_BOX, &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0]),
        piece(SHAPE_SPHERE, &[0.0, f32::NAN, 0.0, 1.0]),
        piece(SHAPE_CAPSULE, &[0.0; 7]),
        piece(SHAPE_TRIANGLE, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
        piece(9, &[1.0; 10]),
    ];
    for bad in pieces {
        assert_eq!(world.ground(&[floor(), bad]), Status::INVALID_VALUE, "{bad:?}");
    }
    assert_eq!(world.ground(&vec![floor(); MAX_PIECES + 1]), Status::INVALID_VALUE);
    let steps = [
        FigureStep { seconds: 0.0, ..STEP },
        FigureStep { seconds: 1e-8, ..STEP },
        FigureStep { seconds: 0.11, ..STEP },
        FigureStep { gravity: [f32::INFINITY, 0.0, 0.0], ..STEP },
        FigureStep { velocity_passes: 1, ..STEP },
        FigureStep { position_passes: 33, ..STEP },
        FigureStep { reach: 0.019, ..STEP },
        FigureStep { reach: f32::NAN, ..STEP },
    ];
    for bad in steps {
        assert_eq!(world.move_figure(&bad, &mut states).0, Status::INVALID_VALUE, "{bad:?}");
    }
    let led = |part: u32| Led { part, place: Place { position: [0.0; 3], rotation: UPRIGHT } };
    let unturned = Led { place: Place { position: [0.0; 3], rotation: [0.0; 4] }, ..led(0) };
    for bad in [vec![led(LINKS as u32)], vec![led(1), led(0)], vec![led(1); 2], vec![unturned]] {
        assert_eq!(world.move_figure(&leading(&bad), &mut states).0, Status::INVALID_VALUE, "{bad:?}");
    }
    states[0].angular[0] = f32::NAN;
    assert_eq!(world.move_figure(&STEP, &mut states).0, Status::INVALID_VALUE);
    assert!(world.state() == before, "a refusal changed the world");
}

/// What a step returns, the next takes: a spin held to the most there is may come back a rounding over it, and a held
/// part goes as fast as it's put somewhere.
#[test]
fn what_a_step_returns_can_be_given_back() {
    let parts = parts();
    let fastest = Figure { max_speed: 500.0, max_spin: 15.0 * std::f32::consts::PI, ..figure(&parts, &[]) };
    let world = world();
    let mut states = lying(50.0);
    assert_eq!(world.figure(&fastest, &states), Status::OK);
    for step in 0..200_u32 {
        for (link, state) in states.iter_mut().enumerate() {
            let mut spin = [0.0; 3];
            spin[link % 3] = 100.0 + 0.37 * step as f32;
            (state.angular, state.linear) = (spin, spin.map(|v| 10.0 * v));
        }
        for _ in 0..2 {
            assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK, "step {step}: {states:?}");
        }
        states = lying(50.0);
        assert_eq!(world.start(&fastest, &states), Status::OK);
    }
    let place = Place { position: [0.0, 5000.0, 0.0], rotation: UPRIGHT };
    assert_eq!(world.move_figure(&leading(&[Led { part: 0, place }]), &mut states).0, Status::OK);
    assert!(states[0].linear[1] > 1e5, "{:?}", states[0]);
    assert_eq!(world.move_figure(&STEP, &mut states).0, Status::OK, "let go");
    assert!(states[0].linear[1] <= 500.1, "{:?}", states[0]);
}

/// A figure tells its parts by numbers another body hasn't got, so neither goes in a world with the other.
#[test]
fn a_figure_shares_its_world_with_no_other_body() {
    let ball = body(SHAPE_SPHERE, [0.1, 0.0, 0.0], MOTION_DYNAMIC, at(0.0, 5.0, 0.0));
    let filled = made(&[floor()]);
    let before = filled.state();
    assert_eq!(filled.add(&ball), Err(Status::WORLD_FULL));
    assert!(filled.state() == before);

    let config =
        WorldConfig { max_bodies: 64, max_body_pairs: 64, max_contact_constraints: 64, gravity: [0.0; 3] };
    let world = World::try_new(&config).unwrap();
    world.add(&ball).unwrap();
    let before = world.state();
    let (parts, joints) = (parts(), joints());
    assert_eq!(world.figure(&figure(&parts, &joints), &lying(0.0)), Status::WORLD_FULL);
    assert!(world.state() == before);
}

#[test]
fn a_null_pointer_is_refused() {
    let world = made(&[]);
    let (parts, joints, mut states) = (parts(), joints(), lying(0.0));
    let desc = figure(&parts, &joints);
    let mut report = FigureReport::default();
    // SAFETY: every pointer is null, which is allowed and refused, or to its type.
    unsafe {
        let room = FigureRoom { parts: LINKS as u32, joints: LINKS as u32, limbs: 0 };
        assert_eq!(sj_figure_create(world.0, null(), &desc, states.as_ptr()), Status::NULL_POINTER);
        assert_eq!(sj_figure_create(world.0, &room, null(), states.as_ptr()), Status::NULL_POINTER);
        assert_eq!(sj_figure_start(world.0, &desc, null()), Status::NULL_POINTER);
        let no_parts = Figure { parts: null(), ..desc };
        assert_eq!(sj_figure_start(world.0, &no_parts, states.as_ptr()), Status::NULL_POINTER);
        let no_joints = Figure { joints: null(), ..desc };
        assert_eq!(sj_figure_start(world.0, &no_joints, states.as_ptr()), Status::NULL_POINTER);
        let limb = Part { size: [0.0; 3], shape: SHAPE_LIMB, ..parts[0] };
        let no_limbs = Figure { parts: &limb, part_count: 1, joint_count: 0, ..desc };
        assert_eq!(sj_figure_start(world.0, &no_limbs, states.as_ptr()), Status::NULL_POINTER);
        assert_eq!(sj_figure_limb(world.0, 0, null()), Status::NULL_POINTER);
        assert_eq!(sj_figure_joint(world.0, 0, null()), Status::NULL_POINTER);
        assert_eq!(sj_figure_ground(world.0, null(), 1), Status::NULL_POINTER);
        assert_eq!(
            sj_figure_step(world.0, null(), states.as_mut_ptr(), None, null_mut(), &mut report),
            Status::NULL_POINTER
        );
        let nobody_led = FigureStep { led_count: 1, ..STEP };
        assert_eq!(
            sj_figure_step(world.0, &nobody_led, states.as_mut_ptr(), None, null_mut(), &mut report),
            Status::NULL_POINTER
        );
        assert_eq!(
            sj_figure_step(world.0, &STEP, null_mut(), None, null_mut(), &mut report),
            Status::NULL_POINTER
        );
        assert_eq!(
            sj_figure_step(world.0, &STEP, states.as_mut_ptr(), None, null_mut(), null_mut()),
            Status::NULL_POINTER
        );
        assert_eq!(sj_figure_ground(world.0 + 1, null(), 0), Status::BAD_WORLD);
    }
}
