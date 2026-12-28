//! Weather (M6 W8a; m6-plan §3, "One wind and one weather state"): the [`WeatherSystem`], which chooses
//! the world's weather state each frame and blends a change over seconds of world time, into time of
//! day's look (the states' partial days, [`TimeOfDay::set_weather_blend`]) and a [`WeatherFrame`] for
//! what time of day has no word for (precipitation, wind over the zone's, lightning, the wet shares'
//! targets, temperature, the sea, audio and the environment's groups).
//!
//! The states are a `WeatherDocument` ([`sapphire_tod::weather`]); [`default_weather`] is the shipped
//! ten. A zone's plan ([`sapphire_zone::ZoneWeatherPlan`], cooked into its presentation) names a
//! document and says when and where each state shows, which [`WeatherSetup::read`] turns into a
//! [`WeatherPlan`].
//!
//! # Choosing
//!
//! Each layer over the one before, the first four into the world's state, which changes by a timed
//! transition:
//!
//! 1. **The schedule** ([`WeatherSchedule`]): a pure function of the day and the hour on time of day's
//!    clock, so the same clock always shows the same weather, at any frame rate and after any jump.
//! 2. **A region** ([`WeatherRegion`]): the highest-priority one the probe stands in (the camera, or the
//!    player), its state over the schedule's while the probe is inside; stepping in or out changes the
//!    state by a transition like any other.
//! 3. **An override** ([`WeatherSystem::set_override`]): a story flag's state, over both, changing in
//!    its own seconds if it gives some. A zone's plan names its story beats ([`WeatherPlan::overrides`],
//!    M6 Y6): the stage asks the story's flags each frame and sets the first set flag's state, or none.
//! 4. **A cutscene's key** ([`crate::tod::TodCutscene::weather`]): the shot's state by the track's eased
//!    weight over the world's whole blend ([`WeatherSystem::shot`]), so the shot's weather comes and goes
//!    with the shot and the world's states fade under it, never cut: three states are live while a shot
//!    eases in or out over a world's transition.
//! 5. **The tool** ([`WeatherSystem::set_tool`]): a blend the overlay or a capture pins, in place of all
//!    of these.
//!
//! The world has at most two states ([`WeatherBlend`]), and no change jumps. One back to where the
//! transition came from turns it round from where it is; one to a third state first finishes the
//! transition on its heavier state, four times faster from where it is, then starts toward the third.
//! The override and the tool hold their states by name, found again in a new document.
//! Every rate is in world seconds, so pause and slow motion hold or slow a transition with the rest of
//! the world, and an accelerated clock changes weather faster.
//!
//! # Accumulation (M6 Y2)
//!
//! The system integrates the world's surfaces' shares ([`Weather`]: wetness, puddles, snow, sand and
//! ice) on world time toward the targets of the world's dominant state (the heavier of its two, the
//! incoming one from an even split; none drying everything), by [`Weather::settle`]'s closed form and
//! couplings: see `sapphire_look::weather`. The world's state alone: an override moves the shares as
//! the schedule does, but a cutscene's state and the tool's blend are looks laid over the world, so
//! the street stays as wet as the world made it ([`WeatherSystem::shares`]; a capture that wants other
//! shares sets them, `Scene::set_weather`). Every rate is in world seconds, so pause holds the shares,
//! slow motion slows them and an accelerated world clock hurries them.
//!
//! Between changes of the dominant state the shares are one formula from where the last change left
//! them, never stepped frame by frame, so rounding never adds up. A change lands on the first frame
//! that sees it, so a frame rate moves them by at most a frame of the faster rate. A clock set back
//! holds them where they were and moves them on from there.
//!
//! **Re-warming, never saving.** Nothing about the shares is kept: on its first resolve, which a zone's
//! arrival and a load both bring ([`WeatherSystem::set_plan`]), the system integrates the plan's last
//! six game hours ([`REWARM_HOURS`]) at the probe from dry, in [`REWARM_STEPS`] steps, each split
//! exactly where the dominant state changes (a slot's start, plus half its transition), so a street is
//! wet on arrival if it rained an hour ago, and the shares land where a day played through would have
//! left them if they were near dry six game hours back: a fast day (six game hours of little world
//! time) or a freezing hold (snow and ice from before) leaves a played day's elsewhere. With time of day
//! standing still, the weather has stood as it is, six hours of world time. An override isn't
//! replayed: a story flag that should hold across a load asks again, and a state held over the plan when
//! the shares re-warm (a story beat its flag asked again, or one set by hand) warms them straight to its
//! own targets ([`HELD_SECONDS`], M6 Y6). Beats persist, and a load is most often of a beat long held, so
//! its streets show it whole; the rarer beat begun a minute before the save shows it early, the lesser
//! error. **A jump of time of day in play** (photo mode's hour, a debug or a cutscene's jump: the day's hour
//! moving, and by more than [`JUMP_HOURS`] other than the world's seconds took it, or moving while time of day
//! stands still) is an arrival at the new hour (M6 Z3): the world shows the hour's state at once and the shares
//! re-warm there, as a load at that hour does. The editor's weather pane (M6 Y8) takes the same at each point
//! of its scrub: the blend a played day shows there ([`WeatherPlan::played`]) and the shares an arrival at that
//! hour re-warms ([`rewarm`]).
//!
//! # Never the simulation
//!
//! Weather is presentation. The simulation never reads it, a replay never records it and no simulation
//! digest covers it: the schedule hashes the presentation's clock, a zone's plan lies in its
//! presentation, never its simulation, and the shares are re-warmed rather than saved.
//!
//! # Lightning (M6 W8b)
//!
//! The frame's lightning rate strikes by [`lightning`]: when and where a pure function of the world's clock, the
//! plan's seed and the camera's cell, each strike a flash laid in time of day's look after the states and before the
//! volumes, a bolt among the world's effects and a thunder its distance behind.
//!
//! # Later
//!
//! - **V**'s packages read the shares as covers (snow, sand, ice), the environment's cover, rings,
//!   aurora and fog density, and the rainbow's condition ([`WeatherSystem::rainbow`]); **N** the
//!   precipitation and **U** the audio parameters. Until each lands, its groups are data only.
//! - **V4**'s exposure and **V5**'s cover add their previews to the editor's weather pane (M6 Y8) when
//!   they land.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use bevy_ecs::prelude::Resource;
use sapphire_core::Name;
use sapphire_look::{Accumulation, Rainbow, Weather, WeatherFrame};
use sapphire_math::{Ease, Vec3};
use sapphire_time::Stopwatch;
use sapphire_tod::DAY_HOURS;
use sapphire_tod::weather::{WeatherBlend, WeatherDocument, WeatherError, WeatherSchedule, WeatherState};
use sapphire_zone::CookedWeatherPlan;
use sapphire_zone::weather::ZoneWeatherPlan;

use crate::tod::{TimeOfDay, VolumeShape};

pub mod lightning;

/// What the audio reads of the weather each frame (M6 W8a, Y3), as the stage publishes it.
pub use sapphire_look::WeatherAudio;
/// What falls and how cold it is (M6 W8a), as the stage reads them for the weather on its characters (M6 W9).
pub use sapphire_look::{Precipitation, PrecipitationKind, Temperature};

/// The shipped weather states' document (see [`default_weather`]).
const PRESETS: &str = include_str!("../../../content/weather/presets.weather.ron");

/// Sapphire's twelve weather states (`content/weather/presets.weather.ron`), compiled in: clear, overcast,
/// drizzle, rain, storm, snow, blizzard, hail, sandstorm, mist, veil and aurora (M6 V11). A zone's plan may name this file or a
/// document of its own.
/// Parsed once, on first use, and shared: a stage costs a reference count, not a parse.
pub fn default_weather() -> Arc<WeatherDocument> {
    static SHIPPED: LazyLock<Arc<WeatherDocument>> = LazyLock::new(|| {
        Arc::new(
            WeatherDocument::from_ron(PRESETS)
                .expect("the shipped weather states are checked by this module's tests"),
        )
    });
    Arc::clone(&SHIPPED)
}

/// A place with weather of its own, in the world's space: inside `shape`, `state` over the schedule's.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherRegion {
    pub shape: VolumeShape,
    /// Which wins where regions overlap: the highest, then the first.
    pub priority: u8,
    /// The state, by its index in the document.
    pub state: usize,
}

/// A story beat's weather, as a zone's plan names it (M6 Y6): while the story flag `flag` is set (anything but 0),
/// `then` over the schedule and the regions, as [`WeatherSystem::set_override`] lays it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlaggedWeather {
    pub flag: Name,
    pub then: WeatherOverride,
}

/// When and where a zone's weather is which state: its schedule, regions and story beats, over one document's
/// states.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherPlan {
    schedule: WeatherSchedule,
    /// Highest priority first, the plan's order kept among equals.
    regions: Vec<WeatherRegion>,
    /// As the plan lists them: the first whose flag is set wins.
    overrides: Vec<FlaggedWeather>,
}

impl WeatherPlan {
    /// A plan of `schedule` and `regions`, with no story beats.
    pub fn new(schedule: WeatherSchedule, mut regions: Vec<WeatherRegion>) -> Self {
        regions.sort_by_key(|region| std::cmp::Reverse(region.priority));
        Self { schedule, regions, overrides: Vec::new() }
    }

    /// The plan with `overrides` as its story beats (M6 Y6), the first whose flag is set winning.
    #[must_use]
    pub fn with_overrides(self, overrides: Vec<FlaggedWeather>) -> Self {
        Self { overrides, ..self }
    }

    /// Every hour of every day `state`, with no regions.
    pub fn always(state: usize) -> Self {
        Self::new(WeatherSchedule::always(state), Vec::new())
    }

    pub fn schedule(&self) -> &WeatherSchedule {
        &self.schedule
    }

    /// Highest priority first.
    pub fn regions(&self) -> &[WeatherRegion] {
        &self.regions
    }

    /// Its story beats (M6 Y6), as listed.
    pub fn overrides(&self) -> &[FlaggedWeather] {
        &self.overrides
    }

    /// The override the story's flags ask of the plan (M6 Y6): the first of its beats whose flag `flag` reads set
    /// (anything but 0), or none. Allocates nothing.
    pub fn flagged(&self, flag: impl Fn(Name) -> i32) -> Option<WeatherOverride> {
        self.overrides.iter().find(|beat| flag(beat.flag) != 0).map(|beat| beat.then)
    }

    /// The state the plan shows at `day`, `hours`, seen from `probe`, and the region that chose it, if one
    /// did. Allocates nothing.
    pub fn state_at(&self, day: i64, hours: f32, probe: Vec3) -> (usize, Option<usize>) {
        match self.regions.iter().position(|region| region.shape.distance(probe) <= 0.0) {
            Some(region) => (self.regions[region].state, Some(region)),
            None => (self.schedule.state_at(day, hours), None),
        }
    }

    /// The world's blend at `clock`, seen from `probe`, as a day played through to it shows it (M6 Y8: a tool's
    /// scrub through the day, which arrives at each hour rather than playing to it): the state the plan shows,
    /// coming in over the one it showed just before its slot began, eased over the pair's seconds of world time from
    /// the slot's start, as [`WeatherSystem::resolve`] eases a change. Exact wherever the change into the slot
    /// before had finished by then; a probe in a region shows the region's state settled, as one standing in it
    /// does. With time of day standing still (no day length) a state is settled. Allocates nothing.
    pub fn played(&self, document: &WeatherDocument, clock: WeatherClock, probe: Vec3) -> WeatherBlend {
        let (state, region) = self.state_at(clock.day, clock.hours, probe);
        if region.is_some() {
            return WeatherBlend::settled(state);
        }
        let Some(length) = clock.day_length.filter(|length| length.is_finite() && *length > 0.0) else {
            return WeatherBlend::settled(state);
        };
        let hour_seconds = f64::from(length) / f64::from(DAY_HOURS);
        let (day, from) = self.schedule.slot_start(clock.day, clock.hours);
        let elapsed = f64::from(clock.hours) - f64::from(from);
        let since =
            (if day == clock.day { elapsed } else { elapsed + f64::from(DAY_HOURS) }).max(0.0) * hour_seconds;
        // Directly index the preceding slot. Subtracting a hundredth can skip a short slot.
        let (_, slot) = self.schedule.slot_at(clock.day, clock.hours);
        // No earlier transition is representable for the first slot or a clipped overnight slot.
        if day == i64::MIN && (slot == 0 || from == 0.0) {
            return WeatherBlend::settled(state);
        }
        let outgoing = match slot {
            0 => self.schedule.pick(day - 1, self.schedule.starts().len() - 1),
            _ => self.schedule.pick(day, slot - 1),
        };
        let seconds = f64::from(document.seconds(outgoing, state));
        if outgoing == state || since >= seconds {
            return WeatherBlend::settled(state);
        }
        WeatherBlend { from: Some(outgoing), to: state, weight: Ease::Smooth.apply((since / seconds) as f32) }
    }

    /// Every state the plan may show, anywhere at any hour or story beat, once each or more.
    pub fn states(&self) -> impl Iterator<Item = usize> + '_ {
        let regions = self.regions.iter().map(|region| region.state);
        self.schedule.choices().chain(regions).chain(self.overrides.iter().map(|beat| beat.then.state))
    }

    /// Whether any state the plan may show wets surfaces (M6 Y2, [`Accumulation::wets`]): what a stage
    /// declares the wet surfaces' pipelines by.
    pub fn may_be_wet(&self, document: &WeatherDocument) -> bool {
        self.states().any(|state| wets(document, Some(state)))
    }

    /// Whether any state the plan may show lets rain or snow fall (M6 W6, [`falls`]): what a stage declares
    /// the precipitation pipeline by, and what a zone cooks its shelter by.
    pub fn may_precipitate(&self, document: &WeatherDocument) -> bool {
        self.states().any(|state| falls(document, Some(state)))
    }

    /// Whether any state the plan may show lays snow, sand, ice or frost (M6 V5, [`covers`]): what a stage
    /// declares the environment's cover surfaces by.
    pub fn may_cover(&self, document: &WeatherDocument) -> bool {
        self.states().any(|state| covers(document, Some(state)))
    }

    /// Whether any state the plan may show draws a storm deck (M6 Y4, [`WeatherState::storms`]): what a stage
    /// declares the sky's storm variants by.
    pub fn may_storm(&self, document: &WeatherDocument) -> bool {
        self.states().any(|state| storms(document, state))
    }

    /// Whether any state the plan may show rings the sun or moon with a halo or hangs an aurora (M6 V11,
    /// [`WeatherState::halo_or_aurora`]): with its wet states, what a stage declares the sky's optics by.
    pub fn may_show_halo_or_aurora(&self, document: &WeatherDocument) -> bool {
        self.states().any(|state| halo_or_aurora(document, state))
    }

    /// Whether any state the plan may show strikes lightning (M6 W8b, its rate above 0): what a stage declares the
    /// bolt's pipelines and loads the thunder by, for a zone on stage or one a trip brings (M6 Z3).
    pub fn may_strike(&self, document: &WeatherDocument) -> bool {
        self.states().any(|state| strikes(document, state))
    }

    /// Whether any state the plan may show is cold enough for breath to show (M6 Y7, [`Temperature::is_cold`]):
    /// what a stage declares the characters' breath's pipelines by, for a zone on stage or one a trip brings (M6
    /// line 51).
    pub fn may_chill(&self, document: &WeatherDocument) -> bool {
        self.states().any(|state| chills(document, state))
    }
}

/// Whether `state` of `document` lets anything fall (M6 W6 and Y5, [`WeatherState::lets_fall`]).
pub fn falls(document: &WeatherDocument, state: Option<usize>) -> bool {
    state.and_then(|state| document.states().get(state)).is_some_and(WeatherState::lets_fall)
}

/// Whether `state` of `document` draws a storm deck (M6 Y4, [`WeatherState::storms`]).
pub fn storms(document: &WeatherDocument, state: usize) -> bool {
    document.states().get(state).is_some_and(WeatherState::storms)
}

/// Whether `state` of `document` draws a halo or an aurora (M6 V11, [`WeatherState::halo_or_aurora`]).
pub fn halo_or_aurora(document: &WeatherDocument, state: usize) -> bool {
    document.states().get(state).is_some_and(WeatherState::halo_or_aurora)
}

/// Whether `state` of `document` lays a cover (M6 V5, [`WeatherState::covers`]): its targets lay snow, sand or ice
/// at its temperature, or it keys frost.
pub fn covers(document: &WeatherDocument, state: Option<usize>) -> bool {
    state.and_then(|state| document.states().get(state)).is_some_and(WeatherState::covers)
}

/// What the shares move toward under `state` of `document` (none: dry), and at what temperature.
fn accumulation(document: &WeatherDocument, state: Option<usize>) -> (Accumulation, Temperature) {
    match state.and_then(|state| document.states().get(state)) {
        Some(state) => (
            state.accumulation.map(Accumulation::from).unwrap_or_default(),
            state.temperature.map(Temperature::from).unwrap_or_default(),
        ),
        None => (Accumulation::default(), Temperature::default()),
    }
}

/// Whether `state` of `document` strikes: its lightning's rate is above 0 (M6 W8b).
fn strikes(document: &WeatherDocument, state: usize) -> bool {
    document.states().get(state).and_then(|state| state.lightning).is_some_and(|key| key.per_minute > 0.0)
}

/// Whether `state` of `document` is cold enough for breath to show (M6 Y7, [`Temperature::is_cold`]).
fn chills(document: &WeatherDocument, state: usize) -> bool {
    let temperature = document.states().get(state).and_then(|state| state.temperature);
    temperature.is_some_and(|key| Temperature::from(key).is_cold())
}

/// Whether `state` of `document` wets surfaces.
fn wets(document: &WeatherDocument, state: Option<usize>) -> bool {
    let (toward, temperature) = accumulation(document, state);
    toward.wets(temperature)
}

/// The game hours of weather a re-warm walks through (M6 Y2; m6-plan §3, "The frame's uniforms").
pub const REWARM_HOURS: f32 = 6.0;
/// The world seconds a state held over the plan at a re-warm is taken to have held (M6 Y6): 64 of the
/// slowest rise, so every share has arrived at its target.
pub const HELD_SECONDS: f64 = 64.0 * sapphire_tod::weather::MAX_RISE as f64;
/// The steps it walks them in, each split where the dominant state changes inside it.
pub const REWARM_STEPS: u32 = 120;
/// How far, in game hours, the day's hour may move other than the world's seconds took it before a resolve takes
/// it for a jump of time of day and arrives at the new hour (M6 Z3): three game minutes, far past the rounding of
/// the clock's hours and the frame's interpolation, and short of any jump a person makes.
pub const JUMP_HOURS: f64 = 0.05;

/// The shares the world's weather under `plan` of `document` leaves at `clock`, seen from `probe`, from
/// a dry world [`REWARM_HOURS`] earlier (see the [module docs](self)): exact wherever each change of state
/// finishes before the next begins. Settled under the state at the start, as a plan arrives; a change of
/// state flips the dominant state half its transition after its slot starts, as the world's blend does.
/// With time of day standing still, the state as it is for six hours of world time. Allocates nothing.
pub fn rewarm(document: &WeatherDocument, plan: &WeatherPlan, clock: WeatherClock, probe: Vec3) -> Weather {
    let mut flips = Flips::new(document, plan, clock, probe);
    let span = f64::from(REWARM_HOURS) * flips.hour_seconds;
    let settle = |shares: Weather, state: usize, seconds: f64| {
        let (toward, temperature) = accumulation(document, Some(state));
        shares.settle(toward, temperature, seconds)
    };
    let (mut shares, mut dominant, mut cursor) = (Weather::DRY, flips.wanted, 0.0);
    let mut flip = flips.next();
    for step in 1..=REWARM_STEPS {
        let end = span * f64::from(step) / f64::from(REWARM_STEPS);
        while let Some((at, state)) = flip.filter(|&(at, _)| at <= end) {
            shares = settle(shares, dominant, at - cursor);
            (cursor, dominant) = (at, state);
            flip = flips.next();
        }
        shares = settle(shares, dominant, end - cursor);
        cursor = end;
    }
    shares
}

/// The world's dominant state changing through a re-warm's window, as the world's own blend would
/// change it: the seconds of world time into the window each change comes, and the state it brings.
/// A change past the window's end is never reached.
struct Flips<'a> {
    document: &'a WeatherDocument,
    plan: &'a WeatherPlan,
    probe: Vec3,
    /// The window's start and end, and how far the walk has come, in game hours since day 0's midnight.
    start: f64,
    end: f64,
    cursor: f64,
    /// Seconds of world time a game hour takes.
    hour_seconds: f64,
    /// Whether time of day runs: without a cycle the state never changes.
    cycling: bool,
    /// The state the world wants after the walk so far.
    wanted: usize,
    /// The last change's seconds, which no later one comes before.
    last: f64,
}

impl<'a> Flips<'a> {
    fn new(document: &'a WeatherDocument, plan: &'a WeatherPlan, clock: WeatherClock, probe: Vec3) -> Self {
        let (hour_seconds, cycling) = match clock.day_length {
            Some(length) if length.is_finite() && length > 0.0 => {
                (f64::from(length) / f64::from(DAY_HOURS), true)
            }
            _ => (3_600.0, false),
        };
        let end = clock.day as f64 * f64::from(DAY_HOURS) + f64::from(clock.hours);
        let start = if cycling { end - f64::from(REWARM_HOURS) } else { end };
        let mut flips = Self {
            document,
            plan,
            probe,
            start,
            end,
            cursor: start,
            hour_seconds,
            cycling,
            wanted: 0,
            last: 0.0,
        };
        flips.wanted = flips.state(start, flips.next_change(start).min(end));
        flips
    }

    /// `game` hours as time of day's day and hour.
    fn clock(game: f64) -> (i64, f32) {
        let day = (game / f64::from(DAY_HOURS)).floor();
        let hours = (game - day * f64::from(DAY_HOURS)) as f32;
        (day as i64, if hours >= DAY_HOURS { 0.0 } else { hours })
    }

    /// The state the plan shows between `from` and `to`, which lie in one slot.
    fn state(&self, from: f64, to: f64) -> usize {
        let (day, hours) = Self::clock(0.5 * (from + to));
        self.plan.state_at(day, hours, self.probe).0
    }

    /// Where the next slot after `game` starts, in game hours.
    fn next_change(&self, game: f64) -> f64 {
        // A hair past `game`, so a slot whose start rounds a little early in `f32` reads as begun.
        let past = game + 1e-5;
        let (day, hours) = Self::clock(past);
        let (day, hours) = self.plan.schedule().next_slot(day, hours);
        (day as f64 * f64::from(DAY_HOURS) + f64::from(hours)).max(past)
    }
}

impl Iterator for Flips<'_> {
    type Item = (f64, usize);

    fn next(&mut self) -> Option<(f64, usize)> {
        while self.cycling && self.cursor < self.end {
            let begins = self.next_change(self.cursor);
            if begins <= self.cursor || begins >= self.end {
                self.cursor = self.end;
                return None;
            }
            let state = self.state(begins, self.next_change(begins).min(self.end));
            self.cursor = begins;
            if state != self.wanted {
                // The blend weighs the incoming state over the outgoing halfway through its transition.
                let halfway = f64::from(self.document.seconds(self.wanted, state)) * 0.5;
                let at = ((begins - self.start) * self.hour_seconds + halfway).max(self.last);
                (self.wanted, self.last) = (state, at);
                return Some((at, state));
            }
        }
        None
    }
}

/// A zone's weather as it reads: its states and its plan over them, its regions in the zone's space (so
/// the probe a resolve takes is too).
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherSetup {
    pub document: Arc<WeatherDocument>,
    pub plan: WeatherPlan,
}

impl WeatherSetup {
    /// Reads a cooked plan: its states' document, and every name it gives held to them. A cook checked all
    /// of this; a zone that doesn't read can't come (Z3 review F4), so a reader still says why. Parses RON:
    /// off the frame's thread.
    pub fn read(plan: &CookedWeatherPlan) -> Result<Self, WeatherError> {
        let document = WeatherDocument::from_ron(&plan.states)
            .map_err(|error| WeatherError::new("weather_plan.states", error.to_string()))?;
        let state = |field: String, name: &str| {
            document
                .state(name)
                .ok_or_else(|| WeatherError::new(field, format!("`{name}` isn't one of its states")))
        };
        let mut slots = Vec::with_capacity(plan.schedule.len());
        for (index, slot) in plan.schedule.iter().enumerate() {
            let mut choices = Vec::with_capacity(slot.states.len());
            for (choice, pick) in slot.states.iter().enumerate() {
                choices.push((
                    state(format!("weather_plan.schedule[{index}].states[{choice}]"), &pick.state)?,
                    pick.weight,
                ));
            }
            slots.push((slot.from, choices));
        }
        let schedule = WeatherSchedule::new(plan.seed, slots, document.states().len())
            .map_err(|error| WeatherError::new(format!("weather_plan.{}", error.field), error.problem))?;
        let mut regions = Vec::with_capacity(plan.regions.len());
        for (index, region) in plan.regions.iter().enumerate() {
            regions.push(WeatherRegion {
                shape: VolumeShape::from_zone(region.position, region.shape),
                priority: region.priority,
                state: state(format!("weather_plan.regions[{index}].state"), &region.state)?,
            });
        }
        let mut overrides = Vec::with_capacity(plan.overrides.len());
        for (index, beat) in plan.overrides.iter().enumerate() {
            let then = WeatherOverride {
                state: state(format!("weather_plan.overrides[{index}].state"), &beat.state)?,
                seconds: beat.seconds,
            };
            overrides.push(FlaggedWeather { flag: Name::new(&beat.flag), then });
        }
        let plan = WeatherPlan::new(schedule, regions).with_overrides(overrides);
        Ok(Self { document: Arc::new(document), plan })
    }

    /// Reads a plan written as a document of its own (M6 Y9, `ZoneWeatherPlan::from_ron`), its states' document
    /// read by `states` from the path the plan gives it, and holds every name it gives to them, as a zone's cook
    /// and [`Self::read`] do. Parses RON: off the frame's thread.
    pub fn read_alone(
        text: &str,
        states: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<Self, WeatherError> {
        let plan = ZoneWeatherPlan::from_ron(text)
            .map_err(|error| WeatherError::new("weather plan", error.to_string()))?;
        let text =
            states(&plan.states).map_err(|problem| WeatherError::new("weather plan.states", problem))?;
        let cooked = sapphire_zone::weather::cook(&plan, text)
            .map_err(|error| WeatherError::new("weather plan", error.to_string()))?;
        Self::read(&cooked)
    }

    /// Whether a state its plan may show wets surfaces (M6 Y2, [`WeatherPlan::may_be_wet`]).
    pub fn may_be_wet(&self) -> bool {
        self.plan.may_be_wet(&self.document)
    }

    /// Whether a state its plan may show lets rain or snow fall (M6 W6, [`WeatherPlan::may_precipitate`]).
    pub fn may_precipitate(&self) -> bool {
        self.plan.may_precipitate(&self.document)
    }

    /// Whether a state its plan may show lays a cover (M6 V5, [`WeatherPlan::may_cover`]).
    pub fn may_cover(&self) -> bool {
        self.plan.may_cover(&self.document)
    }

    /// Whether a state its plan may show draws a storm deck (M6 Y4, [`WeatherPlan::may_storm`]).
    pub fn may_storm(&self) -> bool {
        self.plan.may_storm(&self.document)
    }

    /// Whether a state its plan may show draws a halo or an aurora (M6 V11, [`WeatherPlan::may_show_halo_or_aurora`]).
    pub fn may_show_halo_or_aurora(&self) -> bool {
        self.plan.may_show_halo_or_aurora(&self.document)
    }

    /// Whether a state its plan may show strikes lightning (M6 W8b, [`WeatherPlan::may_strike`]).
    pub fn may_strike(&self) -> bool {
        self.plan.may_strike(&self.document)
    }

    /// Whether a state its plan may show is cold enough for breath (M6 Y7, [`WeatherPlan::may_chill`]).
    pub fn may_chill(&self) -> bool {
        self.plan.may_chill(&self.document)
    }
}

/// The clock weather reads, for one frame: the world's seconds, which transitions run on, and time of
/// day's day and hour, which the schedule picks by. Presentation's clocks alone, interpolated as
/// transforms draw (never the simulation's step).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeatherClock {
    /// Seconds of world time (the frame packet's `time_seconds`): pause and slow motion hold or slow it.
    pub seconds: f64,
    /// Time of day's day ([`crate::tod::TodClock::day`]).
    pub day: i64,
    /// Time of day's hour ([`crate::tod::TodClock::hours`]).
    pub hours: f32,
    /// The seconds a day takes ([`crate::tod::TodClock::day_length`]), `None` while time of day stands
    /// still: how far back a re-warm's six game hours reach (M6 Y2).
    pub day_length: Option<f32>,
}

impl WeatherClock {
    /// `time_of_day`'s day and hour `alpha` of the way through the latest step, at `seconds` of world time.
    pub fn of(time_of_day: &TimeOfDay, seconds: f64, alpha: f32) -> Self {
        let clock = time_of_day.clock();
        Self { seconds, day: clock.day(alpha), hours: clock.hours(alpha), day_length: clock.day_length() }
    }
}

/// A story flag's weather: `state` over the schedule and the regions, arriving in `seconds` of world time
/// if it gives them, or the document's for the pair.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherOverride {
    pub state: usize,
    pub seconds: Option<f32>,
}

/// What weather did in its last resolve (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WeatherStats {
    /// CPU time of the last [`WeatherSystem::resolve`].
    pub resolve_time: Duration,
    /// States live, 0 to 2.
    pub live: u8,
    /// The world's transition, 0 to 1: 1 settled.
    pub transition: f32,
    /// The world's state, by index, if it has one.
    pub state: Option<usize>,
    /// The region the probe stood in, by its index in [`WeatherPlan::regions`].
    pub region: Option<usize>,
    pub overridden: bool,
    /// A cutscene's weather's weight, 0 without one.
    pub cutscene_weight: f32,
    pub tool: bool,
    pub resolves: u64,
    /// The world's surfaces' shares after the last resolve (M6 Y2).
    pub shares: Weather,
    /// Re-warms since the system was made: one a zone's arrival or a load.
    pub rewarms: u64,
}

/// The shares between changes of the world's dominant state (M6 Y2): where the last change left them,
/// when, and the state they move toward since, none drying.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Accumulated {
    from: Weather,
    since: f64,
    toward: Option<usize>,
    /// Where they are at the last resolve.
    now: Weather,
    /// The world clock's seconds at the last resolve.
    at: f64,
}

/// The world's weather (see the [module docs](self)). A resource for a world that wants one; the stage holds
/// its own as a field.
#[derive(Resource, Debug)]
pub struct WeatherSystem {
    document: Arc<WeatherDocument>,
    plan: Option<WeatherPlan>,
    /// The override and the tool's blend, held by their states' names too, which a new document
    /// resolves again ([`Self::set_plan`]).
    request: Option<(WeatherOverride, String)>,
    tool: Option<(WeatherBlend, Option<String>, String)>,
    world: Option<Transition>,
    /// The next resolve shows the world's state at once: the first, and the first in a new plan.
    snap: bool,
    blend: Option<WeatherBlend>,
    shot: Option<(usize, f32)>,
    frame: WeatherFrame,
    /// The world's surfaces' shares (M6 Y2), re-warmed whenever the world's state snaps.
    shares: Accumulated,
    /// The last resolve's clock, against which a jump of time of day shows (M6 Z3, [`JUMP_HOURS`]).
    clock: Option<WeatherClock>,
    /// How many plans [`Self::set_plan`] has laid: a [`WeatherHold`] from under another plan puts none of the
    /// world's weather back (M6 Z3).
    plans: u64,
    stats: WeatherStats,
}

/// The world's weather as it stood, kept by [`WeatherSystem::hold`] to put back with [`WeatherSystem::restore`]
/// (M6 Z3): its state's transition, its surfaces' shares and the clock it last resolved at, the plan they were
/// the world's under, and the tool by its states' names. A preview that moves the hour and puts it back, as photo
/// mode does, keeps one, so the round trip isn't read as a jump of the hour.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherHold {
    world: Option<Transition>,
    snap: bool,
    shares: Accumulated,
    clock: Option<WeatherClock>,
    /// [`WeatherSystem`]'s count of plans laid, when held.
    plans: u64,
    tool: Option<(WeatherBlend, Option<String>, String)>,
}

/// A tool's blend held by its states' names, found again in `document`, or none if it hasn't them.
fn named_in(
    document: &WeatherDocument,
    (blend, from_name, to_name): (WeatherBlend, Option<String>, String),
) -> Option<(WeatherBlend, Option<String>, String)> {
    let from = match &from_name {
        Some(name) => Some(document.state(name)?),
        None => None,
    };
    let to = document.state(&to_name)?;
    Some((WeatherBlend { from, to, ..blend }, from_name, to_name))
}

/// How many times faster than its own a transition finishes when the world wants a third state.
const TAIL_RATE: f32 = 4.0;

/// Whether time of day jumped between two resolves' clocks (M6 Z3): its hour moved, and by more than [`JUMP_HOURS`]
/// other than the world's seconds took it (none while it stands still), either way. An hour that holds while the
/// seconds run, as a tool's or a test's pinned hour, or a clock set back, never jumps.
fn jumped(last: WeatherClock, clock: WeatherClock) -> bool {
    let hours = |clock: WeatherClock| clock.day as f64 * f64::from(DAY_HOURS) + f64::from(clock.hours);
    let ran = match clock.day_length {
        Some(length) if length > 0.0 => {
            (clock.seconds - last.seconds) * f64::from(DAY_HOURS) / f64::from(length)
        }
        _ => 0.0,
    };
    let moved = hours(clock) - hours(last);
    moved.is_finite() && ran.is_finite() && moved.abs() > JUMP_HOURS && (moved - ran).abs() > JUMP_HOURS
}

/// The region travels with the weather it supplied, including while fading out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Source {
    state: Option<usize>,
    region: Option<usize>,
}

/// The world's state changing from `from` to `to` (either none: no state, the day as it is), from
/// `start` over `seconds`, eased slow at both ends; then, if the world wants a third state, toward `then`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Transition {
    from: Source,
    to: Source,
    start: f64,
    seconds: f32,
    /// A quickened pair stays quick even if its queue is cancelled.
    accelerated: bool,
    /// The state the world wants once this one finishes.
    then: Option<Source>,
}

impl Transition {
    fn settled(state: Source, now: f64) -> Self {
        Self { from: state, to: state, start: now, seconds: 0.0, accelerated: false, then: None }
    }

    /// Where it is headed in the end.
    fn aim(&self) -> Source {
        self.then.unwrap_or(self.to)
    }

    /// How far along it is at `now`, 0 to 1, before easing.
    fn progress(&self, now: f64) -> f32 {
        if self.seconds <= 0.0 || self.from.state == self.to.state {
            return 1.0;
        }
        (((now - self.start) / f64::from(self.seconds)) as f32).clamp(0.0, 1.0)
    }

    /// The states and weights at `now`: `to` over `from` by the eased progress.
    fn blend(&self, now: f64) -> Option<WeatherBlend> {
        let weight = Ease::Smooth.apply(self.progress(now));
        match (self.from.state, self.to.state) {
            (Some(from), Some(to)) => Some(WeatherBlend { from: Some(from), to, weight }),
            (None, Some(to)) => Some(WeatherBlend { from: None, to, weight }),
            (Some(from), None) => Some(WeatherBlend { from: None, to: from, weight: 1.0 - weight }),
            (None, None) => None,
        }
    }
}

impl Default for WeatherSystem {
    /// The shipped states ([`default_weather`]) with no plan: no weather until a zone's plan, a story
    /// flag, a cutscene or the tool names some.
    fn default() -> Self {
        Self::new(default_weather(), None)
    }
}

impl WeatherSystem {
    /// Weather of `document`'s states, chosen by `plan` if there is one.
    pub fn new(document: Arc<WeatherDocument>, plan: Option<WeatherPlan>) -> Self {
        Self {
            document,
            plan,
            request: None,
            tool: None,
            world: None,
            snap: true,
            blend: None,
            shot: None,
            frame: WeatherFrame::default(),
            shares: Accumulated::default(),
            clock: None,
            plans: 0,
            stats: WeatherStats::default(),
        }
    }

    pub fn document(&self) -> &Arc<WeatherDocument> {
        &self.document
    }

    pub fn plan(&self) -> Option<&WeatherPlan> {
        self.plan.as_ref()
    }

    /// Takes a zone's states and plan (or the stage's own states and none), showing the plan's state at
    /// once on the next resolve, which re-warms the shares from the plan's last six game hours
    /// ([`rewarm`]), or to the targets of an override held then (M6 Y6): a zone arrives in its weather, its
    /// streets as wet as its last hours left them, or as its story beat's own. An
    /// override and a tool's blend keep their states by name, found again in the new document; one naming
    /// a state it hasn't is dropped.
    pub fn set_plan(&mut self, document: Arc<WeatherDocument>, plan: Option<WeatherPlan>) {
        self.request = self.request.take().and_then(|(request, name)| {
            let state = document.state(&name)?;
            Some((WeatherOverride { state, ..request }, name))
        });
        self.tool = self.tool.take().and_then(|tool| named_in(&document, tool));
        self.document = document;
        self.plan = plan;
        self.world = None;
        self.snap = true;
        self.plans = self.plans.wrapping_add(1);
    }

    /// Starts the world's weather over where it stands (a game's run started over, after M6 Z3's review): the plan's
    /// state shown at once on the next resolve and its shares re-warmed, as [`Self::set_plan`] with the document and
    /// plan it holds does, an override and a tool's blend kept. Allocates nothing, so a restart inside a fixed step
    /// keeps rule R6.
    pub fn start_over(&mut self) {
        self.world = None;
        self.snap = true;
    }

    /// A story flag's state over the plan's, or `None` to give the plan back, by a transition either way.
    /// One naming no state of the document is refused. It holds the state by name across a new document.
    pub fn set_override(&mut self, request: Option<WeatherOverride>) -> Result<(), WeatherError> {
        let Some(request) = request else {
            self.request = None;
            return Ok(());
        };
        let Some(state) = self.document.states().get(request.state) else {
            return Err(WeatherError::new("override.state", "isn't one of the states"));
        };
        if request.seconds.is_some_and(|seconds| !(seconds.is_finite() && seconds >= 0.0)) {
            return Err(WeatherError::new("override.seconds", "must be 0 or more"));
        }
        self.request = Some((request, state.name.clone()));
        Ok(())
    }

    pub fn override_state(&self) -> Option<WeatherOverride> {
        self.request.as_ref().map(|(request, _)| *request)
    }

    /// The tool's blend in place of everything else (a capture's, the overlay's), or `None` to give the
    /// world's back at once. One naming no state of the document is refused. It holds its states by name
    /// across a new document.
    pub fn set_tool(&mut self, blend: Option<WeatherBlend>) -> Result<(), WeatherError> {
        let Some(blend) = blend else {
            self.tool = None;
            return Ok(());
        };
        let states = self.document.states();
        let refused = || WeatherError::new("tool", "names a state the document hasn't");
        let to = states.get(blend.to).ok_or_else(refused)?.name.clone();
        let from = match blend.from {
            Some(from) => Some(states.get(from).ok_or_else(refused)?.name.clone()),
            None => None,
        };
        self.tool = Some((blend, from, to));
        Ok(())
    }

    pub fn tool(&self) -> Option<WeatherBlend> {
        self.tool.as_ref().map(|(blend, ..)| *blend)
    }

    /// The world's weather as it stands (M6 Z3, [`WeatherHold`]), for [`Self::restore`].
    #[must_use]
    pub fn hold(&self) -> WeatherHold {
        WeatherHold {
            world: self.world,
            snap: self.snap,
            shares: self.shares,
            clock: self.clock,
            plans: self.plans,
            tool: self.tool.clone(),
        }
    }

    /// Puts back the world's weather as [`Self::hold`] kept it: the tool, by its states' names
    /// ([`Self::restore_tool`]), and, under the plan it was held under, the world's weather: a transition in flight
    /// runs on, the shares are where they were, and a resolve at the clock it kept is no jump. A trip under
    /// preview keeps the destination plan and override. Resolve its arrival again at the next gameplay
    /// camera, even if photo mode never changed the hour.
    pub fn restore(&mut self, hold: &WeatherHold) {
        self.restore_tool(hold);
        if hold.plans == self.plans {
            self.restore_world(hold);
        } else {
            self.start_over();
        }
    }

    /// [`Self::restore`] without the tool: the world's weather as `hold` kept it, if no plan was laid since.
    pub fn restore_world(&mut self, hold: &WeatherHold) {
        if hold.plans == self.plans {
            let WeatherHold { world, snap, shares, clock, .. } = *hold;
            (self.world, self.snap, self.shares, self.clock) = (world, snap, shares, clock);
        }
    }

    /// Lays the tool `hold` kept again, its states found by name in the document as it is: one it hasn't is no
    /// tool (M6 Z3).
    pub fn restore_tool(&mut self, hold: &WeatherHold) {
        self.tool = hold.tool.clone().and_then(|tool| named_in(&self.document, tool));
    }

    /// Chooses and blends the weather for a frame at `clock`, seen from `probe`, with a playing cutscene's
    /// state and weight (`TimeOfDay::cutscene_weather`): see the [module docs](self). Allocates nothing.
    pub fn resolve(
        &mut self,
        clock: WeatherClock,
        probe: Vec3,
        cutscene: Option<(&str, f32)>,
    ) -> &WeatherFrame {
        profiling::scope!("WeatherSystem::resolve");
        let stopwatch = Stopwatch::start();
        let now = clock.seconds;
        let (planned, region) = match &self.plan {
            Some(plan) => {
                let (state, region) = plan.state_at(clock.day, clock.hours, probe);
                (Some(state), region)
            }
            None => (None, None),
        };
        let wanted = match &self.request {
            Some((request, _)) => Source { state: Some(request.state), region: None },
            None => Source { state: planned, region },
        };
        // A jump of time of day arrives at its hour, as a load there does (M6 Z3).
        self.snap |= self.clock.replace(clock).is_some_and(|last| jumped(last, clock));
        let world = match self.world.filter(|_| !self.snap) {
            Some(world) => {
                let world = self.go_on(world, now);
                // A tail already done (a transition changed at its very start) goes on at once.
                if world.aim() == wanted { world } else { self.go_on(self.change(world, wanted, now), now) }
            }
            None => Transition::settled(wanted, now),
        };
        let snapped = std::mem::take(&mut self.snap);
        self.world = Some(world);
        let mut blend = world.blend(now);
        self.accumulate(clock, probe, blend.and_then(|blend| blend.dominant()), snapped);
        let mut shot = None;
        if let Some((name, weight)) = cutscene
            && let Some(state) = self.document.state(name)
            && weight > 0.0
        {
            shot = Some((state, weight.min(1.0)));
        }
        let cutscene_weight = shot.map_or(0.0, |(_, weight)| weight);
        if let Some((tool, ..)) = &self.tool {
            (blend, shot) = (Some(*tool), None);
        }
        self.blend = blend;
        self.shot = shot;
        self.frame = if blend.is_none() && shot.is_none() {
            WeatherFrame::default()
        } else {
            self.document.frame_over(blend, shot)
        };
        self.stats = WeatherStats {
            resolve_time: stopwatch.elapsed(),
            live: self.frame.live,
            transition: Ease::Smooth.apply(world.progress(now)),
            state: world.aim().state,
            region,
            overridden: self.request.is_some(),
            cutscene_weight,
            tool: self.tool.is_some(),
            resolves: self.stats.resolves + 1,
            shares: self.shares.now,
            rewarms: self.stats.rewarms + u64::from(snapped),
        };
        &self.frame
    }

    /// Moves the shares to `clock`, toward the world's `dominant` state from now on (M6 Y2): re-warmed when
    /// the world's state `snapped`, else settled from where the last change of state left them.
    fn accumulate(&mut self, clock: WeatherClock, probe: Vec3, dominant: Option<usize>, snapped: bool) {
        let now = clock.seconds;
        let shares = &mut self.shares;
        if snapped {
            let warm = match &self.request {
                // A story beat held at a load or an arrival (M6 Y6): at its own targets, as a beat long held.
                Some((request, _)) => {
                    let (toward, temperature) = accumulation(&self.document, Some(request.state));
                    Weather::DRY.settle(toward, temperature, HELD_SECONDS)
                }
                None => {
                    self.plan.as_ref().map_or(Weather::DRY, |plan| rewarm(&self.document, plan, clock, probe))
                }
            };
            *shares = Accumulated { from: warm, since: now, toward: dominant, now: warm, at: now };
            return;
        }
        // A clock set back (never the world's own) holds the shares where the last resolve left them
        // and moves them on from there: no share runs backward.
        let back = now < shares.at;
        if !back {
            let (toward, temperature) = accumulation(&self.document, shares.toward);
            shares.now = shares.from.settle(toward, temperature, now - shares.since);
        }
        shares.at = now;
        if dominant != shares.toward || back {
            *shares =
                Accumulated { from: shares.now, since: now, toward: dominant, now: shares.now, at: now };
        }
    }

    /// The clock of the last resolve, if there was one (M6 Z3).
    #[must_use]
    pub fn clock(&self) -> Option<WeatherClock> {
        self.clock
    }

    /// The world's surfaces' shares after the last resolve (M6 Y2; see the [module docs](self)): what the
    /// frame's weather is made from where nothing lies over it.
    pub fn shares(&self) -> Weather {
        self.shares.now
    }

    /// The current stage can still draw an outgoing override after its request has gone.
    /// Include its transition and any queued state until they finish. A trip carries the
    /// requests alone and starts a fresh transition in its destination.
    fn transitioning(&self) -> impl Iterator<Item = usize> {
        self.world.into_iter().flat_map(|world| {
            let moving = self.clock.is_some_and(|clock| world.progress(clock.seconds) < 1.0);
            [world.from.state.filter(|_| moving), world.to.state, world.then.and_then(|next| next.state)]
                .into_iter()
                .flatten()
        })
    }

    /// Whether the shares may go wet here (M6 Y2): wet already, or a state the plan may show or the
    /// override names wets. What a stage declares the wet surfaces' pipelines by.
    pub fn may_be_wet(&self) -> bool {
        self.shares.now.is_wet()
            || self.plan.as_ref().is_some_and(|plan| plan.may_be_wet(&self.document))
            || self.override_wets()
            || self.transitioning().any(|state| wets(&self.document, Some(state)))
    }

    /// Whether rain or snow may fall here (M6 W6): a state the plan may show, the override's, the tool's
    /// blend or the last resolve's cutscene's (from the shot's first frame, as [`Self::may_strike`]) lets it.
    /// What a stage declares the precipitation pipeline by.
    pub fn may_precipitate(&self) -> bool {
        self.tool_falls()
            || self.override_falls()
            || self.transitioning().any(|state| falls(&self.document, Some(state)))
            || self.shot.is_some_and(|(state, _)| falls(&self.document, Some(state)))
            || self.plan.as_ref().is_some_and(|plan| plan.may_precipitate(&self.document))
    }

    /// Whether a cover may lie here (M6 V5): snow, sand or ice lie already, or a state the plan may show, the
    /// override's, the tool's blend or the last resolve's cutscene's lays one ([`covers`]). What a stage declares
    /// the environment's cover surfaces by. Kept apart from the cold's predicates (Y7's): frost and sand cover
    /// without a chill, and a cold state with nothing laid covers nothing.
    pub fn may_cover(&self) -> bool {
        let now = self.shares.now;
        now.is_covered()
            || now.ice > 0.0
            || self.tool_covers()
            || self.override_covers()
            || self.transitioning().any(|state| covers(&self.document, Some(state)))
            || self.shot.is_some_and(|(state, _)| covers(&self.document, Some(state)))
            || self.plan.as_ref().is_some_and(|plan| plan.may_cover(&self.document))
    }

    /// Whether the override's state lays a cover (M6 V5), as [`Self::override_falls`].
    pub fn override_covers(&self) -> bool {
        self.request.as_ref().is_some_and(|(request, _)| covers(&self.document, Some(request.state)))
    }

    /// Whether either state of the tool's blend lays a cover (M6 V5), as [`Self::tool_falls`].
    pub fn tool_covers(&self) -> bool {
        self.tool()
            .is_some_and(|blend| covers(&self.document, blend.from) || covers(&self.document, Some(blend.to)))
    }

    /// Whether the override's state lets rain or snow fall (M6 W6), as [`Self::override_wets`].
    pub fn override_falls(&self) -> bool {
        self.request.as_ref().is_some_and(|(request, _)| falls(&self.document, Some(request.state)))
    }

    /// Whether either state of the tool's blend lets rain or snow fall (M6 W6): a tool's weather lies over any
    /// zone's.
    pub fn tool_falls(&self) -> bool {
        self.tool()
            .is_some_and(|blend| falls(&self.document, blend.from) || falls(&self.document, Some(blend.to)))
    }

    /// Whether lightning may strike here (M6 W8b): a state the plan may show, the override's, the tool's or the last
    /// resolve's cutscene's (from the shot's first frame) has a rate above 0. What a stage declares the bolt's
    /// pipelines and loads the thunder by.
    pub fn may_strike(&self) -> bool {
        self.plan.as_ref().is_some_and(|plan| plan.may_strike(&self.document))
            || self.override_strikes()
            || self.transitioning().any(|state| strikes(&self.document, state))
            || self.shot.is_some_and(|(state, _)| strikes(&self.document, state))
            || self.tool_strikes()
    }

    /// Whether the override's state strikes lightning (M6 W8b), as [`Self::override_storms`]: a trip keeps it, so
    /// it declares the bolt by it beside the coming zone's own weather (M6 Z3).
    pub fn override_strikes(&self) -> bool {
        self.request.as_ref().is_some_and(|(request, _)| strikes(&self.document, request.state))
    }

    /// Whether either state of the tool's blend strikes lightning (M6 W8b), as [`Self::tool_storms`].
    pub fn tool_strikes(&self) -> bool {
        self.tool().is_some_and(|blend| {
            blend.from.is_some_and(|state| strikes(&self.document, state))
                || strikes(&self.document, blend.to)
        })
    }

    /// Whether the air may turn cold here (M6 Y7): a state the plan may show, the override's, the tool's or the last
    /// resolve's cutscene's is `Cold` or `Freezing`, as [`Self::may_strike`] asks of the lightning. What a stage
    /// declares the characters' breath's pipelines by.
    pub fn may_chill(&self) -> bool {
        self.plan.as_ref().is_some_and(|plan| plan.may_chill(&self.document))
            || self.override_chills()
            || self.transitioning().any(|state| chills(&self.document, state))
            || self.shot.is_some_and(|(state, _)| chills(&self.document, state))
            || self.tool_chills()
    }

    /// Whether the override's state is cold enough for breath (M6 Y7), as [`Self::override_strikes`]: a trip keeps
    /// it, so it declares the breath by it beside the coming zone's own weather (M6 line 51).
    pub fn override_chills(&self) -> bool {
        self.request.as_ref().is_some_and(|(request, _)| chills(&self.document, request.state))
    }

    /// Whether either state of the tool's blend is cold enough for breath (M6 Y7), as [`Self::tool_strikes`].
    pub fn tool_chills(&self) -> bool {
        self.tool().is_some_and(|blend| {
            blend.from.is_some_and(|state| chills(&self.document, state)) || chills(&self.document, blend.to)
        })
    }

    /// Whether a storm deck may draw here (M6 Y4): a state the plan may show, the override's, the tool's or the
    /// last resolve's cutscene's (from the shot's first frame) keys one, as [`Self::may_strike`] asks of the
    /// lightning. What a stage declares the sky's storm variants by.
    pub fn may_storm(&self) -> bool {
        let storms = |state: usize| storms(&self.document, state);
        self.plan.as_ref().is_some_and(|plan| plan.states().any(storms))
            || self.override_storms()
            || self.transitioning().any(storms)
            || self.shot.is_some_and(|(state, _)| storms(state))
            || self.tool_storms()
    }

    /// Whether the override's state draws a storm deck (M6 Y4), as [`Self::override_falls`].
    pub fn override_storms(&self) -> bool {
        self.request.as_ref().is_some_and(|(request, _)| storms(&self.document, request.state))
    }

    /// Whether either state of the tool's blend draws a storm deck (M6 Y4), as [`Self::tool_falls`].
    pub fn tool_storms(&self) -> bool {
        self.tool().is_some_and(|blend| {
            blend.from.is_some_and(|state| storms(&self.document, state)) || storms(&self.document, blend.to)
        })
    }

    /// Whether a halo or an aurora may draw here (M6 V11): a state the plan may show, the override's, the tool's or
    /// the last resolve's cutscene's draws one, as [`Self::may_storm`] asks of the deck. With the wet weather a
    /// rainbow needs, what a stage declares the sky's optics by.
    pub fn may_show_halo_or_aurora(&self) -> bool {
        let shows = |state: usize| halo_or_aurora(&self.document, state);
        self.plan.as_ref().is_some_and(|plan| plan.states().any(shows))
            || self.override_halo_or_aurora()
            || self.transitioning().any(shows)
            || self.shot.is_some_and(|(state, _)| shows(state))
            || self.tool_halo_or_aurora()
    }

    /// Whether the override's state draws a halo or an aurora (M6 V11), as [`Self::override_falls`].
    pub fn override_halo_or_aurora(&self) -> bool {
        self.request.as_ref().is_some_and(|(request, _)| halo_or_aurora(&self.document, request.state))
    }

    /// Whether either state of the tool's blend draws a halo or an aurora (M6 V11), as [`Self::tool_falls`].
    pub fn tool_halo_or_aurora(&self) -> bool {
        self.tool().is_some_and(|blend| {
            blend.from.is_some_and(|state| halo_or_aurora(&self.document, state))
                || halo_or_aurora(&self.document, blend.to)
        })
    }

    /// Whether the override's state wets (M6 Y2): a new plan keeps it by its name ([`Self::set_plan`]), so
    /// a trip declares the wet surfaces by it beside the coming zone's own weather.
    pub fn override_wets(&self) -> bool {
        self.request.as_ref().is_some_and(|(request, _)| wets(&self.document, Some(request.state)))
    }

    /// Whether the last resolve's air and light allow a rainbow (M6 Y2, [`Rainbow::condition`]), and where:
    /// `drawn`'s wetness and the frame's rain, under a sun `toward_sun` (a direction toward it) and clouds
    /// covering `coverage` of the sky, both as time of day resolved them this frame. For the sky (M6 V11), which
    /// passes the weather the frame draws: the shares where a plan leads, with what volumes, a cutscene or a tool
    /// lay over them, so a bow stands over the wet streets the frame shows.
    pub fn rainbow(&self, drawn: Weather, toward_sun: Vec3, coverage: f32) -> Rainbow {
        Rainbow::condition(drawn, self.frame.rain(), toward_sun, coverage)
    }

    /// Seconds a change from `from` to `to` takes: the override's own if it is the override's state, or the
    /// document's for the pair.
    fn seconds(&self, from: Option<usize>, to: Option<usize>) -> f32 {
        let own = self
            .request
            .as_ref()
            .filter(|(request, _)| Some(request.state) == to)
            .and_then(|(request, _)| request.seconds);
        own.unwrap_or_else(|| match (from, to) {
            (Some(from), Some(to)) => self.document.seconds(from, to),
            _ => self.document.transitions().seconds,
        })
    }

    /// `world` at `now`: a finished transition with a state queued starts toward it from where it ended.
    fn go_on(&self, world: Transition, now: f64) -> Transition {
        match world.then {
            Some(then) if world.progress(now) >= 1.0 => {
                let end = world.start + f64::from(world.seconds);
                if then.state == world.to.state {
                    return Transition::settled(then, end);
                }
                Transition {
                    from: world.to,
                    to: then,
                    start: end,
                    seconds: self.seconds(world.to.state, then.state),
                    accelerated: false,
                    then: None,
                }
            }
            _ => world,
        }
    }

    /// The world's state changing to `wanted` from `world` at `now`, never jumping:
    ///
    /// - settled, a transition from where it is;
    /// - back the way it came, turned round from where it is (the ease is symmetric, so the weights hold);
    /// - toward the state a quickened transition is finishing on, that transition alone;
    /// - toward a third state, the transition finishes first on its heavier state, [`TAIL_RATE`] times
    ///   faster from where it is (turned round if the outgoing state is the heavier), and the change to
    ///   `wanted` follows from there. So two states at most are ever the world's.
    fn change(&self, world: Transition, wanted: Source, now: f64) -> Transition {
        let progress = world.progress(now);
        if progress >= 1.0 {
            if world.to.state == wanted.state {
                return Transition::settled(wanted, now);
            }
            let seconds = self.seconds(world.to.state, wanted.state);
            return Transition {
                from: world.to,
                to: wanted,
                start: now,
                seconds,
                accelerated: false,
                then: None,
            };
        }
        if world.then.is_some_and(|next| next.state == wanted.state) {
            return Transition { then: Some(wanted), ..world };
        }
        if wanted.state == world.to.state {
            return Transition { to: wanted, then: None, ..world };
        }
        if wanted.state == world.from.state {
            let seconds = self.seconds(world.to.state, wanted.state);
            let start = now - f64::from(1.0 - progress) * f64::from(seconds);
            return Transition { from: world.to, to: wanted, start, seconds, accelerated: false, then: None };
        }
        if world.accelerated {
            return Transition { then: Some(wanted), ..world };
        }
        // A third state: finish on the heavier one, quickly, from exactly where the blend is.
        let seconds = world.seconds / TAIL_RATE;
        let (from, to, done) = if progress >= 0.5 {
            (world.from, world.to, progress)
        } else {
            (world.to, world.from, 1.0 - progress)
        };
        let start = now - f64::from(done) * f64::from(seconds);
        Transition { from, to, start, seconds, accelerated: true, then: Some(wanted) }
    }

    /// Pick the source of a natural strike using an independent unit draw. Only regional
    /// contributions restrict its placement. Tool, story, schedule and shot strikes are free.
    #[must_use]
    pub fn lightning_region(&self, draw: f64) -> Option<&WeatherRegion> {
        if self.stats.tool {
            return None;
        }
        let world = self.world?;
        let mut remaining = draw * f64::from(self.frame.lightning);
        for (state, weight) in self.blend?.live() {
            let weight = weight * (1.0 - self.stats.cutscene_weight);
            let rate = self.document.states().get(state)?.lightning.map_or(0.0, |storm| storm.per_minute);
            remaining -= f64::from(weight * rate);
            if remaining < 0.0 {
                let source = if world.to.state == Some(state) { world.to } else { world.from };
                return self.plan.as_ref()?.regions().get(source.region?);
            }
        }
        None
    }

    /// The last resolve's blend, which [`TimeOfDay::set_weather_blend`] takes: `None` with no state live.
    pub fn blend(&self) -> Option<WeatherBlend> {
        self.blend
    }

    /// The last resolve's frame (before the first, no weather).
    pub fn frame(&self) -> &WeatherFrame {
        &self.frame
    }

    /// What the state the weather heads for at `clock`, seen from `probe`, lets fall (M6 V9): the tool's, else the
    /// override's, else the plan's; none with none of them. It changes nothing, so a step before any frame has
    /// resolved the weather (a capture's) reads what the first frame's will settle on.
    pub fn heading_precipitation(
        &self,
        clock: WeatherClock,
        probe: Vec3,
    ) -> Option<(PrecipitationKind, f32)> {
        let state = (self.tool.as_ref().map(|(blend, ..)| blend.to))
            .or_else(|| self.request.as_ref().map(|(request, _)| request.state))
            .or_else(|| self.plan.as_ref().map(|plan| plan.state_at(clock.day, clock.hours, probe).0))?;
        let key = self.document.states().get(state)?.precipitation?;
        Some((key.kind.into(), key.density))
    }

    pub fn stats(&self) -> WeatherStats {
        self.stats
    }

    /// Hands the last resolve's states and blend to `time_of_day`, whose look they lie in, and whether the
    /// shares stand for its day's keyed weather: while a plan is live (M6 Y2, [`TimeOfDay::set_weather_shares`]).
    pub fn write(&self, time_of_day: &mut TimeOfDay) {
        let same = time_of_day.weather().is_some_and(|document| Arc::ptr_eq(document, &self.document));
        if !same {
            time_of_day.set_weather(Some(self.document.clone()));
        }
        time_of_day.set_weather_blend(self.blend);
        time_of_day.set_weather_shot(self.shot);
        time_of_day.set_weather_shares(self.plan.is_some());
    }

    /// The last resolve's cutscene state and its weight, laid over [`Self::blend`]'s.
    pub fn shot(&self) -> Option<(usize, f32)> {
        self.shot
    }
}

#[cfg(test)]
mod tests;
