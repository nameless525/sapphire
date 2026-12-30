//! What `coopers-yard` plays (M7 D3b): a zone whose own document has props. Baskets kicked, a crate pushed, a stack
//! knocked over and one barrel rolled into another, leg by leg. And a fight in that zone that starts over.

use sapphire_colliders::ColliderDocument;
use sapphire_core::Name;
use sapphire_gameplay::replay::{LiveMoves, PreparedFight, Recording, SCENARIOS, find_scenario, find_script};
use sapphire_gameplay::zone::{ZoneEntry, ZoneGround};
use sapphire_gameplay::{ActorActions, Buttons, Simulation, Stick, TickActions};
use sapphire_math::Vec3;
use sapphire_serialize::AssetId;
use sapphire_zone::{PropKind, ZoneDocument, ZoneGeometry};

const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../content/zones/coopers_yard/");

fn read(file: &str) -> String {
    std::fs::read_to_string(format!("{FOLDER}{file}")).unwrap_or_else(|error| panic!("{file}: {error}"))
}

/// Where the prop the document calls `name` is.
fn place(sim: &Simulation, name: &str) -> Vec3 {
    let id = sim.prop_named(Name::new(name)).expect("the yard's");
    sim.prop(id).expect("in the yard").now.position
}

#[test]
fn the_yard_plays_what_it_says() {
    let scenario = find_scenario(&SCENARIOS, "coopers-yard").expect("listed");
    let script = find_script("coopers-yard").expect("listed");
    let mut run = Recording::new(scenario, scenario.config).expect("starts");
    let mut to = |tick: u32| {
        run.run_script(script, tick).expect("runs");
        let sim = run.simulation();
        assert_eq!((sim.stats().prop_steps_overflowed, sim.stats().props_lost), (0, 0));
        assert_eq!(sim.props().len(), 9);
        let at = |name: &str| place(sim, name);
        let stack = ["stack_1", "stack_2", "stack_3", "stack_4"].map(at);
        let feet = sim.actors().next().expect("the player").position;
        (
            feet,
            [at("basket_left"), at("basket_right"), at("crate"), at("barrel_near"), at("barrel_far")],
            stack,
        )
    };

    let (_, start, stacked) = to(0);
    // North through the baskets, which don't slow a runner, and the crate then does.
    let (feet, props, _) = to(75);
    assert!(feet.z > -3.2, "{feet}");
    assert!((props[0] - start[0]).length() > 1.0 && (props[1] - start[1]).length() > 1.0, "{props:?}");
    let (feet, props, stack) = to(180);
    assert!(props[2].z > start[2].z + 1.5 && feet.z < props[2].z, "pushed to {}", props[2]);
    for (stood, stands) in stacked.iter().zip(stack) {
        assert!((stands - stood).length() < 0.01, "the stack stands until it's struck: {stands}");
    }

    // The swing is at tick 232.
    let (_, _, stack) = to(340);
    for (index, lies) in stack.iter().enumerate() {
        assert!(lies.y < 0.4, "stack_{} is down: {lies}", index + 1);
    }

    // The near barrel is rolled into the far one, and both go on.
    let (_, props, _) = to(455);
    assert!(props[3].z > start[3].z + 1.0 && (props[4] - start[4]).length() < 0.01, "{props:?}");
    let (_, props, _) = to(540);
    assert!(props[4].z > start[4].z + 1.5 && props[4].z > props[3].z + 0.5, "{props:?}");
}

/// The yard, cooked but for what draws it.
fn yard() -> ZoneGround {
    let document = ZoneDocument::from_ron(&read("coopers_yard.zone.ron")).expect("reads");
    let prop_kinds = (document.prop_kinds().into_iter())
        .map(|kind| PropKind::from_ron(&read(kind)).expect("reads"))
        .collect();
    let zone = document.cook(ZoneGeometry { prop_kinds, ..ZoneGeometry::default() }).expect("cooks");
    let colliders = ColliderDocument::from_ron(&read("coopers_yard.colliders.ron")).expect("reads");
    let colliders = colliders.cook().and_then(|set| set.to_cooked()).expect("cooks");
    let named = document.colliders;
    let bytes = zone.to_cooked().expect("writes");
    ZoneGround::from_cooked(AssetId::from_bytes([1; 16]), "zone_coopers_yard", &bytes, |id| {
        (Some(id) == named).then_some(colliders.as_slice())
    })
    .expect("loads")
}

/// A fight in the yard that starts over has each prop where the document says, plays to the same checksums, and takes
/// nothing from what it was before.
#[test]
fn a_fight_in_the_yard_starts_over_the_same() {
    let arena = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
    let mut fight = PreparedFight::new(false)
        .expect("prepares")
        .start_resettable_with_setup(arena.config, &LiveMoves::default(), |_, _| Ok(()))
        .expect("starts");
    let zone = fight.add_zone(yard()).expect("on the shelf");
    fight.enter_zone(ZoneEntry { zone, spawner: 0 }).expect("in the yard");
    fight.restart().expect("it starts over");
    let begun = fight.checksum();
    let document = ZoneDocument::from_ron(&read("coopers_yard.zone.ron")).expect("reads");
    let ids: Vec<_> = fight.props().iter().map(|prop| prop.id).collect();
    let mut trail = || -> Vec<u64> {
        for prop in &document.props {
            assert_eq!(place(&fight, &prop.name), Vec3::from(prop.position), "{}", prop.name);
        }
        assert!(fight.props().iter().all(|prop| prop.before.is_none()), "none comes from anywhere");
        let player = fight.cast()[0];
        let played = (0..150)
            .map(|_| {
                let mut actions = TickActions::NEUTRAL;
                let north = ActorActions { buttons: Buttons::NONE, stick: Stick::new(0, 127) };
                actions.set(player, north).expect("room");
                fight.step(&actions);
                fight.checksum()
            })
            .collect();
        assert!(place(&fight, "crate").z > -1.5, "it was pushed");
        fight.restart().expect("it starts over");
        assert_eq!(fight.checksum(), begun);
        assert!(fight.props().iter().map(|prop| prop.id).eq(ids.iter().copied()), "the same ones");
        played
    };
    let first = trail();
    assert_eq!(trail(), first);
}
