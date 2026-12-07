//! Lightning: the strikes a pure function of the clock, the seed and the cell at any frame rate, their thunders'
//! delays, the flash's pulse and look, and a region's strikes held inside it.

use sapphire_tod::TodGroup;

use super::*;

const SEED: u64 = 0x5EED;
const HOUR: f64 = 3_600.0;

fn view(seconds: f64, per_minute: f32) -> LightningView {
    LightningView { seconds, per_minute, seed: SEED, camera: Vec3::new(10.0, 2.0, 10.0), looking: Vec3::Z }
}

/// Every strike the schedule holds in `[0, seconds)` at `per_minute`, from the camera's cell.
fn scheduled(per_minute: f32, seconds: f64) -> Vec<Strike> {
    let cell = cell_of(view(0.0, per_minute).camera);
    (0..slot_of(seconds))
        .filter_map(|slot| strike_in(SEED, cell, slot, per_minute))
        .filter(|strike| strike.at > 0.0)
        .collect()
}

/// Every strike a [`Lightning`] lets fall over `seconds` of the world's clock, stepped `step` at a time, and every
/// thunder with the clock that heard it.
fn played(per_minute: f32, seconds: f64, step: f64) -> (Vec<Strike>, Vec<(f64, Thunder)>) {
    let mut lightning = Lightning::default();
    let (mut strikes, mut thunders) = (Vec::new(), Vec::new());
    let frames = (seconds / step).round() as u64;
    for frame in 0..=frames {
        let now = frame as f64 * step;
        lightning.update(view(now, per_minute), None);
        strikes.extend(lightning.bolts().map(|bolt| bolt.strike));
        thunders.extend(lightning.thunders().map(|thunder| (now, thunder)));
    }
    (strikes, thunders)
}

/// An hour of the storm's rate at a fixed seed: the same strikes from the pure schedule and from frames at the world
/// clock's own speed, at half (frames of half the world time) and at twice it, each pinned, their number about the
/// rate's mean.
#[test]
fn an_hours_strikes_are_the_same_at_a_fixed_seed_at_any_speed() {
    let schedule = scheduled(4.0, HOUR);
    assert_eq!(schedule, scheduled(4.0, HOUR), "a pure function");
    for step in [1.0 / 60.0, 0.5 / 60.0, 2.0 / 60.0] {
        let (strikes, _) = played(4.0, HOUR, step);
        assert_eq!(strikes, schedule, "frames of {step} s of world time");
    }
    // The mean is 240 an hour; the hash's draw at this seed is pinned, and falls within its Poisson spread.
    assert_eq!(schedule.len(), 262);
    let first = schedule[0];
    assert_eq!(
        (first.at, first.bearing, first.distance),
        (38.690923478513966, -0.41708618, 1068.3536),
        "pinned"
    );
    assert!(schedule.windows(2).all(|pair| pair[1].at - pair[0].at > 0.0), "in order, one a slot");
    for strike in &schedule {
        assert!((-1.0..=1.0).contains(&strike.bearing));
        assert!((NEAREST..=FARTHEST).contains(&strike.distance), "{strike:?}");
    }
    // Another cell, or another seed, strikes otherwise.
    let cell = cell_of(view(0.0, 4.0).camera);
    let elsewhere: Vec<Strike> =
        (0..slot_of(HOUR)).filter_map(|slot| strike_in(SEED, [5, -3], slot, 4.0)).collect();
    assert_ne!(elsewhere, schedule);
    let reseeded: Vec<Strike> =
        (0..slot_of(HOUR)).filter_map(|slot| strike_in(SEED + 1, cell, slot, 4.0)).collect();
    assert_ne!(reseeded, schedule);
    // No rate, no strikes; the most a state may key, about one a second.
    assert!(scheduled(0.0, HOUR).is_empty());
    let busiest = scheduled(sapphire_tod::weather::MAX_LIGHTNING, HOUR).len();
    assert!((3_450..3_750).contains(&busiest), "{busiest}");
}

/// The first strike a state's rate brings after a time is the schedule's first strike after it: what a script reads
/// to know when its storm first strikes.
#[test]
fn the_first_strike_is_the_schedules_first() {
    let schedule = scheduled(4.0, HOUR);
    let cell = cell_of(view(0.0, 4.0).camera);
    let from = 600.0;
    let expected = schedule.iter().find(|strike| strike.at >= from).copied();
    assert_eq!(first_strike(SEED, cell, 4.0, from, 120.0), expected);
    assert_eq!(first_strike(SEED, cell, 0.0, from, 120.0), None);
    let gap = expected.expect("one within two minutes").at - from;
    assert_eq!(first_strike(SEED, cell, 4.0, from, gap), None, "the window's end is open");
}

/// A thunder is heard its distance over sound's speed after its strike, on the frame that reaches it, at the
/// strike's place.
#[test]
fn a_thunder_comes_its_distance_over_sounds_speed_after_its_strike() {
    let step = 1.0 / 60.0;
    let (strikes, thunders) = played(4.0, 600.0, step);
    assert!(!strikes.is_empty());
    let heard: Vec<_> = thunders.iter().filter(|(now, _)| *now < 590.0).collect();
    assert_eq!(heard.len(), strikes.iter().filter(|strike| strike.at + 10.0 < 590.0).count());
    for (now, thunder) in &thunders {
        let strike = strikes.iter().find(|strike| strike.distance == thunder.distance).expect("its strike's");
        let due = strike.at + f64::from(strike.distance / SPEED_OF_SOUND);
        assert!(*now >= due && *now - due < step, "heard at {now}, due at {due}");
        assert_eq!(thunder.distance, strike.distance);
        assert_eq!(thunder.place, strike.place(view(0.0, 4.0).camera, Vec3::Z));
    }
    let near = Strike { at: 0.0, bearing: 0.0, distance: 343.0 };
    assert_eq!(near.thunder_delay(), 1.0);
    assert_eq!(Strike { distance: 1_372.0, ..near }.thunder_delay(), 4.0);
}

/// A strike falls where the camera can see it: its distance from the camera, its bearing a share of the spread from
/// where the camera looks, its foot below the camera; its bolt faces the camera.
#[test]
fn a_strike_falls_in_front_of_the_camera_and_its_bolt_faces_it() {
    let camera = Vec3::new(5.0, 30.0, -8.0);
    let ahead = Strike { at: 0.0, bearing: 0.0, distance: 500.0 };
    let place = ahead.place(camera, Vec3::new(0.0, -0.3, 1.0));
    assert!((place - (camera + Vec3::new(0.0, -FOOT_BELOW, 500.0))).length() < 1e-3, "{place}");
    let right = Strike { bearing: 1.0, ..ahead }.place(camera, Vec3::Z);
    let turned = (right - camera).with_y(0.0).normalize().dot(Vec3::Z);
    assert!((turned - HALF_SPREAD.cos()).abs() < 1e-4, "{turned}");
    assert!(right.x < camera.x, "+1 to the camera's right, looking along +Z with +Y up: toward -X");

    let mut lightning = Lightning::default();
    lightning.update(view(0.0, 0.0), None);
    lightning.strike(Strike { at: 0.1, ..ahead });
    lightning.update(LightningView { seconds: 0.2, looking: Vec3::X, ..view(0.0, 0.0) }, None);
    let bolt = lightning.bolts().next().expect("the strike laid");
    let toward = (view(0.0, 0.0).camera - bolt.place).with_y(0.0).normalize();
    assert!((bolt.facing * Vec3::Z).dot(toward) > 0.9999, "its +Z toward the camera");
    assert_eq!(lightning.stats().strikes, 1);
}

/// The flash: a stroke and a return stroke over about half a second, its peak by the strike's distance, the latest
/// strikes' brightest the frame's.
#[test]
fn a_flash_pulses_by_its_strikes_distance() {
    assert_eq!(flash_pulse(0.0), 0.0);
    assert_eq!(flash_pulse(-1.0), 0.0);
    assert_eq!(flash_pulse(0.02), 1.0);
    assert!((flash_pulse(0.05) - 0.675).abs() < 1e-6);
    assert!(flash_pulse(0.13) > flash_pulse(0.08), "a return stroke");
    assert_eq!(flash_pulse(FLASH_SECONDS), 0.0);
    assert_eq!(flash_pulse(f32::NAN), 0.0);
    let near = Strike { at: 0.0, bearing: 0.0, distance: NEAREST };
    assert_eq!(near.strength(), FLASH_PEAK);
    assert_eq!(Strike { distance: 100.0, ..near }.strength(), FLASH_PEAK);
    assert_eq!(Strike { distance: 2.0 * NEAREST, ..near }.strength(), FLASH_PEAK * 0.5);
    assert_eq!(Strike { distance: FARTHEST, ..near }.strength(), FLASH_PEAK / 3.0);

    let mut lightning = Lightning::default();
    lightning.update(view(0.0, 0.0), None);
    lightning.strike(Strike { at: 1.0, ..near });
    lightning.update(view(0.99, 0.0), None);
    assert_eq!(lightning.flash(), 0.0, "nothing before it");
    lightning.update(view(1.02, 0.0), None);
    assert!((lightning.flash() - FLASH_PEAK).abs() < 1e-4, "{}", lightning.flash());
    lightning.update(view(1.0 + f64::from(FLASH_SECONDS), 0.0), None);
    assert_eq!(lightning.flash(), 0.0, "and none after");
    assert_eq!(lightning.stats().flashes, 1);
}

/// The world's clock leaping or set back makes nothing fall, and nothing waiting sounds twice.
#[test]
fn a_leap_or_a_clock_set_back_strikes_nothing() {
    let mut lightning = Lightning::default();
    lightning.update(view(0.0, MAX_RATE), None);
    lightning.update(view(LONGEST_STEP + 1.0, MAX_RATE), None);
    assert_eq!(lightning.stats().strikes, 0, "a leap");
    for frame in 1..=300 {
        lightning.update(view(LONGEST_STEP + 1.0 + f64::from(frame) / 60.0, MAX_RATE), None);
    }
    assert!(lightning.stats().strikes > 0, "walked again from the leap's end");
    // A second leap, with thunders waiting: forgotten with the flashes, none sounding at once or later.
    let heard = lightning.stats().thunders;
    let leapt = 2.0 * LONGEST_STEP + 10.0;
    lightning.update(view(leapt, 0.0), None);
    assert_eq!((lightning.flash(), lightning.thunders().count()), (0.0, 0), "a leap");
    for frame in 1..600 {
        lightning.update(view(leapt + f64::from(frame) / 60.0, 0.0), None);
    }
    assert_eq!(lightning.stats().thunders, heard, "what waited before the leap is forgotten");
    let start = leapt + 10.0;
    for frame in 0..=300 {
        lightning.update(view(start + f64::from(frame) / 60.0, MAX_RATE), None);
    }
    let (struck, heard) = (lightning.stats().strikes, lightning.stats().thunders);
    lightning.update(view(1.0, MAX_RATE), None);
    assert_eq!(lightning.stats().strikes, struck, "set back");
    for frame in 1..600 {
        lightning.update(view(1.0 + f64::from(frame) / 60.0, 0.0), None);
    }
    assert_eq!(lightning.stats().thunders, heard, "what waited before the clock went back is forgotten");
}

const MAX_RATE: f32 = sapphire_tod::weather::MAX_LIGHTNING;

/// A region's state strikes inside its region: a strike outside is drawn in toward the camera, halved twice at most,
/// and one still outside falls nowhere and is counted. A forced strike falls where it's asked to.
#[test]
fn a_regions_strikes_fall_inside_it() {
    let camera = view(0.0, 0.0).camera;
    let near = |place: Vec3| (place - camera).with_y(0.0).length() < 350.0;
    let schedule = scheduled(MAX_RATE, 60.0);
    let mut lightning = Lightning::default();
    let mut bolts = Vec::new();
    for frame in 0..=3_600 {
        lightning.update(view(f64::from(frame) / 60.0, MAX_RATE), Some(&near));
        bolts.extend(lightning.bolts());
    }
    let stats = lightning.stats();
    assert!(stats.strikes > 20 && stats.outside > 0, "{stats:?}");
    assert_eq!(
        stats.strikes + stats.outside,
        schedule.len() as u64,
        "each scheduled strike falls or is outside"
    );
    for bolt in &bolts {
        assert!(near(bolt.place), "{bolt:?}");
        let scheduled =
            schedule.iter().find(|strike| strike.at == bolt.strike.at).expect("a scheduled strike");
        let halved = [1.0, 0.5, 0.25].map(|share| scheduled.distance * share);
        assert!(halved.contains(&bolt.strike.distance), "{bolt:?} from {scheduled:?}");
    }
    let nowhere = |_: Vec3| false;
    lightning.strike(Strike { at: 60.5, bearing: 0.0, distance: 1_200.0 });
    lightning.update(view(61.0, 0.0), Some(&nowhere));
    assert_eq!(lightning.bolts().map(|bolt| bolt.strike.distance).collect::<Vec<_>>(), [1_200.0], "forced");
}

/// The flash's look keys the sky, the clouds, the ambient and the characters' key, nothing else: no direction to
/// turn a shadow, no exposure or grade to change the frame's look.
#[test]
fn the_flash_keys_the_sky_clouds_ambient_and_the_characters_key() {
    let groups: Vec<TodGroup> = flash_look().groups().iter().collect();
    assert_eq!(groups, [TodGroup::Sky, TodGroup::Ambient, TodGroup::Character, TodGroup::Clouds]);
    assert_eq!(flash_look().keys().len(), 1, "the same at every hour");
}
