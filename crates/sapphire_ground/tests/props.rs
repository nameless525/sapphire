//! Props on the ground: who meets which, where they're drawn, and whether anything moved.

use sapphire_ground::{
    GROUND_SLOTS, Ground, GroundProp, Near, PropNumber, PropRefused, Purpose, Touch, Weight, Whose,
};
use sapphire_math::det::{quat_angle_between, quat_nlerp, quat_slerp};
use sapphire_math::{Quat, Vec3};
use sapphire_physics::{
    ColliderId, Group, HeightField, PhysicsWorld, Pose, RayTally, Shape, StaticCollider, StaticShape,
};

const PURPOSES: [Purpose; 8] = [
    Purpose::Foot,
    Purpose::Hold,
    Purpose::Step,
    Purpose::Fall,
    Purpose::Camera,
    Purpose::Sound,
    Purpose::Raft,
    Purpose::Body,
];

/// A floor whose top is at height 0, 40 m across.
fn floor() -> PhysicsWorld {
    let floor = StaticCollider {
        id: ColliderId(7),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(20.0, 0.5, 20.0) }),
        pose: Pose::at(Vec3::new(0.0, -0.5, 0.0)),
        memberships: Group::World.mask(),
    };
    PhysicsWorld::new(vec![floor], 0).expect("a world")
}

fn on_the_floor() -> Ground {
    let mut ground = Ground::default();
    ground.stand_on(&floor());
    ground
}

/// A crate a metre across, on the floor at `x`.
fn crate_at(number: u64, x: f32) -> GroundProp {
    GroundProp {
        number: PropNumber(number),
        named: None,
        shape: Shape::Box { half_extents: Vec3::splat(0.5) },
        pose: Pose::at(Vec3::new(x, 0.5, 0.0)),
        velocity: Vec3::ZERO,
        spin: Vec3::ZERO,
        weight: Weight::Heavy,
    }
}

/// A can, on the floor at `x`.
fn can_at(number: u64, x: f32) -> GroundProp {
    let shape = Shape::Capsule { half_height: 0.05, radius: 0.04 };
    let pose = Pose::at(Vec3::new(x, 0.09, 0.0));
    GroundProp { shape, pose, weight: Weight::Light, ..crate_at(number, x) }
}

fn place(ground: &mut Ground, props: &[GroundProp]) {
    ground.place_props(|placing| {
        for prop in props {
            placing.put(prop).expect("there's room");
        }
    });
}

fn down(ground: &Ground, purpose: Purpose, x: f32) -> Option<Touch> {
    ground.ray(purpose, Vec3::new(x, 5.0, 0.0), Vec3::NEG_Y, 10.0, &mut RayTally::default())
}

const PROP: fn(u64) -> Whose = |number| Whose::Prop(PropNumber(number));
const FLOOR: Whose = Whose::Static(ColliderId(7));

/// Every way of asking says the same of who meets what.
#[test]
fn each_purpose_meets_the_props_it_says_it_does() {
    let mut ground = on_the_floor();
    place(&mut ground, &[crate_at(1, 0.0), can_at(2, 3.0)]);
    for purpose in PURPOSES {
        use Purpose::{Body, Camera, Fall, Foot, Hold, Raft, Sound, Step};
        let (heavy, light) = match purpose {
            Foot | Step | Camera | Sound | Body => (true, false),
            Fall => (true, true),
            Hold | Raft => (false, false),
        };
        for (x, meets, number, top) in [(0.0, heavy, 1, 1.0), (3.0, light, 2, 0.18)] {
            let (whose, height) = if meets { (PROP(number), top) } else { (FLOOR, 0.0) };
            let touch = down(&ground, purpose, x).expect("a floor at least");
            assert_eq!(touch.whose, whose, "{purpose:?}");
            assert!((touch.point.y - height).abs() < 1e-3, "{purpose:?}: {touch:?}");
            assert!((touch.normal - Vec3::Y).length() < 1e-3, "{purpose:?}: {touch:?}");

            let touch =
                ground.sweep(purpose, 0.02, Vec3::new(x, 5.0, 0.0), Vec3::NEG_Y, 10.0).expect("a floor");
            assert_eq!(touch.whose, whose, "{purpose:?}");
            let inside = Vec3::new(x, 0.08, 0.0);
            assert_eq!(ground.push_out(purpose, 0.02, inside).is_some(), meets, "{purpose:?}");
            let ball = Shape::Sphere { radius: 0.02 };
            let met = ground.overlap::<2>(purpose, &ball, Pose::at(inside));
            let there = if meets { vec![PROP(number)] } else { Vec::new() };
            assert_eq!(met.whose(), there, "{purpose:?}");
            let mut near = Vec::new();
            ground.near(purpose, inside - 0.05, inside + 0.05, |found| {
                near.push(match found {
                    Near::Static(view) => Whose::Static(view.id),
                    Near::Prop(prop) => Whose::Prop(prop.number),
                });
            });
            assert_eq!(near, there, "{purpose:?}");
        }
    }
}

/// A ray meets the nearest of the scenery and the props, whichever slots they're in, and a shape drawn turned is met
/// turned.
#[test]
fn a_ray_meets_the_nearest() {
    let mut ground = on_the_floor();
    let turned = Pose::new(Vec3::new(8.0, 0.5, 0.0), Quat::from_rotation_y(std::f32::consts::FRAC_PI_4));
    place(
        &mut ground,
        &[crate_at(3, 5.0), crate_at(1, 2.0), GroundProp { pose: turned, ..crate_at(9, 0.0) }],
    );
    let from = |x: f32, along| {
        ground
            .ray(Purpose::Sound, Vec3::new(x, 0.5, 0.0), along, 30.0, &mut RayTally::default())
            .map(|touch| (touch.whose, touch.distance))
    };
    let near = |hit: Option<(Whose, f32)>, number, distance: f32| {
        let (whose, found) = hit.expect("a hit");
        assert!(whose == PROP(number) && (found - distance).abs() < 1e-3, "{whose:?} at {found}");
    };
    near(from(-3.0, Vec3::X), 1, 4.5);
    near(from(3.5, Vec3::X), 3, 1.0);
    near(from(3.5, Vec3::NEG_X), 1, 1.0);
    near(from(12.0, Vec3::NEG_X), 9, 4.0 - std::f32::consts::FRAC_1_SQRT_2);
    assert_eq!(from(12.0, Vec3::X), None);
}

/// A point on a turning prop moves with it, and scenery stands still.
#[test]
fn a_touch_says_how_fast_its_point_moves() {
    let mut ground = on_the_floor();
    let turning = GroundProp { velocity: Vec3::new(1.0, 0.0, 0.0), spin: Vec3::Y * 2.0, ..crate_at(1, 0.0) };
    place(&mut ground, &[turning]);
    let touch = down(&ground, Purpose::Foot, 0.25).expect("the crate");
    assert!((touch.velocity - Vec3::new(1.0, 0.0, -0.5)).length() < 1e-4, "{touch:?}");
    assert_eq!(down(&ground, Purpose::Foot, 4.0).expect("the floor").velocity, Vec3::ZERO);

    // A new speed is known at once, and doesn't count as having moved.
    let seen = ground.look(Purpose::Foot, Vec3::splat(-1.0), Vec3::splat(1.0));
    place(&mut ground, &[GroundProp { velocity: Vec3::ZERO, spin: Vec3::ZERO, ..turning }]);
    assert_eq!(down(&ground, Purpose::Foot, 0.25).expect("the crate").velocity, Vec3::ZERO);
    assert!(!ground.moved_since(&seen));
}

/// A prop is asked for by the number it was given: whoever isn't placed has gone, and no one else answers to it.
#[test]
fn whoever_isnt_placed_has_gone() {
    let mut ground = on_the_floor();
    place(&mut ground, &[crate_at(1, 0.0), crate_at(2, 3.0)]);
    assert_eq!(ground.prop(PropNumber(2)).expect("placed").pose.position.x, 3.0);
    place(&mut ground, &[crate_at(2, 4.0)]);
    assert_eq!(ground.prop(PropNumber(1)), None);
    assert_eq!(ground.prop(PropNumber(2)).expect("placed").pose.position.x, 4.0);
    assert_eq!(down(&ground, Purpose::Foot, 0.0).expect("the floor").whose, FLOOR);
    // The next takes the place in here that the first left.
    place(&mut ground, &[crate_at(2, 4.0), crate_at(3, 0.0)]);
    assert_eq!(ground.prop(PropNumber(1)), None);
    assert_eq!(down(&ground, Purpose::Foot, 0.0).expect("the crate").whose, PROP(3));
    ground.place_props(|_| {});
    assert!(ground.prop(PropNumber(2)).is_none() && ground.prop(PropNumber(3)).is_none());

    // Somewhere else, nobody's placed yet.
    place(&mut ground, &[crate_at(4, 0.0)]);
    ground.stand_on(&floor());
    assert_eq!(ground.prop(PropNumber(4)), None);
    assert_eq!(down(&ground, Purpose::Foot, 0.0).expect("the floor").whose, FLOOR);
    place(&mut ground, &[crate_at(4, 0.0)]);
    assert_eq!(down(&ground, Purpose::Foot, 0.0).expect("the crate").whose, PROP(4));
}

#[test]
fn a_prop_that_cant_be_placed_is_refused() {
    let mut ground = on_the_floor();
    ground.place_props(|placing| {
        for number in 0..GROUND_SLOTS as u64 {
            placing.put(&crate_at(number, number as f32 * 0.2 - 12.0)).expect("there's room");
        }
        assert_eq!(placing.put(&crate_at(500, 0.0)), Err(PropRefused::Full));
        assert_eq!(placing.put(&crate_at(3, 0.0)), Err(PropRefused::Twice));
        let nowhere = GroundProp { pose: Pose::at(Vec3::NAN), ..crate_at(501, 0.0) };
        assert_eq!(placing.put(&nowhere), Err(PropRefused::Invalid));
        let flat = GroundProp { shape: Shape::Sphere { radius: 0.0 }, ..crate_at(502, 0.0) };
        assert_eq!(placing.put(&flat), Err(PropRefused::Invalid));
    });
    assert_eq!(ground.props_refused(), 4);
    assert_eq!(
        ground.prop(PropNumber(3)).expect("the first of its number").pose.position.x,
        3.0 * 0.2 - 12.0
    );
    assert!([500, 501, 502].iter().all(|&number| ground.prop(PropNumber(number)).is_none()));
    place(&mut ground, &[crate_at(3, 0.0)]);
    assert_eq!(ground.props_refused(), 0, "it's the last time's");
}

/// As many as there's room for go, and as many others come, in one frame. They all find a slot, and whoever stays keeps
/// lying there.
#[test]
fn a_full_ground_can_change_all_its_props_at_once() {
    let mut ground = on_the_floor();
    let most = GROUND_SLOTS as u64;
    let row =
        |from: u64| (from..from + most).map(move |number| crate_at(number, (number - from) as f32 * 2.0));
    let (first, second): (Vec<_>, Vec<_>) = (row(0).collect(), row(1000).collect());
    place(&mut ground, &first);
    let seen = ground.look(Purpose::Foot, Vec3::ZERO, Vec3::ONE);
    place(&mut ground, &second);
    assert_eq!(ground.props_refused(), 0);
    assert!(ground.moved_since(&seen), "the one that lay there is another");
    assert_eq!(down(&ground, Purpose::Foot, 0.0).expect("the crate").whose, PROP(1000));
    // One of them alone changes, put before all who stay.
    let one: Vec<_> = std::iter::once(crate_at(5000, 0.0)).chain(second[1..].iter().copied()).collect();
    place(&mut ground, &one);
    assert_eq!(ground.props_refused(), 0);
    assert!(one.iter().all(|prop| ground.prop(prop.number).is_some_and(|there| there.pose == prop.pose)));
    assert_eq!(ground.prop(PropNumber(1000)), None);
}

#[test]
fn a_prop_is_found_by_what_its_document_calls_it() {
    let mut ground = on_the_floor();
    let named = |number: u64, name| GroundProp { named: name, ..crate_at(number, number as f32 * 2.0) };
    place(&mut ground, &[named(1, Some(77)), named(2, None), named(3, Some(5)), named(4, Some(6))]);
    let mut near = 0;
    let found = |name, near: &mut u32| ground.prop_named(name, near).map(|prop| prop.number.0);
    assert_eq!(
        [77, 5, 6, 77, 9].map(|name| found(name, &mut near)),
        [Some(1), Some(3), Some(4), Some(1), None]
    );
    assert_eq!(Ground::default().prop_named(77, &mut near), None);
}

/// With nobody there and nobody placed, a frame does nothing: no room, no revision, nothing for anyone to look at
/// again.
#[test]
fn placing_nobody_does_nothing() {
    let mut ground = on_the_floor();
    let seen = ground.look(Purpose::Fall, Vec3::splat(-1.0), Vec3::splat(1.0));
    let before = format!("{ground:?}");
    for _ in 0..3 {
        ground.place_props(|_| {});
    }
    assert_eq!(format!("{ground:?}"), before);
    assert!(!ground.moved_since(&seen));
}

/// Props lie in a ground with no scenery too, which had nothing at all until then.
#[test]
fn a_ground_with_nothing_in_it_answers_nothing() {
    let mut ground = Ground::default();
    assert_eq!(down(&ground, Purpose::Foot, 0.0), None);
    assert_eq!(ground.sweep(Purpose::Camera, 0.2, Vec3::ZERO, Vec3::X, 5.0), None);
    assert_eq!(ground.push_out(Purpose::Camera, 0.2, Vec3::ZERO), None);
    assert_eq!(ground.overlap::<1>(Purpose::Raft, &Shape::Sphere { radius: 1.0 }, Pose::IDENTITY).found, 0);
    assert_eq!(ground.floor_below(Vec3::ZERO, 5.0), None);
    assert!(!ground.ground_over(Vec3::ZERO, 5.0));
    assert_eq!(ground.scenery().count(), 0);
    place(&mut ground, &[crate_at(1, 0.0)]);
    assert_eq!(down(&ground, Purpose::Foot, 0.0).expect("the crate").whose, PROP(1));
    assert_eq!(ground.scenery().count(), 0);
}

/// A flat field of 4 by 4 squares at `height`.
fn field(height: u16) -> HeightField {
    HeightField {
        spacing: 1.0,
        columns: 5,
        rows: 5,
        height_min: 0.0,
        height_max: 6.5535,
        heights: vec![height; 25].into(),
        holes: vec![0; HeightField::hole_words(5, 5)].into(),
    }
}

/// An edit is one call, and props, revisions and the place it came from are as they should be after it.
#[test]
fn an_edited_terrain_is_met_as_edited() {
    let terrain = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::HeightField(field(0)),
        pose: Pose::IDENTITY,
        memberships: Group::World.mask(),
    };
    let cooked = PhysicsWorld::new(vec![terrain], 0).expect("a world");
    let mut ground = Ground::default();
    ground.stand_on(&cooked);
    let on = GroundProp { pose: Pose::at(Vec3::new(1.0, 0.5, 0.5)), ..crate_at(1, 0.0) };
    place(&mut ground, &[on]);
    let seen = ground.look(Purpose::Foot, Vec3::splat(90.0), Vec3::splat(91.0));
    let revision = ground.scenery_revision();
    let under = |ground: &Ground, x| {
        let from = Vec3::new(x, 5.0, 0.5);
        ground.ray(Purpose::Foot, from, Vec3::NEG_Y, 9.0, &mut RayTally::default()).expect("ground").point.y
    };

    ground.edit(Vec::new()).expect("nothing to do");
    assert!(ground.edit(vec![(ColliderId(5), field(1))]).is_err());
    assert!(!ground.moved_since(&seen) && ground.scenery_revision() == revision, "nothing changed yet");

    ground.edit(vec![(ColliderId(1), field(2_000))]).expect("a field is there");
    assert!(ground.moved_since(&seen), "a change of the scenery is everyone's");
    assert!(ground.scenery_revision() > revision);
    assert!((under(&ground, 3.0) - 0.2).abs() < 1e-3);
    assert!((under(&ground, 1.0) - 1.0).abs() < 1e-3, "the prop's still there");
    let mut from_the_cook = Ground::default();
    from_the_cook.stand_on(&cooked);
    assert!(under(&from_the_cook, 3.0).abs() < 1e-3, "whoever else has the place keeps it as it was");
    assert!(Ground::default().edit(vec![(ColliderId(1), field(1))]).is_err());
}

/// Whether something moved is told right from however long ago someone looked.
#[test]
fn a_change_is_told_to_those_it_concerns() {
    let (low, high) = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0));
    let mut ground = on_the_floor();
    let far = crate_at(1, 10.0);
    place(&mut ground, &[crate_at(2, 0.0), far]);
    let seen = |ground: &Ground| ground.look(Purpose::Fall, low, high);
    let holds = seen(&ground);

    // Nobody moved, however many times they're placed, in whatever order.
    place(&mut ground, &[crate_at(2, 0.0), far]);
    place(&mut ground, &[far, crate_at(2, 0.0)]);
    assert!(!ground.moved_since(&holds));
    // One far off moves for a while.
    for k in 0..200 {
        place(&mut ground, &[crate_at(2, 0.0), crate_at(1, 10.0 - k as f32 * 0.01)]);
        assert!(!ground.moved_since(&holds), "at step {k}");
    }
    // It comes in.
    place(&mut ground, &[crate_at(2, 0.0), crate_at(1, 1.2)]);
    assert!(ground.moved_since(&holds));

    // One that was in there moves, turns, grows, goes out in one go, or goes for good.
    let was = crate_at(2, 0.0);
    let spun = Pose::new(was.pose.position, Quat::from_rotation_y(0.01));
    for (what, now) in [
        ("moves", vec![crate_at(2, 0.001)]),
        ("turns", vec![GroundProp { pose: spun, ..was }]),
        ("grows", vec![GroundProp { shape: Shape::Box { half_extents: Vec3::splat(0.6) }, ..was }]),
        ("weighs less", vec![GroundProp { weight: Weight::Light, ..was }]),
        ("goes out", vec![crate_at(2, 9.0)]),
        ("goes", vec![]),
        ("gives way to another", vec![crate_at(3, 0.0)]),
    ] {
        place(&mut ground, &[was]);
        let holds = seen(&ground);
        let foot = ground.look(Purpose::Foot, low, high);
        let hand = ground.look(Purpose::Hold, low, high);
        place(&mut ground, &now);
        assert!(ground.moved_since(&holds), "one that {what}");
        assert!(ground.moved_since(&foot), "one that {what}");
        assert!(!ground.moved_since(&hand), "a hand takes no props, so one that {what} is nothing to it");
        // And still so, much later.
        for k in 0..5 {
            place(&mut ground, &[&now[..], &[crate_at(8, 15.0 + k as f32 * 0.1)]].concat());
        }
        assert!(ground.moved_since(&holds), "one that {what}, a while ago");
        assert!(!ground.moved_since(&seen(&ground)), "and it's quiet once they've looked");
    }

    // A light one is nothing to a foot.
    place(&mut ground, &[can_at(5, 5.0)]);
    let (body, foot) = (seen(&ground), ground.look(Purpose::Foot, low, high));
    place(&mut ground, &[can_at(5, 0.0)]);
    assert!(ground.moved_since(&body) && !ground.moved_since(&foot));

    // Another place is everyone's business.
    let raft = ground.look(Purpose::Raft, low, high);
    ground.stand_on(&floor());
    assert!(ground.moved_since(&raft));
}

/// A frame draws a prop between its last two steps, and that blend of a pose with itself isn't the same to the bit.
/// It lies still all the same, wherever it is. One that creeps moves as soon as it's a hair from where it was held.
#[test]
fn a_prop_drawn_where_it_lay_hasnt_moved() {
    let everywhere = |ground: &Ground| ground.look(Purpose::Fall, Vec3::splat(-2e4), Vec3::splat(2e4));
    let mut others = 0;
    for x in [0.3, 150.7, 1_034.3, 16_001.3] {
        for turn in [0.0, 0.4, 2.9] {
            let turned = Quat::from_euler(sapphire_math::EulerRot::YXZ, turn, turn * 0.3, 0.2);
            let still = GroundProp { pose: Pose::new(Vec3::new(x, 0.7, -x), turned), ..crate_at(1, 0.0) };
            let Pose { position, rotation } = still.pose;
            let mut ground = on_the_floor();
            place(&mut ground, &[still]);
            let seen = everywhere(&ground);
            for k in 0..250 {
                let along = k as f32 / 250.0;
                let blend = if k % 2 == 0 { quat_slerp } else { quat_nlerp };
                let pose = Pose::new(position.lerp(position, along), blend(rotation, rotation, along));
                others += u32::from(pose != still.pose);
                place(&mut ground, &[GroundProp { pose, ..still }]);
                assert!(!ground.moved_since(&seen), "at {x}, turned {turn}, {along} along");
                assert_eq!(
                    ground.prop(still.number).expect("placed").pose,
                    still.pose,
                    "it's one place to all"
                );
            }
        }
    }
    assert!(others > 1_000, "{others} blends of 3,000 differ, so this shows little");

    let was = crate_at(1, 0.0);
    let slides = |k: u32| Pose::at(was.pose.position + Vec3::X * 3e-5 * k as f32);
    let turns = |k: u32| Pose::new(was.pose.position, Quat::from_rotation_y(3e-5 * k as f32));
    let ways: [(&str, &dyn Fn(u32) -> Pose); 2] = [("slides", &slides), ("turns", &turns)];
    for (what, drawn) in ways {
        let mut ground = on_the_floor();
        place(&mut ground, &[was]);
        let mut seen = everywhere(&ground);
        let moves: Vec<u32> = (1..=12)
            .filter(|&k| {
                let drawn = drawn(k);
                place(&mut ground, &[GroundProp { pose: drawn, ..was }]);
                let held = ground.prop(was.number).expect("placed").pose;
                assert!(held.position.distance(drawn.position) <= 1.01e-4, "{what} {k}");
                assert!(quat_angle_between(held.rotation, drawn.rotation) <= 1.01e-4, "{what} {k}");
                let moved = ground.moved_since(&seen);
                seen = everywhere(&ground);
                moved
            })
            .collect();
        assert_eq!(moves, [4, 8, 12], "it {what}");
    }
}

/// What isn't promised: something that comes in and leaves again between two looks. And what is: who asks every frame
/// sees it, unless it crosses the whole box in one.
#[test]
fn a_prop_that_came_and_went_between_two_looks_is_missed() {
    let (low, high) = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0));
    let mut ground = on_the_floor();
    place(&mut ground, &[crate_at(1, -4.0)]);
    let seen = ground.look(Purpose::Fall, low, high);
    let asked_each_frame: Vec<bool> = [-4.0, -2.0, 0.0, 2.0, 4.0]
        .into_iter()
        .map(|x| {
            place(&mut ground, &[crate_at(1, x)]);
            ground.moved_since(&seen)
        })
        .collect();
    assert_eq!(asked_each_frame, [false, false, true, false, false], "the last two are a look too late");

    // Whoever looks again each frame hears of it from its coming in until it has gone out.
    let mut held = ground.look(Purpose::Fall, low, high);
    let mut heard = Vec::new();
    for x in [-4.0, -2.0, 0.0, 2.0, 4.0] {
        place(&mut ground, &[crate_at(1, x)]);
        heard.push(ground.moved_since(&held));
        held = ground.look(Purpose::Fall, low, high);
    }
    assert_eq!(heard, [false, false, true, true, false]);

    // 8 m in a frame is past a box 2 m wide before anyone can ask.
    place(&mut ground, &[crate_at(1, -4.0)]);
    let held = ground.look(Purpose::Fall, low, high);
    place(&mut ground, &[crate_at(1, 4.0)]);
    assert!(!ground.moved_since(&held));
}

/// At 128 props, a ray far from them tests nothing it wouldn't without them, and one near some tests those.
#[test]
fn a_ray_tests_only_the_props_it_comes_near() {
    let mut bare = RayTally::default();
    let from = Vec3::new(0.0, 5.0, 0.0);
    let mut ground = on_the_floor();
    ground.ray(Purpose::Foot, from, Vec3::NEG_Y, 10.0, &mut bare);
    let props: Vec<_> = (0..GROUND_SLOTS as u64)
        .map(|k| {
            let at = Vec3::new((k % 16) as f32 * 1.5 + 5.0, 0.5, (k / 16) as f32 * 1.5);
            GroundProp { pose: Pose::at(at), ..crate_at(k, 0.0) }
        })
        .collect();
    place(&mut ground, &props);
    let mut tally = RayTally::default();
    ground.ray(Purpose::Foot, from, Vec3::NEG_Y, 10.0, &mut tally);
    assert_eq!(tally, bare);
    let mut tally = RayTally::default();
    ground.ray(Purpose::Foot, Vec3::new(5.0, 5.0, 0.0), Vec3::NEG_Y, 10.0, &mut tally).expect("a crate");
    assert_eq!(tally, RayTally { rays: 1, narrow_tests: bare.narrow_tests + 1 });
}
