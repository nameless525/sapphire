//! The thermal ladder (M4 T2; spec §6.3, m4-plan §3 "The ladder"): what a tier gives up, in order, when
//! the device runs hot or the GPU can't hold the tier's budget, and when it takes each back.
//!
//! # Rungs
//!
//! A tier's rungs are data, `ladder` in `tiers.ron` ([`Rung`]), and spend what the look can spare first.
//! Each holds what the rungs above it hold ([`LadderState`]): at depth 2 a desktop renders at most 0.85 of
//! its base scale *and* sheds its optional passes. Five kinds:
//!
//! - [`Rung::Scale`]: the render scale at most this fraction of the base. Dynamic resolution works below it
//!   ([`DynamicResolution::set_ceiling`](super::DynamicResolution::set_ceiling)), and a scale under the
//!   tier's dynamic floor holds there: Mobile-Low's 0.75 is a rung only.
//! - [`Rung::Shed`]: optional passes off, each one step ([`OptionalPass`]), in place:
//!   [`Renderer::set_shed`](crate::Renderer::set_shed) changes no pipeline, so a rung builds nothing.
//!   GTAO keeps the environment's pipelines and reads an open stand-in, its passes skipped; a bloom level
//!   fewer draws a shorter chain with the same pipelines; the sky's face rate is a schedule. The cirrus and
//!   the wind levels aren't rungs (m4-plan §3: T0 measured no saving from either, and stilled leaves
//!   show), and a ladder can't hold them: only a new renderer sheds them, the wind levels being pipeline
//!   constants.
//! - [`Rung::LodBias`]: levels of detail coarser by this much on the tier's bias (M5 D4, the `levels`
//!   module): [`Renderer::set_rung_lod_bias`](crate::Renderer::set_rung_lod_bias) builds nothing and
//!   allocates nothing, and the frames apply it a 32nd of a doubling at a time, either way, so the levels
//!   move through their hysteresis as a slow step of the camera moves them, never half the view on one
//!   frame. Every tier lists it last before its frame-rate cap: what it saves is triangles and vertices,
//!   unmeasured until the zones' meshes have levels (m5-plan D6), and what it costs is pops a little
//!   nearer, which show less than a halved frame rate and more than a scale or a pass.
//! - [`Rung::FrameRate`]: frames per second at most, which the platform paces to; dynamic resolution's
//!   budgets stretch to the longer frame ([`QualityTier::resolution_budget_at`]).
//! - [`Rung::Tier`]: a lower tier, the last rung. The ladder only asks: a tier change makes a new renderer,
//!   so the game takes it at a pause or a wipe, never in a fight
//!   ([`Quality::take_tier_request`](super::Quality::take_tier_request)). The new tier's ladder starts at its deepest rung short of a tier, since everything above was already given,
//!   and climbs back as its holds allow; at its top and calm for [`TIER_HOLD`] it asks for the tier it came
//!   from, which starts the same way.
//!
//! No rung touches the character family, the outlines, the ramps or the grade.
//!
//! # Going down
//!
//! - **Heat** ([`heat`]): the OS's state, Android's headroom forecast and iOS's Low Power Mode, as one level
//!   on Android's scale. `Light` asks for the first rung, `Moderate` the first two, `Severe` every rung
//!   short of a tier, and `Critical` all of them. Heat goes straight to its depth: Google's guide says to
//!   cut load "immediately" from a forecast of 0.95 (below).
//! - **Pressure:** dynamic resolution at its lowest scale and still over its budget
//!   ([`Pressure::Over`], [`DynamicResolution::pressure`](super::DynamicResolution::pressure)). Held for
//!   [`PRESSURE_DWELL`] it takes one more rung, skipping a scale the controller already renders at or
//!   below or a frame rate the player's cap already holds, and waits as long again before the next, so each
//!   rung's saving shows in the timings first.
//!   Desktops, which report no heat, go down the ladder only this way. While dynamic resolution
//!   is off, as a desktop's player starts, there's none.
//!
//! # Coming back
//!
//! One effective rung at a time. A fixed-size scaler skips scale rungs on the way back as it does on
//! descent. Recovery runs only while heat asks for less than the ladder holds and the GPU has room for the
//! rung back: the frame under dynamic resolution's low-water mark (85% of its budget) at the budget the
//! rung above would give it, twice as long a frame under a 30 fps cap as at 60 ([`Pressure::Within`];
//! the same under a cap of the player's that holds anyway, [`Ladder::cap_rate`]), or nothing measured
//! (dynamic resolution off). The hold is measured from the later of the last change
//! and the moment both became true: [`HOLD`] (10 s) for most rungs, [`FRAME_RATE_HOLD`] (60 s) for a
//! frame-rate cap, which shows the most when it goes and comes. A load that only fits the rung below
//! stays there rather than coming back to press again. A device that times no GPU passes can't say what
//! room it has ([`Pressure::Paced`]), nor can a phone whose GPU makes no frame late, as its clock may be lowered
//! to its pace, unless its times show the room even so. There each rung comes back once it has held, but for those
//! pressure took: they stay while the device is as hot as it was then, or hotter, so a rung the load
//! needs is tried once and not again and again. For [`REDESCENT_WINDOW`] after a rung comes back so, misses
//! no more than [`MISS_GAP`] apart press as one: a phone just past its limit misses now and then, never for
//! long, and stood without a miss before.
//!
//! A phone that times its GPU passes, and so can tell whose fault a late frame is, tries the rungs pressure took
//! again ([`Ladder::try_again`]), since a heavy view may be behind it: one at a time, each after [`TRY_HOLD`] (30 s,
//! and a frame-rate cap after its own 60 s) with no frame late for the GPU. A rung the load takes back within
//! 30 s doubles those times for the next try (and the 30 s with them), up to [`MAX_BACKOFF`] times, and while one
//! stands the next waits half as long. So a load that needs a rung pays for a few seconds of late frames every four
//! minutes, eight under a cap. The holds of the rungs that come back without a try, as heat's do, don't grow with
//! failed ones, but a try waits for at least [`HOLD`] as those holds are stretched (below). A lower tier that pressure
//! asks for is let go of the same way, until the game has taken it; from then on it is held whole, on any device, as
//! trying it would build a renderer each time.
//!
//! A ladder that has to go down again within [`REDESCENT_WINDOW`] of coming up doubles its holds, up to
//! [`MAX_BACKOFF`] times, until it has stood at its top for [`CALM_RESET`]: heat that comes and goes
//! settles a rung lower instead of flapping.
//!
//! # Frames that draw no world
//!
//! A frame held under a modal screen (M6 F7) costs the GPU next to nothing and says nothing of the fight's load, so
//! while dynamic resolution measures, the ladder's clock stands still through it ([`Ladder::hold`]): the pressure and
//! every hold go on from where they were once the world draws again, and no rung comes back for a pause's light
//! frames. Heat that asks for a deeper rung gets it all the same.
//!
//! # Sources
//!
//! Read 2026-11-10 (`research_notes/Ship readiness for M4/thermal.md` has the scout's notes):
//!
//! - developer.android.com/games/optimize/adpf/thermal: a headroom of 1.0 is throttling at `SEVERE`;
//!   at 0.95 "reduce workload immediately"; at 0.85 "reduce workload if possible"; above 1.0 reduce it and
//!   keep it lower until headroom falls. Those three are [`HEADROOM_LIGHT`], [`HEADROOM_MODERATE`] and
//!   [`HEADROOM_SEVERE`]. It gives no hold: quality comes back "once headroom decreases to safer levels".
//! - The holds are thermal.md's ("ours", the scout's): about 10 s below a threshold, and about 60 s before
//!   a frame-rate cap comes off. m4-plan §3 settles them.
//! - Low Power Mode counts as `Severe`, as thermal.md proposes for iOS's `serious`: the player asked the
//!   phone to save power, and the frame-rate cap is what saves it.
//!
//! The controller is pure: time comes in as a [`Duration`] from the app's clock, and nothing here reads
//! the OS. It allocates nothing after it is made.

use std::num::NonZeroU32;
use std::time::Duration;

use bevy_reflect::Reflect;
use sapphire_core::thermal::{ThermalReading, ThermalState};
use serde::{Deserialize, Serialize};

use super::dynamic::LOW_WATER;
use super::{OptionalPass, OptionalPasses, Pressure, QualityTier, TierId};
use crate::MIN_RENDER_SCALE;

/// The hold before a rung comes back (m4-plan §3: "about 10 s").
pub const HOLD: Duration = Duration::from_secs(10);
/// The hold before a frame-rate cap comes off (m4-plan §3: 60 s).
pub const FRAME_RATE_HOLD: Duration = Duration::from_secs(60);
/// How long a lowered tier is calm at its top before it asks for the tier it came from, and before a
/// requested lower tier is given up.
pub const TIER_HOLD: Duration = Duration::from_secs(60);
/// How long dynamic resolution's pressure holds before it takes a rung, and between rungs it takes.
pub const PRESSURE_DWELL: Duration = Duration::from_secs(2);
/// The hold before a rung that pressure took is tried again, on a device that tries ([`Ladder::try_again`]).
pub const TRY_HOLD: Duration = Duration::from_secs(30);
/// Going down again this soon after coming up doubles the holds.
pub const REDESCENT_WINDOW: Duration = Duration::from_secs(30);
/// Paced frames over budget at most this far apart press as one, soon after a rung came back.
pub const MISS_GAP: Duration = Duration::from_millis(500);
/// The holds grow at most this many times.
pub const MAX_BACKOFF: u32 = 8;
/// The holds go back to their own length after this long at the top.
pub const CALM_RESET: Duration = Duration::from_secs(300);
/// Headroom forecasts at or above these count as the state they name (Google's guide, above).
pub const HEADROOM_LIGHT: f32 = 0.85;
pub const HEADROOM_MODERATE: f32 = 0.95;
pub const HEADROOM_SEVERE: f32 = 1.0;
/// The most rungs a tier lists.
pub const MAX_RUNGS: usize = 8;

/// One rung of a tier's ladder (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum Rung {
    /// The render scale at most this fraction of the tier's base scale.
    Scale(f32),
    /// These optional passes off, in place.
    Shed(Vec<OptionalPass>),
    /// Levels of detail coarser: this added to the tier's bias (`lod_bias`), in place (M5 D4).
    LodBias(f32),
    /// Frames per second at most.
    FrameRate(u32),
    /// A lower tier of the same class, at the game's next pause or wipe.
    Tier(TierId),
}

impl Rung {
    /// How long this rung holds once nothing asks for it.
    pub fn hold(&self) -> Duration {
        match self {
            Self::FrameRate(_) => FRAME_RATE_HOLD,
            Self::Tier(_) => TIER_HOLD,
            Self::Scale(_) | Self::Shed(_) | Self::LodBias(_) => HOLD,
        }
    }
}

/// Checks `tier`'s ladder, returning what is wrong.
pub(super) fn validate(tier: &QualityTier) -> Result<(), &'static str> {
    let rungs = &tier.ladder;
    if rungs.len() > MAX_RUNGS {
        return Err("lists more than 8 rungs");
    }
    let mut scale = 1.0;
    let mut shed = OptionalPasses::NONE;
    let mut frame_rate = None;
    let mut lod_bias = None;
    for (index, rung) in rungs.iter().enumerate() {
        match rung {
            Rung::Scale(next) => {
                if !(MIN_RENDER_SCALE..scale).contains(next) {
                    return Err("scales must fall, each within 0.25..1");
                }
                scale = *next;
            }
            Rung::Shed(passes) => {
                if passes.is_empty() {
                    return Err("sheds nothing");
                }
                for &pass in passes {
                    if !pass.in_place() {
                        return Err("sheds a pass only a new renderer can: the cirrus or a wind level");
                    }
                    if shed.contains(pass) {
                        return Err("sheds a pass twice");
                    }
                    shed = shed.with(pass);
                }
            }
            Rung::LodBias(bias) => {
                let total = tier.lod_bias + bias;
                if lod_bias.is_some() || !(*bias > 0.0 && total <= crate::LevelSettings::MAX_BIAS) {
                    return Err("raises the levels' bias more than once, or not by more than 0 within 4");
                }
                lod_bias = Some(*bias);
            }
            Rung::FrameRate(rate) => {
                if frame_rate.is_some() || !(1..tier.frame_rate).contains(rate) {
                    return Err("caps the frame rate more than once, or not below the tier's");
                }
                frame_rate = Some(*rate);
            }
            Rung::Tier(lower) => {
                if lower.class() != tier.id.class() || *lower >= tier.id || index + 1 != rungs.len() {
                    return Err("a tier must be lower, of the same class, and the last rung");
                }
            }
        }
    }
    Ok(())
}

/// What the rungs down to a depth hold together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderState {
    /// Rungs taken, from the top.
    pub depth: usize,
    /// The render scale at most, as a fraction of the base: 1 for none.
    pub scale: f32,
    /// Optional passes off.
    pub shed: OptionalPasses,
    /// What the levels of detail's bias is raised by (M5 D4): 0 for none
    /// ([`Renderer::set_rung_lod_bias`](crate::Renderer::set_rung_lod_bias)).
    pub lod_bias: f32,
    /// A frame-rate cap.
    pub frame_rate: Option<u32>,
    /// A lower tier asked for.
    pub tier: Option<TierId>,
}

impl LadderState {
    /// The ladder's top: everything the tier draws.
    pub const TOP: Self = Self {
        depth: 0,
        scale: 1.0,
        shed: OptionalPasses::NONE,
        lod_bias: 0.0,
        frame_rate: None,
        tier: None,
    };

    /// Apply the parts of a rung that change the renderer in place.
    pub fn apply_to(self, renderer: &mut crate::Renderer) -> Result<(), crate::RenderError> {
        renderer.set_shed(self.shed)?;
        renderer.set_rung_lod_bias(self.lod_bias)
    }

    /// What `rungs` hold together.
    pub fn of(rungs: &[Rung]) -> Self {
        rungs.iter().fold(Self { depth: rungs.len(), ..Self::TOP }, |state, rung| match rung {
            Rung::Scale(scale) => Self { scale: state.scale.min(*scale), ..state },
            Rung::Shed(passes) => {
                Self { shed: passes.iter().fold(state.shed, |shed, &pass| shed.with(pass)), ..state }
            }
            Rung::LodBias(bias) => Self { lod_bias: state.lod_bias + bias, ..state },
            Rung::FrameRate(rate) => {
                Self { frame_rate: Some(state.frame_rate.map_or(*rate, |cap| cap.min(*rate))), ..state }
            }
            Rung::Tier(tier) => Self { tier: Some(*tier), ..state },
        })
    }
}

/// Why the ladder moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// Heat asked for at least this depth.
    Heat(ThermalState),
    /// Dynamic resolution couldn't hold its budget at its lowest scale.
    Pressure,
    /// Nothing asked for the rung through its hold.
    Calm,
    /// `r.rung` holds the ladder at a depth.
    Forced,
}

/// A move of the ladder: what the app applies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderStep {
    pub from: LadderState,
    pub to: LadderState,
    pub cause: Cause,
}

/// The ladder's counters (rule R9).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderStats {
    pub state: LadderState,
    /// Rungs the tier lists.
    pub rungs: usize,
    /// Heat as the last reading gave it.
    pub heat: ThermalState,
    /// Dynamic resolution pressed in the last update.
    pub pressed: bool,
    /// How many times the holds are stretched.
    pub backoff: u32,
    /// Moves since the ladder was made.
    pub steps: u64,
    /// A tier the ladder asks for: a lower one, or the one a lowered tier came from.
    pub tier_request: Option<TierId>,
}

/// Heat on Android's scale, from everything a reading has (see the [module docs](self)): the OS's state,
/// the headroom forecast by Google's thresholds, and Low Power Mode as `Severe`. `Unknown` reads as
/// `Nominal`: a desktop reports no heat.
pub fn heat(reading: &ThermalReading) -> ThermalState {
    let forecast = match reading.headroom {
        Some(headroom) if headroom >= HEADROOM_SEVERE => ThermalState::Severe,
        Some(headroom) if headroom >= HEADROOM_MODERATE => ThermalState::Moderate,
        Some(headroom) if headroom >= HEADROOM_LIGHT => ThermalState::Light,
        _ => ThermalState::Nominal,
    };
    let power = if reading.low_power == Some(true) { ThermalState::Severe } else { ThermalState::Nominal };
    reading.state.max(forecast).max(power)
}

/// The states heat has, each its own index.
const HEATS: usize = ThermalState::Critical as usize + 1;

/// One tier's ladder and where it stands (see the [module docs](self)).
#[derive(Clone, Debug)]
pub struct Ladder {
    rungs: Vec<Rung>,
    /// The tier's own frame rate, which a cap's room is measured against.
    frame_rate: u32,
    /// The player's cap ([`Self::cap_rate`]).
    cap: Option<NonZeroU32>,
    /// The depth pressure last took it to, by the heat then, less the rungs tried again since: paced frames give
    /// nothing back past it, but to try it.
    pressed_to: [usize; HEATS],
    /// Whether it tries those rungs again ([`Self::try_again`]).
    tries: bool,
    /// Rungs before a tier rung.
    soft: usize,
    /// The tier this one was lowered from, which it asks for again once calm.
    lowered_from: Option<TierId>,
    depth: usize,
    state: LadderState,
    heat: ThermalState,
    pressed_since: Option<Duration>,
    /// When a frame was last over budget.
    over_at: Option<Duration>,
    /// When demand fell below the depth.
    calm_since: Option<Duration>,
    /// When the GPU began to show room for the rung above: a frame of it amid paced ones is no hold.
    room_since: Option<Duration>,
    /// When a lowered ladder last stood calm at its top.
    top_since: Option<Duration>,
    changed_at: Option<Duration>,
    rose_at: Option<Duration>,
    backoff: u32,
    /// When the rung that came back last did, if that was a try the load hasn't undone.
    tried_at: Option<Duration>,
    /// What multiplies the holds of tries: a failed one says nothing of heat's rungs.
    try_backoff: u32,
    /// The heats at which pressure had taken this tier, a lower one, when the game entered it.
    tier_pressed: [bool; HEATS],
    raise: Option<TierId>,
    steps: u64,
    clock: HoldClock,
    /// The render scale holds still (MetalFX's temporal scaler, M6 W17a): `Scale` rungs relieve nothing, so heat
    /// passes them and the state holds no scale.
    scale_held: bool,
}

/// The clock a ladder's holds count on: the app's, less the time that passed in frames that drew no world.
#[derive(Clone, Copy, Debug, Default)]
struct HoldClock {
    /// The app's clock at the last frame.
    last: Duration,
    /// The time it stood still for.
    stood: Duration,
}

impl HoldClock {
    /// This clock where the app's says `now`.
    fn at(&self, now: Duration) -> Duration {
        now.saturating_sub(self.stood)
    }

    /// A frame at `now` that counts.
    fn run(&mut self, now: Duration) -> Duration {
        self.last = now;
        self.at(now)
    }

    /// A frame at `now` that doesn't: the clock says what it said.
    fn stand(&mut self, now: Duration) -> Duration {
        self.stood += now.saturating_sub(self.last);
        self.run(now)
    }
}

impl Ladder {
    /// `tier`'s ladder, from the top.
    pub fn new(tier: &QualityTier) -> Self {
        let rungs = &tier.ladder;
        let soft = rungs.iter().take_while(|rung| !matches!(rung, Rung::Tier(_))).count();
        Self {
            rungs: rungs.clone(),
            frame_rate: tier.frame_rate,
            cap: None,
            pressed_to: [0; HEATS],
            tries: false,
            soft,
            lowered_from: None,
            depth: 0,
            state: LadderState::TOP,
            heat: ThermalState::Unknown,
            pressed_since: None,
            over_at: None,
            calm_since: None,
            room_since: None,
            top_since: None,
            changed_at: None,
            rose_at: None,
            backoff: 1,
            tried_at: None,
            try_backoff: 1,
            tier_pressed: [false; HEATS],
            raise: None,
            steps: 0,
            clock: HoldClock::default(),
            scale_held: false,
        }
    }

    /// Paces frames to at most `cap` whatever the rungs hold (the player's, or battery saver's): a frame-rate rung at
    /// or above it changes no budget, so letting it go needs no more room.
    pub fn cap_rate(&mut self, cap: Option<NonZeroU32>) {
        self.cap = cap;
    }

    /// Whether paced frames try the rungs that pressure took again, each after [`TRY_HOLD`]: for a device that knows
    /// which late frames are its GPU's, as only those take a rung back.
    pub fn try_again(&mut self, tries: bool) {
        self.tries = tries;
    }

    /// Holds the render scale still, or lets it go (M6 W17a, [`Quality::follow_renderer`](super::Quality::follow_renderer)):
    /// while held, `Light` and `Moderate` heat count only the rungs that relieve something, and the state's scale is 1.
    pub fn hold_scale(&mut self, held: bool) {
        if held != self.scale_held {
            self.scale_held = held;
            self.state = self.state_at(self.depth);
        }
    }

    /// The state with the first `depth` rungs taken, its scale 1 while the scale is held.
    pub(super) fn state_at(&self, depth: usize) -> LadderState {
        let state = LadderState::of(&self.rungs[..depth]);
        if self.scale_held { LadderState { scale: 1.0, ..state } } else { state }
    }

    /// How deep `count` rungs that relieve something reach, short of a tier: every rung but a held scale.
    fn relieving(&self, count: usize) -> usize {
        let mut depth = 0;
        for _ in 0..count {
            match self.next_saving(depth, 0.0) {
                Some(next) if next <= self.soft => depth = next,
                _ => break,
            }
        }
        depth
    }

    /// The ladder of `tier`, entered at `now` from another ladder, `from`: at the deepest rung short of
    /// a tier, to climb back as the holds allow, with `from`'s stretched holds. `lowered_from` is the
    /// tier to ask for again once calm, if this one is lower.
    pub fn entered(tier: &QualityTier, from: &Self, lowered_from: Option<TierId>, now: Duration) -> Self {
        let mut ladder = Self::new(tier);
        ladder.lowered_from = lowered_from;
        ladder.depth = ladder.soft;
        ladder.state = LadderState::of(&ladder.rungs[..ladder.soft]);
        ladder.clock = from.clock;
        ladder.changed_at = Some(ladder.clock.run(now));
        ladder.rose_at = from.rose_at;
        ladder.backoff = from.backoff;
        ladder.try_backoff = from.try_backoff;
        // A load that took the tier takes all of this one's rungs too, as far as paced frames can say.
        ladder.tier_pressed = from.pressed_to.map(|depth| depth > from.soft);
        ladder.pressed_to = ladder.tier_pressed.map(|pressed| if pressed { ladder.soft } else { 0 });
        ladder
    }

    /// What the rungs taken hold.
    pub fn state(&self) -> LadderState {
        self.state
    }

    pub fn rungs(&self) -> &[Rung] {
        &self.rungs
    }

    /// Its deepest depth in place: the rungs before a lower tier, which only a new renderer takes. Every
    /// depth from the top to here sheds on the renderer it has (`Renderer::set_shed`), which is what a walk
    /// of its rungs holds (M4 H3's).
    pub fn in_place_depth(&self) -> usize {
        self.soft
    }

    /// The tier the ladder asks for: its lower tier at its deepest rung, or, lowered and calm at its top
    /// for [`TIER_HOLD`], the tier it came from. The game takes it at a pause or a wipe.
    pub fn tier_request(&self) -> Option<TierId> {
        self.state.tier.or(self.raise)
    }

    pub fn stats(&self) -> LadderStats {
        LadderStats {
            state: self.state,
            rungs: self.rungs.len(),
            heat: self.heat,
            pressed: self.pressed_since.is_some(),
            backoff: self.backoff.max(self.try_backoff),
            steps: self.steps,
            tier_request: self.tier_request(),
        }
    }

    /// Takes a frame's `reading` at `now` (the app's clock, which only moves forward), and how loaded
    /// dynamic resolution says the GPU is. `forced` holds the ladder at a depth (`r.rung`), clamped to
    /// its rungs. Returns the move, if it moved. Call it once a frame; it allocates nothing.
    pub fn update(
        &mut self,
        now: Duration,
        reading: &ThermalReading,
        pressure: Pressure,
        forced: Option<usize>,
    ) -> Option<LadderStep> {
        let now = self.clock.run(now);
        self.heat = heat(reading);
        self.raise = None;
        if self.backoff.max(self.try_backoff) > 1
            && self.depth == 0
            && self.changed_at.is_none_or(|at| now.saturating_sub(at) >= CALM_RESET)
        {
            (self.backoff, self.try_backoff) = (1, 1);
        }
        if let Some(step) = self.forced_or_hotter(now, forced) {
            return step;
        }
        let heat_depth = self.heat_depth();
        if let Pressure::Over(factor) = pressure {
            self.calm_since = None;
            self.top_since = None;
            self.over_at = Some(now);
            let since = *self.pressed_since.get_or_insert(now);
            let settled = self.changed_at.is_none_or(|at| now.saturating_sub(at) >= PRESSURE_DWELL);
            if now.saturating_sub(since) < PRESSURE_DWELL || !settled {
                return None;
            }
            self.pressed_since = Some(now);
            let next = self.next_saving(self.depth, factor);
            self.pressed_to[self.heat as usize] = next.unwrap_or(self.depth);
            return self.go(next?, now, Cause::Pressure);
        }
        if pressure == Pressure::Paced && self.misses_on_return(now) {
            self.calm_since = None;
            self.top_since = None;
            return None;
        }
        self.pressed_since = None;
        // A GPU without room holds every rung: one back would press again. Paced frames may try.
        let room = self.room(pressure);
        let tries = !room && self.tries && pressure == Pressure::Paced;
        if !room {
            self.room_since = None;
        }
        if !(room || tries) || heat_depth >= self.depth {
            self.calm_since = None;
            self.follow_top(now, heat_depth == 0 && room);
            return None;
        }
        self.top_since = None;
        let fell = *self.calm_since.get_or_insert(now);
        let since = self.changed_at.map_or(fell, |at| fell.max(at));
        let mut hold = self.rungs[self.depth - 1].hold();
        let mut try_backoff = self.try_backoff;
        let elapsed = if tries {
            // The rung tried last stands.
            if self.tried_at.is_some() && self.tried_at == self.changed_at {
                try_backoff = (try_backoff / 2).max(1);
            }
            hold = (HOLD * self.backoff).max(hold.max(TRY_HOLD) * try_backoff);
            now.saturating_sub(since)
        } else {
            hold *= self.backoff;
            now.saturating_sub(since.max(*self.room_since.get_or_insert(now)))
        };
        if elapsed < hold {
            return None;
        }
        self.calm_since = Some(now);
        let mut next = self.depth - 1;
        // Remove any newly exposed, ineffective scale rungs with the saving just released.
        // A later release of the fixed-size scaler must not bring those limits back.
        while self.scale_held && next > heat_depth && matches!(self.rungs[next - 1], Rung::Scale(_)) {
            next -= 1;
        }
        self.tried_at = tries.then_some(now);
        if tries {
            self.try_backoff = try_backoff;
            // At its top a lower tier still knows a load that took it, which holds it whole.
            for (pressed, &tier) in
                self.pressed_to.iter_mut().zip(&self.tier_pressed).take(self.heat as usize + 1)
            {
                *pressed = next.max(usize::from(tier)).min(*pressed);
            }
        }
        self.go(next, now, Cause::Calm)
    }

    /// In place of [`Self::update`], for a frame that draws no world while dynamic resolution measures those that do
    /// (one held under a modal screen): nothing says how loaded the GPU is, so the pressure and every hold stand
    /// still, as if the frame took no time, no rung comes back, and a tier already asked for stays asked for (the
    /// game takes it at such a pause). Heat that asks for a deeper rung still gets it at once.
    pub fn hold(
        &mut self,
        now: Duration,
        reading: &ThermalReading,
        forced: Option<usize>,
    ) -> Option<LadderStep> {
        let now = self.clock.stand(now);
        self.heat = heat(reading);
        let step = self.forced_or_hotter(now, forced)?;
        self.raise = None;
        step
    }

    /// The move to `forced`, or to a deeper rung heat asks for, if either decides the depth: both come before the
    /// pressure, and start its holds and calm's over.
    fn forced_or_hotter(&mut self, now: Duration, forced: Option<usize>) -> Option<Option<LadderStep>> {
        let heat_depth = self.heat_depth();
        let (depth, cause) = match forced {
            Some(depth) => (depth.min(self.rungs.len()), Cause::Forced),
            None if heat_depth > self.depth => (heat_depth, Cause::Heat(self.heat)),
            None => return None,
        };
        self.pressed_since = None;
        self.calm_since = None;
        self.top_since = None;
        Some(self.go(depth, now, cause))
    }

    /// The state whose rate and minimum scale must fit before releasing this rung.
    pub(super) fn above(&self) -> LadderState {
        match self.depth {
            0 => self.state,
            depth => self.state_at(depth - 1),
        }
    }

    /// Whether the GPU has room for the rung above: the frame under the low-water mark at the budget it
    /// would have there, or nothing measured, or paced and no load took this rung at this heat or less.
    pub(super) fn room(&self, pressure: Pressure) -> bool {
        match pressure {
            Pressure::Over(_) => false,
            Pressure::Unknown => true,
            Pressure::Paced => {
                let pressed = self.pressed_to[..=self.heat as usize].iter().max();
                pressed.is_none_or(|&pressed| pressed == 0 || self.depth > pressed)
            }
            Pressure::Within(share) => {
                let cap = self.capped_at();
                let rate = |state: LadderState| state.frame_rate.unwrap_or(self.frame_rate).min(cap) as f32;
                share * rate(self.above()) / rate(self.state) <= LOW_WATER
            }
        }
    }

    /// A rung came back a short while ago, and a frame missed so lately that a paced one doesn't end the press.
    fn misses_on_return(&self, now: Duration) -> bool {
        let within = |at: Option<Duration>, window| at.is_some_and(|at| now.saturating_sub(at) < window);
        self.pressed_since.is_some()
            && within(self.rose_at, REDESCENT_WINDOW)
            && within(self.over_at, MISS_GAP)
    }

    /// The depth heat asks for.
    fn heat_depth(&self) -> usize {
        match self.heat {
            ThermalState::Unknown | ThermalState::Nominal => 0,
            ThermalState::Light if self.scale_held => self.relieving(1),
            ThermalState::Moderate if self.scale_held => self.relieving(2),
            ThermalState::Light => self.soft.min(1),
            ThermalState::Moderate => self.soft.min(2),
            ThermalState::Severe => self.soft,
            ThermalState::Critical => self.rungs.len(),
        }
    }

    /// The depth past `from` whose last rung saves something while dynamic resolution renders at
    /// `factor`: a scale at or above it changes nothing, nor does a frame rate the player's cap holds already.
    fn next_saving(&self, from: usize, factor: f32) -> Option<usize> {
        let index = (from..self.rungs.len()).find(|&index| match self.rungs[index] {
            Rung::Scale(scale) => scale < factor,
            Rung::FrameRate(rate) => rate < self.capped_at(),
            _ => true,
        })?;
        Some(index + 1)
    }

    /// The player's cap in frames a second, past any rate without one.
    fn capped_at(&self) -> u32 {
        self.cap.map_or(u32::MAX, NonZeroU32::get)
    }

    /// A lowered ladder at its top with nothing asking (`calm`) asks for the tier it came from after
    /// [`TIER_HOLD`].
    fn follow_top(&mut self, now: Duration, calm: bool) {
        let Some(from) = self.lowered_from.filter(|_| calm && self.depth == 0) else {
            self.top_since = None;
            return;
        };
        let since = *self.top_since.get_or_insert(now);
        let since = self.changed_at.map_or(since, |at| since.max(at));
        if now.saturating_sub(since) >= TIER_HOLD * self.backoff {
            self.raise = Some(from);
        }
    }

    fn go(&mut self, depth: usize, now: Duration, cause: Cause) -> Option<LadderStep> {
        if depth == self.depth {
            return None;
        }
        if cause != Cause::Forced {
            if depth > self.depth {
                let within =
                    |at: Option<Duration>, window| at.is_some_and(|at| now.saturating_sub(at) < window);
                // A try fails once, however many rungs the load then takes.
                if cause == Cause::Pressure && within(self.tried_at, TRY_HOLD * self.try_backoff) {
                    self.try_backoff = (self.try_backoff * 2).min(MAX_BACKOFF);
                    (self.tried_at, self.rose_at) = (None, None);
                } else if within(self.rose_at, REDESCENT_WINDOW) {
                    self.backoff = (self.backoff * 2).min(MAX_BACKOFF);
                }
            } else {
                self.rose_at = Some(now);
            }
        }
        let from = self.state;
        self.depth = depth;
        self.state = self.state_at(depth);
        self.changed_at = Some(now);
        self.steps += 1;
        Some(LadderStep { from, to: self.state, cause })
    }
}

#[cfg(test)]
mod tests;
