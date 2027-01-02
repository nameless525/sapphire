//! Props of several parts: one prop to whoever stands on it, walks under it, pushes it or hits it.

use sapphire_physics::{QueryFilter, RigidPart};

use super::*;

fn part(half_extents: [f32; 3], x: f32, y: f32, z: f32) -> RigidPart {
    let shape = Shape::Box { half_extents: half_extents.into() };
    RigidPart::new(shape, Pose::at(Vec3::new(x, y, z)))
}

fn parts(parts: &[RigidPart]) -> RigidParts {
    RigidParts::new(parts).unwrap()
}

/// Its top 10 cm thick, 1.6 m by 1 m and at `height`, on four legs, its own place on the floor between them.
fn table(height: f32) -> RigidParts {
    let leg = (height - 0.05) / 2.0;
    let legs = [(-0.7, -0.45), (0.7, -0.45), (-0.7, 0.45), (0.7, 0.45)];
    let legs = legs.map(|(x, z)| part([0.05, leg, 0.05], x, leg, z));
    parts(&[&[part([0.8, 0.05, 0.5], 0.0, height - 0.05, 0.0)], &legs[..]].concat())
}

/// A seat 45 cm high, 1.6 m along X, on two sides of board.
fn bench() -> RigidParts {
    let side = |x| part([0.05, 0.2, 0.2], x, 0.2, 0.0);
    parts(&[part([0.8, 0.05, 0.2], 0.0, 0.4, 0.0), side(-0.6), side(0.6)])
}

fn told(sim: &Simulation) -> Vec<About> {
    sim.cues().filter(|cue| matches!(cue.from, CueFrom::Prop(_))).map(|cue| cue.about).collect()
}

/// How far its own X axis has turned towards Z, in degrees.
fn turned(sim: &Simulation, slot: u32) -> f32 {
    let along = body(sim, slot).state.rotation * Vec3::X;
    det::atan2(along.z, along.x).to_degrees()
}

/// Given as one shape or as a list of one, what follows is the same, to the bit.
#[test]
fn a_list_of_one_is_that_one() {
    let run = |listed: bool| {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
        for (at, light) in [(0, false), (1, true), (2, false)] {
            let desc = PropDesc { light, ..crate_at(0.6, 20.0, 1.5 + 0.7 * at as f32, 0.1) };
            let same = parts(&[RigidPart::new(cube(0.6), Pose::IDENTITY)]);
            sim.add_prop(&if listed { PropDesc { parts: same, ..desc } } else { desc }).unwrap();
        }
        (0..600)
            .map(|_| {
                sim.step(&stick(actors[0], 1.0, 0.05));
                sim.checksum()
            })
            .collect::<Vec<_>>()
    };
    assert!(run(true) == run(false));
}

/// A seat is stepped up to or jumped onto, and a walk along one made of three boxes is a walk along one board.
#[test]
fn a_seat_is_stood_on_and_walked_along() {
    let along = |seat: &[RigidPart]| {
        let (mut sim, actors) = on_the_floor(&[Vec3::new(-1.3, 0.35, 0.0)]);
        sim.add_prop(&PropDesc::of(parts(seat), Vec3::ZERO, 200.0)).unwrap();
        wait(&mut sim, 30);
        let mut way = Vec::new();
        for _ in 0..60 {
            sim.step(&stick(actors[0], 0.4, 0.0));
            way.push(feet(&sim, actors[0]));
        }
        way
    };
    let three = [-1.0, 0.0, 1.0].map(|x| part([0.5, 0.15, 0.4], x, 0.15, 0.0));
    let (joined, whole) = (along(&three), along(&[part([1.5, 0.15, 0.4], 0.0, 0.15, 0.0), three[1]]));
    assert!(whole[59].x - whole[0].x > 1.2, "{}", whole[59]);
    for (joined, whole) in joined.iter().zip(&whole) {
        assert!(joined.distance(*whole) < 2.0e-3 && (joined.y - 0.3).abs() < 0.03, "{joined}, not {whole}");
    }

    let (mut sim, actors) = on_the_floor(&[Vec3::new(0.0, 0.0, -1.2)]);
    sim.add_prop(&PropDesc::of(bench(), Vec3::ZERO, 200.0)).unwrap();
    for tick in 0..60 {
        let buttons = if tick == 10 { Buttons::JUMP } else { Buttons::NONE };
        let forward = if feet(&sim, actors[0]).z < -0.1 { 0.4 } else { 0.0 };
        sim.step(&input(actors[0], 0.0, forward, buttons));
    }
    wait(&mut sim, 30);
    assert!((feet(&sim, actors[0]).y - 0.45).abs() < 0.02, "{}", feet(&sim, actors[0]));
}

#[test]
fn a_high_table_is_walked_under_and_a_low_one_isnt() {
    for (height, passes) in [(2.2, true), (0.8, false)] {
        let (mut sim, actors) = on_the_floor(&[Vec3::new(-2.5, 0.0, 0.0)]);
        sim.add_prop(&PropDesc::of(table(height), Vec3::ZERO, 2000.0)).unwrap();
        for _ in 0..120 {
            sim.step(&stick(actors[0], 1.0, 0.0));
        }
        let x = feet(&sim, actors[0]).x;
        assert_eq!(x > 2.0, passes, "{x} under {height}");
        assert!(feet(&sim, actors[0]).y < 0.01);
    }
}

/// Walked into at one of its legs, it swings round, the way that leg goes, and the walker goes on behind it. Walked into in
/// the middle it goes straight on.
#[test]
fn a_push_at_a_leg_turns_the_table() {
    let pushed = |z: f32| {
        let (mut sim, actors) = on_the_floor(&[Vec3::new(-1.6, 0.0, z)]);
        sim.add_prop(&PropDesc::of(table(0.8), Vec3::ZERO, 30.0)).unwrap();
        wait(&mut sim, 30);
        for _ in 0..60 {
            sim.step(&stick(actors[0], 1.0, 0.0));
        }
        assert!(tilt(&body(&sim, 0)) < 3.0, "{}", tilt(&body(&sim, 0)));
        (turned(&sim, 0), feet(&sim, actors[0]).x)
    };
    let ((left, _), (right, went), (straight, _)) = (pushed(-0.4), pushed(0.4), pushed(0.0));
    assert!(right < -4.0 && left > 4.0 && straight.abs() < 0.5, "{left}, {straight}, {right}");
    assert!(went > 0.0, "{went}");
}

/// How hard someone pushes, and how fast they follow, goes by how fast the part that they're at gets away from them. By the
/// middle, which hardly moves when the end of a long board is pushed, they would run into it over and over.
#[test]
fn who_pushes_the_end_of_a_board_gathers_speed_with_it() {
    for mass in [30.0, 60.0] {
        let (mut sim, actors) = on_the_floor(&[Vec3::new(-0.8, 0.0, 1.8)]);
        let board = [-1.0, 1.0].map(|z| part([0.1, 0.5, 1.0], 0.0, 0.5, z));
        sim.add_prop(&PropDesc::of(parts(&board), Vec3::ZERO, mass)).unwrap();
        wait(&mut sim, 30);
        let mut speeds = Vec::new();
        for _ in 0..40 {
            let before = feet(&sim, actors[0]).x;
            sim.step(&stick(actors[0], 1.0, 0.0));
            speeds.push((feet(&sim, actors[0]).x - before) * HZ);
        }
        // They came at a run, and have been stopped by then.
        let pushing = &speeds[7..];
        assert!(pushing.is_sorted() && pushing[0] < 1.5 && pushing[32] > 1.5, "{mass} kg: {speeds:?}");
    }
}

/// One that's pushed no harder than it drags is pushed at its feet, which are its lowest part's, whichever that is and
/// however it stands.
#[test]
fn a_table_is_pushed_at_its_feet() {
    let (mut sim, _) = on_the_floor(&[]);
    for (at, tilt) in [0.0, 0.4, 1.2].into_iter().enumerate() {
        let pose = Pose::new(Vec3::new(4.0 * at as f32, 2.0, 0.0), det::quat_from_rotation_z(tilt));
        sim.add_prop(&PropDesc { pose, ..PropDesc::of(table(0.8), Vec3::ZERO, 30.0) }).unwrap();
        let stands = body(&sim, at as u32);
        let low = |part: &RigidPart| {
            let Shape::Box { half_extents } = part.shape else { panic!("{part:?}") };
            let at = part.place(stands.state.position, stands.state.rotation);
            at.position.y - det::quat_rotate(at.rotation.inverse(), Vec3::Y).abs().dot(half_extents)
        };
        let feet = stands.desc.parts.iter().map(low).fold(f32::MAX, f32::min);
        let point = stands.middle().as_vec3() - Vec3::X * 0.5;
        let push = Push { wanted: Vec3::X, force: 20.0, time: 1.0 / HZ };
        let met = Met { prop: RigidId(at as u32), point, normal: Vec3::NEG_X };
        let (_, place) = push.on(&stands, &met).unwrap();
        assert!((place.y - feet).abs() < 1.0e-3, "{tilt}: pushed at {place}, and its feet are at {feet}");
    }
}

/// Hit at two of its parts at once it's hit once, by a blow away from who swung: from the middle of its mass, which is over
/// its far end here, and not from its own place behind them.
#[test]
fn a_swing_knocks_it_once_away_from_who_swung() {
    let (mut sim, actor) = swordsman(hits_with(Knockback { distance: 1.0, ticks: 12 }), Vec3::ZERO);
    let posts = [-0.3, 0.3].map(|x| part([0.1, 0.9, 0.3], x, 0.9, 3.0));
    sim.add_prop(&PropDesc::of(parts(&posts), Vec3::new(0.0, 0.0, -1.5), 60.0)).unwrap();
    wait(&mut sim, 60);
    let mut blows = Vec::new();
    for tick in 0..40 {
        sim.step(&input(actor, 0.0, 0.0, if tick == 0 { Buttons::LIGHT } else { Buttons::NONE }));
        if !sim.hits().prop_hits().is_empty() {
            let velocity = body(&sim, 0).state.velocity;
            assert!((velocity.z - 5.0).abs() < 0.05, "{velocity}");
        }
        blows.extend(told(&sim).into_iter().filter(|about| matches!(about, About::PropHit(_))));
    }
    assert_eq!((blows.len(), sim.hits().stats().prop_hits), (1, 1), "{blows:?}");
}

/// Dropped tilted it comes down on two of its legs, and that's where it's heard. Two that meet are one landing.
#[test]
fn a_table_lands_on_its_legs() {
    let (mut sim, _) = on_the_floor(&[]);
    let pose = Pose::new(Vec3::new(3.0, 2.0, 0.0), det::quat_from_rotation_z(0.2));
    sim.add_prop(&PropDesc { pose, ..PropDesc::of(table(0.8), Vec3::ZERO, 30.0) }).unwrap();
    let mut first = None;
    for _ in 0..300 {
        sim.step(&TickActions::NEUTRAL);
        first = first.or_else(|| told(&sim).first().copied());
    }
    let Some(About::PropLanded(landed)) = first else { panic!("{first:?}") };
    // The legs at -X, which are the lower ones.
    assert!(landed.point.y.abs() < 0.05 && (landed.point.x - 2.35).abs() < 0.15, "{landed:?}");
    assert!((landed.point.z.abs() - 0.45).abs() < 0.06, "{landed:?}");

    // One comes down on the other, which lies still.
    sim.add_prop(&PropDesc::of(table(0.8), Vec3::new(3.0, 2.0, 0.0), 30.0)).unwrap();
    let mut all = Vec::new();
    for _ in 0..60 {
        sim.step(&TickActions::NEUTRAL);
        all.extend(told(&sim));
        if !all.is_empty() {
            break;
        }
    }
    let [About::PropLanded(landed)] = all[..] else { panic!("{all:?}") };
    assert!((landed.point.y - 0.8).abs() < 0.05, "on the other's top: {landed:?}");
}

/// What slides is what it stands on, which its legs say and not its own place: a sledge slides on its runners, and a bar
/// between two balls rolls.
#[test]
fn it_slides_and_rolls_on_what_it_stands_on() {
    let sent = |sledge: &[RigidPart], friction: f32, ticks: u32| {
        let (mut sim, _) = on_the_floor(&[]);
        sim.add_prop(&PropDesc { friction, ..PropDesc::of(parts(sledge), Vec3::ZERO, 20.0) }).unwrap();
        wait(&mut sim, 60);
        let mut characters = sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>();
        let physics = characters.physics_and_props().0;
        let middle = physics.rigid_body(RigidId(0)).unwrap().middle().as_vec3();
        physics.push_rigid(RigidId(0), Vec3::X * 60.0, middle).unwrap();
        wait(&mut sim, ticks);
        let prop = sim.props()[0];
        (prop.velocity.x, prop.slides, prop.rolls)
    };
    let runner = |x: f32| part([0.1, 0.1, 0.3], x, 0.1, 0.0);
    let (speed, slides, rolls) =
        sent(&[part([0.6, 0.05, 0.3], 0.0, 0.25, 0.0), runner(-0.4), runner(0.4)], 0.1, 1);
    assert!(speed > 2.5 && (slides - speed).abs() < 0.1 && rolls == 0.0, "{speed}: {slides}, {rolls}");
    let ball = |z: f32| RigidPart::new(Shape::Sphere { radius: 0.2 }, Pose::at(Vec3::new(0.0, 0.2, z)));
    let (speed, slides, rolls) =
        sent(&[part([0.05, 0.05, 0.4], 0.0, 0.2, 0.0), ball(-0.5), ball(0.5)], 0.8, 60);
    assert!(speed > 1.0 && slides < 0.1 && (rolls - speed).abs() < 0.1, "{speed}: {slides}, {rolls}");
}

/// Where a table is over two things at once it lands on the nearer, whichever of its legs that's under.
#[test]
fn it_lands_on_the_nearer_of_two_things() {
    for side in [-1.0, 1.0] {
        let (mut sim, _) = on_the_floor(&[]);
        // 4 cm thick, so that the floor is within reach of the other legs.
        let board = Shape::Box { half_extents: Vec3::new(0.3, 0.02, 0.8) };
        sim.add_prop(&PropDesc::new(board, Vec3::new(0.7 * side, 0.02, 0.0), 400.0)).unwrap();
        wait(&mut sim, 60);
        sim.add_prop(&PropDesc::of(table(0.8), Vec3::Y * 0.6, 30.0)).unwrap();
        let mut all = Vec::new();
        while all.is_empty() {
            assert!(sim.tick() < 200);
            sim.step(&TickActions::NEUTRAL);
            all.extend(told(&sim));
        }
        let [About::PropLanded(landed)] = all[..] else { panic!("{all:?}") };
        let near = (landed.point.x - 0.7 * side).abs() < 0.1 && (landed.point.y - 0.04).abs() < 0.015;
        assert!(near, "with the board at {side}: {landed:?}");
    }
}

fn physics(sim: &mut Simulation, change: impl FnOnce(&mut PhysicsWorld)) {
    let mut characters = sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>();
    change(characters.physics_and_props().0);
}

/// It stands on all of its legs, though one goes a little lower than the others: what turns on the spot slides nowhere.
#[test]
fn a_table_a_hair_askew_stands_on_all_its_legs() {
    let (mut sim, _) = on_the_floor(&[]);
    let legs = [(-0.7, -0.45, 0.0), (0.7, -0.45, 0.01), (-0.7, 0.45, 0.01), (0.7, 0.45, 0.01)];
    let legs = legs.map(|(x, z, short)| part([0.05, 0.35 - short, 0.05], x, 0.35 + short, z));
    let top = part([0.8, 0.05, 0.5], 0.0, 0.75, 0.0);
    sim.add_prop(&PropDesc::of(parts(&[&[top], &legs[..]].concat()), Vec3::ZERO, 30.0)).unwrap();
    wait(&mut sim, 60);
    physics(&mut sim, |physics| {
        let middle = physics.rigid_body(RigidId(0)).unwrap().middle().as_vec3();
        for end in [Vec3::X, Vec3::NEG_X] {
            physics.push_rigid(RigidId(0), Vec3::Z * end.x * 10.0, middle + end).unwrap();
        }
    });
    wait(&mut sim, 1);
    let (spin, slides) = (body(&sim, 0).state.spin, sim.props()[0].slides);
    assert!(spin.y.abs() > 1.0 && slides < 0.15, "{spin}, {slides}");
}

/// What goes round on the end of a board that turns doesn't slide on it, wherever its own place is.
#[test]
fn it_slides_against_what_is_under_it_as_that_goes_there() {
    let (mut sim, _) = on_the_floor(&[]);
    let board = Shape::Box { half_extents: Vec3::new(2.0, 0.1, 0.4) };
    sim.add_prop(&PropDesc::new(board, Vec3::Y * 0.1, 200.0)).unwrap();
    // Its own place is at the board's other end.
    let pair = [-0.15, 0.15].map(|z| part([0.1, 0.1, 0.1], 3.0, 0.1, z));
    sim.add_prop(&PropDesc::of(parts(&pair), Vec3::new(-1.5, 0.2, 0.0), 5.0)).unwrap();
    wait(&mut sim, 60);
    physics(&mut sim, |physics| {
        for end in [-1.8, 1.8] {
            physics.push_rigid(RigidId(0), Vec3::Z * end * 60.0, Vec3::new(end, 0.1, 0.0)).unwrap();
        }
        let middle = physics.rigid_body(RigidId(1)).unwrap().middle().as_vec3();
        let goes = physics.rigid_body(RigidId(0)).unwrap().velocity_at(middle);
        physics.push_rigid(RigidId(1), goes * 5.0, middle).unwrap();
    });
    wait(&mut sim, 1);
    let [under, over] = sim.props() else { panic!("there are two") };
    assert!(over.velocity.length() > 1.0 && under.velocity.length() < 0.1, "{under:?}, {over:?}");
    assert!(over.slides < 0.3, "{}", over.slides);
}

/// Two benches and two tables in a heap, and a bench apart.
fn heap() -> (Simulation, ActorId, PropId) {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    for at in 0..4_u8 {
        let at = f32::from(at);
        let place = Vec3::new(2.0 + 0.3 * at, 0.05 + 0.9 * at, 0.1 * at);
        sim.add_prop(&PropDesc::of([table(0.8), bench()][at as usize % 2], place, 25.0)).unwrap();
    }
    let apart = sim.add_prop(&PropDesc::of(bench(), Vec3::new(-3.0, 0.1, 0.0), 25.0)).unwrap();
    (sim, actors[0], apart)
}

#[test]
fn the_same_run_gives_the_same_checksums() {
    let run = || {
        let (mut sim, actor, _) = heap();
        let play = |tick: u32| {
            sim.step(&input(
                actor,
                1.0,
                0.0,
                if tick.is_multiple_of(50) { Buttons::JUMP } else { Buttons::NONE },
            ));
            sim.checksum()
        };
        (0..300).map(play).collect::<Vec<_>>()
    };
    assert!(run() == run());
}

/// A restart puts every part back where it was, and one that's taken out goes with them all.
#[test]
fn it_comes_back_and_goes_whole() {
    let (mut sim, _, apart) = heap();
    let play = |sim: &mut Simulation| {
        sim.restart_builtin_fight(CONFIG);
        let mut heights = Vec::new();
        for _ in 0..240 {
            sim.step(&TickActions::NEUTRAL);
            heights.extend(sim.props().iter().map(|prop| (prop.now, prop.velocity)));
        }
        heights
    };
    let first = play(&mut sim);
    assert!(play(&mut sim) == first);

    let over = || Vec3::new(-3.0, 3.0, 0.0);
    let under = |sim: &Simulation| {
        let shape = Shape::Box { half_extents: Vec3::new(1.0, 0.1, 0.5) };
        let props = QueryFilter::new(Group::Prop.mask());
        sim.physics().cast_shape(&shape, Pose::at(over()), Vec3::NEG_Y, 5.0, &props)
    };
    assert!(under(&sim).is_some());
    assert!(sim.remove_prop(apart));
    assert_eq!(under(&sim), None);
}

/// Parts are counted over all of a world's props, those of a single one too, and a light one has no more than that.
#[test]
fn what_there_is_no_room_for_is_refused() {
    let (mut sim, _) = on_the_floor(&[]);
    let place = |at: usize| Vec3::new((at % 8) as f32 * 2.0 - 8.0, 0.0, (at / 8) as f32 * 2.0);
    let eight = parts(&[&table(0.8)[..], &bench()[..]].concat());
    let light = PropDesc { light: true, ..PropDesc::of(bench(), Vec3::ZERO, 5.0) };
    let refused = sim.add_prop(&light).unwrap_err();
    assert!(refused.to_string().contains("light"), "{refused}");
    assert!(sim.props().is_empty() && sim.physics().rigid_limits().is_none());

    for at in 0..23 {
        sim.add_prop(&PropDesc::of(eight, place(at), 30.0)).unwrap();
    }
    for at in 23..26 {
        sim.add_prop(&PropDesc::new(cube(0.4), place(at) + Vec3::Y * 0.2, 20.0)).unwrap();
    }
    let before = sim.checksum();
    let full = sim.add_prop(&PropDesc::of(eight, place(27), 30.0)).unwrap_err();
    assert!(
        matches!(full, PropError::NoRoomForParts { adding: 8, held: 187, room: MAX_PROP_PARTS }),
        "{full:?}"
    );
    // Nor does a zone's, whole or in part.
    let world = sim.ecs_mut().world_mut();
    world.resource_scope(|world, mut maker: Mut<'_, PropMaker>| {
        let mut characters = world.resource_mut::<CharacterWorld>();
        let both = ["a", "b"].map(|name| (Name::new(name), PropDesc::of(bench(), place(28), 30.0)));
        let full = maker.add_all(None, characters.physics_and_props(), both.into_iter()).unwrap_err();
        assert!(matches!(full, PropError::NoRoomForParts { adding: 6, held: 187, .. }), "{full:?}");
    });
    assert_eq!((sim.checksum(), sim.props().len()), (before, 26));
    sim.add_prop(&PropDesc::of(table(0.8), place(27), 30.0)).unwrap();
    assert!(sim.add_prop(&PropDesc::new(cube(0.4), place(28), 20.0)).is_err());

    // One that went leaves its room, and what lies there comes to rest with every part taken.
    let first = sim.props()[0].id;
    assert!(sim.remove_prop(first));
    sim.add_prop(&PropDesc::of(eight, place(0), 30.0)).unwrap();
    wait(&mut sim, 300);
    assert!(sim.physics().rigid_bodies().iter().all(|body| !body.state.awake));
}
