//! The ladder on modelled traces: heat rising, heat that comes and goes, recovery, and a GPU that
//! can't hold its budget, the last in a loop with dynamic resolution.

use std::time::Duration;

use sapphire_core::thermal::{ThermalReading, ThermalState};

use super::*;
use crate::quality::dynamic::{DynamicResolution, FrameTiming};
use crate::quality::{QualityTier, TierTable};

fn tier(id: TierId) -> QualityTier {
    TierTable::shipped().get(id).clone()
}

fn reading(state: ThermalState) -> ThermalReading {
    ThermalReading { state, ..ThermalReading::default() }
}

fn secs(seconds: f64) -> Duration {
    Duration::from_secs_f64(seconds)
}

/// Every move of a run: when, and to what depth.
type Moves = Vec<(Duration, usize, Cause)>;

/// Runs `ladder` from `from` to `to` seconds, 10 updates a second, with heat and pressure from
/// `trace(seconds)`, and returns its moves.
fn run(ladder: &mut Ladder, from: f64, to: f64, trace: impl Fn(f64) -> (ThermalState, Pressure)) -> Moves {
    let mut moves = Vec::new();
    let mut tenths = (from * 10.0).round() as u64;
    while (tenths as f64) < to * 10.0 {
        let now = Duration::from_millis(tenths * 100);
        let (state, pressure) = trace(tenths as f64 / 10.0);
        if let Some(step) = ladder.update(now, &reading(state), pressure, None) {
            assert_eq!(step.to.depth, ladder.state().depth);
            moves.push((now, step.to.depth, step.cause));
        }
        tenths += 1;
    }
    moves
}

fn depths(moves: &Moves) -> Vec<usize> {
    moves.iter().map(|&(_, depth, _)| depth).collect()
}

#[test]
fn the_shipped_ladders_spend_what_the_look_can_spare_first() {
    use OptionalPass::{BloomLevel, Gtao, Shafts, SkyFaceRate};
    // Desktops: 0.85, the optional passes, the floor, coarser levels (M5 D4), 30 fps, and
    // Desktop-High a tier.
    let desktop = [
        Rung::Scale(0.85),
        Rung::Shed(vec![SkyFaceRate, Shafts, Gtao, BloomLevel]),
        Rung::Scale(0.7),
        Rung::LodBias(1.0),
    ];
    let high = tier(TierId::DesktopHigh);
    assert_eq!(high.ladder[..4], desktop);
    assert_eq!(high.ladder[4..], [Rung::FrameRate(30), Rung::Tier(TierId::DesktopLow)]);
    assert_eq!(tier(TierId::DesktopLow).ladder[..4], desktop);
    assert_eq!(tier(TierId::DesktopLow).ladder[4..], [Rung::FrameRate(30)]);
    // Phones: the passes first, then 0.85 and 0.75, then coarser levels. Neither ships GTAO (Mobile-High's
    // capsules alone since M6 F3), but Mobile-High's first rung still sheds it, so a player's `Full` goes
    // first; Mobile-Low already runs at 30 and is the floor, and its dynamic resolution stops at 0.85,
    // leaving 0.75 to the ladder.
    let mobile_high = tier(TierId::MobileHigh);
    assert_eq!(
        mobile_high.ladder,
        [
            Rung::Shed(vec![SkyFaceRate, Shafts, BloomLevel, Gtao]),
            Rung::Scale(0.85),
            Rung::Scale(0.75),
            Rung::LodBias(1.0),
            Rung::FrameRate(30),
            Rung::Tier(TierId::MobileLow),
        ]
    );
    let mobile_low = tier(TierId::MobileLow);
    assert_eq!(
        mobile_low.ladder,
        [Rung::Shed(vec![SkyFaceRate, BloomLevel]), Rung::Scale(0.85), Rung::Scale(0.75), Rung::LodBias(1.0)]
    );
    assert_eq!(mobile_low.resolution.dynamic_floor, 0.85);
    assert_eq!(mobile_high.resolution.dynamic_floor, 0.75);

    for tier in TierTable::shipped().tiers() {
        let bottom = LadderState::of(&tier.ladder);
        // Each rung holds the ones above it.
        for depth in 1..=tier.ladder.len() {
            let (above, here) =
                (LadderState::of(&tier.ladder[..depth - 1]), LadderState::of(&tier.ladder[..depth]));
            assert!(
                here.scale <= above.scale && here.shed.iter().count() >= above.shed.iter().count(),
                "{}",
                tier.id
            );
        }
        // Every pass sheds in place, and shedding them all touches nothing but what may be shed:
        // `optional_passes_shed_one_step_and_nothing_else` holds the rest of the settings.
        assert!(bottom.shed.iter().all(OptionalPass::in_place), "{}", tier.id);
        assert!(bottom.scale >= 0.7, "{}: no rung below T0's floors", tier.id);
        // One step coarser, within the bias's range on every tier's own.
        assert_eq!(bottom.lod_bias, 1.0, "{}", tier.id);
        assert!(tier.lod_bias + bottom.lod_bias <= crate::LevelSettings::MAX_BIAS, "{}", tier.id);
    }
}

/// A change to one tier's ladder, and what its check says.
type BadLadder = (TierId, fn(&mut QualityTier), &'static str);

#[test]
fn bad_ladders_are_refused() {
    use TierId::*;
    let cases: [BadLadder; 11] = [
        (DesktopLow, |tier| tier.ladder[2] = Rung::Scale(0.9), "scales must fall"),
        (DesktopLow, |tier| tier.ladder[0] = Rung::Scale(0.1), "scales must fall"),
        (DesktopLow, |tier| tier.ladder[1] = Rung::Shed(vec![OptionalPass::Cirrus]), "only a new renderer"),
        (MobileLow, |tier| tier.ladder.push(Rung::Shed(vec![OptionalPass::BloomLevel])), "twice"),
        (MobileLow, |tier| tier.ladder.push(Rung::FrameRate(30)), "frame rate"),
        (DesktopLow, |tier| tier.ladder.push(Rung::Tier(MobileLow)), "a tier must be lower"),
        (MobileHigh, |tier| tier.ladder.swap(4, 5), "a tier must be lower"),
        (MobileHigh, |tier| tier.ladder.insert(1, Rung::Shed(vec![])), "sheds nothing"),
        (MobileLow, |tier| tier.ladder.push(Rung::LodBias(0.5)), "the levels' bias more than once"),
        (DesktopLow, |tier| tier.ladder[3] = Rung::LodBias(0.0), "the levels' bias"),
        (DesktopLow, |tier| tier.ladder[3] = Rung::LodBias(3.75), "within 4"),
    ];
    for (id, edit, problem) in cases {
        let mut tier = tier(id);
        edit(&mut tier);
        let error = validate(&tier).expect_err(problem);
        assert!(error.contains(problem), "{id}: {error}");
        assert!(tier.validate().is_err());
    }
    let mut long = tier(MobileLow);
    long.ladder = (0..9).map(|step| Rung::Scale(0.9 - step as f32 * 0.05)).collect();
    assert!(validate(&long).is_err());
}

/// Google's thresholds (developer.android.com/games/optimize/adpf/thermal, read 2026-11-10): 0.85
/// "reduce workload if possible", 0.95 "reduce workload immediately", 1.0 throttling at SEVERE.
#[test]
fn heat_reads_the_state_the_forecast_and_low_power() {
    use ThermalState::*;
    let with = |state, headroom: Option<f32>, low_power| ThermalReading {
        state,
        headroom,
        hint_session: None,
        low_power,
    };
    assert_eq!(heat(&ThermalReading::default()), Nominal, "a desktop");
    assert_eq!(heat(&with(Moderate, None, None)), Moderate);
    assert_eq!(heat(&with(Nominal, Some(0.84), None)), Nominal);
    assert_eq!(heat(&with(Nominal, Some(0.85), None)), Light);
    assert_eq!(heat(&with(Nominal, Some(0.90), None)), Light, "the emulator's constant forecast");
    assert_eq!(heat(&with(Nominal, Some(0.95), None)), Moderate);
    assert_eq!(heat(&with(Light, Some(1.2), None)), Severe);
    assert_eq!(heat(&with(Critical, Some(0.5), None)), Critical, "the state when it says more");
    assert_eq!(heat(&with(Nominal, None, Some(true))), Severe, "Low Power Mode");
    assert_eq!(heat(&with(Nominal, None, Some(false))), Nominal);
}

/// A phone heating over five minutes: each state takes the ladder straight to its depth, and
/// `Critical` asks for the lower tier.
#[test]
fn heating_takes_each_state_straight_to_its_depth() {
    use ThermalState::*;
    let mut ladder = Ladder::new(&tier(TierId::MobileHigh));
    let states = [Nominal, Light, Moderate, Severe, Critical];
    let moves = run(&mut ladder, 0.0, 300.0, |t| (states[(t / 60.0) as usize], Pressure::Unknown));
    assert_eq!(
        moves,
        [
            (secs(60.0), 1, Cause::Heat(Light)),
            (secs(120.0), 2, Cause::Heat(Moderate)),
            (secs(180.0), 5, Cause::Heat(Severe)),
            (secs(240.0), 6, Cause::Heat(Critical)),
        ]
    );
    let bottom = ladder.state();
    assert_eq!((bottom.scale, bottom.frame_rate, bottom.tier), (0.75, Some(30), Some(TierId::MobileLow)));
    assert_eq!(ladder.tier_request(), Some(TierId::MobileLow));
    // Severe stops short of the tier: it caps the frame rate and keeps the renderer.
    let mut severe = Ladder::new(&tier(TierId::MobileHigh));
    run(&mut severe, 0.0, 10.0, |_| (Severe, Pressure::Unknown));
    assert_eq!((severe.state().depth, severe.tier_request()), (5, None));
}

/// Cooling from the bottom: a rung at a time, the tier after 60 s, the frame-rate cap after 60 s
/// more, each other rung after 10 s.
#[test]
fn recovery_takes_each_rung_back_after_its_hold() {
    use ThermalState::*;
    let mut ladder = Ladder::new(&tier(TierId::MobileHigh));
    run(&mut ladder, 0.0, 30.0, |_| (Critical, Pressure::Unknown));
    let moves = run(&mut ladder, 30.0, 300.0, |_| (Nominal, Pressure::Unknown));
    assert_eq!(
        moves,
        [
            (secs(90.0), 5, Cause::Calm),
            (secs(150.0), 4, Cause::Calm),
            (secs(160.0), 3, Cause::Calm),
            (secs(170.0), 2, Cause::Calm),
            (secs(180.0), 1, Cause::Calm),
            (secs(190.0), 0, Cause::Calm),
        ]
    );
    assert_eq!(ladder.state(), LadderState::TOP);
    // A GPU without slack holds every rung, however cool the device.
    let mut full = Ladder::new(&tier(TierId::DesktopLow));
    run(&mut full, 0.0, 5.0, |_| (Light, Pressure::Unknown));
    assert_eq!(full.state().depth, 1);
    assert!(run(&mut full, 5.0, 600.0, |_| (Nominal, Pressure::Within(0.9))).is_empty());
}

/// Heat that comes and goes doesn't make the ladder flap: one too quick to outlast a hold never
/// brings a rung back, and one that does stretches the holds until it can't.
#[test]
fn heat_that_comes_and_goes_does_not_flap() {
    use ThermalState::*;
    // Light 2 s, Nominal 2 s, for ten minutes: down once and held.
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    let flicker = run(&mut ladder, 0.0, 600.0, |t| {
        (if ((t / 2.0) as u64).is_multiple_of(2) { Light } else { Nominal }, Pressure::Unknown)
    });
    assert_eq!(depths(&flicker), [1]);

    // Light 5 s in every 23: the first cool spell outlasts the 10 s hold, the next can't outlast 20.
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    let waves =
        run(&mut ladder, 0.0, 600.0, |t| (if t % 23.0 < 5.0 { Light } else { Nominal }, Pressure::Unknown));
    assert_eq!(depths(&waves), [1, 0, 1], "{waves:?}");
    assert_eq!(ladder.stats().backoff, 2);
    // Five minutes at the top once the heat stops: the holds are their own length again.
    run(&mut ladder, 600.0, 950.0, |_| (Nominal, Pressure::Unknown));
    assert_eq!((ladder.state().depth, ladder.stats().backoff), (0, 1));

    // The device swinging between Moderate and Severe holds the cap for as long as it does.
    let mut ladder = Ladder::new(&tier(TierId::DesktopHigh));
    let swing = run(&mut ladder, 0.0, 600.0, |t| {
        (if ((t / 20.0) as u64).is_multiple_of(2) { Severe } else { Moderate }, Pressure::Unknown)
    });
    assert_eq!(depths(&swing), [5], "the cap's 60 s hold outlasts every cool spell");
}

/// A GPU in a loop with dynamic resolution: time per frame is a fixed part plus a part per scene
/// pixel, GTAO shed saves 13% of the latter (T0: 12–14% of Desktop-Low's frame), and the frame-rate
/// cap stretches the budget. The ladder reads only what the controller says.
struct Gpu {
    controller: DynamicResolution,
    tier: QualityTier,
    frame: u64,
    timing: FrameTiming,
    times: Vec<Duration>,
}

impl Gpu {
    const PIXELS: f32 = 1920.0 * 1080.0;

    fn new(tier: QualityTier) -> Self {
        let mut controller = DynamicResolution::new(tier.resolution_budget(), true);
        controller.set_enabled(true);
        Self {
            controller,
            tier,
            frame: 1,
            timing: FrameTiming { frame: 1, ..FrameTiming::default() },
            times: vec![Duration::ZERO],
        }
    }

    /// Runs frames at the tier's capped rate from `from` to `to` seconds under `load` (a multiple
    /// of a frame of 1 ms fixed and 13 ms of pixels at scale 1), and returns the ladder's moves.
    fn run(&mut self, ladder: &mut Ladder, from: f64, to: f64, load: impl Fn(f64) -> f32) -> Moves {
        let mut moves = Vec::new();
        let mut now = from;
        while now < to {
            let state = ladder.state();
            let rate = state.frame_rate.unwrap_or(self.tier.frame_rate);
            let pressure = self.controller.pressure();
            if let Some(step) = ladder.update(secs(now), &ThermalReading::default(), pressure, None) {
                moves.push((secs(now), step.to.depth, step.cause));
                if step.to.frame_rate != step.from.frame_rate {
                    let rate = step.to.frame_rate.unwrap_or(self.tier.frame_rate);
                    self.controller.set_budget(self.tier.resolution_budget_at(rate));
                }
            }
            let state = ladder.state();
            self.controller.set_ceiling(state.scale);
            let factor = self.controller.update(&self.timing, Self::PIXELS);
            let shed = if state.shed.contains(OptionalPass::Gtao) { 0.87 } else { 1.0 };
            let ms = load(now) * (1.0 + 13.0 * factor * factor * shed);
            self.times.push(Duration::from_secs_f32(ms / 1000.0));
            // GPU timings come back two frames late.
            let measured = self.frame.checked_sub(1).filter(|&frame| frame >= 1);
            self.frame += 1;
            self.timing = FrameTiming {
                frame: self.frame,
                gpu: measured.map(|frame| (frame, self.times[frame as usize])),
                frame_time: Duration::ZERO,
            };
            now += 1.0 / f64::from(rate);
        }
        moves
    }
}

/// Dynamic resolution at Desktop-Low's floor and over budget presses the ladder a rung at a time,
/// skipping the scales it already renders under; once the load falls the rungs come back.
#[test]
fn pressure_takes_the_rungs_dynamic_resolution_cannot() {
    let tier = tier(TierId::DesktopLow);
    let mut ladder = Ladder::new(&tier);
    let mut gpu = Gpu::new(tier);
    // 11.2 ms at scale 1, inside the 14 ms budget: nothing moves.
    assert!(gpu.run(&mut ladder, 0.0, 60.0, |_| 0.8).is_empty());
    assert_eq!(gpu.controller.factor(), 1.0);
    // Twice that: 16.2 ms at the 0.7 floor. The passes go (skipping 0.85), still 14.2 ms, then the
    // coarser levels (which this model's frame doesn't price, so it stays over), then the cap
    // (skipping 0.7), whose 28 ms frame holds it.
    let overload = gpu.run(&mut ladder, 60.0, 300.0, |_| 2.2);
    assert_eq!(depths(&overload), [2, 4, 5], "{overload:?}");
    assert!(overload.iter().all(|&(_, _, cause)| cause == Cause::Pressure));
    assert!(overload.windows(2).all(|pair| pair[1].0 - pair[0].0 >= PRESSURE_DWELL), "{overload:?}");
    assert!(overload[2].0 < secs(70.0), "within ten seconds of the load: {overload:?}");
    assert_eq!(ladder.state().frame_rate, Some(30));
    // The load falls back: the cap after 60 s, then a rung each 10 s, back to the top.
    let calm = gpu.run(&mut ladder, 300.0, 600.0, |_| 0.8);
    assert_eq!(depths(&calm), [4, 3, 2, 1, 0], "{calm:?}");
    assert!(calm[0].0 >= secs(360.0) && calm[4].0 < secs(430.0), "{calm:?}");
    assert_eq!(ladder.state(), LadderState::TOP);
    assert_eq!(gpu.controller.factor(), 1.0);
}

/// A load that fits only with the passes shed: the ladder sheds them and stays, since a GPU at its
/// floor without slack holds every rung, rather than bringing them back to press again.
#[test]
fn a_load_that_fits_one_rung_down_stays_there() {
    let tier = tier(TierId::DesktopLow);
    let mut ladder = Ladder::new(&tier);
    let mut gpu = Gpu::new(tier);
    // 14.7 ms at the 0.7 floor, 13.4 ms with GTAO shed.
    let moves = gpu.run(&mut ladder, 0.0, 600.0, |_| 2.0);
    assert_eq!(depths(&moves), [2], "{moves:?}");
    let Pressure::Within(share) = gpu.controller.pressure() else {
        panic!("{:?}", gpu.controller.pressure())
    };
    assert!(share > LOW_WATER, "no room for GTAO back: {share}");
}

/// Mobile-Low's 0.75 is a rung under its dynamic floor: heat holds the scale there, with dynamic
/// resolution on or off.
#[test]
fn a_scale_under_the_floor_holds_the_scale_there() {
    let tier = tier(TierId::MobileLow);
    let mut controller = DynamicResolution::new(tier.resolution_budget(), true);
    let timing = FrameTiming { frame: 1, ..FrameTiming::default() };
    controller.set_ceiling(0.75);
    assert_eq!(controller.update(&timing, 1.0e6), 0.75, "off, at the ceiling");
    controller.set_enabled(true);
    assert_eq!(controller.update(&timing, 1.0e6), 0.75, "on, held under its 0.85 floor");
    controller.set_ceiling(1.0);
    controller.set_enabled(false);
    assert_eq!(controller.update(&timing, 1.0e6), 1.0);
}

/// A lowered tier starts where the one it left stopped, climbs back, and once calm at its top for a
/// minute asks for the tier it came from.
#[test]
fn a_lowered_tier_climbs_back_and_asks_for_the_tier_it_left() {
    use ThermalState::*;
    let mut high = Ladder::new(&tier(TierId::MobileHigh));
    run(&mut high, 0.0, 1.0, |_| (Critical, Pressure::Unknown));
    assert_eq!(high.tier_request(), Some(TierId::MobileLow));
    // The game takes it at a pause, still hot.
    let mut low = Ladder::entered(&tier(TierId::MobileLow), &high, Some(TierId::MobileHigh), secs(5.0));
    assert_eq!(low.state(), LadderState::of(&tier(TierId::MobileLow).ladder));
    assert_eq!(low.tier_request(), None);
    assert!(run(&mut low, 5.0, 20.0, |_| (Critical, Pressure::Unknown)).is_empty());
    // Cool: each rung after 10 s, then a minute at the top before it asks.
    let moves = run(&mut low, 20.0, 200.0, |_| (Nominal, Pressure::Unknown));
    assert_eq!(depths(&moves), [3, 2, 1, 0]);
    assert_eq!(moves[3].0, secs(60.0));
    assert_eq!(low.tier_request(), Some(TierId::MobileHigh));
    // Warm again and it stops asking.
    run(&mut low, 200.0, 201.0, |_| (Light, Pressure::Unknown));
    assert_eq!(low.tier_request(), None);
}

#[test]
fn forced_depths_hold_whatever_the_heat() {
    let mut ladder = Ladder::new(&tier(TierId::DesktopHigh));
    let step = ladder.update(secs(0.0), &reading(ThermalState::Critical), Pressure::Unknown, Some(2));
    assert_eq!(step.map(|step| (step.to.depth, step.cause)), Some((2, Cause::Forced)));
    assert_eq!(ladder.update(secs(1.0), &reading(ThermalState::Critical), Pressure::Unknown, Some(2)), None);
    // Past the bottom is the bottom.
    ladder.update(secs(2.0), &ThermalReading::default(), Pressure::Unknown, Some(99));
    assert_eq!(ladder.state().depth, 6);
    // Let go, a cool device climbs as usual.
    let moves = run(&mut ladder, 3.0, 300.0, |_| (ThermalState::Nominal, Pressure::Unknown));
    assert_eq!(depths(&moves), [5, 4, 3, 2, 1, 0]);
}

/// As [`run`], each frame drawing no world.
fn run_held(ladder: &mut Ladder, from: f64, to: f64, state: ThermalState) -> Moves {
    let mut moves = Vec::new();
    for tenths in (from * 10.0).round() as u64..(to * 10.0).round() as u64 {
        let now = Duration::from_millis(tenths * 100);
        if let Some(step) = ladder.hold(now, &reading(state), None) {
            moves.push((now, step.to.depth, step.cause));
        }
    }
    moves
}

/// M6 Z3: frames that draw no world take no rung and give none back, however long they go on: the pressure and the
/// holds carry on from where they were. Heat is followed through them.
#[test]
fn frames_that_draw_no_world_move_only_for_heat() {
    use ThermalState::{Moderate, Nominal};
    let mut ladder = Ladder::new(&tier(TierId::DesktopHigh));
    // Pressed for a second of the two it takes, a minute held, and the other second.
    assert_eq!(run(&mut ladder, 0.0, 1.0, |_| (Nominal, Pressure::Over(0.7))), []);
    assert_eq!(run_held(&mut ladder, 1.0, 61.0, Nominal), []);
    let pressed = run(&mut ladder, 61.0, 63.0, |_| (Nominal, Pressure::Over(0.7)));
    assert_eq!(pressed.iter().map(|&(at, ..)| at).collect::<Vec<_>>(), [secs(62.0)]);
    // Calm for five of the ten seconds a rung holds, a minute held, and the rest of them.
    let room = |_| (Nominal, Pressure::Within(0.3));
    assert_eq!(run(&mut ladder, 63.0, 68.0, room), []);
    assert_eq!(run_held(&mut ladder, 68.0, 128.0, Nominal), []);
    let depth = ladder.state().depth;
    let climbed = run(&mut ladder, 128.0, 133.5, room);
    assert_eq!(depths(&climbed), [depth - 1]);
    // Heat goes down through a hold, and cooling waits for a frame that draws.
    run(&mut ladder, 133.5, 190.0, room);
    assert_eq!(ladder.state().depth, 0);
    let hot = run_held(&mut ladder, 190.0, 191.0, Moderate);
    assert_eq!(hot, [(secs(190.0), 2, Cause::Heat(Moderate))]);
    assert_eq!(run_held(&mut ladder, 191.0, 300.0, Nominal), []);
}

/// A tier asked for before a pause is still asked for through it, since a pause is where the game takes it.
#[test]
fn a_tier_asked_for_stays_asked_for_through_held_frames() {
    use ThermalState::{Light, Nominal};
    let high = Ladder::new(&tier(TierId::MobileHigh));
    let mut low = Ladder::entered(&tier(TierId::MobileLow), &high, Some(TierId::MobileHigh), Duration::ZERO);
    run(&mut low, 0.0, 200.0, |_| (Nominal, Pressure::Within(0.3)));
    assert_eq!(low.tier_request(), Some(TierId::MobileHigh));
    run_held(&mut low, 200.0, 260.0, Nominal);
    assert_eq!(low.tier_request(), Some(TierId::MobileHigh));
    run_held(&mut low, 260.0, 261.0, Light);
    assert_eq!(low.tier_request(), None, "warm again");
}

#[test]
fn an_immediate_hold_after_tier_entry_excludes_only_the_pause() {
    let calm = reading(ThermalState::Nominal);
    let mut source = Ladder::new(&tier(TierId::MobileHigh));
    source.update(secs(1.0), &calm, Pressure::Unknown, None);
    let mut low = Ladder::entered(&tier(TierId::MobileLow), &source, None, secs(6.0));
    low.hold(secs(7.0), &calm, None);
    let moves = run(&mut low, 7.0, 18.0, |_| (ThermalState::Nominal, Pressure::Unknown));
    assert_eq!(moves, [(secs(17.0), 3, Cause::Calm)]);
}

#[test]
fn a_fixed_size_scaler_recovers_one_effective_rung_per_hold() {
    use ThermalState::{Moderate, Nominal};
    let mut low = Ladder::new(&tier(TierId::MobileLow));
    low.hold_scale(true);
    low.update(Duration::ZERO, &reading(Moderate), Pressure::Unknown, None);
    assert_eq!(low.state().depth, 4);
    let moves = run(&mut low, 0.0, 21.0, |_| (Nominal, Pressure::Unknown));
    assert_eq!(moves, [(secs(10.0), 1, Cause::Calm), (secs(20.0), 0, Cause::Calm)]);
    low.update(secs(21.0), &reading(Moderate), Pressure::Unknown, None);
    assert_eq!(low.state().depth, 4);
    low.hold_scale(false);
    assert_eq!(low.state().scale, 0.75);
    let moves = run(&mut low, 21.0, 42.0, |_| (Nominal, Pressure::Unknown));
    assert_eq!(depths(&moves), [3], "a renewed descent doubles the next hold");
}

/// Runs `ladder`, which tries its rungs again, from `from` to `to` seconds on a GPU that is over while fewer than
/// `needs(seconds)` rungs are taken and paced else.
fn run_needing(ladder: &mut Ladder, from: f64, to: f64, needs: impl Fn(f64) -> usize) -> Moves {
    ladder.try_again(true);
    let mut moves = Vec::new();
    for tenths in (from * 10.0) as u64..(to * 10.0) as u64 {
        let now = tenths as f64 / 10.0;
        let over = ladder.state().depth < needs(now);
        let pressure = if over { Pressure::Over(1.0) } else { Pressure::Paced };
        if let Some(step) = ladder.update(secs(now), &reading(ThermalState::Nominal), pressure, None) {
            moves.push((secs(now), step.to.depth, step.cause));
        }
    }
    moves
}

/// When each move of `moves` was, in whole seconds.
fn seconds(moves: &Moves) -> Vec<u64> {
    moves.iter().map(|&(at, ..)| at.as_secs()).collect()
}

/// A heavy view took every rung of a phone's: in lighter ones each comes back after its hold, and nothing of the load
/// is left for the rungs heat takes later.
#[test]
fn a_phone_tries_the_rungs_a_load_took() {
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    let moves = run_needing(&mut ladder, 0.0, 200.0, |now| if now < 20.0 { 4 } else { 0 });
    assert_eq!(depths(&moves), [1, 2, 3, 4, 3, 2, 1, 0], "{moves:?}");
    // From the first frame in time at the last rung, eight seconds in.
    assert_eq!(seconds(&moves)[4..], [38, 68, 98, 128], "{moves:?}");
    assert_eq!(ladder.stats().backoff, 1);
    let hot = |now: f64| if now < 205.0 { ThermalState::Moderate } else { ThermalState::Nominal };
    let moves = run(&mut ladder, 200.0, 300.0, |now| (hot(now), Pressure::Paced));
    assert_eq!(seconds(&moves), [200, 215, 225], "{moves:?}");

    // Mobile-High's cap holds a minute, and one that doesn't try stays where the load took it.
    let mut ladder = Ladder::new(&tier(TierId::MobileHigh));
    let moves = run_needing(&mut ladder, 0.0, 300.0, |now| if now < 20.0 { 5 } else { 0 });
    assert_eq!(depths(&moves), [1, 2, 3, 4, 5, 4, 3, 2, 1, 0], "{moves:?}");
    assert_eq!(seconds(&moves)[5..], [70, 100, 130, 160, 190], "{moves:?}");
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    run_needing(&mut ladder, 0.0, 20.0, |_| 4);
    ladder.try_again(false);
    assert!(run(&mut ladder, 20.0, 3600.0, |_| (ThermalState::Nominal, Pressure::Paced)).is_empty());
}

/// A load that goes on needing a rung: the tries fail, further and further apart, and never end in a deeper rung.
#[test]
fn a_rung_the_load_needs_is_tried_ever_less_often() {
    for (id, needs, holds) in
        [(TierId::MobileLow, 2, [30, 60, 120, 240]), (TierId::MobileHigh, 5, [60, 120, 240, 480])]
    {
        let mut ladder = Ladder::new(&tier(id));
        let moves = run_needing(&mut ladder, 0.0, 7200.0, |_| needs);
        let tries: Vec<_> = moves[needs..].chunks(2).collect();
        assert!(tries.iter().all(|pair| pair[0].1 == needs - 1), "{moves:?}");
        assert!(tries.iter().filter(|pair| pair.len() == 2).all(|pair| pair[1].1 == needs), "{moves:?}");
        let mut last = moves[needs - 1].0;
        for (index, pair) in tries.iter().enumerate() {
            let waited = (pair[0].0 - last).as_secs_f64();
            let hold = f64::from(holds[index.min(3)]);
            assert!((hold..hold + 0.5).contains(&waited), "{id:?}, try {index}: {waited}");
            last = pair.last().unwrap().0;
        }
        assert_eq!(ladder.stats().backoff, MAX_BACKOFF);
    }
}

/// A heavy view that comes back fails one try, however many rungs it takes, and only within the last one's hold. Once
/// the waits have grown, each rung that stands halves the next.
#[test]
fn a_heavy_view_that_comes_back_fails_one_try() {
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    let heavy = |now: f64| now < 20.0 || (140.0..160.0).contains(&now);
    let moves = run_needing(&mut ladder, 0.0, 160.0, |now| if heavy(now) { 4 } else { 0 });
    assert_eq!(depths(&moves), [1, 2, 3, 4, 3, 2, 1, 0, 1, 2, 3, 4], "{moves:?}");
    assert_eq!(ladder.stats().backoff, 2);
    let back = run_needing(&mut ladder, 160.0, 400.0, |_| 0);
    let waits: Vec<_> = seconds(&back).windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert_eq!((depths(&back), waits), (vec![3, 2, 1, 0], vec![30, 30, 30]), "{back:?}");
    assert_eq!(back[0].0.as_secs(), moves[11].0.as_secs() + 60);
    // Back 40 s after the last rung stood its 30: that is a new load.
    let since = back[3].0.as_secs_f64() + 40.0;
    run_needing(&mut ladder, 400.0, 420.0, |now| if now > since { 4 } else { 0 });
    assert_eq!((ladder.state().depth, ladder.stats().backoff), (4, 1));

    // Tries that failed three times, and then room.
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    run_needing(&mut ladder, 0.0, 600.0, |_| 4);
    assert_eq!(ladder.stats().backoff, MAX_BACKOFF);
    let back = run_needing(&mut ladder, 600.0, 1400.0, |_| 0);
    let waits: Vec<_> = seconds(&back).windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert_eq!((back.last().unwrap().1, waits), (0, vec![120, 60, 30]), "{back:?}");
}

/// A rung tried after a longer wait is on trial as long, for a load; heat that comes back in that time fails nothing.
#[test]
fn a_try_is_on_trial_as_long_as_its_hold() {
    for (heat, backoff) in [(false, 8), (true, 4)] {
        let mut ladder = Ladder::new(&tier(TierId::MobileLow));
        let mut now = 0.0;
        // Two tries that fail, and a third, two minutes later, that stands for one.
        for _ in 0..300 {
            if ladder.stats().backoff < 4 {
                run_needing(&mut ladder, now, now + 1.0, |_| 4);
                now += 1.0;
            }
        }
        run_needing(&mut ladder, now, now + 10.0, |_| 4);
        let rise = run_needing(&mut ladder, now + 10.0, now + 135.0, |_| 0);
        assert_eq!((depths(&rise), ladder.stats().backoff), (vec![3], 4), "{rise:?}");
        now = rise[0].0.as_secs_f64().round() + 50.0;
        run_needing(&mut ladder, rise[0].0.as_secs_f64() + 0.1, now, |_| 0);
        if heat {
            run(&mut ladder, now, now + 5.0, |_| (ThermalState::Severe, Pressure::Paced));
        } else {
            run_needing(&mut ladder, now, now + 5.0, |_| 4);
        }
        assert_eq!((ladder.state().depth, ladder.stats().backoff), (4, backoff), "heat {heat}");
    }
}

/// What a load needed of a hotter phone is not tried by the frames of a cooler one.
#[test]
fn a_try_while_cool_says_nothing_of_a_hotter_phone() {
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    run_needing(&mut ladder, 0.0, 6.0, |_| 2);
    let hot = |_: f64| (ThermalState::Light, Pressure::Over(1.0));
    run(&mut ladder, 6.0, 11.0, hot);
    assert_eq!(ladder.state().depth, 4);
    run_needing(&mut ladder, 11.0, 200.0, |_| 0);
    assert_eq!(ladder.state().depth, 0);
    let cooling = |now: f64| if now < 205.0 { ThermalState::Moderate } else { ThermalState::Light };
    let moves = run(&mut ladder, 200.0, 300.0, |now| (cooling(now), Pressure::Paced));
    assert_eq!((depths(&moves), seconds(&moves)), (vec![2, 1], vec![200, 235]), "{moves:?}");
}

/// A rung tried while warm is tried for a cooler phone too: heat's own come back after their usual hold.
#[test]
fn a_try_while_warm_counts_for_a_cooler_phone() {
    use ThermalState::{Light, Moderate};
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    run_needing(&mut ladder, 0.0, 10.0, |_| 2);
    let moves = run(&mut ladder, 10.0, 60.0, |_| (Light, Pressure::Paced));
    assert_eq!((depths(&moves), seconds(&moves)), (vec![1], vec![34]), "{moves:?}");
    let heat = |now: f64| if now < 75.0 { Moderate } else { Light };
    let moves = run(&mut ladder, 70.0, 90.0, |now| (heat(now), Pressure::Paced));
    assert_eq!((depths(&moves), seconds(&moves)), (vec![2, 1], vec![70, 85]), "{moves:?}");
}

/// Tries that failed stretch the next ones alone: the rungs heat takes come back after their usual holds. Heat that
/// comes and goes stretches the holds of tries too.
#[test]
fn failed_tries_do_not_slow_heats_rungs() {
    let mut ladder = Ladder::new(&tier(TierId::MobileHigh));
    run_needing(&mut ladder, 0.0, 1800.0, |_| 1);
    assert_eq!((ladder.state().depth, ladder.stats().backoff), (1, MAX_BACKOFF));
    let heat = |now: f64| if now < 1860.0 { ThermalState::Severe } else { ThermalState::Nominal };
    let moves = run(&mut ladder, 1800.0, 2300.0, |now| (heat(now), Pressure::Paced));
    assert_eq!(depths(&moves), [5, 4, 3, 2, 1, 0], "{moves:?}");
    assert_eq!(seconds(&moves), [1800, 1920, 1930, 1940, 1950, 2190], "{moves:?}");
    // Five minutes at the top end that.
    let calm = |_: f64| (ThermalState::Nominal, Pressure::Paced);
    run(&mut ladder, 2300.0, 2489.0, calm);
    assert_eq!(ladder.stats().backoff, MAX_BACKOFF);
    run(&mut ladder, 2489.0, 2495.0, calm);
    assert_eq!(ladder.stats().backoff, 1);

    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    ladder.try_again(true);
    let mut now = 0.0;
    for hold in [10.0, 20.0, 40.0] {
        run(&mut ladder, now, now + 5.0, |_| (ThermalState::Light, Pressure::Paced));
        run(&mut ladder, now + 5.0, now + hold + 6.0, |_| (ThermalState::Nominal, Pressure::Paced));
        assert_eq!(ladder.state().depth, 0);
        now += hold + 6.0;
    }
    let moves = run_needing(&mut ladder, now, now + 100.0, |at| if at < now + 5.0 { 1 } else { 0 });
    assert_eq!((depths(&moves), seconds(&moves)[1] - seconds(&moves)[0]), (vec![1, 0], 80), "{moves:?}");
    assert_eq!(ladder.stats().backoff, MAX_BACKOFF);
}

/// Rungs that came back on room and that the load took again stretch the tries' holds from ten seconds, not from the
/// cap's minute: 60 fps is back after 80 s, not eight minutes.
#[test]
fn a_cap_is_tried_soon_after_room_that_came_and_went() {
    let mut ladder = Ladder::new(&tier(TierId::MobileHigh));
    ladder.try_again(true);
    run_needing(&mut ladder, 0.0, 5.0, |_| 1);
    let mut now = 5.0;
    for (hold, backoff) in [(10.0, 2), (20.0, 4), (40.0, 8)] {
        run(&mut ladder, now, now + hold + 1.0, |_| (ThermalState::Nominal, Pressure::Within(0.1)));
        assert_eq!(ladder.state().depth, 0);
        run_needing(&mut ladder, now + hold + 1.0, now + hold + 6.0, |_| 1);
        assert_eq!((ladder.state().depth, ladder.backoff, ladder.try_backoff), (1, backoff, 1));
        now += hold + 6.0;
    }
    let moves = run_needing(&mut ladder, now, now + 120.0, |at| if at < now + 10.0 { 5 } else { 0 });
    assert_eq!(
        (depths(&moves), seconds(&moves)[4] - seconds(&moves)[3]),
        (vec![2, 3, 4, 5, 4], 80),
        "{moves:?}"
    );
}

/// A rung that comes back on room ends the trial of the one before: the load that takes it fails no try.
#[test]
fn room_after_a_try_ends_the_trial() {
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    let tried = run_needing(&mut ladder, 0.0, 40.0, |now| if now < 10.0 { 2 } else { 0 });
    assert_eq!((depths(&tried), seconds(&tried)[2]), (vec![1, 2, 1], 34), "{tried:?}");
    let room = run(&mut ladder, 40.0, 51.0, |_| (ThermalState::Nominal, Pressure::Within(0.1)));
    assert_eq!((depths(&room), seconds(&room)), (vec![0], vec![50]), "{room:?}");
    run_needing(&mut ladder, 51.0, 56.0, |_| 1);
    assert_eq!((ladder.state().depth, ladder.backoff, ladder.try_backoff), (1, 2, 1));
}

/// A frame of room amid paced ones brings nothing back early; room that lasts does, and a rung it brought back that the
/// load takes again stretches room's holds, not those of tries.
#[test]
fn a_frame_of_room_is_no_hold() {
    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    run_needing(&mut ladder, 0.0, 5.0, |_| 1);
    assert_eq!(ladder.state().depth, 1);
    let blinks = |now: f64| {
        if ((now * 10.0) as u64).is_multiple_of(30) { Pressure::Within(0.1) } else { Pressure::Paced }
    };
    let moves = run(&mut ladder, 5.0, 60.0, |now| (ThermalState::Nominal, blinks(now)));
    assert_eq!((depths(&moves), seconds(&moves)), (vec![0], vec![32]), "{moves:?}");

    let mut ladder = Ladder::new(&tier(TierId::MobileLow));
    ladder.try_again(true);
    let load = |now: f64| match now {
        now if now < 2.1 || (20.0..22.1).contains(&now) => Pressure::Over(1.0),
        _ => Pressure::Within(0.1),
    };
    let moves = run(&mut ladder, 0.0, 60.0, |now| (ThermalState::Nominal, load(now)));
    assert_eq!((depths(&moves), seconds(&moves)), (vec![1, 0, 1, 0], vec![2, 12, 22, 42]), "{moves:?}");
    let moves = run_needing(&mut ladder, 100.0, 150.0, |now| if now < 105.0 { 1 } else { 0 });
    assert_eq!((depths(&moves), seconds(&moves)), (vec![1, 0], vec![102, 132]), "{moves:?}");

    // A GPU whose own times say the rung wouldn't fit is not asked to try.
    run_needing(&mut ladder, 200.0, 205.0, |_| 1);
    let full = |_: f64| (ThermalState::Nominal, Pressure::Within(0.95));
    assert_eq!((run(&mut ladder, 205.0, 900.0, full).len(), ladder.state().depth), (0, 1));
}

/// A lower tier a load took climbs back to its own top and stays: only heat's asks for the tier above again, whatever
/// load it met since.
#[test]
fn a_tier_a_load_took_is_not_asked_back() {
    let (high, low) = (tier(TierId::MobileHigh), tier(TierId::MobileLow));
    let mut ladder = Ladder::new(&high);
    let moves = run_needing(&mut ladder, 0.0, 60.0, |_| 6);
    assert_eq!((moves.len(), ladder.tier_request()), (6, Some(TierId::MobileLow)), "{moves:?}");
    let mut lower = Ladder::entered(&low, &ladder, Some(TierId::MobileHigh), secs(60.0));
    let moves = run_needing(&mut lower, 60.0, 3600.0, |_| 0);
    assert_eq!((depths(&moves), lower.tier_request()), (vec![3, 2, 1, 0], None), "{moves:?}");

    let mut hot = Ladder::new(&high);
    hot.try_again(true);
    run(&mut hot, 0.0, 60.0, |_| (ThermalState::Critical, Pressure::Paced));
    assert_eq!(hot.tier_request(), Some(TierId::MobileLow));
    let mut lower = Ladder::entered(&low, &hot, Some(TierId::MobileHigh), secs(60.0));
    let mut after_a_load = lower.clone();
    run_needing(&mut lower, 60.0, 600.0, |_| 0);
    assert_eq!(lower.tier_request(), Some(TierId::MobileHigh));
    // A heavy view the lower tier met later was not what took the higher one.
    run_needing(&mut after_a_load, 60.0, 600.0, |now| if (92.0..96.0).contains(&now) { 4 } else { 0 });
    assert_eq!((after_a_load.state().depth, after_a_load.tier_request()), (0, Some(TierId::MobileHigh)));

    // Nor does a load that took it from a hot phone hold it once a cool one meets another.
    let mut hot = Ladder::new(&high);
    run(&mut hot, 0.0, 60.0, |_| (ThermalState::Severe, Pressure::Over(1.0)));
    assert_eq!(hot.tier_request(), Some(TierId::MobileLow));
    let mut lower = Ladder::entered(&low, &hot, Some(TierId::MobileHigh), secs(60.0));
    run_needing(&mut lower, 60.0, 600.0, |now| if (92.0..96.0).contains(&now) { 4 } else { 0 });
    assert_eq!((lower.state().depth, lower.tier_request()), (0, Some(TierId::MobileHigh)));

    // The waits that failed tries stretched stay so in the tier the game takes.
    let mut failed = Ladder::new(&high);
    run_needing(&mut failed, 0.0, 1800.0, |_| 1);
    let lower = Ladder::entered(&low, &failed, None, secs(1800.0));
    assert_eq!((lower.backoff, lower.try_backoff), (1, MAX_BACKOFF));

    // A lower tier the game never took is let go like a rung.
    run_needing(&mut ladder, 60.0, 80.0, |_| 0);
    assert_eq!((ladder.state().depth, ladder.tier_request()), (5, None));
}
