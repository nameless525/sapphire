//! The weather system: the shipped states, choosing by layer, transitions in world seconds, and the
//! schedule as a pure function of the clock.

use sapphire_math::color::luminance;
use sapphire_tod::TodGroup;
use sapphire_zone::{
    CookedWeatherRegion, WeatherChoice, WeatherOverride as ZoneOverride, WeatherSlot, ZoneShape,
};

use super::*;

const NAMES: [&str; 12] = [
    "clear",
    "overcast",
    "drizzle",
    "rain",
    "storm",
    "snow",
    "blizzard",
    "hail",
    "sandstorm",
    "mist",
    "veil",
    "aurora",
];

/// The states that key no look and no wind: the day as it is, with an optic over it but for `clear`.
const DAYS_AS_THEY_ARE: [&str; 3] = ["clear", "veil", "aurora"];

fn index(document: &WeatherDocument, name: &str) -> usize {
    document.state(name).unwrap_or_else(|| panic!("`{name}` is shipped"))
}

/// A day of `day_seconds` of world time from day 0's midnight: the clock at `seconds`.
fn clock(seconds: f64, day_seconds: f64) -> WeatherClock {
    let days = seconds / day_seconds;
    let hours = ((days - days.floor()) * 24.0) as f32;
    WeatherClock {
        seconds,
        day: days.floor() as i64,
        hours: if hours >= 24.0 { 0.0 } else { hours },
        day_length: Some(day_seconds as f32),
    }
}

/// The presets' checks (M6 Y6) on the shipped document and the nature bench's copy: both read, so every value is
/// in its range (each share's target a share, each rise above 0); no state's sea passes a storm's, so its waves
/// never fold (`SeaState::waves` scales a set that holds at a storm's); and the copy's states are the shipped ones,
/// number for number, so a tuning reaches the bench.
#[test]
fn the_presets_and_the_benchs_copy_check_and_agree() {
    let bench = WeatherDocument::from_ron(include_str!("../../../../bench/nature/nature.weather.ron"))
        .expect("the bench's copy reads and checks");
    let shipped = default_weather();
    assert_eq!(bench, *shipped, "the bench's copy is the presets");
    for state in shipped.states() {
        let sea = state.sea.unwrap_or(0.0);
        assert!((0.0..=1.0).contains(&sea), "{}: the sea at most a storm's", state.name);
        let shares = state.accumulation.expect("every state says where surfaces go");
        for share in
            [shares.wetness, shares.puddles, shares.snow, shares.sand, shares.ice].into_iter().flatten()
        {
            assert!((0.0..=1.0).contains(&share.target) && share.rise > 0.0, "{}: {share:?}", state.name);
        }
    }
}

#[test]
fn the_shipped_states_are_the_twelve_and_read_back() {
    let document = default_weather();
    let names: Vec<&str> = document.states().iter().map(|state| state.name.as_str()).collect();
    assert_eq!(names, NAMES);
    assert_eq!(WeatherDocument::from_ron(&document.to_ron().expect("write")).expect("read"), *document);
    assert!(Arc::ptr_eq(&document, &default_weather()), "parsed once");
    for state in document.states() {
        match &state.look {
            // `veil` and `aurora` (M6 V11) are the day as it is with a halo or an aurora over it; each still
            // keys its share of the key light and the characters' (M6 Y6), and `clear` alone keys neither.
            None => {
                assert!(
                    DAYS_AS_THEY_ARE.contains(&state.name.as_str()),
                    "{} is the day as it is",
                    state.name
                );
                let keyed = state.name != "clear";
                assert_eq!(!state.key_light.is_empty(), keyed, "{}: its share of the key light", state.name);
                assert_eq!(!state.character_light.is_empty(), keyed, "{}: the characters' share", state.name);
            }
            Some(look) => {
                assert!(!look.groups().contains(TodGroup::Weather), "{}: wetness accumulates", state.name);
                assert!(
                    !look.groups().contains(TodGroup::Sun),
                    "{}: a state never moves the sun",
                    state.name
                );
                // Under a lid (M6 Y6): no disc shows through, and the key light is dimmed.
                let lid = state.name != "sandstorm" && state.name != "mist";
                assert_eq!(
                    look.groups().contains(TodGroup::Discs),
                    lid,
                    "{}: the discs under a lid",
                    state.name
                );
                assert!(!state.key_light.is_empty(), "{}: its share of the key light", state.name);
                assert!(!state.character_light.is_empty(), "{}: the characters' share", state.name);
                assert!(!state.shadow_fade.is_empty(), "{}: its shadows fade (M6 W24)", state.name);
            }
        }
        assert!(state.accumulation.is_some(), "{}: every state says where surfaces go", state.name);
        assert_eq!(
            state.wind.is_none(),
            DAYS_AS_THEY_ARE.contains(&state.name.as_str()),
            "{}: only the days as they are blow the zone's wind",
            state.name
        );
    }
    // The characters' share (M6 Y6) dims less than the world's, and in the same order: a darker key light never
    // brings a brighter character.
    let shipped: &WeatherDocument = &document;
    let shares = |hours: f32| {
        (0..shipped.states().len()).map(move |state| {
            let settled = Some(WeatherBlend::settled(state));
            (shipped.key_light_over(settled, None, hours), shipped.character_light_over(settled, None, hours))
        })
    };
    for hours in [0.0, 6.0, 12.0, 18.0] {
        for (index, state) in shipped.states().iter().enumerate() {
            // The characters' tint (M6 W24) turns their key's hue, never its brightness, which is the share's to
            // say: cool under the lids of rain, snowstorm and cloud, white under the rest.
            let settled = Some(WeatherBlend::settled(index));
            let tint = shipped.character_tint_over(settled, None, hours);
            let level = luminance(tint);
            assert!((level - 1.0).abs() < 0.02, "{} at {hours}: a tint of luminance {level}", state.name);
            let cool =
                ["overcast", "drizzle", "rain", "storm", "blizzard", "hail"].contains(&state.name.as_str());
            assert_eq!(tint.z > tint.x, cool, "{} at {hours}: {tint}", state.name);
            assert!(cool || tint == Vec3::ONE, "{} at {hours}: {tint}", state.name);
            // No state fades its shadows without dimming the key light they'd brighten the shade by.
            let fade = shipped.shadow_fade_over(settled, None, hours);
            let key = shipped.key_light_over(settled, None, hours);
            assert!(fade == 0.0 || key < 0.7, "{} at {hours}: {fade} of {key}", state.name);
            let open = state.name == "clear" || DAYS_AS_THEY_ARE.contains(&state.name.as_str());
            assert_eq!(fade == 0.0, open, "{} at {hours}: {fade}", state.name);
        }
        for (key, characters) in shares(hours) {
            assert!(characters >= key, "at {hours}: the characters' {characters} under the world's {key}");
            for (other_key, other) in shares(hours) {
                assert!(
                    key > other_key || characters <= other,
                    "at {hours}: {key} {characters}, {other_key} {other}"
                );
            }
        }
    }
    let clear = document.frame(WeatherBlend::settled(index(&document, "clear")));
    assert_eq!(clear.wind_share, 0.0, "clear leaves the zone's wind bit for bit");
    // Rough sense: the storm is the darkest noon, and snow brings snow.
    let noon = |name: &str| {
        let mut look = crate::tod::default_day().evaluate(12.0);
        document.apply_looks(WeatherBlend::settled(index(&document, name)), &mut look, 12.0);
        look.sky.horizon.length()
    };
    assert!(noon("storm") < noon("overcast") && noon("overcast") < noon("clear"));
    let snow = document.frame(WeatherBlend::settled(index(&document, "snow")));
    assert!(snow.accumulation.expect("keyed").snow.target > 0.5);
    let storm = document.frame(WeatherBlend::settled(index(&document, "storm")));
    assert!(storm.lightning > 0.0 && storm.precipitation[0].is_some());
}

/// The weather a frame shows hangs on the clock alone: one system resolving every few seconds and
/// another made new at each instant agree on the state everywhere, and on the whole frame wherever the
/// first has settled.
#[test]
fn the_schedule_is_a_pure_function_of_the_world_clock() {
    let document = default_weather();
    let (clear, rain, snow, mist) = (
        index(&document, "clear"),
        index(&document, "rain"),
        index(&document, "snow"),
        index(&document, "mist"),
    );
    let schedule = WeatherSchedule::new(
        11,
        vec![(0.0, vec![(clear, 2), (mist, 1)]), (9.0, vec![(rain, 1), (clear, 1), (snow, 1)])],
        10,
    )
    .expect("valid");
    let plan = WeatherPlan::new(schedule.clone(), Vec::new());
    let day = 600.0;
    let mut stepped = WeatherSystem::new(Arc::clone(&document), Some(plan.clone()));
    let mut settled_frames = 0;
    let mut changes = 0;
    let mut last = None;
    for step in 0..(day as u32 * 12 / 4) {
        let at = clock(f64::from(step) * 4.0, day);
        let frame = *stepped.resolve(at, Vec3::ZERO, None);
        let stats = stepped.stats();
        assert_eq!(stats.state, Some(schedule.state_at(at.day, at.hours)), "{at:?}");
        let mut fresh = WeatherSystem::new(Arc::clone(&document), Some(plan.clone()));
        assert_eq!(fresh.resolve(at, Vec3::ZERO, None).live, 1, "a new system arrives settled");
        assert_eq!(fresh.stats().state, stats.state);
        if stats.transition >= 1.0 {
            assert_eq!(&frame, fresh.frame(), "{at:?}");
            settled_frames += 1;
        }
        changes += usize::from(last.is_some_and(|last| last != stats.state));
        last = Some(stats.state);
    }
    assert!(changes >= 4 && settled_frames > 1000, "{changes} changes, {settled_frames} settled");
}

/// Transitions take the document's seconds of world time, whatever the hour does, and ease in and out.
#[test]
fn transitions_run_in_world_seconds() {
    let document = default_weather();
    let (clear, rain, storm) =
        (index(&document, "clear"), index(&document, "rain"), index(&document, "storm"));
    for day in [86_400.0, 60.0] {
        let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
        // The hour held at 10:00 on one day, as a tool holds it, while the world's seconds run: never a jump.
        let at = |seconds: f64| WeatherClock { day: 0, hours: 10.0, ..clock(seconds, day) };
        system.resolve(at(100.0), Vec3::ZERO, None);
        assert_eq!(system.blend(), Some(WeatherBlend::settled(clear)), "the first frame arrives settled");
        system.set_override(Some(WeatherOverride { state: rain, seconds: None })).expect("a state");
        system.resolve(at(100.0), Vec3::ZERO, None);
        assert_eq!(system.blend(), Some(WeatherBlend { from: Some(clear), to: rain, weight: 0.0 }));
        system.resolve(at(115.0), Vec3::ZERO, None);
        let half = system.blend().expect("live");
        assert!((half.weight - 0.5).abs() < 1e-6, "halfway through the document's 30 s: {half:?}");
        assert_eq!(system.frame().live, 2);
        system.resolve(at(122.5), Vec3::ZERO, None);
        let eased = system.blend().expect("live").weight;
        assert!(eased > 0.75 && eased < 0.9, "smoothstep at three quarters: {eased}");
        system.resolve(at(130.0), Vec3::ZERO, None);
        assert_eq!(system.blend(), Some(WeatherBlend { from: Some(clear), to: rain, weight: 1.0 }));
        assert_eq!(system.frame().live, 1);
        // A pair's own seconds, and an override's own.
        assert_eq!(document.seconds(clear, storm), 90.0);
        system.set_override(Some(WeatherOverride { state: clear, seconds: Some(10.0) })).expect("a state");
        system.resolve(at(200.0), Vec3::ZERO, None);
        system.resolve(at(205.0), Vec3::ZERO, None);
        assert!((system.blend().expect("live").weight - 0.5).abs() < 1e-6);
    }
}

/// Turning back mid-transition runs it the other way from where it is; a third state waits for the
/// transition to finish, quickly, on its heavier state. Never a jump, and never more than two live.
#[test]
fn a_change_of_mind_never_jumps_and_never_shows_three() {
    let document = default_weather();
    let (clear, rain, snow) = (index(&document, "clear"), index(&document, "rain"), index(&document, "snow"));
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
    let at = |seconds: f64| clock(seconds, 86_400.0);
    system.resolve(at(0.0), Vec3::ZERO, None);
    system.set_override(Some(WeatherOverride { state: rain, seconds: None })).expect("a state");
    system.resolve(at(0.0), Vec3::ZERO, None);
    system.resolve(at(9.0), Vec3::ZERO, None);
    let before = system.blend().expect("live");
    system.set_override(None).expect("none");
    system.resolve(at(9.0), Vec3::ZERO, None);
    let after = system.blend().expect("live");
    assert_eq!((after.from, after.to), (Some(rain), clear), "turned round");
    assert!((after.weight - (1.0 - before.weight)).abs() < 1e-5, "{before:?} {after:?}");
    system.resolve(at(12.0), Vec3::ZERO, None);
    assert!(system.blend().expect("live").weight > after.weight, "and on toward clear");

    // A third state: the transition finishes on its heavier state, clear, quickly and from where it is,
    // then snow comes in from clear. Every state's weight moves a little a frame, and two at most live.
    let before = weights(&system);
    system.set_override(Some(WeatherOverride { state: snow, seconds: None })).expect("a state");
    system.resolve(at(12.0), Vec3::ZERO, None);
    assert!(step(&before, &weights(&system)) < 1e-4, "no jump at the change");
    let mut last = before;
    let mut seconds = 12.0;
    while seconds < 60.0 {
        seconds += 0.1;
        let frame = system.resolve(at(seconds), Vec3::ZERO, None);
        assert!(frame.live <= 2, "{seconds}");
        let now = weights(&system);
        assert!(step(&last, &now) < 0.03, "a jump at {seconds}: {last:?} to {now:?}");
        last = now;
    }
    assert_eq!(
        system.blend(),
        Some(WeatherBlend { from: Some(clear), to: snow, weight: 1.0 }),
        "snow in the end"
    );
    // Back to rain while finishing toward clear for snow: the queued state changes, nothing jumps.
    system.set_override(Some(WeatherOverride { state: rain, seconds: None })).expect("a state");
    system.resolve(at(70.0), Vec3::ZERO, None);
    system.set_override(Some(WeatherOverride { state: clear, seconds: None })).expect("a state");
    let mut last = weights(&system);
    let mut seconds = 70.0;
    while seconds < 140.0 {
        seconds += 0.1;
        system.resolve(at(seconds), Vec3::ZERO, None);
        let now = weights(&system);
        assert!(step(&last, &now) < 0.03, "a jump at {seconds}: {last:?} to {now:?}");
        last = now;
    }
    assert_eq!(system.stats().state, Some(clear));
}

/// Each shipped state's weight in the last resolve: the world's blend under a cutscene's state.
fn weights(system: &WeatherSystem) -> [f32; 10] {
    let mut weights = [0.0; 10];
    let shot = system.shot();
    let under = 1.0 - shot.map_or(0.0, |(_, weight)| weight);
    for (state, weight) in system.blend().into_iter().flat_map(|blend| blend.live()) {
        weights[state] += weight * under;
    }
    if let Some((state, weight)) = shot {
        weights[state] += weight;
    }
    weights
}

/// The largest change of any state's weight between two frames.
fn step(last: &[f32; 10], now: &[f32; 10]) -> f32 {
    last.iter().zip(now).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

/// A cutscene naming a state comes in and goes out by its weight over a world in mid-transition, the
/// world's transition crossing its midpoint under the shot: no state's weight jumps, at the shot's start,
/// its end or the midpoint, and the frame's wind follows.
#[test]
fn a_cutscene_comes_and_goes_over_a_transition_without_a_jump() {
    let document = default_weather();
    let (clear, rain) = (index(&document, "clear"), index(&document, "rain"));
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
    let at = |seconds: f64| clock(seconds, 86_400.0);
    system.resolve(at(0.0), Vec3::ZERO, None);
    system.set_override(Some(WeatherOverride { state: rain, seconds: None })).expect("a state");
    let shot_weight =
        |seconds: f64| ((seconds - 5.0) / 4.0).clamp(0.0, 1.0).min(((25.0 - seconds) / 4.0).clamp(0.0, 1.0));
    let mut last = None;
    let mut last_wind: Option<f32> = None;
    let mut seconds = 0.0;
    let mut most_live = 0;
    while seconds < 35.0 {
        let weight = shot_weight(seconds) as f32;
        let shot = (weight > 0.0).then_some(("storm", weight));
        let frame = *system.resolve(at(seconds), Vec3::ZERO, shot);
        most_live = most_live.max(frame.live);
        let now = weights(&system);
        if let Some(last) = last {
            assert!(step(&last, &now) < 0.03, "a jump at {seconds}: {last:?} to {now:?}");
        }
        let wind = frame.wind.strength * frame.wind_share + (1.0 - frame.wind_share);
        if let Some(last_wind) = last_wind {
            assert!((wind - last_wind).abs() < 0.05, "the wind jumps at {seconds}: {last_wind} to {wind}");
        }
        (last, last_wind) = (Some(now), Some(wind));
        seconds += 0.1;
    }
    assert_eq!(most_live, 3, "clear, rain and the shot's storm while it eases in over the transition");
    assert_eq!(system.shot(), None, "the shot has gone");
    assert_eq!(system.blend(), Some(WeatherBlend { from: Some(clear), to: rain, weight: 1.0 }));
}

/// The override and the tool hold their states by name: a new document finds them again, or drops them.
#[test]
fn an_override_and_the_tool_follow_their_names_into_a_new_document() {
    let document = default_weather();
    let snow = index(&document, "snow");
    let mut system = WeatherSystem::new(Arc::clone(&document), None);
    system.set_override(Some(WeatherOverride { state: snow, seconds: Some(3.0) })).expect("a state");
    system
        .set_tool(Some(WeatherBlend { from: Some(index(&document, "rain")), to: snow, weight: 0.5 }))
        .expect("states");
    let two = r#"(type: "sapphire::world::WeatherDocument", version: 1, data: (states: [
        (name: "snow", look: (keys: [(time: 0.0, exposure: 1.0)])),
        (name: "rain", look: (keys: [(time: 0.0, exposure: 2.0)])),
    ]))"#;
    system.set_plan(Arc::new(WeatherDocument::from_ron(two).expect("valid")), None);
    assert_eq!(
        system.override_state(),
        Some(WeatherOverride { state: 0, seconds: Some(3.0) }),
        "snow, found again"
    );
    assert_eq!(system.tool(), Some(WeatherBlend { from: Some(1), to: 0, weight: 0.5 }));
    let one = r#"(type: "sapphire::world::WeatherDocument", version: 1, data: (states: [
        (name: "rain", look: (keys: [(time: 0.0, exposure: 2.0)])),
    ]))"#;
    system.set_plan(Arc::new(WeatherDocument::from_ron(one).expect("valid")), None);
    assert_eq!((system.override_state(), system.tool()), (None, None), "no snow here: both dropped");
}

/// The layers in order: the schedule, a region over it, an override over both, a cutscene's state by its
/// weight over the world's, and the tool's blend in place of everything.
#[test]
fn layers_choose_in_order() {
    let document = default_weather();
    let [clear, rain, snow, storm, mist] =
        ["clear", "rain", "snow", "storm", "mist"].map(|name| index(&document, name));
    let low = WeatherRegion {
        shape: VolumeShape::Sphere { center: Vec3::ZERO, radius: 10.0 },
        priority: 0,
        state: rain,
    };
    let high = WeatherRegion {
        shape: VolumeShape::Box { center: Vec3::ZERO, half_extents: Vec3::splat(2.0), yaw: 0.0 },
        priority: 3,
        state: mist,
    };
    let plan = WeatherPlan::new(WeatherSchedule::always(clear), vec![low, high]);
    assert_eq!(plan.regions()[0].state, mist, "highest priority first");
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(plan));
    let at = clock(0.0, 86_400.0);
    let state = |system: &mut WeatherSystem, probe: Vec3| {
        system.resolve(at, probe, None);
        system.stats().state
    };
    assert_eq!(state(&mut system, Vec3::new(50.0, 0.0, 0.0)), Some(clear), "the schedule's");
    assert_eq!(state(&mut system, Vec3::new(5.0, 0.0, 0.0)), Some(rain), "a region's over it");
    assert_eq!(system.stats().region, Some(1));
    assert_eq!(state(&mut system, Vec3::ZERO), Some(mist), "the higher region where both are");
    system.set_override(Some(WeatherOverride { state: snow, seconds: Some(0.0) })).expect("a state");
    assert_eq!(state(&mut system, Vec3::ZERO), Some(snow), "an override over regions");
    assert_eq!(
        system.blend().map(|blend| (blend.to, blend.weight)),
        Some((snow, 1.0)),
        "at once: no seconds"
    );

    system.resolve(at, Vec3::ZERO, Some(("storm", 0.25)));
    assert_eq!(
        system.blend().map(|blend| (blend.to, blend.weight)),
        Some((snow, 1.0)),
        "the world's whole, under"
    );
    assert_eq!(system.shot(), Some((storm, 0.25)), "a cutscene's over it");
    assert_eq!(system.stats().cutscene_weight, 0.25);
    system.resolve(at, Vec3::ZERO, Some(("no such state", 1.0)));
    assert_eq!(system.shot(), None, "a name the document hasn't shows nothing");

    system.set_tool(Some(WeatherBlend::settled(clear))).expect("a state");
    system.resolve(at, Vec3::ZERO, Some(("storm", 1.0)));
    assert_eq!(
        (system.blend(), system.shot()),
        (Some(WeatherBlend::settled(clear)), None),
        "the tool's over everything"
    );
    assert!(system.set_tool(Some(WeatherBlend::settled(99))).is_err());
    assert!(system.set_override(Some(WeatherOverride { state: 99, seconds: None })).is_err());
    system.set_tool(None).expect("none");
    system.resolve(at, Vec3::ZERO, None);
    assert_eq!(system.blend().map(|blend| blend.to), Some(snow));

    // No plan: no weather, until something names a state.
    let mut bare = WeatherSystem::default();
    assert_eq!(bare.resolve(at, Vec3::ZERO, None).live, 0);
    assert_eq!(bare.blend(), None);
    bare.resolve(at, Vec3::ZERO, Some(("rain", 0.5)));
    assert_eq!((bare.blend(), bare.shot()), (None, Some((rain, 0.5))), "over the day as it is");
    assert_eq!(bare.frame().live, 1);
}

/// The world's weather lies in time of day's look through [`WeatherSystem::write`].
#[test]
fn the_system_hands_time_of_day_its_states() {
    let mut world = sapphire_time::ScaledClock::new();
    let mut tod = TimeOfDay::new(crate::tod::default_day(), world.new_local_clock(), 12.0).expect("complete");
    let base = tod.resolve(Vec3::ZERO, 1.0).look;
    let document = default_weather();
    let storm = index(&document, "storm");
    let mut system = WeatherSystem::new(document, Some(WeatherPlan::always(storm)));
    system.resolve(WeatherClock::of(&tod, 0.0, 1.0), Vec3::ZERO, None);
    system.write(&mut tod);
    let stormy = tod.resolve(Vec3::ZERO, 1.0).look;
    assert!(stormy.sky.horizon.length() < base.sky.horizon.length());
    assert_eq!(stormy.sun.direction, base.sun.direction, "never moved");
    let (sun, day) = (stormy.sun.color, base.sun.color);
    assert!((luminance(sun) - luminance(day)).abs() < 1e-5, "nor dimmed past its share: {sun} of {day}");
    assert!(sun.max_element() - sun.min_element() < day.max_element() - day.min_element(), "greyer: {sun}");
    let share = default_weather().key_light_over(Some(WeatherBlend::settled(storm)), None, 12.0);
    assert!((stormy.sun.intensity - share * base.sun.intensity).abs() < 1e-6, "dimmed under the lid (M6 Y6)");
}

#[test]
fn a_cooked_plan_reads_and_a_name_its_states_lack_is_refused() {
    let plan = |region_state: &str| CookedWeatherPlan {
        states: PRESETS.to_owned(),
        seed: 3,
        schedule: vec![
            WeatherSlot { from: 0.0, states: vec![WeatherChoice { state: "clear".into(), weight: 1 }] },
            WeatherSlot {
                from: 12.0,
                states: vec![
                    WeatherChoice { state: "rain".into(), weight: 2 },
                    WeatherChoice { state: "overcast".into(), weight: 1 },
                ],
            },
        ],
        regions: vec![CookedWeatherRegion {
            id: 1,
            name: "peak".into(),
            position: [0.0, 100.0, 0.0],
            shape: ZoneShape::Ellipsoid { radii: [40.0, 20.0, 40.0], yaw: 30.0 },
            state: region_state.into(),
            priority: 1,
        }],
        overrides: vec![
            ZoneOverride { flag: "bridge_burned".into(), state: "storm".into(), seconds: Some(45.0) },
            ZoneOverride { flag: "thaw".into(), state: "rain".into(), seconds: None },
        ],
    };
    let setup = WeatherSetup::read(&plan("snow")).expect("valid");
    assert_eq!(setup.document.states().len(), 12);
    assert_eq!(setup.plan.regions()[0].state, index(&setup.document, "snow"));
    assert_eq!(setup.plan.schedule().seed(), 3);
    assert_eq!(setup.plan.state_at(0, 10.0, Vec3::ZERO).0, index(&setup.document, "clear"));
    assert_eq!(
        setup.plan.state_at(0, 10.0, Vec3::new(0.0, 100.0, 0.0)),
        (index(&setup.document, "snow"), Some(0))
    );
    let error = WeatherSetup::read(&plan("monsoon")).expect_err("no such state");
    assert_eq!(error.field, "weather_plan.regions[0].state");
    let broken = CookedWeatherPlan { states: "(".into(), ..plan("snow") };
    assert_eq!(WeatherSetup::read(&broken).expect_err("doesn't read").field, "weather_plan.states");
    // Its story beats (M6 Y6): the first whose flag is set wins, and every state one names may show.
    let storm = index(&setup.document, "storm");
    let (bridge, thaw) = (Name::new("bridge_burned"), Name::new("thaw"));
    fn flags(set: &[Name]) -> impl Fn(Name) -> i32 + '_ {
        move |flag| i32::from(set.contains(&flag))
    }
    assert_eq!(setup.plan.flagged(flags(&[])), None, "no flag set");
    let stormy = WeatherOverride { state: storm, seconds: Some(45.0) };
    assert_eq!(setup.plan.flagged(flags(&[bridge, thaw])), Some(stormy), "the first listed");
    let rain = WeatherOverride { state: index(&setup.document, "rain"), seconds: None };
    assert_eq!(setup.plan.flagged(flags(&[thaw])), Some(rain));
    assert!(setup.plan.states().any(|state| state == storm), "the beat's storm may show");
    let mut bad = plan("snow");
    bad.overrides[1].state = "monsoon".into();
    assert_eq!(WeatherSetup::read(&bad).expect_err("no such state").field, "weather_plan.overrides[1].state");
}

// Accumulation (M6 Y2).

/// The scripted day: dry until six, then each coupling in turn (rain and a storm; snow over the puddles;
/// a freezing blizzard; a mild half hour melting it; a sandstorm and the drizzle that washes it; hail),
/// clear from half past eleven. Each slot one state.
fn scripted_day(document: &WeatherDocument) -> WeatherPlan {
    let slots = SCRIPT.iter().map(|&(from, name)| (from as f32, vec![(index(document, name), 1)])).collect();
    WeatherPlan::new(WeatherSchedule::new(5, slots, document.states().len()).expect("valid"), Vec::new())
}

/// The scripted day's slots: the game hour each starts and its one state.
const SCRIPT: [(f64, &str); 10] = [
    (0.0, "clear"),
    (6.0, "rain"),
    (7.0, "storm"),
    (7.5, "snow"),
    (8.5, "blizzard"),
    (9.5, "clear"),
    (10.0, "sandstorm"),
    (10.5, "drizzle"),
    (11.0, "hail"),
    (11.5, "clear"),
];

/// The scripted day's dominant state at `seconds` of world time, derived from its slots alone (not the
/// system's blend): each slot's state takes over halfway through the change into it, which starts at
/// the slot and lasts the document's seconds for the pair.
fn scripted_state(document: &WeatherDocument, seconds: f64) -> usize {
    let mut state = index(document, SCRIPT[0].1);
    for &(hours, name) in &SCRIPT[1..] {
        let next = index(document, name);
        if seconds >= hours * 900.0 + f64::from(document.seconds(state, next)) / 2.0 {
            state = next;
        }
    }
    state
}

/// A game hour of the scripted day takes 900 s of world time.
const DAY_SECONDS: f64 = 24.0 * 900.0;
/// Frames of 50 ms.
const FRAME: f64 = 0.05;

fn shares_of(weather: Weather) -> [f64; 5] {
    [weather.wetness, weather.puddles, weather.snow, weather.sand, weather.ice].map(f64::from)
}

/// The CPU reference: the shares' differential equations written out again from the module docs, each
/// share's rate `(target - share) / τ`, integrated by fourth-order Runge-Kutta in steps of 5 ms. It shares
/// no code with the integrator: not its couplings, its drying or its closed form.
struct Reference {
    shares: [f64; 5],
}

impl Reference {
    fn rates(state: Option<&WeatherState>, shares: [f64; 5]) -> [f64; 5] {
        use sapphire_tod::weather::{ShareKey, TemperatureKey};
        let key = state.and_then(|state| state.accumulation).unwrap_or_default();
        let pair = |share: Option<ShareKey>| {
            share.map_or((0.0, 0.0), |share| (f64::from(share.target), f64::from(share.rise)))
        };
        let (mut wet, mut puddles, mut snow, sand, mut ice) =
            (pair(key.wetness), pair(key.puddles), pair(key.snow), pair(key.sand), pair(key.ice));
        let temperature = state.and_then(|state| state.temperature).unwrap_or(TemperatureKey::Mild);
        let freezing = temperature == TemperatureKey::Freezing;
        if matches!(temperature, TemperatureKey::Warm | TemperatureKey::Mild) {
            if snow.0 > wet.0 {
                wet = snow;
            }
            snow = (0.0, 0.0);
        }
        if freezing {
            for water in [wet, puddles] {
                if water.0 > ice.0 {
                    ice = water;
                }
            }
            (wet, puddles) = ((0.0, 0.0), (0.0, 0.0));
        }
        if shares[2] > 0.5 {
            puddles = (0.0, 0.0);
        }
        let sand_drying = if wet.0 > 0.0 { wet.1.min(1_800.0) } else { 1_800.0 };
        let targets = [wet, puddles, snow, sand, ice];
        let drying = [180.0, 900.0, 1_200.0, sand_drying, 900.0];
        std::array::from_fn(|share| {
            let ((target, rise), now) = (targets[share], shares[share]);
            if target > now {
                (target - now) / rise
            } else if target < now && !(freezing && (share == 2 || share == 4)) {
                (target - now) / drying[share]
            } else {
                0.0
            }
        })
    }

    fn advance(&mut self, state: Option<&WeatherState>, seconds: f64) {
        let steps = (seconds / 0.005).round().max(1.0) as u32;
        let h = seconds / f64::from(steps);
        let add = |a: [f64; 5], b: [f64; 5], scale: f64| -> [f64; 5] {
            std::array::from_fn(|i| a[i] + b[i] * scale)
        };
        for _ in 0..steps {
            let s = self.shares;
            let k1 = Self::rates(state, s);
            let k2 = Self::rates(state, add(s, k1, h / 2.0));
            let k3 = Self::rates(state, add(s, k2, h / 2.0));
            let k4 = Self::rates(state, add(s, k3, h));
            self.shares =
                std::array::from_fn(|i| s[i] + h / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]));
        }
    }
}

/// The scripted day played frame by frame from midnight to noon: the shares stay within 1e-4 of the CPU
/// reference at every frame, through every coupling; and at each check a zone arriving (`set_plan`) and a
/// load (a system made new) re-warm to the shares the played day reached, within 1e-4.
#[test]
fn the_shares_follow_the_reference_through_a_scripted_day_and_a_rewarm_lands_on_it() {
    let document = default_weather();
    let plan = scripted_day(&document);
    let mut played = WeatherSystem::new(Arc::clone(&document), Some(plan.clone()));
    let mut reference = Reference { shares: [0.0; 5] };
    let checks =
        [7.25, 8.0, 9.0, 9.75, 10.25, 10.75, 11.25, 12.0].map(|hours: f64| (hours * 900.0 / FRAME) as u64);
    let mut worst = 0.0f64;
    let (mut crossed, mut froze, mut melted, mut washed) = (false, false, false, false);
    let mut last = Weather::DRY;
    let mut before = 0;
    let (mut flips, mut last_state) = (0, None);
    for frame in 0..=(12 * 900 * 20u64) {
        let seconds = frame as f64 * FRAME;
        played.resolve(clock(seconds, DAY_SECONDS), Vec3::ZERO, None);
        if frame > 0 {
            reference.advance(document.states().get(before), FRAME);
        }
        // The state the shares follow from this frame on is the script's, and the system agrees.
        before = scripted_state(&document, seconds);
        let dominant = played.blend().and_then(|blend| blend.dominant());
        assert_eq!(dominant, Some(before), "the dominant state at {seconds} s");
        flips += usize::from(frame > 0 && Some(before) != last_state);
        last_state = Some(before);
        let shares = played.shares();
        for (got, want) in shares_of(shares).into_iter().zip(reference.shares) {
            worst = worst.max((got - want).abs());
        }
        crossed |= last.snow <= 0.5 && shares.snow > 0.5;
        froze |= shares.ice > 0.3;
        melted |= last.snow > 0.5 && shares.snow <= 0.5;
        washed |= shares.sand < last.sand && before == index(&document, "drizzle");
        last = shares;
        if checks.contains(&frame) {
            let at = clock(seconds, DAY_SECONDS);
            let mut arrived = WeatherSystem::new(Arc::clone(&document), None);
            arrived.resolve(clock(seconds - 1.0, DAY_SECONDS), Vec3::ZERO, None);
            arrived.set_plan(Arc::clone(&document), Some(plan.clone()));
            arrived.resolve(at, Vec3::ZERO, None);
            let mut loaded = WeatherSystem::new(Arc::clone(&document), Some(plan.clone()));
            loaded.resolve(at, Vec3::ZERO, None);
            for (what, warm) in [("a zone's arrival", arrived.shares()), ("a load", loaded.shares())] {
                for (got, want) in shares_of(warm).into_iter().zip(shares_of(shares)) {
                    assert!((got - want).abs() < 1e-4, "{what} at {}: {warm:?} against {shares:?}", at.hours);
                }
            }
            assert_eq!((arrived.stats().rewarms, loaded.stats().rewarms), (2, 1));
        }
    }
    assert!(worst < 1e-4, "the shares strayed {worst} from the reference");
    assert_eq!(flips, SCRIPT.len() - 1, "every slot's state took over");
    assert!(crossed && froze && melted && washed, "{crossed} {froze} {melted} {washed}: every coupling ran");
    assert_eq!(played.stats().rewarms, 1, "the played day re-warmed once, at its start");
    assert_eq!(played.stats().shares, played.shares());
}

/// Z3 (Y2's re-warm): a jump of time of day in play (photo mode's hour, a debug jump), the hour moving where the
/// world's seconds didn't take it, shows the hour's weather at once and re-warms the shares, as a load at that
/// hour does; the day running on re-warms nothing, and neither does time of day standing still.
#[test]
fn a_jump_of_the_hour_shows_its_weather_and_rewarms_the_shares() {
    let document = default_weather();
    let plan = scripted_day(&document);
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(plan.clone()));
    for frame in 0..60 {
        system.resolve(clock(f64::from(frame) * FRAME, DAY_SECONDS), Vec3::ZERO, None);
    }
    assert_eq!(system.stats().rewarms, 1, "the day running on");
    let hours = 10.0;
    let jumped = WeatherClock { seconds: 60.0 * FRAME, ..clock(hours * DAY_SECONDS / 24.0, DAY_SECONDS) };
    system.resolve(jumped, Vec3::ZERO, None);
    let mut loaded = WeatherSystem::new(Arc::clone(&document), Some(plan));
    loaded.resolve(jumped, Vec3::ZERO, None);
    assert_eq!(system.stats().rewarms, 2, "the jump re-warmed");
    assert_eq!(system.shares(), loaded.shares(), "as a load at the hour");
    assert_eq!(system.blend(), loaded.blend(), "the hour's weather at once");
    let held = WeatherClock { day_length: None, ..jumped };
    for frame in 61..120 {
        system.resolve(WeatherClock { seconds: f64::from(frame) * FRAME, ..held }, Vec3::ZERO, None);
    }
    assert_eq!(system.stats().rewarms, 2, "time of day standing still");
}

/// A preview that moves the hour and puts it back, as photo mode does (M6 Z3, a fix after its review), keeps
/// the world's weather with `hold` and puts it back with `restore`: a change in flight runs on, and the blend and
/// the shares a frame on are a system's that never jumped. Without, the way back is a jump too.
#[test]
fn a_preview_of_another_hour_puts_the_weather_back_as_it_found_it() {
    let document = default_weather();
    let (clear, rain) = (index(&document, "clear"), index(&document, "rain"));
    let start = |system: &mut WeatherSystem| {
        system.resolve(clock(0.0, DAY_SECONDS), Vec3::ZERO, None);
        system.set_override(Some(WeatherOverride { state: rain, seconds: Some(60.0) })).expect("a state");
        for frame in 0..=600 {
            system.resolve(clock(f64::from(frame) * FRAME, DAY_SECONDS), Vec3::ZERO, None);
        }
    };
    let started = || {
        let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
        start(&mut system);
        system
    };
    let (mut never, mut held, mut jumped) = (started(), started(), started());
    let at = clock(600.0 * FRAME, DAY_SECONDS);
    let blend = never.blend().expect("a blend");
    assert!(blend.weight > 0.0 && blend.weight < 1.0, "mid-transition: {blend:?}");
    // Photo mode: the world's clock stands while the hour steps to night and back.
    let night = WeatherClock { hours: 22.0, ..at };
    let kept = held.hold();
    for system in [&mut held, &mut jumped] {
        system.resolve(night, Vec3::ZERO, None);
        system.resolve(night, Vec3::ZERO, None);
    }
    held.restore(&kept);
    let on = clock(601.0 * FRAME, DAY_SECONDS);
    for system in [&mut never, &mut held, &mut jumped] {
        system.resolve(at, Vec3::ZERO, None);
        system.resolve(on, Vec3::ZERO, None);
    }
    assert_eq!((held.blend(), held.shares()), (never.blend(), never.shares()), "as if it never jumped");
    // The step to night re-warmed (the preview shows that hour's weather); the way back is no jump.
    assert_eq!(held.stats().rewarms, never.stats().rewarms + 1, "the step to night alone");
    assert_eq!(jumped.stats().rewarms, never.stats().rewarms + 2, "without, the way back snaps too");
    assert_ne!(jumped.shares(), never.shares(), "and re-warms the shares");
}

/// A plan laid while a preview holds the weather, as a trip's arrival lays one under photo mode (M6 Z3, from its review
/// of the stage and game), is kept when the preview puts the weather back: the new zone arrives in its own weather,
/// re-warmed at the hour, as a fresh system with its plan does, whether a frame drew between or none did.
#[test]
fn a_restore_after_a_new_plan_keeps_the_arrival() {
    let document = default_weather();
    let (clear, rain, snow) = (index(&document, "clear"), index(&document, "rain"), index(&document, "snow"));
    let at = clock(600.0 * FRAME, DAY_SECONDS);
    for previewed in [0, 2] {
        // Clear to rain, 30 s into 60, as photo mode opens.
        let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
        system.resolve(clock(0.0, DAY_SECONDS), Vec3::ZERO, None);
        system.set_override(Some(WeatherOverride { state: rain, seconds: Some(60.0) })).expect("a state");
        for frame in 0..=600 {
            system.resolve(clock(f64::from(frame) * FRAME, DAY_SECONDS), Vec3::ZERO, None);
        }
        let kept = system.hold();
        // The trip arrives in a snowy zone with no story beat, drawn at photo mode's night, or not yet drawn.
        system.set_plan(Arc::clone(&document), Some(WeatherPlan::always(snow)));
        system.set_override(None).expect("none");
        for _ in 0..previewed {
            system.resolve(WeatherClock { hours: 22.0, ..at }, Vec3::ZERO, None);
        }
        system.restore(&kept);
        system.resolve(at, Vec3::ZERO, None);
        let mut fresh = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(snow)));
        fresh.resolve(at, Vec3::ZERO, None);
        assert_eq!(system.blend(), fresh.blend(), "{previewed} frames: the new zone's weather");
        assert_eq!(system.shares(), fresh.shares(), "{previewed} frames: re-warmed as it arrives");
    }
}

#[test]
fn a_trip_under_a_preview_arrives_at_the_gameplay_camera_even_at_the_same_hour() {
    let document = default_weather();
    let (rain, snow) = (index(&document, "rain"), index(&document, "snow"));
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(rain)));
    let at = clock(0.0, DAY_SECONDS);
    system.resolve(at, Vec3::ZERO, None);
    let hold = system.hold();
    let region = WeatherRegion {
        shape: VolumeShape::Sphere { center: Vec3::ZERO, radius: 5.0 },
        priority: 0,
        state: snow,
    };
    let plan = WeatherPlan::new(WeatherSchedule::always(rain), vec![region]);
    system.set_plan(Arc::clone(&document), Some(plan.clone()));
    system.resolve(at, Vec3::ZERO, None);
    assert_eq!(system.stats().state, Some(snow));
    system.restore(&hold);
    let gameplay = Vec3::X * 10.0;
    system.resolve(at, gameplay, None);
    let mut fresh = WeatherSystem::new(document, Some(plan));
    fresh.resolve(at, gameplay, None);
    assert_eq!(system.blend(), fresh.blend());
    assert_eq!(system.shares(), fresh.shares());
}

/// Every rate is in world seconds: a world clock running twice as fast reaches the same shares in half
/// the frames, a paused one holds them, and time of day running faster shortens the six hours of
/// weather a re-warm reaches back through.
#[test]
fn an_accelerated_clock_accelerates_the_shares() {
    let document = default_weather();
    let (clear, rain) = (index(&document, "clear"), index(&document, "rain"));
    let run = |frames: u32, step: f64| {
        // Arriving dry from a clear day's last hours, then a story flag's rain at once (one held at the
        // arrival would warm the shares to its targets, M6 Y6).
        let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
        system.resolve(clock(0.0, DAY_SECONDS), Vec3::ZERO, None);
        assert_eq!(system.shares(), Weather::DRY, "a clear day leaves it dry");
        system.set_override(Some(WeatherOverride { state: rain, seconds: Some(0.0) })).expect("a state");
        system.resolve(clock(0.0, DAY_SECONDS), Vec3::ZERO, None);
        for frame in 1..=frames {
            system.resolve(clock(f64::from(frame) * step, DAY_SECONDS), Vec3::ZERO, None);
        }
        system.shares()
    };
    let real = run(1_200, 0.05);
    let double = run(600, 0.1);
    assert!(real.wetness > 0.7 && (real.wetness - double.wetness).abs() < 1e-6, "{real:?} {double:?}");
    assert!((real.puddles - double.puddles).abs() < 1e-6);
    // Paused: the world's seconds stand, and so do the shares.
    let mut paused = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
    paused.resolve(clock(10.0, DAY_SECONDS), Vec3::ZERO, None);
    paused.set_override(Some(WeatherOverride { state: rain, seconds: Some(0.0) })).expect("a state");
    paused.resolve(clock(20.0, DAY_SECONDS), Vec3::ZERO, None);
    let held = paused.shares();
    for _ in 0..100 {
        paused.resolve(clock(20.0, DAY_SECONDS), Vec3::ZERO, None);
    }
    assert_eq!(paused.shares(), held);
    // Two game hours of rain before arriving at noon: under a day of real time the street is soaked and
    // the puddles nearly full; under a day of four minutes, ten world seconds a game hour, the rain began
    // 20 s before and weighed most 15 s into its 30 s transition, so it has wetted for 5 s.
    let plan = WeatherPlan::new(
        WeatherSchedule::new(1, vec![(0.0, vec![(clear, 1)]), (10.0, vec![(rain, 1)])], 10).expect("valid"),
        Vec::new(),
    );
    let arrive = |day: f64| {
        let mut system = WeatherSystem::new(Arc::clone(&document), Some(plan.clone()));
        system.resolve(WeatherClock { hours: 12.0, day: 3, ..clock(0.0, day) }, Vec3::ZERO, None);
        system.shares()
    };
    let slow = arrive(86_400.0);
    assert!(slow.wetness > 0.99 && slow.puddles > 0.59, "{slow:?}");
    let fast = arrive(240.0);
    let wet = 1.0 - (-5.0f64 / 45.0).exp();
    assert!((f64::from(fast.wetness) - wet).abs() < 1e-5, "{fast:?} against {wet}");
}

/// A state held over the plan when the shares re-warm (M6 Y6) lands them at its own targets, never the plan's
/// last hours: a dry beat over a plan that rained all day arrives dry, and a freezing one arrives as its snow
/// left the ground, covered, the puddles under it gone and the ice at its target.
#[test]
fn a_held_beat_warms_the_shares_to_its_own_targets() {
    let document = default_weather();
    let (clear, rain, blizzard) =
        (index(&document, "clear"), index(&document, "rain"), index(&document, "blizzard"));
    let arrive = |plan: usize, beat: usize| {
        let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(plan)));
        system.set_override(Some(WeatherOverride { state: beat, seconds: None })).expect("a state");
        system.resolve(clock(DAY_SECONDS / 2.0, DAY_SECONDS), Vec3::ZERO, None);
        system.shares()
    };
    let unheld = {
        let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(rain)));
        system.resolve(clock(DAY_SECONDS / 2.0, DAY_SECONDS), Vec3::ZERO, None);
        system.shares()
    };
    assert!(unheld.wetness > 0.9, "the plan's own last hours of rain: {unheld:?}");
    assert_eq!(arrive(rain, clear), Weather::DRY, "the dry beat's, not the rain's last hours");
    let frozen = arrive(clear, blizzard);
    let (toward, temperature) = accumulation(&document, Some(blizzard));
    assert_eq!(frozen, Weather::DRY.settle(toward, temperature, HELD_SECONDS));
    let targets = document.states()[blizzard].accumulation.expect("keyed");
    let target = |key: Option<sapphire_tod::weather::ShareKey>| key.expect("keyed").target;
    assert_eq!((frozen.snow, frozen.ice), (target(targets.snow), target(targets.ice)), "{frozen:?}");
    assert_eq!(frozen.puddles, 0.0, "covered, so no puddle: {frozen:?}");
}

/// Time of day standing still, the weather has stood as it is: a re-warm settles the state the plan
/// shows for six hours of world time, across its 120 steps; and with no plan the world arrives dry.
#[test]
fn a_rewarm_with_time_standing_still_settles_the_state_as_it_is() {
    let document = default_weather();
    let snow = index(&document, "snow");
    let still = WeatherClock { seconds: 5.0, day: 0, hours: 9.0, day_length: None };
    let warm = rewarm(&document, &WeatherPlan::always(snow), still, Vec3::ZERO);
    let (toward, temperature) = accumulation(&document, Some(snow));
    let once = Weather::DRY.settle(toward, temperature, f64::from(REWARM_HOURS) * 3_600.0);
    for (got, want) in shares_of(warm).into_iter().zip(shares_of(once)) {
        assert!((got - want).abs() < 1e-6, "{warm:?} against {once:?}");
    }
    assert!(warm.snow > 0.79 && warm.puddles == 0.0, "settled snow over the puddles: {warm:?}");
    let mut system = WeatherSystem::default();
    system.resolve(still, Vec3::ZERO, None);
    assert_eq!((system.shares(), system.stats().rewarms), (Weather::DRY, 1));
}

/// The shares are the world's: the schedule's and an override's states move them, while a cutscene's
/// state and the tool's blend lay a look over the world and leave the street as the world made it.
#[test]
fn only_the_worlds_state_moves_the_shares() {
    let document = default_weather();
    let (clear, storm) = (index(&document, "clear"), index(&document, "storm"));
    let wet_after = |set: &dyn Fn(&mut WeatherSystem), cutscene: Option<(&str, f32)>| {
        let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
        let at = |seconds: f64| WeatherClock { hours: 10.0, ..clock(seconds, DAY_SECONDS) };
        system.resolve(at(0.0), Vec3::ZERO, None);
        set(&mut system);
        for frame in 1..=600 {
            system.resolve(at(f64::from(frame) * 0.5), Vec3::ZERO, cutscene);
        }
        system.shares().wetness
    };
    assert_eq!(wet_after(&|_| {}, None), 0.0, "a clear day stays dry");
    let flag = |system: &mut WeatherSystem| {
        system.set_override(Some(WeatherOverride { state: storm, seconds: None })).expect("a state");
    };
    assert!(wet_after(&flag, None) > 0.99, "a story flag's storm soaks the street");
    let tool = |system: &mut WeatherSystem| {
        system.set_tool(Some(WeatherBlend::settled(storm))).expect("a state");
    };
    assert_eq!(wet_after(&tool, None), 0.0, "the tool's storm is a look");
    assert_eq!(wet_after(&|_| {}, Some(("storm", 1.0))), 0.0, "and so is a cutscene's");
}

/// A clock set back (a tool's, never the world's own) holds the shares where they were and moves them
/// on from there: drying never runs backward into wetter streets, and a storm's soaking never undoes.
#[test]
fn a_clock_set_back_holds_the_shares() {
    let document = default_weather();
    let (clear, storm) = (index(&document, "clear"), index(&document, "storm"));
    let at = |seconds: f64| WeatherClock { hours: 10.0, ..clock(seconds, DAY_SECONDS) };
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
    system.resolve(at(1_000.0), Vec3::ZERO, None);
    system.set_override(Some(WeatherOverride { state: storm, seconds: None })).expect("a state");
    system.resolve(at(1_000.0), Vec3::ZERO, None);
    system.resolve(at(1_600.0), Vec3::ZERO, None);
    system.set_override(None).expect("cleared");
    // Clear again: drying from about 1,600 s, frame by frame.
    for second in 1_600..=1_800 {
        system.resolve(at(f64::from(second)), Vec3::ZERO, None);
    }
    let drying = system.shares();
    assert!(drying.wetness > 0.1 && drying.wetness < 0.9, "{drying:?}");
    // Back to 1,750 s: the shares hold, and dry on from there, 100 s on from 1,750 s as from 1,800 s.
    system.resolve(at(1_750.0), Vec3::ZERO, None);
    assert_eq!(system.shares(), drying);
    system.resolve(at(1_850.0), Vec3::ZERO, None);
    let on = drying.settle(Accumulation::default(), Temperature::Mild, 100.0);
    assert!((system.shares().wetness - on.wetness).abs() < 1e-6 && on.wetness < drying.wetness);
    // Back to 1,000 s, before the soaking began: they hold again, never running back to dry.
    let held = system.shares();
    system.resolve(at(1_000.0), Vec3::ZERO, None);
    assert_eq!(system.shares(), held);
}

/// What may go wet, so what declares the wet surfaces' pipelines: a plan with a state that wets, sleet
/// included, or a region's; never one of dry or freezing states alone; an override that wets.
#[test]
fn a_plan_may_go_wet_by_its_states() {
    let document = default_weather();
    let plan_of = |names: &[&str]| {
        let slots =
            names.iter().enumerate().map(|(slot, name)| (slot as f32, vec![(index(&document, name), 1)]));
        WeatherPlan::new(WeatherSchedule::new(0, slots.collect(), 10).expect("valid"), Vec::new())
    };
    let wets = |names: &[&str]| plan_of(names).may_be_wet(&document);
    assert!(!wets(&["clear", "overcast", "sandstorm"]), "dry states");
    assert!(!wets(&["blizzard"]), "at freezing, water is ice");
    assert!(wets(&["clear", "rain"]) && wets(&["snow"]) && wets(&["mist"]));
    let region = WeatherRegion {
        shape: VolumeShape::Sphere { center: Vec3::ZERO, radius: 5.0 },
        priority: 0,
        state: index(&document, "storm"),
    };
    let regioned = WeatherPlan::new(WeatherSchedule::always(index(&document, "clear")), vec![region]);
    assert!(regioned.may_be_wet(&document), "a region's state counts");
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(plan_of(&["clear"])));
    assert!(!system.may_be_wet());
    let rain = index(&document, "rain");
    system.set_override(Some(WeatherOverride { state: rain, seconds: None })).expect("a state");
    assert!(system.may_be_wet(), "a story flag's rain");
}

/// Lightning may strike by any state that could show (M6 W8b): the plan's, the override's, the tool's, and a
/// cutscene's from the shot's first resolve.
#[test]
fn lightning_may_strike_by_any_state_that_could_show() {
    let document = default_weather();
    let (clear, storm) = (index(&document, "clear"), index(&document, "storm"));
    let calm = || Some(WeatherPlan::always(clear));
    let at = clock(0.0, 900.0);
    let mut system = WeatherSystem::new(Arc::clone(&document), calm());
    system.resolve(at, Vec3::ZERO, None);
    assert!(!system.may_strike(), "clear skies");
    assert!(WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(storm))).may_strike());
    system.resolve(at, Vec3::ZERO, Some(("storm", 0.5)));
    assert!(system.may_strike(), "a stormy shot");
    system.resolve(at, Vec3::ZERO, None);
    assert!(!system.may_strike(), "the shot over");
    system.set_override(Some(WeatherOverride { state: storm, seconds: None })).expect("a state");
    assert!(system.may_strike(), "a story flag's storm");
    system.set_override(None).expect("none");
    system.set_tool(Some(WeatherBlend::settled(storm))).expect("a state");
    assert!(system.may_strike(), "the tool's");
}

#[test]
fn a_released_storm_stays_declared_until_the_transition_ends() {
    let document = default_weather();
    let (clear, storm) = (index(&document, "clear"), index(&document, "storm"));
    let mut system = WeatherSystem::new(document, Some(WeatherPlan::always(clear)));
    system.set_override(Some(WeatherOverride { state: storm, seconds: None })).unwrap();
    system.resolve(clock(0.0, DAY_SECONDS), Vec3::ZERO, None);
    system.set_override(None).unwrap();
    for t in [0.0, FRAME] {
        system.resolve(clock(t, DAY_SECONDS), Vec3::ZERO, None);
        assert!(system.may_strike() && system.may_precipitate() && system.may_storm());
    }
    system.resolve(clock(120.0, DAY_SECONDS), Vec3::ZERO, None);
    assert!(!system.may_strike() && !system.may_precipitate() && !system.may_storm());
}

/// The air may turn cold by any state that could show (M6 Y7), as lightning may strike: the plan's, the override's,
/// the tool's, and a cutscene's from the shot's first resolve; `Cold` and `Freezing` both, `Mild` neither. The plan's,
/// the override's and the tool's each answer alone too, as a trip asks them of what it keeps (M6 line 51).
#[test]
fn the_air_may_chill_by_any_state_that_could_show() {
    let document = default_weather();
    let (clear, snow, blizzard) =
        (index(&document, "clear"), index(&document, "snow"), index(&document, "blizzard"));
    let at = clock(0.0, 900.0);
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
    system.resolve(at, Vec3::ZERO, None);
    assert!(!system.may_chill(), "a mild clear day");
    assert!(!WeatherPlan::always(clear).may_chill(&document));
    for cold in [snow, blizzard] {
        assert!(WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(cold))).may_chill());
        assert!(WeatherPlan::always(cold).may_chill(&document));
    }
    system.resolve(at, Vec3::ZERO, Some(("blizzard", 0.5)));
    assert!(system.may_chill(), "a freezing shot");
    system.resolve(at, Vec3::ZERO, None);
    assert!(!system.may_chill(), "the shot over");
    assert!(!system.override_chills() && !system.tool_chills());
    system.set_override(Some(WeatherOverride { state: snow, seconds: None })).expect("a state");
    assert!(system.may_chill() && system.override_chills(), "a story flag's snow");
    system.set_override(None).expect("none");
    assert!(!system.override_chills());
    system.set_tool(Some(WeatherBlend::settled(blizzard))).expect("a state");
    assert!(system.may_chill() && system.tool_chills(), "the tool's");
    assert!(!system.override_chills());
}

/// The rainbow's condition reads the world's shares and the frame's rain: none while it pours, a bow
/// a minute after it stops under a low sun, none under a closed sky.
#[test]
fn a_rainbow_comes_as_the_rain_ends() {
    let document = default_weather();
    let (clear, rain) = (index(&document, "clear"), index(&document, "rain"));
    let slots = vec![(0.0, vec![(rain, 1)]), (12.0, vec![(clear, 1)])];
    let plan = WeatherPlan::new(WeatherSchedule::new(1, slots, 10).expect("valid"), Vec::new());
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(plan));
    let low_sun = Vec3::new(0.3, 0.3, -1.0);
    let at = |seconds: f64| clock(seconds, DAY_SECONDS);
    let mut seconds = 11.0 * 900.0;
    system.resolve(at(seconds), Vec3::ZERO, None);
    assert_eq!(system.rainbow(system.shares(), low_sun, 0.3).strength, 0.0, "pouring");
    while seconds < 12.0 * 900.0 + 60.0 {
        seconds += 0.5;
        system.resolve(at(seconds), Vec3::ZERO, None);
    }
    let bow = system.rainbow(system.shares(), low_sun, 0.3);
    assert!(bow.strength > 0.9, "{bow:?}");
    assert!((bow.antisolar + low_sun.normalize()).length() < 1e-6);
    assert_eq!(system.rainbow(system.shares(), low_sun, 0.95).strength, 0.0, "overcast hides the sun");
}

/// A tool's scrub arrives at each hour (M6 Y8): the blend [`WeatherPlan::played`] gives there is the one a day
/// played through to it shows, through each change in from a slot's start (a pair's own seconds among them), past
/// midnight, and in a region, which shows its own state settled.
#[test]
fn a_scrub_shows_the_blend_a_played_day_does() {
    let document = default_weather();
    let (clear, rain, storm, mist, snow) = (
        index(&document, "clear"),
        index(&document, "rain"),
        index(&document, "storm"),
        index(&document, "mist"),
        index(&document, "snow"),
    );
    let slots = vec![
        (1.0, vec![(mist, 1)]),
        (10.0, vec![(rain, 1)]),
        (11.0, vec![(storm, 1)]),
        (20.0, vec![(clear, 1)]),
    ];
    let region = WeatherRegion {
        shape: VolumeShape::Sphere { center: Vec3::X * 50.0, radius: 5.0 },
        priority: 0,
        state: snow,
    };
    let plan = WeatherPlan::new(WeatherSchedule::new(3, slots, 10).expect("valid"), vec![region]);
    // An hour of 60 s of world time: each change (30 s, the storm's 90 s) is half an hour or more of the day.
    let day = 1_440.0;
    let (compared, mid) = walk_against_played(&document, &plan, day, |_| Vec3::ZERO);
    assert!(compared > 4_000 && mid > 300, "{compared} compared, {mid} mid-change");
    let at = |hours: f64| clock(hours * 60.0, day);
    let halfway = plan.played(&document, at(10.25), Vec3::ZERO);
    assert_eq!(halfway, WeatherBlend { from: Some(mist), to: rain, weight: 0.5 }, "half the 30 s");
    let midnight = plan.played(&document, at(24.0 + 1.25), Vec3::ZERO);
    assert_eq!(
        midnight,
        WeatherBlend { from: Some(clear), to: mist, weight: 0.5 },
        "the last slot runs past midnight"
    );
    assert_eq!(
        plan.played(&document, at(10.25), Vec3::X * 50.0),
        WeatherBlend::settled(snow),
        "in the region"
    );
    let still = WeatherClock { day_length: None, ..at(10.25) };
    assert_eq!(plan.played(&document, still, Vec3::ZERO), WeatherBlend::settled(rain), "time standing still");
}

/// Steps a system through a day and a half of `plan` at 2 Hz, the camera at `probe(seconds)`, and holds its blend
/// to [`WeatherPlan::played`]'s at every frame past the first two minutes and two minutes from the probe's last move
/// (a region entered or left eases in as a change of state, which a scrub, a fresh arrival, never shows): how many
/// frames it compared, and how many of them mid-change.
fn walk_against_played(
    document: &Arc<WeatherDocument>,
    plan: &WeatherPlan,
    day: f64,
    probe: impl Fn(f64) -> Vec3,
) -> (usize, usize) {
    let mut system = WeatherSystem::new(Arc::clone(document), Some(plan.clone()));
    let (mut seconds, mut compared, mut mid) = (0.0, 0, 0);
    let (mut moved, mut was) = (0.0, probe(0.0));
    while seconds < 1.5 * day {
        let at = clock(seconds, day);
        let here = probe(seconds);
        if here != was {
            (moved, was) = (seconds, here);
        }
        system.resolve(at, here, None);
        if seconds > 2.0 * 60.0 && seconds - moved > 2.0 * 60.0 {
            let played: Vec<_> = system.blend().expect("a state").live().collect();
            let scrubbed: Vec<_> = plan.played(document, at, here).live().collect();
            let same = played.len() == scrubbed.len()
                && played.iter().zip(&scrubbed).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-4);
            assert!(same, "{at:?} at {here}: played {played:?}, scrubbed {scrubbed:?}");
            compared += 1;
            mid += usize::from(scrubbed.len() == 2);
        }
        seconds += 0.5;
    }
    (compared, mid)
}

/// A slot at midnight, whose change in reads the slot before it on the day before, and a walk that stands in a
/// region for a third of the day: the scrub shows what the stepped system does, the region's state settled while
/// the camera is in it and the schedule's again once it leaves (M6 Y8).
#[test]
fn a_scrub_shows_a_slot_at_midnight_and_a_region_as_played() {
    let document = default_weather();
    let (clear, rain, mist, snow) = (
        index(&document, "clear"),
        index(&document, "rain"),
        index(&document, "mist"),
        index(&document, "snow"),
    );
    let slots = vec![(0.0, vec![(mist, 1)]), (10.0, vec![(rain, 1)]), (20.0, vec![(clear, 1)])];
    let region = WeatherRegion {
        shape: VolumeShape::Sphere { center: Vec3::X * 50.0, radius: 5.0 },
        priority: 0,
        state: snow,
    };
    let plan = WeatherPlan::new(WeatherSchedule::new(3, slots, 10).expect("valid"), vec![region]);
    let day = 1_440.0;
    // In the region from 8:00 to 16:00 of the first day, across the change into the rain.
    let inside = |seconds: f64| (8.0 * 60.0..16.0 * 60.0).contains(&seconds);
    let (compared, mid) =
        walk_against_played(
            &document,
            &plan,
            day,
            |seconds| {
                if inside(seconds) { Vec3::X * 50.0 } else { Vec3::ZERO }
            },
        );
    assert!(compared > 3_500 && mid > 100, "{compared} compared, {mid} mid-change");
    let at = |hours: f64| clock(hours * 60.0, day);
    assert_eq!(
        plan.played(&document, at(24.25), Vec3::ZERO),
        WeatherBlend { from: Some(clear), to: mist, weight: 0.5 },
        "the slot at midnight, halfway in from the day before's last"
    );
    assert_eq!(
        plan.played(&document, at(12.0), Vec3::X * 50.0),
        WeatherBlend::settled(snow),
        "in the region"
    );
    assert_eq!(plan.played(&document, at(12.0), Vec3::ZERO), WeatherBlend::settled(rain), "outside it");
}

/// What may fall, so what declares the precipitation pipeline and cooks a zone's shelter (M6 W6; hail and
/// dust since Y5): a plan's state or a region's that lets anything fall, drizzle, blizzard, hail and dust
/// included; never a dry sky; a cutscene's from the shot's first resolve; an override's state; either side of
/// the tool's blend.
#[test]
fn a_plan_may_precipitate_by_its_states_an_override_and_the_tool() {
    let document = default_weather();
    let plan_of = |names: &[&str]| {
        let slots =
            names.iter().enumerate().map(|(slot, name)| (slot as f32, vec![(index(&document, name), 1)]));
        WeatherPlan::new(WeatherSchedule::new(0, slots.collect(), 10).expect("valid"), Vec::new())
    };
    let falls = |names: &[&str]| plan_of(names).may_precipitate(&document);
    assert!(!falls(&["clear", "overcast", "mist"]), "dry skies");
    assert!(falls(&["hail"]) && falls(&["sandstorm"]), "hail and dust fall since Y5");
    assert!(falls(&["clear", "drizzle"]) && falls(&["storm"]) && falls(&["snow"]) && falls(&["blizzard"]));
    let region = WeatherRegion {
        shape: VolumeShape::Sphere { center: Vec3::ZERO, radius: 5.0 },
        priority: 0,
        state: index(&document, "rain"),
    };
    let regioned = WeatherPlan::new(WeatherSchedule::always(index(&document, "clear")), vec![region]);
    assert!(regioned.may_precipitate(&document), "a region's state counts");

    let (clear, rain, snow) = (index(&document, "clear"), index(&document, "rain"), index(&document, "snow"));
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(plan_of(&["clear"])));
    assert!(!system.may_precipitate() && !system.override_falls() && !system.tool_falls());
    let at = clock(0.0, 900.0);
    system.resolve(at, Vec3::ZERO, Some(("rain", 0.5)));
    assert!(system.may_precipitate(), "a rainy shot");
    system.resolve(at, Vec3::ZERO, None);
    assert!(!system.may_precipitate(), "the shot over");
    system.set_override(Some(WeatherOverride { state: rain, seconds: None })).expect("a state");
    assert!(system.override_falls() && system.may_precipitate(), "a story flag's rain");
    system.set_override(None).expect("cleared");
    system.set_tool(Some(WeatherBlend { from: Some(snow), to: clear, weight: 0.5 })).expect("states");
    assert!(system.tool_falls() && system.may_precipitate(), "the blend's from side snows");
    system.set_tool(Some(WeatherBlend::settled(clear))).expect("a state");
    assert!(!system.tool_falls() && !system.may_precipitate());
}

/// What may cover, so what declares the environment's cover surfaces (M6 V5): a plan's state or a region's that
/// lays snow, sand or ice or keys frost (snow, the blizzard, hail's ice, the sandstorm, the mist's frost), never
/// a dry or rainy one; a cutscene's from the shot's first resolve; an override's state; either side of the
/// tool's blend.
#[test]
fn a_plan_may_cover_by_its_states_an_override_the_tool_and_its_shares() {
    let document = default_weather();
    let plan_of = |names: &[&str]| {
        let slots =
            names.iter().enumerate().map(|(slot, name)| (slot as f32, vec![(index(&document, name), 1)]));
        WeatherPlan::new(WeatherSchedule::new(0, slots.collect(), 10).expect("valid"), Vec::new())
    };
    let covers = |names: &[&str]| plan_of(names).may_cover(&document);
    assert!(!covers(&["clear", "overcast", "drizzle", "rain", "storm"]), "bare and wet skies");
    for state in ["snow", "blizzard", "hail", "sandstorm", "mist"] {
        assert!(covers(&["clear", state]), "{state}");
    }
    let region = WeatherRegion {
        shape: VolumeShape::Sphere { center: Vec3::ZERO, radius: 5.0 },
        priority: 0,
        state: index(&document, "snow"),
    };
    let regioned = WeatherPlan::new(WeatherSchedule::always(index(&document, "clear")), vec![region]);
    assert!(regioned.may_cover(&document), "a region's state counts");

    let (clear, snow, sandstorm) =
        (index(&document, "clear"), index(&document, "snow"), index(&document, "sandstorm"));
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(plan_of(&["clear"])));
    assert!(!system.may_cover());
    let at = clock(0.0, 900.0);
    system.resolve(at, Vec3::ZERO, Some(("snow", 0.5)));
    assert!(system.may_cover(), "a snowy shot");
    system.resolve(at, Vec3::ZERO, None);
    assert!(!system.may_cover(), "the shot over");
    system.set_override(Some(WeatherOverride { state: sandstorm, seconds: None })).expect("a state");
    assert!(system.may_cover(), "a story flag's sandstorm");
    system.set_override(None).expect("cleared");
    system.set_tool(Some(WeatherBlend { from: Some(snow), to: clear, weight: 0.5 })).expect("states");
    assert!(system.may_cover(), "the blend's from side snows");
    system.set_tool(Some(WeatherBlend::settled(clear))).expect("a state");
    assert!(!system.may_cover());
}

/// The storm deck (M6 Y4) follows the blend: stepped at 20 Hz through the shipped clear-to-storm change (90 s),
/// its cover is the storm's weight at every tick, rising without a step back, its shape the storm's throughout;
/// the storm keys one, and hail a full lid of its own (M6 Y6); and it may draw by a plan's state, an
/// override's, a cutscene's or the tool's, as the lightning may strike.
#[test]
fn the_storm_deck_follows_the_blend_through_a_transition() {
    let document = default_weather();
    let (clear, storm) = (index(&document, "clear"), index(&document, "storm"));
    let decked: Vec<&str> =
        document.states().iter().filter(|state| state.storms()).map(|state| state.name.as_str()).collect();
    assert_eq!(decked, ["storm", "hail"]);
    let shape = document.states()[storm].sky.expect("the storm keys a deck");
    let mut system = WeatherSystem::new(Arc::clone(&document), Some(WeatherPlan::always(clear)));
    assert!(!system.may_storm() && !system.override_storms() && !system.tool_storms(), "clear skies");
    let at = |tick: u32| WeatherClock { hours: 14.0, ..clock(1_000.0 + f64::from(tick) / 20.0, 86_400.0) };
    system.resolve(at(0), Vec3::ZERO, None);
    assert_eq!(system.frame().deck.cover, 0.0);
    system.set_override(Some(WeatherOverride { state: storm, seconds: None })).expect("a state");
    assert!(system.override_storms() && system.may_storm(), "a story flag's storm");
    let mut last = 0.0;
    for tick in 0..=20 * 95 {
        system.resolve(at(tick), Vec3::ZERO, None);
        let blend = system.blend().expect("live");
        let deck = system.frame().deck;
        assert_eq!(deck.cover, blend.weight * shape.cover, "tick {tick}: {deck:?} under {blend:?}");
        assert!(deck.cover >= last, "tick {tick}: the deck never thins on the way in");
        last = deck.cover;
        if deck.cover > 0.0 {
            assert!((deck.base - shape.base).abs() < 1e-3 && (deck.darkness - shape.darkness).abs() < 1e-6);
        }
    }
    assert_eq!(last, shape.cover, "settled: the whole lid");
    system.set_override(None).expect("none");
    system.resolve(at(0), Vec3::ZERO, Some(("storm", 0.5)));
    assert!(system.may_storm(), "a stormy shot");
    system.resolve(at(0), Vec3::ZERO, None);
    assert!(!system.may_storm(), "the shot over");
    system.set_tool(Some(WeatherBlend { from: Some(storm), to: clear, weight: 0.5 })).expect("states");
    assert!(system.tool_storms() && system.may_storm(), "the blend's from side storms");
    assert!(WeatherPlan::always(storm).may_storm(&document), "a plan's state");
}

/// What the state the weather heads for lets fall (M6 V9), read before any resolve and changing nothing: the
/// plan's, an override's over it, the tool's over both, and none with none of them.
#[test]
fn the_heading_precipitation_reads_the_state_ahead_before_any_frame() {
    let document = default_weather();
    let (clear, rain, snow) = (index(&document, "clear"), index(&document, "rain"), index(&document, "snow"));
    let at = clock(0.0, 900.0);
    let kind = |system: &WeatherSystem| system.heading_precipitation(at, Vec3::ZERO).map(|(kind, _)| kind);
    assert_eq!(kind(&WeatherSystem::new(Arc::clone(&document), None)), None, "no plan, no weather");
    let mut system = WeatherSystem::new(
        Arc::clone(&document),
        Some(WeatherPlan::new(WeatherSchedule::always(rain), Vec::new())),
    );
    assert_eq!(kind(&system), Some(PrecipitationKind::Rain), "the plan's rain before its first frame");
    system.set_override(Some(WeatherOverride { state: clear, seconds: None })).expect("a state");
    assert_eq!(kind(&system), None, "a story flag's clear sky");
    system.set_tool(Some(WeatherBlend { from: Some(clear), to: snow, weight: 0.5 })).expect("states");
    assert_eq!(kind(&system), Some(PrecipitationKind::Snow), "the tool's blend heads for snow");
}

/// A plan whose only decked state is a story beat's hail declares the storm deck (M6 Y6 with V12): hail keys a
/// deck of its own, and a beat's states are among those the plan may show, so a load of such a zone builds the
/// sky's storm variants and the receivers casting the deck's shadow before the beat brings it, never on first
/// use. Both what a stage declares by (`WeatherSystem::may_storm`) and what a zone's air asks
/// (`WeatherPlan::may_storm`) read it.
#[test]
fn a_plan_with_only_a_hail_beat_declares_the_deck() {
    let document = default_weather();
    let (clear, hail) = (index(&document, "clear"), index(&document, "hail"));
    assert!(storms(&document, hail), "hail keys a deck of its own");
    let calm = WeatherPlan::always(clear);
    assert!(!calm.may_storm(&document), "a clear plan draws no deck");
    let beat = FlaggedWeather {
        flag: Name::new("hail_falls"),
        then: WeatherOverride { state: hail, seconds: None },
    };
    let hailing = calm.with_overrides(vec![beat]);
    assert!(hailing.may_storm(&document), "its hail beat may bring the deck");
    let system = WeatherSystem::new(Arc::clone(&document), Some(hailing));
    assert!(system.may_storm(), "and the stage declares it");
}

/// The exit run's day (M6 Y9, exit test 15): `bench/nature/day.weather_plan.ron` and its sandstorm arm over
/// `day.weather.ron`, played frame by frame at 60 frames a second from 07:00 for a day and an hour at 600× (a day
/// 144 s of world time), its probe walking the nature zone's `day` rail at 32 m/s and holding at its end, as
/// `--zone-walk day:32 --time-of-day 7 --day-length 144` does. Its walker is a model of that walk: 2 m over the
/// ground's plane, on the rail's points as `nature.ron` writes them (x and z), so its hours run slightly ahead of
/// the sandbox's, whose walker climbs the ground's rises and whose camera stands behind it; the weather system
/// alone on the walk's clock and path, not the sandbox's frames, which the walk's captures read. The day's states are the bench's (so the presets')
/// to the last number, with only their changes a fifth as long; the shares stay within 1e-4 of the CPU reference
/// at every frame, so at every checkpoint; each of the schedule's states takes over in its turn (the next morning's
/// clear last), the snow region in its place; the storm's lightning is live while the walk is in the cave, and its
/// first strike falls by 14:30, as the stage's lightning reads it about the walker. Prints each change of the
/// dominant state, the region's entry and the first strike: the exit run's checkpoints' hours.
#[test]
#[allow(
    clippy::print_stdout,
    reason = "the turns, the region's entry and the first strike are what the exit run reads"
)]
fn the_exit_runs_day_follows_the_reference_and_takes_each_state_in_turn() {
    #[derive(serde::Deserialize)]
    struct Part {
        data: Walks,
    }
    #[derive(serde::Deserialize)]
    struct Walks {
        walks: Vec<Rail>,
    }
    #[derive(serde::Deserialize)]
    struct Rail {
        name: String,
        points: Vec<[f32; 2]>,
    }
    const DAY_SECONDS: f64 = 144.0;
    const FRAME: f64 = 1.0 / 60.0;
    const SPEED: f32 = 32.0;
    let states = include_str!("../../../../bench/nature/day.weather.ron");
    let (day, bench) = (
        WeatherDocument::from_ron(states).expect("the day's states read"),
        WeatherDocument::from_ron(include_str!("../../../../bench/nature/nature.weather.ron")).expect("read"),
    );
    assert_eq!(day.states(), bench.states(), "the day's states are the bench's");
    let (fast, slow) = (day.transitions(), bench.transitions());
    assert_eq!(fast.seconds * 5.0, slow.seconds);
    assert_eq!(fast.pairs.len(), slow.pairs.len());
    for (fast, slow) in fast.pairs.iter().zip(&slow.pairs) {
        assert_eq!((&fast.from, &fast.to, fast.seconds * 5.0), (&slow.from, &slow.to, slow.seconds));
    }
    let part: Part = sapphire_serialize::ron::from_str(include_str!("../../../../bench/nature/nature.ron"))
        .expect("the zone reads");
    let rail = part.data.walks.into_iter().find(|rail| rail.name == "day").expect("the day's rail").points;
    // Where the walker is after `seconds`, on the ground's plane: along the rail at the walk's speed, then its end.
    let walker = |seconds: f64| {
        let mut left = seconds as f32 * SPEED;
        for leg in rail.windows(2) {
            let length = ((leg[1][0] - leg[0][0]).powi(2) + (leg[1][1] - leg[0][1]).powi(2)).sqrt();
            if left <= length {
                let t = left / length;
                let [x, z] =
                    [leg[0][0] + (leg[1][0] - leg[0][0]) * t, leg[0][1] + (leg[1][1] - leg[0][1]) * t];
                return Vec3::new(x, 2.0, z);
            }
            left -= length;
        }
        let end = rail[rail.len() - 1];
        Vec3::new(end[0], 2.0, end[1])
    };
    for (plan, arm) in [
        (include_str!("../../../../bench/nature/day.weather_plan.ron"), "blizzard"),
        (include_str!("../../../../bench/nature/day_sandstorm.weather_plan.ron"), "sandstorm"),
    ] {
        let setup = WeatherSetup::read_alone(plan, |name| {
            assert_eq!(name, "day.weather.ron");
            Ok(states.to_owned())
        })
        .expect("the day's plan reads");
        let document = Arc::clone(&setup.document);
        let mut played = WeatherSystem::new(Arc::clone(&document), Some(setup.plan.clone()));
        let mut lightning = lightning::Lightning::default();
        // The world's clock from 0, as the packet's, at 07:00 of day 0, 42 s into the day.
        let start = 7.0 / 24.0 * DAY_SECONDS;
        let frames = ((DAY_SECONDS + DAY_SECONDS / 24.0) / FRAME) as u64;
        let mut reference = None::<Reference>;
        let (mut worst, mut before) = (0.0f64, None);
        let mut turns: Vec<(String, f32)> = Vec::new();
        let (mut region_at, mut struck_in_cave, mut first_strike) = (None, false, None);
        println!("the day with a {arm}:");
        for frame in 0..=frames {
            let seconds = frame as f64 * FRAME;
            let day = clock(start + seconds, DAY_SECONDS);
            played.resolve(WeatherClock { seconds, ..day }, walker(seconds), None);
            // Its strikes, as the stage's lightning reads them, about the walker looking along the rail.
            let view = lightning::LightningView {
                seconds,
                per_minute: played.frame().lightning,
                seed: u64::from(setup.plan.schedule().seed()),
                camera: walker(seconds),
                looking: walker(seconds + 1.0) - walker(seconds),
            };
            lightning.update(view, None);
            if first_strike.is_none() && lightning.stats().strikes > 0 {
                println!("{:6.2} h (tick {frame}): the first strike", 7.0 + seconds / 6.0);
                first_strike = Some(frame);
            }
            let reference = reference.get_or_insert_with(|| Reference { shares: shares_of(played.shares()) });
            if frame > 0 {
                reference.advance(before.and_then(|state| document.states().get(state)), FRAME);
            }
            for (got, want) in shares_of(played.shares()).into_iter().zip(reference.shares) {
                worst = worst.max((got - want).abs());
            }
            before = played.blend().and_then(|blend| blend.dominant());
            let name = before.map_or("none", |state| document.states()[state].name.as_str());
            let hours = 7.0 + (seconds / 6.0) as f32;
            if turns.last().is_none_or(|(last, _)| last != name) {
                println!("{hours:6.2} h (tick {frame}): {name}, shares {:?}", played.shares());
                turns.push((name.to_owned(), hours));
            }
            if region_at.is_none() && played.stats().region.is_some() {
                println!("{hours:6.2} h (tick {frame}): the snow region entered");
                region_at = Some(hours);
            }
            // In the cave's dark, which the rail enters at about 13:20 and leaves by 13:35.
            if (13.35..13.55).contains(&hours) {
                struck_in_cave |= played.frame().lightning > 0.0;
            }
        }
        let names: Vec<&str> = turns.iter().map(|(name, _)| name.as_str()).collect();
        let want = ["clear", "rain", "storm", "snow", arm, "clear", "snow", "aurora", "clear"];
        assert_eq!(names, want, "{turns:?}");
        let entered = region_at.expect("the walk enters the snow region");
        assert!((19.0..20.0).contains(&entered), "the snow region at {entered}");
        assert!(turns[6].1 > entered, "the region's snow takes over once it's entered");
        assert!(turns[7].1 < 23.0, "the aurora before the night key");
        assert!(struck_in_cave, "the storm may strike while the walk is in the cave");
        let first = first_strike.expect("the storm strikes") as f64 * FRAME / 6.0 + 7.0;
        assert!(
            (10.0..14.5).contains(&first),
            "the first strike at {first}, in the storm or as it turns to snow"
        );
        assert!(worst < 1e-4, "the shares strayed {worst} from the reference");
    }
}

/// Starting the weather over in place (after M6 Z3's review, a game's run started over) resolves as laying the same
/// document and plan again does: the plan's state at once and its shares re-warmed, an override held taken at once,
/// beat to plan and plan to beat alike.
#[test]
fn starting_over_resolves_as_the_same_plan_laid_again() {
    let document = default_weather();
    let (snow, blizzard) = (index(&document, "snow"), index(&document, "blizzard"));
    let plan = WeatherPlan::always(snow);
    let storm = WeatherOverride { state: blizzard, seconds: Some(4.0) };
    for (before, after) in [(Some(storm), None), (None, Some(storm))] {
        let played = |start_over: bool| {
            let mut system = WeatherSystem::new(Arc::clone(&document), Some(plan.clone()));
            system.set_override(before).expect("a state");
            for frame in 0..200 {
                system.resolve(clock(600.0 + f64::from(frame) * FRAME, DAY_SECONDS), Vec3::ZERO, None);
            }
            if start_over {
                system.start_over();
            } else {
                system.set_plan(Arc::clone(&document), Some(plan.clone()));
            }
            system.set_override(after).expect("a state");
            system.resolve(clock(611.0, DAY_SECONDS), Vec3::ZERO, None);
            let stats = system.stats();
            (system.blend(), stats.state, stats.transition, stats.rewarms, system.shares())
        };
        let again = played(false);
        assert_eq!(played(true), again, "{before:?} then {after:?}");
        assert_eq!(again.2, 1.0, "at once");
    }
}

/// Forgetting the lightning (after M6 Z3's review, a game's run started over) drops a thunder on its way: a strike
/// 1,600 m off, heard seconds after it falls, never sounds once forgotten, though the clock runs on past it.
#[test]
fn forgotten_lightning_sounds_no_thunder_on_its_way() {
    let view = |seconds: f64| lightning::LightningView {
        seconds,
        per_minute: 0.0,
        seed: 0,
        camera: Vec3::ZERO,
        looking: Vec3::Z,
    };
    let heard = |forget: bool| {
        let mut lightning = lightning::Lightning::default();
        lightning.strike(lightning::Strike { at: 0.5, bearing: 0.0, distance: 1_600.0 });
        let mut heard = 0;
        for frame in 0..=200 {
            let seconds = f64::from(frame) * FRAME;
            lightning.update(view(seconds), None);
            if frame == 20 {
                assert_eq!(lightning.stats().strikes, 1, "it fell");
                if forget {
                    lightning.forget();
                }
            }
            heard += lightning.thunders().count();
        }
        heard
    };
    assert_eq!(heard(false), 1, "its thunder, seconds after");
    assert_eq!(heard(true), 0, "forgotten");
}

#[test]
fn regional_bounds_follow_the_contribution_to_the_lightning_rate() {
    let document = default_weather();
    let [clear, storm] = ["clear", "storm"].map(|name| index(&document, name));
    let system = |base, state| {
        let region = WeatherRegion {
            shape: VolumeShape::Sphere { center: Vec3::ZERO, radius: 1.0 },
            priority: 0,
            state,
        };
        let plan = WeatherPlan::new(WeatherSchedule::always(base), vec![region]);
        WeatherSystem::new(Arc::clone(&document), Some(plan))
    };
    let at = |seconds| clock(seconds, 86_400.0);
    let outside = Vec3::splat(10.0);
    let mut schedule = system(storm, clear);
    let rate = schedule.resolve(at(0.0), outside, None).lightning;
    assert!(rate > 0.0);
    assert_eq!(schedule.resolve(at(1.0), Vec3::ZERO, None).lightning, rate);
    assert!(schedule.stats().region.is_some());
    assert!(schedule.lightning_region(0.5).is_none(), "still the schedule's strike");
    let mut regional = system(clear, storm);
    regional.resolve(at(0.0), Vec3::ZERO, None);
    regional.resolve(at(1.0), outside, None);
    assert!(regional.lightning_region(0.5).is_some(), "still the region's strike");
    let halfway = 1.0 + 0.5 * f64::from(document.seconds(storm, clear));
    regional.resolve(at(halfway), outside, Some(("storm", 0.5)));
    // One half regional under a half-weight shot. Of three quarters total
    // one quarter comes from the region, i.e. one strike in three.
    assert!(regional.lightning_region(0.33).is_some());
    assert!(regional.lightning_region(0.34).is_none());
    regional.resolve(at(halfway), Vec3::ZERO, None);
    assert!(regional.lightning_region(0.99).is_some(), "also after reversal");
}
