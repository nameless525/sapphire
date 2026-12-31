//! What a step tells of its props ([`super::impacts`]).

use super::*;

/// This step's cues of props.
fn told(sim: &Simulation) -> Vec<(PropId, About)> {
    let of_a_prop = |cue: CueEvent| match cue.from {
        CueFrom::Prop(prop) => {
            assert_eq!((cue.tick, cue.move_time), (sim.tick(), SimDuration::ZERO));
            Some((prop, cue.about))
        }
        CueFrom::Actor(_) => None,
    };
    sim.cues().filter_map(of_a_prop).collect()
}

/// All told in `ticks`, with the tick of each.
fn heard(
    sim: &mut Simulation,
    ticks: u32,
    mut actions: impl FnMut(&Simulation) -> TickActions,
) -> Vec<(u32, PropId, About)> {
    let mut all = Vec::new();
    for tick in 0..ticks {
        let actions = actions(sim);
        sim.step(&actions);
        all.extend(told(sim).into_iter().map(|(prop, about)| (tick, prop, about)));
    }
    all
}

fn landing(about: About) -> PropLandedCue {
    let About::PropLanded(landing) = about else { panic!("a landing: {about:?}") };
    landing
}

fn hit(about: About) -> PropHitCue {
    let About::PropHit(hit) = about else { panic!("a blow: {about:?}") };
    hit
}

/// Sends a prop off through its middle at `velocity`, in m/s, as a blow of the last step would have.
fn send(sim: &mut Simulation, slot: u32, velocity: Vec3) {
    let mut characters = sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>();
    let (physics, props) = characters.physics_and_props();
    let body = physics.rigid_body(RigidId(slot)).unwrap();
    let (middle, mass) = (body.state.position.as_vec3(), body.desc.mass);
    physics.push_rigid(RigidId(slot), velocity * mass, middle).unwrap();
    props.step(physics);
}

const NEUTRAL: fn(&Simulation) -> TickActions = |_| TickActions::NEUTRAL;

/// Two metres is 6.3 m/s, of 60 kg. It's told of once, where it lands, and lying there isn't told of at all.
#[test]
fn a_fall_is_one_landing_as_hard_as_it_was_fast() {
    let (mut sim, _) = on_the_floor(&[]);
    let id = sim.add_prop(&PropDesc::new(cube(0.8), Vec3::new(3.0, 2.4, 1.0), 60.0)).unwrap();
    let all = heard(&mut sim, 300, NEUTRAL);
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].1, id);
    let landed = landing(all[0].2);
    let speed = (2.0 * GRAVITY * 2.0).sqrt();
    assert!((landed.impulse / 60.0 - speed).abs() < 0.3, "{landed:?}");
    assert!((landed.point - Vec3::new(3.0, 0.0, 1.0)).length() < 0.03, "{landed:?}");
}

/// A stack that stands is quiet, from when it's added, and so is one that someone lands on or walks into.
#[test]
fn what_lies_still_is_quiet() {
    let (mut sim, actors) = on_the_floor(&[Vec3::new(3.1, 2.4 + 2.0, 0.05), Vec3::ZERO]);
    stack(&mut sim, 3.0);
    let all = heard(&mut sim, 400, |_| stick(actors[1], 1.0, 0.0));
    assert!(all.is_empty(), "{all:?}");
}

/// The swing gives it a person's momentum, and that's the blow.
#[test]
fn a_swing_is_a_blow_by_who_swung() {
    let (mut sim, actor) = swordsman(hits_with(Knockback { distance: 1.0, ticks: 12 }), Vec3::ZERO);
    let shape = Shape::Box { half_extents: Vec3::new(0.5, 0.9, 0.5) };
    let id = sim.add_prop(&PropDesc::new(shape, Vec3::new(0.0, 0.9, 1.6), 60.0)).unwrap();
    wait(&mut sim, 60);
    let mut presses = [Buttons::LIGHT].into_iter();
    let all = heard(&mut sim, 40, |_| input(actor, 0.0, 0.0, presses.next().unwrap_or(Buttons::NONE)));
    let blows: Vec<_> = all.iter().filter(|(.., about)| matches!(about, About::PropHit(_))).collect();
    assert_eq!(blows.len(), 1, "{all:?}");
    let blow = hit(blows[0].2);
    assert_eq!((blows[0].1, blow.by), (id, actor));
    assert!((blow.impulse - 300.0).abs() < 1.0, "{blow:?}");
    assert!((blow.point.z - 1.1).abs() < 0.1, "on its near side: {blow:?}");
}

/// A swing that sends nobody back moves no prop, and nothing is told of it.
#[test]
fn a_swing_without_a_knockback_is_no_blow() {
    let (mut sim, actor) = swordsman(hits_with(Knockback { distance: 0.0, ticks: 0 }), Vec3::ZERO);
    let shape = Shape::Box { half_extents: Vec3::new(0.5, 0.9, 0.5) };
    sim.add_prop(&PropDesc::new(shape, Vec3::new(0.0, 0.9, 1.6), 60.0)).unwrap();
    wait(&mut sim, 60);
    let mut presses = [Buttons::LIGHT].into_iter();
    let mut met = 0;
    let all = heard(&mut sim, 40, |sim| {
        met += sim.world().resource::<crate::HitQuery>().prop_hits().len();
        input(actor, 0.0, 0.0, presses.next().unwrap_or(Buttons::NONE))
    });
    assert_eq!((met, all.len()), (1, 0), "{all:?}");
}

/// The lightest crate a zone may have that stops who walks into it is quiet between them and a wall. A lighter one is
/// knocked again and again there, which is why the document refuses it.
#[test]
fn the_lightest_heavy_crate_is_quiet_against_a_wall() {
    let against_a_wall = |mass: f32| {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
        let wall = Shape::Box { half_extents: Vec3::new(0.5, 1.0, 3.0) };
        sim.add_prop(&PropDesc::new(wall, Vec3::new(3.0, 1.0, 0.0), 1.0e6)).unwrap();
        sim.add_prop(&crate_at(0.4, mass, 1.5, 0.0)).unwrap();
        let mut walk = |_: &Simulation| stick(actors[0], 1.0, 0.0);
        heard(&mut sim, 120, &mut walk);
        assert!(middle(&sim, 1).x > 2.2, "{mass} kg is at the wall: {}", middle(&sim, 1));
        heard(&mut sim, 240, &mut walk).len()
    };
    let told = [sapphire_zone::props::LEAST_HEAVY, 15.0, 60.0, 4.0].map(against_a_wall);
    assert_eq!(told[..3], [0; 3], "of 10, 15 and 60 kg");
    assert!(told[3] > 240, "of 4 kg, a knock and a landing a step: {told:?}");
}

/// A light one that's walked into, and a heavy one light enough to be off at once, are knocked by who did it. What they
/// run into then, they land on. One of 60 kg is only pushed, and that's what its sliding is for.
#[test]
fn a_kick_and_a_shove_are_blows_and_not_landings() {
    for (mass, light) in [(3.0, true), (4.0, false)] {
        let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
        let wall = Shape::Box { half_extents: Vec3::new(0.5, 1.0, 3.0) };
        let wall = sim.add_prop(&PropDesc::new(wall, Vec3::new(7.0, 1.0, 0.0), 1.0e6)).unwrap();
        let id = sim.add_prop(&PropDesc { light, ..crate_at(0.4, mass, 1.5, 0.0) }).unwrap();
        wait(&mut sim, 60);
        let mut walk = |sim: &Simulation| {
            // Until it's off, and then it's left to slide.
            stick(actors[0], if feet(sim, actors[0]).x < 4.0 { 1.0 } else { 0.0 }, 0.0)
        };
        let all = heard(&mut sim, 240, &mut walk);
        let (_, first, about) = all[0];
        let blow = hit(about);
        assert_eq!((first, blow.by), (id, actors[0]), "{mass} kg: {all:?}");
        assert!(blow.impulse >= mass, "{mass} kg: {blow:?}");
        assert!((blow.point.x - 1.3).abs() < 0.5, "{mass} kg: {blow:?}");
        assert!(all.iter().all(|(_, prop, _)| *prop != wall), "the wall felt nothing: {all:?}");
        for (tick, _, about) in &all {
            if let About::PropLanded(landed) = about {
                assert!((landed.point.x - 6.5).abs() < 0.1, "{mass} kg at {tick}: {landed:?}");
            }
        }
    }
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    sim.add_prop(&crate_at(0.8, 60.0, 2.0, 0.0)).unwrap();
    let all = heard(&mut sim, 240, |_| stick(actors[0], 1.0, 0.0));
    assert!(middle(&sim, 0).x > 3.0 && all.is_empty(), "{all:?}");
}

/// Who a crate falls on didn't knock it.
#[test]
fn a_crate_that_falls_on_someone_lands_on_them() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let id = sim.add_prop(&PropDesc::new(cube(0.8), Vec3::new(0.05, 4.4, 0.0), 60.0)).unwrap();
    let all = heard(&mut sim, 60, NEUTRAL);
    let (_, first, about) = all[0];
    assert_eq!(first, id);
    let landed = landing(about);
    assert!(landed.point.y > feet(&sim, actors[0]).y + 1.0, "on their head: {landed:?}");
}

/// Both of the two feel it, and it's one sound.
#[test]
fn two_crates_that_meet_are_one_landing() {
    let (mut sim, _) = on_the_floor(&[]);
    let pair = [-1.5, 1.5].map(|x| sim.add_prop(&crate_at(0.8, 60.0, x, 0.0)).unwrap());
    wait(&mut sim, 60);
    send(&mut sim, 0, Vec3::X * 5.0);
    send(&mut sim, 1, Vec3::X * -5.0);
    let all = heard(&mut sim, 60, NEUTRAL);
    let first = all[0].0;
    let together: Vec<_> = all.iter().filter(|(tick, ..)| *tick == first).collect();
    assert_eq!(together.len(), 1, "{all:?}");
    assert!(pair.contains(&together[0].1) && landing(together[0].2).point.x.abs() < 0.2, "{all:?}");
}

/// Ten in a stack, struck at the foot: never more than eight a step, the hardest first.
#[test]
fn a_falling_stack_tells_of_the_hardest_first() {
    let (mut sim, _) = on_the_floor(&[]);
    for level in 0..10 {
        sim.add_prop(&PropDesc::new(cube(0.5), Vec3::new(0.0, 0.25 + 0.5 * level as f32, 0.0), 15.0))
            .unwrap();
    }
    wait(&mut sim, 30);
    for slot in 3..10 {
        send(&mut sim, slot, Vec3::X * (0.6 * (slot - 2) as f32));
    }
    let mut most = 0;
    let mut landed = std::collections::BTreeSet::new();
    for _ in 0..180 {
        sim.step(&TickActions::NEUTRAL);
        let told = told(&sim);
        let hard: Vec<f32> = told.iter().map(|(_, about)| landing(*about).impulse).collect();
        assert!(hard.is_sorted_by(|a, b| a >= b), "{hard:?}");
        assert!(hard.len() <= impacts::MOST);
        most = most.max(hard.len());
        landed.extend(told.iter().map(|(prop, _)| prop.slot().0));
    }
    assert!(most >= 2 && landed.into_iter().eq(3..10), "each that fell, and {most} at once");
}

/// Nine that land together are told of by how hard, and of equals by which they are, whoever is asked about first. The
/// ninth isn't.
#[test]
fn the_same_are_told_of_whatever_order_they_come_in() {
    let masses = [15.0, 60.0, 15.0, 30.0, 90.0, 15.0, 15.0, 45.0, 15.0];
    let (mut sim, _) = on_the_floor(&[]);
    for (at, mass) in masses.into_iter().enumerate() {
        let place = Vec3::new(at as f32 * 2.0 - 8.0, 1.5, 0.0);
        sim.add_prop(&PropDesc::new(cube(0.8), place, mass)).unwrap();
    }
    let all = heard(&mut sim, 60, NEUTRAL);
    let slots: Vec<u32> = all.iter().map(|(_, prop, _)| prop.slot().0).collect();
    assert_eq!(slots, [4, 1, 7, 3, 0, 2, 5, 6]);

    let offer = |order: &mut dyn Iterator<Item = usize>| {
        let mut impacts = Impacts::NONE;
        for at in order {
            let prop = PropId::for_tests(at as u32, 7);
            impacts.hit(ActorId::from_raw(1).unwrap(), prop, Vec3::X * at as f32, masses[at]);
        }
        impacts
    };
    let forward = offer(&mut (0..9));
    assert_eq!(forward, offer(&mut (0..9).rev()));
    assert_eq!(forward, offer(&mut [3, 8, 0, 6, 1, 5, 2, 7, 4].into_iter()));
}

/// The floor in one piece and in nine, given in either order: the same landings.
#[test]
fn the_ground_in_another_order_gives_the_same_landings() {
    let run = |reversed: bool| {
        let tile = |at: u32| StaticCollider {
            id: ColliderId(at),
            shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(4.0, 0.5, 4.0) }),
            pose: Pose::at(Vec3::new((at % 3) as f32 * 8.0 - 8.0, -0.5, (at / 3) as f32 * 8.0 - 8.0)),
            memberships: Group::World.mask(),
        };
        let mut tiles: Vec<_> = (0..9).map(tile).collect();
        if reversed {
            tiles.reverse();
        }
        let mut sim = Simulation::new(CONFIG);
        sim.set_physics_world(PhysicsWorld::new(tiles, 256).unwrap()).unwrap();
        for at in 0..12 {
            let place = Vec3::new((at % 4) as f32 * 0.9 - 1.0, 1.0 + (at / 4) as f32 * 0.9, 0.3);
            let turned = det::quat_from_rotation_y(at as f32 * 0.2) * det::quat_from_rotation_x(0.3);
            let pose = Pose::new(place, turned);
            sim.add_prop(&PropDesc { pose, ..PropDesc::new(cube(0.8), place, 60.0) }).unwrap();
        }
        heard(&mut sim, 180, NEUTRAL)
    };
    let all = run(false);
    assert!(all.len() > 8);
    assert_eq!(all, run(true));
}

/// Over the ground, and not over the crate it stands on, which goes along with it. In the air there's nothing to slide on.
#[test]
fn a_pushed_crate_slides_and_the_one_on_it_doesnt() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let [low, high] = [0.4, 1.0].map(|y| {
        let size = if y < 0.5 { 0.8 } else { 0.4 };
        sim.add_prop(&PropDesc::new(cube(size), Vec3::new(1.5, y, 0.0), 30.0)).unwrap()
    });
    for _ in 0..90 {
        sim.step(&stick(actors[0], 0.5, 0.0));
    }
    for _ in 0..30 {
        sim.step(&stick(actors[0], 0.5, 0.0));
        let [under, on] = [low, high].map(|id| *sim.prop(id).unwrap());
        let speed = under.velocity.length();
        assert!(speed > 0.5 && (under.slides - speed).abs() < 0.25 * speed, "{under:?}");
        assert!(on.slides < 0.1 && on.velocity.length() > 0.5, "{on:?}");
        assert_eq!((under.rolls, on.rolls), (0.0, 0.0));
    }
    wait(&mut sim, 300);
    assert_eq!(sim.props().iter().map(|prop| prop.slides + prop.rolls).sum::<f32>(), 0.0, "at rest");

    let thrown = PropDesc::new(cube(0.5), Vec3::new(-9.0, 20.0, 0.0), 15.0);
    let id = sim.add_prop(&thrown).unwrap();
    send(&mut sim, id.slot().0, Vec3::X * 4.0);
    for _ in 0..60 {
        wait(&mut sim, 1);
        let prop = sim.prop(id).unwrap();
        assert!(prop.velocity.x > 3.0 && (prop.slides, prop.rolls) == (0.0, 0.0), "{prop:?}");
    }
}

/// On its side it rolls and hardly slips. A step in which the world stands still moves neither.
#[test]
fn a_barrel_rolls() {
    let (mut sim, _) = on_the_floor(&[]);
    let shape = Shape::Capsule { half_height: 0.18, radius: 0.3 };
    let lying = Pose::new(Vec3::new(0.0, 0.3, 0.0), det::quat_from_rotation_x(std::f32::consts::FRAC_PI_2));
    let id = sim.add_prop(&PropDesc { pose: lying, ..PropDesc::new(shape, lying.position, 40.0) }).unwrap();
    send(&mut sim, 0, Vec3::X * 3.0);
    wait(&mut sim, 1);
    assert!(sim.prop(id).unwrap().slides > 1.0, "it slips at first: {:?}", sim.prop(id));
    wait(&mut sim, 60);
    for _ in 0..30 {
        wait(&mut sim, 1);
        let prop = sim.prop(id).unwrap();
        let speed = prop.velocity.length();
        assert!(speed > 1.0 && (prop.rolls - speed).abs() < 0.1 * speed && prop.slides < 0.1, "{prop:?}");
    }
    let mut characters = sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>();
    characters.step_props(SimDuration::ZERO);
    let (physics, props) = characters.physics_and_props();
    props.step(physics);
    let prop = sim.prop(id).unwrap();
    assert!((prop.slides, prop.rolls) == (0.0, 0.0) && prop.velocity.x > 1.0, "{prop:?}");
}

/// The step it falls out in tells of it still, and says where, since the prop can't any more.
#[test]
fn a_landing_outlives_its_prop() {
    let (mut sim, _) = on_the_floor(&[]);
    let id = sim.add_prop(&PropDesc::new(cube(0.8), Vec3::new(3.0, 2.4, 0.0), 60.0)).unwrap();
    let mut characters = sim.ecs_mut().world_mut().resource_mut::<CharacterWorld>();
    while characters.impacts == Impacts::NONE {
        characters.step_props(SimDuration::from_ticks(1));
        let (physics, props) = characters.physics_and_props();
        props.step(physics);
    }
    characters.physics_mut().remove_rigid(id.slot());
    let (physics, props) = characters.physics_and_props();
    props.step(physics);
    assert!(sim.prop(id).is_none());
    let all = heard(&mut sim, 1, NEUTRAL);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].1, id);
    assert!(landing(all[0].2).point.y.abs() < 0.1, "{all:?}");
}

#[test]
fn a_prop_is_drawn_between_its_two_states_and_where_it_is_without_a_first() {
    let (mut sim, _) = on_the_floor(&[]);
    let mut desc = PropDesc::new(cube(0.8), Vec3::new(3.0, 2.4, 0.0), 60.0);
    // Turned, so that a blend of its turn with itself can come out a hair off.
    desc.pose.rotation = det::quat_from_rotation_y(0.7);
    let id = sim.add_prop(&desc).unwrap();
    let new = *sim.prop(id).unwrap();
    assert_eq!((new.shape, new.mass), (desc.shape, desc.mass));
    assert_eq!([0.0, 0.5, 1.0].map(|alpha| new.drawn(alpha)), [new.now; 3]);
    wait(&mut sim, 10);
    let falls = *sim.prop(id).unwrap();
    let before = falls.before.unwrap();
    assert_eq!(falls.drawn(0.0).position, before.position);
    assert_eq!(falls.drawn(1.0).position, falls.now.position);
    let half = falls.drawn(0.5).position.y;
    assert!(falls.now.position.y < half && half < before.position.y);
    wait(&mut sim, 300);
    let rests = *sim.prop(id).unwrap();
    assert!(rests.slept);
    for step in 0..=100 {
        assert_eq!(rests.drawn(step as f32 * 0.01), rests.now);
    }
}

/// The solver holds down what goes up out of a pile that a character pushes at. It only takes back what that step gave it,
/// so one that's thrown up there loses nothing it had: it's quiet until it comes down.
#[test]
fn one_thrown_up_out_of_a_pushed_pile_is_quiet_until_it_lands() {
    let (mut sim, actors) = on_the_floor(&[Vec3::ZERO]);
    let pile =
        [0.4, 1.2].map(|y| sim.add_prop(&PropDesc::new(cube(0.8), Vec3::new(1.5, y, 0.0), 20.0)).unwrap());
    let walk = |_: &Simulation| stick(actors[0], 1.0, 0.0);
    assert!(heard(&mut sim, 90, walk).is_empty());
    let pushed = *sim.prop(pile[0]).unwrap();
    assert!(pushed.slides > 0.1, "it's being pushed: {pushed:?}");
    send(&mut sim, pile[1].slot().0, Vec3::Y * 4.0);
    let all = heard(&mut sim, 120, walk);
    let up = 2.0 * 4.0 / GRAVITY * HZ;
    assert!(!all.is_empty() && all.iter().all(|(tick, ..)| *tick as f32 > 0.9 * up), "{all:?}");
}
