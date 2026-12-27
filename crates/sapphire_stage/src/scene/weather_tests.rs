//! A zone's story beats on the stage (M6 Y6), and the "Zone weather" recipe walked from its own documents.

use sapphire_core::Name;
use sapphire_world::weather::{FlaggedWeather, WeatherOverride, WeatherSetup, default_weather};
use sapphire_zone::{Zone, ZoneDocument, ZoneGeometry};

use super::*;

const BOUNDS: [[f32; 3]; 2] = [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]];

/// `count` frames as an app runs them, the story's `flags` handed over each.
fn frames(scene: &mut Scene, flags: &Flags, count: usize) {
    for _ in 0..count {
        scene.follow_flags(flags);
        scene.step();
        scene.frame_packet(1.0, None, &mut ());
        scene.end_frame();
    }
}

/// The steps of `seconds` of world time, and one more.
fn steps(seconds: f32) -> usize {
    (seconds * TICK_HZ as f32).ceil() as usize + 1
}

/// `--camera-rim` sets the share a preset takes under a lid of cloud too (M6 W24), so 0 draws no camera rim in a
/// storm, where the shipped presets do.
#[test]
fn a_set_camera_rim_holds_under_a_lid() {
    let mut scene = Scene::new(BOUNDS, false);
    let shares = |scene: &Scene, fade: f32| -> Vec<f32> {
        let rigs = scene.ecs.world().resource::<LightRigs>();
        rigs.names()
            .map(|name| rigs.rig(rigs.find(name).expect("listed")).camera_rim.under(fade).share)
            .collect()
    };
    assert!(shares(&scene, 0.85).iter().any(|&share| share > 0.5), "the shipped presets' under a storm");
    for share in [0.0, 0.4] {
        scene.set_camera_rim(share).expect("a share");
        for fade in [0.0, 0.85, 1.0] {
            assert!(shares(&scene, fade).iter().all(|&held| held == share), "{share} at a fade of {fade}");
        }
    }
}

/// A story flag the plan names brings its state over the schedule by a transition of its own seconds and holds
/// it while the flag is set; a load, which keeps no override, shows it at once from the flags the save kept; a
/// cleared flag gives the plan back by the document's seconds; and an override set by hand holds until the
/// flags ask something else.
#[test]
fn a_story_flag_brings_its_weather_holds_across_a_load_and_clears() {
    let shipped = default_weather();
    let state = |name: &str| shipped.state(name).expect("shipped");
    let (clear, storm, rain) = (state("clear"), state("storm"), state("rain"));
    let beat = Name::new("bridge_burned");
    let plan = WeatherPlan::always(clear).with_overrides(vec![FlaggedWeather {
        flag: beat,
        then: WeatherOverride { state: storm, seconds: Some(2.0) },
    }]);
    let stand = || {
        let mut scene = Scene::new(BOUNDS, false);
        scene.set_weather_plan(Arc::clone(&shipped), Some(plan.clone()));
        scene
    };
    let mut scene = stand();
    let mut flags = Flags::default();
    frames(&mut scene, &flags, 2);
    let stats = scene.weather_system().stats();
    assert_eq!((stats.state, stats.overridden, stats.transition), (Some(clear), false, 1.0), "the plan's");

    flags.set(beat, 1);
    frames(&mut scene, &flags, 1);
    let stats = scene.weather_system().stats();
    assert_eq!((stats.state, stats.overridden), (Some(storm), true), "the beat's storm comes");
    assert!(stats.transition < 0.1, "by a transition: {}", stats.transition);
    frames(&mut scene, &flags, steps(2.0));
    assert_eq!(scene.weather_system().stats().transition, 1.0, "in its own two seconds");
    assert_eq!(scene.weather_system().stats().state, Some(storm));

    // A load: a stage with the plan and no override, the kept flags handed over on its first frame.
    let mut loaded = stand();
    frames(&mut loaded, &flags, 1);
    let stats = loaded.weather_system().stats();
    assert_eq!(
        (stats.state, stats.overridden, stats.transition),
        (Some(storm), true, 1.0),
        "held across a load"
    );
    // Its streets at the beat's own targets (M6 Y6), as a beat long held, where the beat begun two seconds
    // before is still wetting them.
    let targets = shipped.states()[storm].accumulation.expect("the storm says where surfaces go");
    let (fresh, held) = (scene.weather_system().stats().shares, stats.shares);
    let keyed = (targets.wetness.map(|key| key.target), targets.puddles.map(|key| key.target));
    assert_eq!((Some(held.wetness), Some(held.puddles)), keyed, "{held:?}");
    assert!(fresh.puddles < 0.5 * held.puddles, "the beat begun in play: {fresh:?}");

    flags.set(beat, 0);
    frames(&mut scene, &flags, 1);
    let stats = scene.weather_system().stats();
    assert_eq!((stats.state, stats.overridden), (Some(clear), false), "the plan back once the flag clears");
    assert!(stats.transition < 0.1, "by a transition: {}", stats.transition);

    // By hand, over flags that ask nothing new.
    let held = WeatherOverride { state: rain, seconds: None };
    scene.weather_system_mut().set_override(Some(held)).expect("a state");
    frames(&mut scene, &flags, 2);
    assert_eq!(scene.weather_system().override_state(), Some(held), "a hand's override holds");
    flags.set(beat, 2);
    frames(&mut scene, &flags, 1);
    assert_eq!(scene.weather_system().stats().state, Some(storm), "until the flags ask another");

    // A trip to a zone whose plan has the same beat asks again and keeps it, shown at once.
    scene.set_weather_plan(Arc::clone(&shipped), Some(plan.clone()));
    frames(&mut scene, &flags, 1);
    let stats = scene.weather_system().stats();
    assert_eq!((stats.state, stats.overridden, stats.transition), (Some(storm), true, 1.0), "the beat holds");

    // A plan with no beats asks nothing: a trip to a zone that names none gives the plan back.
    scene.set_weather_plan(Arc::clone(&shipped), Some(WeatherPlan::always(clear)));
    frames(&mut scene, &flags, 1);
    assert_eq!(scene.weather_system().override_state(), None, "the beat is its zone's");
}

/// Starting a run over allocates nothing (rule R6; fixes after M6 Z3's review): the sandbox's restarts (the fight
/// bench's, the window's restart key) reach it inside a fixed step, under a plan with a beat held and the cold's
/// breath.
#[test]
fn starting_a_run_over_allocates_nothing() {
    assert!(sapphire_core::alloc::is_installed());
    let shipped = default_weather();
    let state = |name: &str| shipped.state(name).expect("shipped");
    let beat = Name::new("bridge_burned");
    let plan = WeatherPlan::always(state("snow")).with_overrides(vec![FlaggedWeather {
        flag: beat,
        then: WeatherOverride { state: state("blizzard"), seconds: Some(2.0) },
    }]);
    let mut scene = Scene::new(BOUNDS, false);
    scene.set_weather_plan(Arc::clone(&shipped), Some(plan));
    let mut flags = Flags::default();
    flags.set(beat, 1);
    frames(&mut scene, &flags, 4);
    let ((), counted) = sapphire_core::alloc::count_in_scope(|| scene.start_run_over());
    if sapphire_core::alloc::PER_THREAD_COUNTS {
        assert_eq!(counted.allocations, 0, "rule R6");
    }
}

/// The "Zone weather" recipe in `docs/m6-handoff.md` (M6 Y6), walked from its own documents: its weather document
/// of the zone's own states and the plan of its zone's document (a schedule, a region and a story beat) cook into a
/// zone, which the stage reads as a trip does; the schedule shows outside the region, the region's state inside it,
/// and the flag the recipe's script sets brings the gale, held to its state, over both. An edit to the recipe's
/// documents is an edit to this test's.
#[test]
fn the_zone_weather_recipe_walks_from_its_documents() {
    let handoff = include_str!("../../../../docs/m6-handoff.md");
    let start = handoff.find("### Zone weather: ").expect("the recipe");
    let recipe = &handoff[start..];
    let recipe = &recipe[..recipe[4..].find("\n### ").map_or(recipe.len(), |end| end + 4)];
    let blocks = |language: &str| -> Vec<String> {
        let fence = format!("```{language}\n");
        recipe
            .split(&fence)
            .skip(1)
            .map(|block| block[..block.find("```").expect("a closed block")].to_owned())
            .collect()
    };
    let (ron, luau) = (blocks("ron"), blocks("luau"));
    assert_eq!((ron.len(), luau.len()), (2, 1), "its states, its plan and its script");
    let (states, plan) = (&ron[0], &ron[1]);

    // The cook: the zone's document as the recipe gives its plan, cooked with its states' text as a cook reads it.
    let text = format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), {plan}))"#
    );
    let document = ZoneDocument::from_ron(&text).expect("the recipe's zone reads and checks");
    let geometry = ZoneGeometry { weather: Some(states.clone()), ..ZoneGeometry::default() };
    let bytes = document.cook(geometry).expect("cooks").to_cooked().expect("writes");
    let cooked =
        Zone::read(&bytes).expect("reads").presentation.weather_plan.as_ref().expect("its plan").to_native();
    // The stage reads it as a trip does.
    let WeatherSetup { document: states, plan } = WeatherSetup::read(&cooked).expect("the stage reads it");
    let state = |name: &str| states.state(name).unwrap_or_else(|| panic!("the recipe's `{name}`"));
    let (quay, beat) = (&cooked.regions[0], &cooked.overrides[0]);
    assert!(luau[0].contains(&format!("\"{}\"", beat.flag)), "the recipe's script names the beat's flag");
    let gale = state(&beat.state);
    assert!(states.states()[gale].storms() && states.states()[gale].lets_fall(), "the gale storms and rains");
    assert!(
        plan.may_storm(&states) && plan.may_precipitate(&states),
        "the stage declares the gale's pipelines"
    );

    let mut scene = Scene::new(BOUNDS, false);
    scene.set_weather_plan(Arc::clone(&states), Some(plan.clone()));
    let mut flags = Flags::default();
    // Out on the water at noon, the schedule's; then on the quay, the region's.
    scene.time_of_day_mut().clock_mut().set_hours(12.0);
    *scene.camera_mut() = OrbitCamera::fitting(Vec3::new(-200.0, 1.0, 200.0), (0.5, 0.5));
    frames(&mut scene, &flags, 2);
    let stats = scene.weather_system().stats();
    let (day, hours) = (scene.time_of_day().clock().day(1.0), scene.time_of_day().clock().hours(1.0));
    assert_eq!(
        (stats.state, stats.region),
        (Some(plan.schedule().state_at(day, hours)), None),
        "the schedule's"
    );
    *scene.camera_mut() = OrbitCamera::fitting(Vec3::from(quay.position), (0.5, 0.5));
    frames(&mut scene, &flags, 2);
    let stats = scene.weather_system().stats();
    assert_eq!((stats.state, stats.region), (Some(state(&quay.state)), Some(0)), "the quay's own");

    // The story's flag: the gale over the region, arriving in the beat's seconds once the quay's change, two
    // frames in, has finished on its heavier state (four times faster: a second is ample).
    flags.set(Name::new(&beat.flag), 1);
    frames(&mut scene, &flags, steps(beat.seconds.expect("the recipe's beat gives its seconds") + 1.0));
    let stats = scene.weather_system().stats();
    assert_eq!(
        (stats.state, stats.overridden, stats.transition),
        (Some(gale), true, 1.0),
        "the gale, arrived"
    );
    assert!(
        scene.weather_system().frame().lightning > 0.0 && scene.weather_system().frame().deck.cover > 0.0
    );
    flags.set(Name::new(&beat.flag), 0);
    frames(&mut scene, &flags, 1);
    assert_eq!(scene.weather_system().stats().state, Some(state(&quay.state)), "and gone when it clears");
}
