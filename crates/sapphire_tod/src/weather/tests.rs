use super::*;
use crate::{CloudsKey, TodKey};

fn document(text: &str) -> Result<WeatherDocument, DocumentError> {
    WeatherDocument::from_ron(&format!(
        r#"(type: "sapphire::world::WeatherDocument", version: 1, data: ({text}))"#
    ))
}

fn clouds(coverage: f32) -> CloudsKey {
    CloudsKey { lit: [1.0, 1.0, 1.0], shade: [0.5, 0.5, 0.5], rim: [1.0, 1.0, 1.0], coverage, cirrus: 0.0 }
}

/// A partial day of one key at noon setting the clouds, and the exposure if given.
fn day(coverage: f32, exposure: Option<f32>) -> TodTimeline {
    TodTimeline::new(vec![TodKey {
        time: 12.0,
        clouds: Some(clouds(coverage)),
        exposure,
        ..TodKey::default()
    }])
    .expect("a valid partial day")
}

fn state(name: &str) -> WeatherState {
    WeatherState { name: name.to_owned(), ..WeatherState::default() }
}

fn light(time: f32, scale: f32, tint: Rgb) -> CharacterLightKey {
    CharacterLightKey { time, scale, tint }
}

/// Four states and a day of four slots, the table below pins.
fn schedule() -> WeatherSchedule {
    let slots = vec![
        (0.0, vec![(0, 1), (1, 1), (2, 2)]),
        (6.0, vec![(0, 3), (3, 1)]),
        (12.0, vec![(1, 1), (2, 1), (3, 1)]),
        (18.0, vec![(0, 1), (2, 1)]),
    ];
    WeatherSchedule::new(7, slots, 4).expect("a valid schedule")
}

/// The schedule's states at a fixed seed are these, on every machine: the hash is integer maths alone,
/// so a change here is a change to every zone's weather.
#[test]
fn the_schedules_states_at_a_fixed_seed_are_pinned() {
    let schedule = schedule();
    let week: Vec<[usize; 4]> =
        (0..7).map(|day| std::array::from_fn(|slot| schedule.pick(day, slot))).collect();
    let pinned =
        [[2, 0, 2, 2], [2, 3, 3, 0], [1, 0, 3, 0], [2, 3, 2, 0], [2, 0, 1, 2], [1, 0, 1, 0], [2, 3, 1, 0]];
    assert_eq!(week, pinned);
    assert_eq!(schedule.pick(-3, 2), schedule.pick(-3, 2), "days before the first are days too");
    let other = WeatherSchedule::new(
        8,
        schedule.slots.iter().map(|slot| (slot.from as f32 / 100.0, slot.choices.clone())).collect(),
        4,
    )
    .expect("valid");
    let differs = (0..64).any(|day| (0..4).any(|slot| other.pick(day, slot) != schedule.pick(day, slot)));
    assert!(differs, "another seed is another sequence");
}

/// Over many days each choice comes up about as often as its weight says.
#[test]
fn choices_come_up_by_their_weights() {
    let schedule = schedule();
    let mut counts = [0u32; 4];
    for day in 0..12_000 {
        counts[schedule.pick(day, 0)] += 1;
    }
    let shares = counts.map(|count| f64::from(count) / 12_000.0);
    assert!((shares[0] - 0.25).abs() < 0.02 && (shares[1] - 0.25).abs() < 0.02, "{shares:?}");
    assert!((shares[2] - 0.5).abs() < 0.02 && counts[3] == 0, "{shares:?}");
}

/// The schedule is a pure function of the day and the hour: the same answer however it's asked, in any
/// order, and an hour before the first slot belongs to the night before.
#[test]
fn the_schedule_is_a_pure_function_of_the_clock() {
    let schedule = schedule();
    let times: Vec<(i64, f32)> = (0..400).map(|step| (step / 48, (step % 48) as f32 * 0.5)).collect();
    let forward: Vec<usize> = times.iter().map(|&(day, hours)| schedule.state_at(day, hours)).collect();
    let backward: Vec<usize> =
        times.iter().rev().map(|&(day, hours)| schedule.state_at(day, hours)).collect();
    assert_eq!(forward, backward.into_iter().rev().collect::<Vec<_>>());
    assert_eq!(schedule.slot_at(3, 5.99), (3, 0));
    assert_eq!(schedule.slot_at(3, 6.0), (3, 1));
    assert_eq!(schedule.slot_at(3, 23.5), (3, 3));
    let late = WeatherSchedule::new(1, vec![(6.0, vec![(0, 1)]), (20.0, vec![(1, 1)])], 2).expect("valid");
    assert_eq!(late.slot_at(3, 2.0), (2, 1), "before the first slot is the night before's last");
    assert_eq!(late.state_at(3, 2.0), 1);
    assert_eq!(WeatherSchedule::always(2).state_at(-40, 13.0), 2);
}

/// Where the state may next change (M6 Y2): the next slot's start, across midnight and from the night
/// before's last slot; and every state the slots may pick.
#[test]
fn the_next_slot_is_where_the_state_may_change() {
    let schedule = schedule();
    assert_eq!(schedule.next_slot(3, 0.0), (3, 6.0));
    assert_eq!(schedule.next_slot(3, 6.0), (3, 12.0), "a slot's own start is in it");
    assert_eq!(schedule.next_slot(3, 23.5), (4, 0.0), "the last slot ends at the next day's first");
    let late = WeatherSchedule::new(1, vec![(6.25, vec![(0, 1)]), (20.0, vec![(1, 1)])], 2).expect("valid");
    assert_eq!(late.next_slot(3, 2.0), (3, 6.25), "the night before's slot ends this morning");
    assert_eq!(late.next_slot(3, 21.0), (4, 6.25));
    assert_eq!(WeatherSchedule::always(1).next_slot(-2, 13.0), (-1, 0.0));
    // The state holds from a slot's start to the next.
    for day in 0..20 {
        let (next_day, next) = schedule.next_slot(day, 7.0);
        assert_eq!(schedule.state_at(day, 6.0), schedule.state_at(day, 11.99));
        assert_eq!((next_day, next), (day, 12.0));
    }
    let mut choices: Vec<usize> = schedule.choices().collect();
    choices.sort_unstable();
    choices.dedup();
    assert_eq!(choices, [0, 1, 2, 3]);
    assert_eq!(late.choices().collect::<Vec<_>>(), [0, 1]);
}

/// A schedule's slots as [`WeatherSchedule::new`] takes them.
type Slots = Vec<(f32, Vec<(usize, u32)>)>;

#[test]
fn slots_stop_at_the_ends_of_the_day_counter() {
    let schedule = WeatherSchedule::new(1, vec![(12.0, vec![(0, 1)])], 1).expect("valid");
    assert_eq!(schedule.slot_at(i64::MIN, 11.0), (i64::MIN, 0));
    assert_eq!(schedule.slot_start(i64::MIN, 11.0), (i64::MIN, 0.0));
    assert_eq!(schedule.next_slot(i64::MIN, 11.0), (i64::MIN, 12.0));
    assert_eq!(schedule.slot_start(i64::MIN + 1, 11.0), (i64::MIN, 12.0));
    assert_eq!(schedule.next_slot(i64::MAX - 1, 13.0), (i64::MAX, 12.0));
    assert_eq!(schedule.next_slot(i64::MAX, 13.0), (i64::MAX, DAY_HOURS));
}

#[test]
fn a_bad_schedule_is_refused_by_its_field() {
    let cases: [(Slots, &str); 6] = [
        (vec![], "schedule"),
        (vec![(24.0, vec![(0, 1)])], "schedule[0].from"),
        (vec![(f32::NAN, vec![(0, 1)])], "schedule[0].from"),
        (vec![(6.0, vec![(0, 1)]), (6.0, vec![(1, 1)])], "schedule[1].from"),
        (vec![(0.0, vec![(5, 1)])], "schedule[0].states[0]"),
        (vec![(0.0, vec![(0, 0)])], "schedule[0].states[0]"),
    ];
    for (slots, field) in cases {
        assert_eq!(WeatherSchedule::new(0, slots, 2).expect_err(field).field, field);
    }
}

#[test]
fn a_document_reads_writes_and_takes_its_defaults() {
    let document = document(
        r#"states: [
            (name: "clear"),
            (name: "rain", precipitation: Some((kind: Rain, density: 0.7)), wind: Some((strength: 2.0)),
             accumulation: Some((wetness: (target: 1.0, rise: 30.0))), temperature: Some(Mild)),
        ], transitions: (pairs: [(from: "rain", to: "clear", seconds: 90.0)])"#,
    )
    .expect("a good document");
    assert_eq!(document.states().len(), 2);
    assert_eq!(document.state("rain"), Some(1));
    assert_eq!(document.state("snow"), None);
    let rain = &document.states()[1];
    let falling = rain.precipitation.expect("set");
    assert_eq!((falling.size, falling.speed), (1.0, 1.0), "sizes and speeds default to the kind's");
    assert_eq!(rain.wind.expect("set").gustiness, 0.0);
    assert_eq!(document.seconds(0, 1), 90.0, "a pair holds either way");
    assert_eq!(document.seconds(1, 0), 90.0);
    assert_eq!(document.seconds(0, 0), 30.0, "half a minute by default");
    let text = document.to_ron().expect("writes");
    assert_eq!(WeatherDocument::from_ron(&text).expect("reads back"), document);
}

#[test]
fn a_transition_can_only_be_set_once_in_either_direction() {
    for (from, to) in [("rain", "clear"), ("clear", "rain")] {
        let transitions = Transitions {
            pairs: vec![
                TransitionPair { from: "clear".into(), to: "rain".into(), seconds: 3.0 },
                TransitionPair { from: from.into(), to: to.into(), seconds: 9.0 },
            ],
            ..Transitions::default()
        };
        let result = WeatherDocument::new(vec![state("clear"), state("rain")], transitions);
        assert_eq!(result.expect_err("duplicate pair").field, "transitions.pairs[1]");
    }
}

#[test]
fn a_bad_document_is_refused_by_its_field() {
    let cases = [
        (r#"states: []"#, "states"),
        (r#"states: [(name: "")]"#, "states[0].name"),
        (r#"states: [(name: "rain"), (name: "rain")]"#, "states[1].name"),
        (
            r#"states: [(name: "rain", precipitation: Some((kind: Rain, density: 1.5)))]"#,
            "states[0].precipitation.density",
        ),
        (
            r#"states: [(name: "rain", precipitation: Some((kind: Hail, density: 0.5, size: 0.0)))]"#,
            "states[0].precipitation.size",
        ),
        (r#"states: [(name: "gale", wind: Some((strength: 9.0)))]"#, "states[0].wind.strength"),
        (
            r#"states: [(name: "gale", wind: Some((strength: 2.0, turbulence: -0.1)))]"#,
            "states[0].wind.turbulence",
        ),
        (
            r#"states: [(name: "storm", lightning: Some((per_minute: 61.0)))]"#,
            "states[0].lightning.per_minute",
        ),
        (
            r#"states: [(name: "snow", accumulation: Some((snow: (target: 1.0, rise: 0.0))))]"#,
            "states[0].accumulation.snow.rise",
        ),
        (r#"states: [(name: "storm", sea: Some(2.0))]"#, "states[0].sea"),
        (r#"states: [(name: "storm", audio: Some((thunder: 1.1)))]"#, "states[0].audio.thunder"),
        (
            r#"states: [(name: "mist", environment: Some((fog_density: 17.0)))]"#,
            "states[0].environment.fog_density",
        ),
        (r#"states: [(name: "rain")], transitions: (seconds: 601.0)"#, "transitions.seconds"),
        (
            r#"states: [(name: "rain")], transitions: (pairs: [(from: "rain", to: "snow", seconds: 1.0)])"#,
            "transitions.pairs[0].to",
        ),
        (
            r#"states: [(name: "rain", look: Some((keys: [(time: 12.0, weather: Some((wetness: 1.0)))])))]"#,
            "states[0].look",
        ),
        (
            r#"states: [(name: "storm", sky: Some((cover: 1.2, base: 700.0, darkness: 0.5)))]"#,
            "states[0].sky.cover",
        ),
        (
            r#"states: [(name: "storm", sky: Some((cover: 1.0, base: 50.0, darkness: 0.5)))]"#,
            "states[0].sky.base",
        ),
        (
            r#"states: [(name: "storm", sky: Some((cover: 1.0, base: 700.0, darkness: -0.1)))]"#,
            "states[0].sky.darkness",
        ),
        (
            r#"states: [(name: "storm", sky: Some((cover: 1.0, base: 700.0, darkness: 0.5, drift: 9.0)))]"#,
            "states[0].sky.drift",
        ),
        (r#"states: [(name: "rain", key_light: [(time: 24.0, scale: 0.5)])]"#, "states[0].key_light[0].time"),
        (
            r#"states: [(name: "rain", key_light: [(time: 12.0, scale: 0.5), (time: 6.0, scale: 0.5)])]"#,
            "states[0].key_light[1].time",
        ),
        (
            r#"states: [(name: "rain", key_light: [(time: 12.0, scale: 1.5)])]"#,
            "states[0].key_light[0].scale",
        ),
        (
            r#"states: [(name: "rain", character_light: [(time: 12.0, scale: 0.5), (time: 12.0, scale: 0.6)])]"#,
            "states[0].character_light[1].time",
        ),
        (
            r#"states: [(name: "rain", character_light: [(time: 12.0, scale: -0.1)])]"#,
            "states[0].character_light[0].scale",
        ),
    ];
    for (text, field) in cases {
        let message = document(text).expect_err(field).to_string();
        assert!(message.contains(&format!("`{field}`")), "`{message}` must name `{field}`");
    }
    let message = document(r#"states: [(name: "rain", hail: 1.0)]"#).expect_err("unknown").to_string();
    assert!(message.contains("hail"), "{message}");
}

/// At most two states, and each group blends as `WeatherFrame` says.
#[test]
fn a_blend_resolves_each_group_as_its_kind_does() {
    let mut clear = state("clear");
    clear.temperature = Some(TemperatureKey::Mild);
    let mut storm = state("storm");
    storm.precipitation =
        Some(PrecipitationKey { kind: PrecipitationKindKey::Rain, density: 1.0, size: 1.0, speed: 2.0 });
    storm.wind = Some(WeatherWindKey { strength: 3.0, gustiness: 0.8, turbulence: 0.6 });
    storm.lightning = Some(LightningKey { per_minute: 4.0 });
    storm.accumulation = Some(AccumulationKey {
        wetness: Some(ShareKey { target: 1.0, rise: 20.0 }),
        ..AccumulationKey::default()
    });
    storm.temperature = Some(TemperatureKey::Cold);
    storm.sea = Some(1.0);
    storm.environment =
        Some(WeatherEnvironmentKey { rings: 1.0, fog_density: 3.0, ..WeatherEnvironmentKey::default() });
    let mut drizzle = state("drizzle");
    drizzle.precipitation =
        Some(PrecipitationKey { kind: PrecipitationKindKey::Rain, density: 0.3, size: 0.5, speed: 1.0 });
    let mut snow = state("snow");
    snow.precipitation =
        Some(PrecipitationKey { kind: PrecipitationKindKey::Snow, density: 0.8, size: 1.0, speed: 1.0 });
    let document =
        WeatherDocument::new(vec![clear, storm, drizzle, snow], Transitions::default()).expect("valid");

    assert_eq!(WeatherDocument::frame(&document, WeatherBlend::settled(0)).live, 1);
    let quarter = document.frame(WeatherBlend { from: Some(0), to: 1, weight: 0.25 });
    assert_eq!((quarter.live, quarter.transition), (2, 0.25));
    assert_eq!(quarter.wind_share, 0.25, "only the storm sets a wind");
    assert_eq!(
        quarter.wind,
        WeatherWind { strength: 3.0, gustiness: 0.8, turbulence: 0.6 },
        "its own, by its share"
    );
    assert_eq!(quarter.lightning, 1.0);
    assert_eq!(quarter.sea, 0.25);
    assert_eq!(quarter.environment.rings, 0.25);
    assert_eq!(quarter.environment.fog_density, 1.5, "from the neutral 1 a quarter of the way to 3");
    let rain = quarter.precipitation[0].expect("the storm's rain");
    assert_eq!((rain.kind, rain.density), (PrecipitationKind::Rain, 0.25));
    assert_eq!(quarter.precipitation[1], None);
    assert_eq!(quarter.accumulation, None, "the clear sky dominates, and accumulates nothing");
    assert_eq!(quarter.temperature, Some(Temperature::Mild));
    let half = document.frame(WeatherBlend { from: Some(0), to: 1, weight: 0.5 });
    assert_eq!(half.temperature, Some(Temperature::Cold), "the incoming state from an even split");
    assert_eq!(half.accumulation.map(|a| a.wetness.target), Some(1.0));

    let same_kind = document.frame(WeatherBlend { from: Some(2), to: 1, weight: 0.5 });
    let rain = same_kind.precipitation[0].expect("one layer");
    assert_eq!(same_kind.precipitation[1], None, "the same kind blends into one layer");
    assert!((rain.density - 0.65).abs() < 1e-6);
    assert!((rain.size - (0.5 + 0.5 * (1.0 / 1.3))).abs() < 1e-6, "by the two's densities: {}", rain.size);
    let two_kinds = document.frame(WeatherBlend { from: Some(1), to: 3, weight: 0.75 });
    let [Some(outgoing), Some(incoming), None] = two_kinds.precipitation else {
        panic!("two layers: {:?}", two_kinds.precipitation);
    };
    assert_eq!((outgoing.kind, outgoing.density), (PrecipitationKind::Rain, 0.25));
    assert_eq!((incoming.kind, incoming.density), (PrecipitationKind::Snow, 0.6));

    assert_eq!(
        document.frame(WeatherBlend { from: Some(1), to: 1, weight: 0.3 }),
        document.frame(WeatherBlend::settled(1))
    );
    assert_eq!(
        document.frame(WeatherBlend { from: Some(1), to: 0, weight: f32::NAN }),
        document.frame(WeatherBlend::settled(1))
    );

    // Over no state at all, as a cutscene's state blends in over a zone with no plan: the rest is the day's.
    let coming = document.frame(WeatherBlend { from: None, to: 1, weight: 0.25 });
    assert_eq!((coming.live, coming.transition, coming.wind_share), (1, 0.25, 0.25));
    assert_eq!(coming.environment.fog_density, 1.5, "a quarter of the way from the day's 1 to 3");
    assert_eq!(coming.precipitation[0].map(|rain| rain.density), Some(0.25));
    assert_eq!((coming.accumulation, coming.temperature), (None, None), "the day still outweighs it");
    assert_eq!(document.frame(WeatherBlend { from: None, to: 1, weight: 0.0 }), WeatherFrame::default());
}

/// A group both states key reads exactly between them, the look beneath never showing through; a group
/// one keys fades over what's beneath; a settled state's look is its own, bit for bit.
#[test]
fn looks_blend_between_states_never_through_to_the_day() {
    let mut overcast = state("overcast");
    overcast.look = Some(day(0.8, Some(-0.5)));
    let mut storm = state("storm");
    storm.look = Some(day(1.0, None));
    let document = WeatherDocument::new(vec![overcast, storm], Transitions::default()).expect("valid");
    let base = || {
        let mut look = TodLook::default();
        look.clouds.coverage = 0.0;
        look.exposure = 1.0;
        look
    };
    let mut settled = base();
    document.apply_looks(WeatherBlend::settled(1), &mut settled, 12.0);
    assert_eq!(settled.clouds.coverage, 1.0);
    assert_eq!(settled.exposure, 1.0, "the storm keys no exposure, so the day's stands");
    let mut look = base();
    document.apply_looks(WeatherBlend { from: Some(0), to: 1, weight: 0.25 }, &mut look, 12.0);
    assert!((look.clouds.coverage - 0.85).abs() < 1e-6, "between the two states: {}", look.clouds.coverage);
    assert!(
        (look.exposure - (1.0 - 1.5 * 0.75)).abs() < 1e-6,
        "overcast's exposure by its weight over the day's"
    );
    let mut out = base();
    document.apply_looks(WeatherBlend { from: Some(1), to: 0, weight: 1.0 }, &mut out, 12.0);
    let mut alone = base();
    document.apply_looks(WeatherBlend::settled(0), &mut alone, 12.0);
    assert_eq!(out, alone);
}

/// Rain and snow above nothing fall (M6 W6), and hail and dust (Y5); a density of 0 is none.
#[test]
fn a_state_lets_fall_any_kind_above_nothing() {
    let document = document(
        r#"states: [
            (name: "clear"),
            (name: "rain", precipitation: Some((kind: Rain, density: 0.7))),
            (name: "snow", precipitation: Some((kind: Snow, density: 0.2))),
            (name: "still", precipitation: Some((kind: Rain, density: 0.0))),
            (name: "hail", precipitation: Some((kind: Hail, density: 0.5))),
            (name: "dust", precipitation: Some((kind: Dust, density: 0.5))),
        ]"#,
    )
    .expect("a good document");
    let falls: Vec<bool> = document.states().iter().map(WeatherState::lets_fall).collect();
    assert_eq!(falls, [false, true, true, false, true, true]);
}

/// M6 Y4: the storm deck's cover grows by the incoming storm's weight from a sky without one, its shape staying
/// the storm's; between two decks every value blends; a version 1 document reads as it was, with no deck.
#[test]
fn the_storm_deck_grows_in_by_the_blend() {
    let document = document(
        r#"states: [
            (name: "clear"),
            (name: "storm", sky: Some((cover: 1.0, base: 700.0, darkness: 0.6, drift: 1.5))),
            (name: "squall", sky: Some((cover: 0.5, base: 1100.0, darkness: 0.2))),
        ]"#,
    )
    .expect("a version 1 document");
    assert_eq!(document.states()[2].sky.expect("set").drift, 1.0, "drift defaults to the wind's");
    let storms: Vec<bool> = document.states().iter().map(WeatherState::storms).collect();
    assert_eq!(storms, [false, true, true]);
    let deck = |from: usize, to: usize, weight: f32| {
        document.frame(WeatherBlend { from: Some(from), to, weight }).deck
    };
    assert_eq!(deck(0, 0, 1.0), StormDeck::NONE, "no state keys a deck");
    let near = |a: f32, b: f32| (a - b).abs() <= 1e-4 * b.abs().max(1.0);
    let mut last = 0.0;
    for step in 0..=10 {
        let weight = step as f32 / 10.0;
        let grown = deck(0, 1, weight);
        assert!(near(grown.cover, weight) && grown.cover >= last, "{grown:?} at {weight}");
        last = grown.cover;
        if weight > 0.0 {
            let shape = near(grown.base, 700.0) && near(grown.darkness, 0.6) && near(grown.drift, 1.5);
            assert!(shape, "the storm's own shape: {grown:?}");
        }
    }
    let between = deck(1, 2, 0.25);
    assert!(near(between.cover, 0.875) && near(between.base, 800.0), "{between:?}");
    assert!(near(between.darkness, 0.5) && near(between.drift, 1.375), "{between:?}");
    let text = document.to_ron().expect("writes");
    assert!(text.contains("version: 5"), "{text}");
    assert_eq!(WeatherDocument::from_ron(&text).expect("reads back"), document);
}

/// M6 V11: the halo and the aurora blend by the weights, a state without them weighing in as none, and a state
/// with either draws the sky's optics; a halo out of range names its field.
#[test]
fn the_halo_and_the_aurora_blend_by_the_weights() {
    let library = document(
        r#"states: [
            (name: "clear"),
            (name: "veil", environment: Some((halo: 0.8))),
            (name: "aurora", environment: Some((aurora: 1.0, frost: 0.2))),
        ]"#,
    )
    .expect("a version 1 document");
    let optics: Vec<bool> = library.states().iter().map(WeatherState::halo_or_aurora).collect();
    assert_eq!(optics, [false, true, true]);
    let environment = |from: usize, to: usize, weight: f32| {
        library.frame(WeatherBlend { from: Some(from), to, weight }).environment
    };
    let half = environment(0, 1, 0.5);
    assert!((half.halo - 0.4).abs() < 1e-6 && half.aurora == 0.0, "{half:?}");
    let across = environment(1, 2, 0.25);
    assert!((across.halo - 0.6).abs() < 1e-6 && (across.aurora - 0.25).abs() < 1e-6, "{across:?}");
    let invalid = document(r#"states: [(name: "veil", environment: Some((halo: 1.5)))]"#);
    assert!(invalid.expect_err("out of range").to_string().contains("environment.halo"));
}

/// A state's share of the key light (M6 Y6) runs straight between its keys, wrapping at midnight, and a blend
/// runs straight from one state's share to the other's, a cutscene's state over the world's by its weight.
#[test]
fn the_key_light_runs_between_its_keys_and_blends_by_weight() {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let mut lid = state("lid");
    lid.key_light = vec![KeyLightKey { time: 0.0, scale: 0.2 }, KeyLightKey { time: 12.0, scale: 0.4 }];
    let mut late = state("late");
    late.key_light = vec![KeyLightKey { time: 18.0, scale: 0.5 }];
    let document =
        WeatherDocument::new(vec![state("clear"), lid, late], Transitions::default()).expect("checks");
    let alone =
        |state: usize, hours: f32| document.key_light_over(Some(WeatherBlend::settled(state)), None, hours);
    for hour in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for state in 0..3 {
            assert_eq!(alone(state, hour), alone(state, 0.0));
        }
    }
    assert_eq!(alone(0, 12.0), 1.0, "a state keying none lets it all through");
    assert!(near(alone(1, 12.0), 0.4) && near(alone(1, 0.0), 0.2) && near(alone(1, 6.0), 0.3));
    assert!(near(alone(1, 18.0), 0.3) && near(alone(1, 23.9), 0.2 + 0.2 * 0.1 / 12.0), "wraps at midnight");
    assert!(near(alone(2, 3.0), 0.5) && near(alone(2, 18.0), 0.5), "one key holds all day");
    assert_eq!(document.key_light_over(None, None, 12.0), 1.0, "no weather, the day's light");
    let mut last = 1.0;
    for step in 0..=10 {
        let weight = step as f32 / 10.0;
        let share = document.key_light_over(Some(WeatherBlend { from: Some(0), to: 1, weight }), None, 12.0);
        assert!(near(share, 1.0 - 0.6 * weight) && share <= last, "{share} at {weight}");
        last = share;
    }
    let shot = document.key_light_over(Some(WeatherBlend::settled(1)), Some((2, 0.5)), 12.0);
    assert!(near(shot, 0.45), "the shot's state over the world's by its weight: {shot}");
}

/// The characters' share (M6 Y6) is the key light's form apart: a state keying only one leaves the other whole.
#[test]
fn the_characters_share_is_keyed_and_blended_apart_from_the_key_lights() {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let mut lid = state("lid");
    lid.key_light = vec![KeyLightKey { time: 12.0, scale: 0.2 }];
    lid.character_light = vec![light(0.0, 0.6, [1.0; 3]), light(12.0, 0.7, [1.0; 3])];
    let document = WeatherDocument::new(vec![state("clear"), lid], Transitions::default()).expect("checks");
    let characters = |weight: f32, hours: f32| {
        document.character_light_over(Some(WeatherBlend { from: Some(0), to: 1, weight }), None, hours)
    };
    for hour in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(characters(1.0, hour), characters(1.0, 0.0));
    }
    assert!(
        near(characters(1.0, 12.0), 0.7)
            && near(characters(1.0, 6.0), 0.65)
            && near(characters(1.0, 18.0), 0.65)
    );
    assert!(near(characters(0.5, 12.0), 0.85) && characters(0.0, 12.0) == 1.0, "by the blend's weight");
    assert!(
        near(document.key_light_over(Some(WeatherBlend::settled(1)), None, 0.0), 0.2),
        "the world's apart"
    );
    let mut only = state("only");
    only.key_light = vec![KeyLightKey { time: 12.0, scale: 0.3 }];
    let document = WeatherDocument::new(vec![only], Transitions::default()).expect("checks");
    assert_eq!(document.character_light_over(Some(WeatherBlend::settled(0)), None, 12.0), 1.0);
}

/// A version 3 document (M6 Y4's `sky` and V11's halo, before Y6's lights) reads as it is, with neither light
/// keyed, and writes back as version 5.
#[test]
fn a_version_3_document_reads_with_no_lights_keyed() {
    let text = r#"(type: "sapphire::world::WeatherDocument", version: 3, data: (states: [
        (name: "clear"),
        (name: "storm", sky: Some((cover: 1.0, base: 700.0, darkness: 0.6, drift: 1.5))),
        (name: "veil", environment: Some((halo: 0.8))),
    ]))"#;
    let document = WeatherDocument::from_ron(text).expect("a version 3 document reads");
    let storm = &document.states()[1];
    assert_eq!(storm.sky.map(|sky| sky.cover), Some(1.0));
    assert!(document.states()[2].halo_or_aurora(), "its halo kept");
    for state in document.states() {
        assert!(state.key_light.is_empty() && state.character_light.is_empty(), "{}", state.name);
    }
    assert_eq!(document.key_light_over(Some(WeatherBlend::settled(1)), None, 12.0), 1.0);
    assert!(document.to_ron().expect("writes").contains("version: 5"));
}

/// A version 4 document (M6 Y6's lights, before W24's tint and fade) reads as it is, its characters' light white and
/// its shadows the day's, to the bit at any blend, and writes back as version 5 with neither named.
#[test]
fn a_version_4_document_reads_with_no_tint_and_no_fade() {
    let text = r#"(type: "sapphire::world::WeatherDocument", version: 4, data: (states: [
        (name: "clear"),
        (name: "rain", key_light: [(time: 12.0, scale: 0.35)], character_light: [(time: 12.0, scale: 0.67)]),
    ]))"#;
    let document = WeatherDocument::from_ron(text).expect("a version 4 document reads");
    let rain = &document.states()[1];
    assert_eq!(rain.character_light, [light(12.0, 0.67, [1.0; 3])]);
    assert!(rain.shadow_fade.is_empty());
    for weight in [0.0, 0.3, 1.0] {
        let blend = Some(WeatherBlend { from: Some(0), to: 1, weight });
        assert_eq!(document.character_tint_over(blend, None, 7.0), Vec3::ONE);
        assert_eq!(document.shadow_fade_over(blend, None, 7.0), 0.0);
    }
    let written = document.to_ron().expect("writes");
    assert!(written.contains("version: 5"));
    assert!(!written.contains("tint") && !written.contains("shadow_fade"), "{written}");
}

/// The characters' tint and the shadows' fade (M6 W24) run between their keys and blend by the states' weights as
/// the shares do, a cutscene's state over the world's by its weight, and leave the shares alone.
#[test]
fn the_tint_and_the_fade_run_between_their_keys_and_blend_by_weight() {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let mut lid = state("lid");
    lid.character_light = vec![light(0.0, 0.5, [0.6, 0.8, 1.2]), light(12.0, 0.5, [0.8, 1.0, 1.0])];
    lid.shadow_fade = vec![ShadowFadeKey { time: 0.0, fade: 1.0 }, ShadowFadeKey { time: 12.0, fade: 0.6 }];
    let mut haze = state("haze");
    haze.shadow_fade = vec![ShadowFadeKey { time: 12.0, fade: 0.2 }];
    let document =
        WeatherDocument::new(vec![state("clear"), lid, haze], Transitions::default()).expect("checks");
    let blend = |weight: f32| Some(WeatherBlend { from: Some(0), to: 1, weight });
    let tint = document.character_tint_over(blend(1.0), None, 6.0);
    assert!(tint.abs_diff_eq(Vec3::new(0.7, 0.9, 1.1), 1e-5), "halfway between its keys: {tint}");
    let half = document.character_tint_over(blend(0.5), None, 12.0);
    assert!(half.abs_diff_eq(Vec3::new(0.9, 1.0, 1.0), 1e-5), "half the lid, mid-transition: {half}");
    assert!(near(document.shadow_fade_over(blend(1.0), None, 6.0), 0.8));
    assert!(near(document.shadow_fade_over(blend(0.5), None, 12.0), 0.3));
    assert!(near(document.character_light_over(blend(1.0), None, 6.0), 0.5), "the share apart from the tint");
    let shot = Some((2, 0.5));
    assert!(near(document.shadow_fade_over(blend(1.0), shot, 12.0), 0.4), "a shot's state over the world's");
    let under = document.character_tint_over(blend(1.0), shot, 12.0);
    assert!(under.abs_diff_eq(Vec3::new(0.9, 1.0, 1.0), 1e-5), "a shot keying no tint is white: {under}");
    assert_eq!(document.character_tint_over(blend(0.0), None, 12.0), Vec3::ONE, "clear is exact");
    assert_eq!(document.shadow_fade_over(None, None, 12.0), 0.0, "no weather, the day's shadows");
}

/// A tint past its range and a fade past a share are refused by their fields (M6 W24).
#[test]
fn a_tint_or_a_fade_out_of_range_is_refused() {
    let refused = |lid: WeatherState| {
        WeatherDocument::new(vec![lid], Transitions::default()).expect_err("refused").to_string()
    };
    let mut lid = state("lid");
    lid.character_light = vec![light(12.0, 0.5, [1.0, 1.0, MAX_CHARACTER_TINT + 0.1])];
    assert!(refused(lid).contains("character_light[0].tint"));
    for fade in [-0.1, 1.1, f32::NAN] {
        let mut lid = state("lid");
        lid.shadow_fade = vec![ShadowFadeKey { time: 12.0, fade }];
        assert!(refused(lid).contains("shadow_fade[0].fade"), "{fade}");
    }
    let mut lid = state("lid");
    lid.shadow_fade = vec![ShadowFadeKey { time: 12.0, fade: 0.0 }, ShadowFadeKey { time: 6.0, fade: 1.0 }];
    assert!(refused(lid).contains("shadow_fade[1].time"));
}

/// A share of 0 is refused (M6 Y6): the characters' key fades at the horizon by the share of the sun's and moon's
/// keyed light still reaching the scene, so a key light keyed to nothing would leave nothing to fade by and a
/// character would keep the whole of its key while the world went dark.
#[test]
fn a_share_of_nothing_is_refused() {
    for (name, keys) in [("key_light", true), ("character_light", false)] {
        let mut lid = state("lid");
        let zero = [(0.0, 0.4), (12.0, 0.0)];
        if keys {
            lid.key_light = zero.map(|(time, scale)| KeyLightKey { time, scale }).to_vec();
        } else {
            lid.character_light = zero.map(|(time, scale)| light(time, scale, [1.0; 3])).to_vec();
        }
        let message =
            WeatherDocument::new(vec![lid], Transitions::default()).expect_err("refused").to_string();
        assert!(message.contains(&format!("{name}[1].scale")), "{message}");
    }
    let mut dim = state("dim");
    dim.key_light = vec![KeyLightKey { time: 12.0, scale: 0.01 }];
    assert!(WeatherDocument::new(vec![dim], Transitions::default()).is_ok(), "a little light is enough");
}

#[test]
fn each_hundredth_of_an_hour_is_an_exact_slot_boundary() {
    for tick in 1..2400 {
        let start = tick as f32 / 100.0;
        let schedule = WeatherSchedule::new(1, vec![(0.0, vec![(0, 1)]), (start, vec![(1, 1)])], 2).unwrap();
        assert_eq!(schedule.slot_at(3, start.next_down()), (3, 0));
        assert_eq!(schedule.slot_at(3, start), (3, 1));
        assert_eq!(schedule.slot_at(3, start.next_up()), (3, 1));
    }
}

#[test]
fn large_weather_weights_keep_every_choice_reachable() {
    for weight in [1, 3_000_000_000] {
        let choices = (0..3).map(|state| (state, weight)).collect();
        let schedule = WeatherSchedule::new(1, vec![(0.0, choices)], 3).unwrap();
        let mut counts = [0; 3];
        for day in 0..10_000 {
            counts[schedule.pick(day, 0)] += 1;
        }
        assert!(counts.iter().all(|count| (3000..3700).contains(count)), "{counts:?}");
    }
}

#[test]
fn a_weather_document_registers_the_day_gradient_and_storm_deck_under_distinct_paths() {
    use sapphire_reflect::{TypePath, TypeRegistry};
    use std::any::TypeId;

    let mut registry = TypeRegistry::new();
    registry.register::<WeatherDocument>();
    assert_eq!(crate::SkyKey::type_path(), "sapphire::world::SkyKey");
    assert_eq!(SkyKey::type_path(), "sapphire::world::StormDeckKey");
    fn identity<T: TypePath>() -> (TypeId, &'static str) {
        (TypeId::of::<T>(), T::type_path())
    }
    for (id, path) in [
        identity::<crate::SkyKey>(),
        identity::<SkyKey>(),
        identity::<Option<crate::SkyKey>>(),
        identity::<Option<SkyKey>>(),
    ] {
        assert!(registry.get(id).is_some());
        assert_eq!(registry.get_with_type_path(path).unwrap().type_id(), id, "{path}");
    }
}
