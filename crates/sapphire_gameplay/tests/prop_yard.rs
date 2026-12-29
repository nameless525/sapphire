//! What `prop-yard` plays (M7 D3b): light props kicked, a stack knocked over in slow motion, a heavy crate pushed into
//! another, climbed on, and a zone left and entered again. And a fight with props that starts over.

use sapphire_gameplay::replay::{
    LiveMoves, PreparedFight, Recording, SCENARIOS, YARD_BESIDE, YARD_BLOCK, YARD_LIGHT, YARD_PUSHED,
    YARD_STACK, YARD_STEP, find_scenario, find_script,
};
use sapphire_gameplay::{
    ActorActions, ActorId, Buttons, PropDesc, SimConfig, Simulation, Stick, TickActions,
};
use sapphire_math::Vec3;
use sapphire_physics::Shape;

fn feet(sim: &Simulation) -> Vec3 {
    sim.actors().next().expect("the player").position
}

#[test]
fn the_yard_plays_what_it_says() {
    let scenario = find_scenario(&SCENARIOS, "prop-yard").expect("listed");
    let script = find_script("prop-yard").expect("listed");
    let mut run = Recording::new(scenario, scenario.config).expect("starts");
    let mut to = |tick: u32| -> Vec<Vec3> {
        run.run_script(script, tick).expect("runs");
        let sim = run.simulation();
        let mut places = vec![feet(sim)];
        places.extend(sim.props().iter().map(|prop| prop.now.position));
        assert_eq!((sim.stats().prop_steps_overflowed, sim.stats().props_lost), (0, 0));
        places
    };
    let prop = |places: &[Vec3], place: usize| places[place + 1];

    let start = to(0);
    let run_through = to(90);
    let kicked = YARD_LIGHT.filter(|&id| (prop(&run_through, id) - prop(&start, id)).length() > 0.5).count();
    assert!(kicked >= 3, "{kicked} light ones were kicked");
    assert!(run_through[0].z > 8.0, "and none stopped the player: {}", run_through[0]);

    // The swing meets the stack at about tick 140, and with the world at a fifth of its speed it's still up a second on.
    let slowed = to(190);
    let top = YARD_STACK.end - 1;
    assert!(prop(&slowed, top).y > 1.7 && prop(&slowed, top).x > prop(&start, top).x + 0.05);
    let fallen = to(270);
    for id in YARD_STACK {
        assert!(prop(&fallen, id).y < 0.4, "crate {id} is down: {}", prop(&fallen, id));
    }

    // The tick before it goes.
    let left = to(429);
    for id in [YARD_PUSHED, YARD_BESIDE] {
        assert!(prop(&left, id).x < prop(&start, id).x - 1.0, "{id} was pushed to {}", prop(&left, id));
    }

    // The proving ground's one, pushed north.
    let away = to(525);
    assert_eq!(away.len(), 2);
    assert!(away[1].z > 3.5, "{}", away[1]);

    // Back in the hub, where they were let go of.
    let back = to(531);
    for id in [YARD_PUSHED, YARD_BESIDE] {
        let gone_on = (prop(&back, id) - prop(&left, id)).length();
        assert!(gone_on < 0.06, "{id} is {gone_on} m from where it was left");
    }
    // Up the step, onto the block, and a jump on it.
    let up = to(680);
    assert!((up[0].y - 0.5).abs() < 0.02, "on the block: {}", up[0]);
    assert!(to(705)[0].y > 1.2, "a jump from it");
    let end = to(840);
    for id in [YARD_BLOCK, YARD_STEP] {
        assert!((prop(&end, id) - prop(&start, id)).length() < 0.02, "{id} never moved: {}", prop(&end, id));
    }
}

/// Three crates and a light one in the arena, where the player stands.
fn add_props(sim: &mut Simulation, player: ActorId) {
    let place = sim.actor(player).expect("standing").position;
    let cube = |size: f32| Shape::Box { half_extents: Vec3::splat(size * 0.5) };
    for (x, z, light) in [(1.5, 0.0, false), (-1.5, 0.5, false), (0.7, -0.3, true), (0.4, -1.5, false)] {
        let (size, mass) = if light { (0.4, 3.0) } else { (0.8, 60.0) };
        let desc = PropDesc::new(cube(size), place + Vec3::new(x, size * 0.5 + 0.01, z), mass);
        sim.add_prop(&PropDesc { light, ..desc }).expect("room");
    }
}

/// The same fight, again and again in one simulation and in another: the same checksums.
#[test]
fn a_fight_among_props_starts_over_the_same() {
    let arena = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
    let start = || {
        PreparedFight::new(false)
            .expect("prepares")
            .start_resettable_with_setup(arena.config, &LiveMoves::default(), |sim, cast| {
                add_props(sim, cast[0]);
                Ok(())
            })
            .expect("starts")
    };
    let mut fight = start();
    let player = fight.cast()[0];
    let trail = |fight: &mut sapphire_gameplay::replay::FightWorld, turn: usize| -> Vec<u64> {
        let sticks = [(127, 0), (-127, 40), (0, 127), (30, -127)];
        (0..240)
            .map(|tick| {
                let (x, z) = sticks[(tick / 60 + turn) % sticks.len()];
                let buttons = if tick % 60 == 45 { Buttons::LIGHT } else { Buttons::NONE };
                let mut actions = TickActions::NEUTRAL;
                actions.set(player, ActorActions { buttons, stick: Stick::new(x, z) }).expect("room");
                fight.step(&actions);
                fight.checksum()
            })
            .collect()
    };
    let begun = fight.checksum();
    let first = trail(&mut fight, 0);
    let places = |sim: &Simulation| sim.props().iter().map(|prop| prop.now.position).collect::<Vec<_>>();
    let moved = places(&fight);
    for turn in [1, 2] {
        fight.restart().expect("it starts over");
        assert_eq!(fight.checksum(), begun);
        let back = places(&fight).into_iter().zip(&moved).map(|(back, &moved)| (back - moved).length());
        assert!(back.fold(0.0, f32::max) > 1.0, "what was kicked is back");
        // Another fight in between, which leaves the props all over.
        trail(&mut fight, turn);
        fight.restart().expect("it starts over");
        assert_eq!(trail(&mut fight, 0), first);
    }
    assert_eq!(trail(&mut start(), 0), first);
}

/// A recording with props plays the same whatever room the solver was given, here for more characters: everyone and every
/// prop is where they were, to the bit. The checksums can't be compared: the world clock counts the clocks it gave out,
/// one for each actor there's room for. `sapphire_simulation` compares them, in rooms of other sizes for the same actors.
#[test]
fn a_recording_with_props_plays_the_same_in_any_room() {
    for name in ["prop-yard", "coopers-yard"] {
        let scenario = find_scenario(&SCENARIOS, name).expect("listed");
        let script = find_script(name).expect("listed");
        let play = |max_actors: u32| {
            let config = SimConfig { max_actors, ..scenario.config };
            let mut run = Recording::new(scenario, config).expect("starts");
            let limits = run.simulation().physics().rigid_limits().expect("it has props");
            let played: Vec<_> = (1..=500)
                .map(|tick| {
                    run.run_script(script, tick).expect("runs");
                    let sim = run.simulation();
                    let actors: Vec<_> = sim.actors().map(|actor| (actor.position, actor.yaw)).collect();
                    (actors, sim.props().to_vec())
                })
                .collect();
            (limits, run.simulation().tables_hash(), played)
        };
        let own = play(scenario.config.max_actors);
        let other = play(scenario.config.max_actors * 3 + 1);
        assert_ne!(own.0, other.0);
        assert_eq!(own.1, other.1, "{name}: its tables");
        for (tick, (was, is)) in own.2.iter().zip(&other.2).enumerate() {
            assert_eq!(was, is, "{name} after {} ticks", tick + 1);
        }
    }
}
