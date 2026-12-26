//! Lightning (M6 W8b; m6-plan's W8 row, spec §5.21): when and where the weather's strikes fall, the flash each
//! lays over the look, and the thunder each sends after it. Presentation only, like the rest of the weather: the
//! simulation never reads it, a replay never records it and no digest covers it.
//!
//! # When and where
//!
//! The world's clock is cut into slots of [`SLOT_SECONDS`]. A slot holds a strike with a chance of the weather's
//! rate (strikes a minute, [`WeatherFrame::lightning`](sapphire_look::WeatherFrame::lightning)) times the slot's
//! length, drawn from a hash of the seed (the weather plan's), the slot and the cell of the ground the camera stands
//! over ([`cell_of`], [`CELL_METRES`] a side): a Poisson rate, one strike a slot at most, its mean exact at every
//! rate a state may key. The same hash says when in the slot it falls, how far off ([`NEAREST`] to [`FARTHEST`],
//! evenly over the ground between them) and at what bearing, a share of [`HALF_SPREAD`] either side of where the
//! camera looks, so a strike falls where it can be seen. All of it is a pure function ([`strike_in`],
//! [`first_strike`]): the same clock, seed and cell strike the same at any frame rate and any speed of the world's
//! clock, and a replay of a walk strikes as the walk did. Exactly so for a still camera: a moving one's cell and
//! a strike's place are read at the frame that passes the strike, so they may differ by that frame's move. Only the rate is read as the frame has it, so a strike in a
//! slot a transition is crossing falls by the rate of the frame that reaches it.
//!
//! A region's state strikes inside its region: a place outside it is drawn halfway in toward the camera, twice at
//! most, and a strike still outside falls nowhere (counted, [`LightningStats::outside`]). It's looked for at the
//! camera's own height, as how far down its foot is drawn ([`FOOT_BELOW`]) says nothing of the region's floor, and at
//! its foot, for a camera that has just risen out of the region.
//!
//! # What a strike does
//!
//! - **The flash** ([`Lightning::flash`]): a pulse ([`flash_pulse`], about half a second, a stroke and a return
//!   stroke) times the strike's strength by its distance ([`Strike::strength`]), of a partial day
//!   ([`flash_look`], `lightning_flash.ron`: the sky, the clouds, the ambient and the characters' key) laid over
//!   the weather's states and under the atmosphere volumes
//!   ([`TimeOfDay::set_lightning_flash`](crate::tod::TimeOfDay::set_lightning_flash)), so a cave's volume keeps
//!   it out. The flash's weight is also what V3's darkness is lifted by
//!   ([`TimeOfDay::lightning_flash`](crate::tod::TimeOfDay::lightning_flash)).
//! - **Its screen flash and the flash limiter** (M6 Z3, as it had bypassed the limiter): the flash over the whole frame
//!   is a full-screen flash, so a fight's flash limiter rules it as it rules the cues' (WCAG 2.3.1, M4 A3). A stage
//!   whose fight limits flashes sets a [`ScreenRule`] each frame ([`Lightning::set_screen_rule`]): each strike
//!   that falls under it waits ([`Lightning::unruled`]) for the limiter to take it as one ordinary flash, its
//!   stroke and return stroke together ([`Lightning::rule`]). At reduced flashes a strike is held as it falls and
//!   never asks, so it spends none of the limiter's room on a flash it never draws. One the limiter holds, one
//!   still waiting, and every one at reduced flashes is drawn under the flash threshold: its weight on the look
//!   held to [`HELD_FLASH`] ([`Lightning::flash`]), and one swell everywhere: the clouds it lights over where it
//!   fell ([`Lightning::flashes`]) take its pulse's swell ([`flash_swell`]: up, held over the dip, and away), never
//!   a stroke and a return stroke. With no rule, as a stage without a fight has, every strike shows whole.
//! - **The bolt** ([`Lightning::bolts`]): where it fell and turned to face the camera, for the stage to spawn as
//!   one of the world's effects ([`BOLT_EFFECT`], a mesh effect of the world's library).
//! - **The thunder** ([`Lightning::thunders`]): the strike's place, due [`Strike::thunder_delay`] after it (sound's
//!   [`SPEED_OF_SOUND`] over its distance) on the world's clock, so a pause holds it; its level is the thunder
//!   cue's attenuation over that distance.
//!
//! # A capture's strike
//!
//! [`Lightning::strike`] lays a strike of the caller's (a time, a bearing and a distance) beside the weather's: it
//! falls when the clock passes it, as one of the hash's would, whatever the rate, and where it's asked to, a region
//! or not. A capture or a script forces its
//! strike this way (the sandbox's `--strike`), at a time it knows the frames will reach.
//!
//! Nothing here allocates but [`flash_look`]'s first call, which parses the look: a stage calls it as it's made.

use std::sync::LazyLock;

use sapphire_math::{Quat, Vec3, det};

use crate::tod::TodTimeline;

/// The seconds of the world's clock each slot covers: one strike in it at most.
pub const SLOT_SECONDS: f64 = 0.5;
/// The side of the cells of the ground the camera's cell seeds the strikes by, in metres.
pub const CELL_METRES: f32 = 200.0;
/// The nearest a strike falls to the camera, and the farthest, in metres.
pub const NEAREST: f32 = 300.0;
pub const FARTHEST: f32 = 1_600.0;
/// The most a strike's bearing turns from where the camera looks, either way, in radians (70°).
pub const HALF_SPREAD: f32 = 70.0 * std::f32::consts::PI / 180.0;
/// Sound's speed in air, metres a second: the thunder's delay over a strike's distance.
pub const SPEED_OF_SOUND: f32 = 343.0;
/// The seconds a flash's pulse lasts ([`flash_pulse`]).
pub const FLASH_SECONDS: f32 = 0.55;
/// The flash's weight at its peak for a strike at [`NEAREST`]; a farther one's falls with its distance to a
/// third of it ([`Strike::strength`]).
pub const FLASH_PEAK: f32 = 0.7;
/// The world's library's bolt: a mesh effect spawned where a strike falls.
pub const BOLT_EFFECT: &str = "lightning_bolt";
/// How far below the camera a strike's foot stands, in metres: the ground the camera looks over, on the whole.
pub const FOOT_BELOW: f32 = 20.0;
/// The longest the world's clock may move between two frames and still be walked: past it a leap (a clock set, a
/// load), whose strikes nobody saw, fall nowhere.
pub const LONGEST_STEP: f64 = 10.0;
/// The most strikes a frame, and thunders waiting to be heard: a clock that ran fast past more counts them dropped.
pub const MAX_FRAME_STRIKES: usize = 4;
pub const MAX_THUNDERS: usize = 16;

/// The most a held strike's flash weighs on the look over the whole frame (M6 Z3): reduced flashes' swing
/// ([`EffectScale::SAFE_FLASH_SWING`](sapphire_look::post::EffectScale::SAFE_FLASH_SWING)), so the frame moves at
/// most that share of its way to the flash's partial day, under WCAG 2.3.1's threshold of 0.1, and the pulse's dip
/// between its stroke and return stroke (0.35 of its peak, at the farthest a third of [`FLASH_PEAK`]) never falls
/// below it: one swell, never two.
pub const HELD_FLASH: f32 = sapphire_look::post::EffectScale::SAFE_FLASH_SWING;

/// How the next [`Lightning::update`] draws a strike's flash over the whole frame (M6 Z3): set each frame by a stage
/// whose fight limits flashes, and gone after the update it rules, so a stage that stops setting it shows every
/// strike whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenRule {
    /// Reduced flashes (M4 A3): every strike's screen flash is held to [`HELD_FLASH`].
    pub reduced: bool,
}

/// Whether a strike's flash shows over the whole frame (M6 Z3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Screen {
    /// Whole: no rule, or the limiter let it through.
    #[default]
    Shown,
    /// Fallen under a rule and not yet taken by the limiter: held, as it would be if the limiter held it.
    Waiting,
    /// The limiter held it: held to [`HELD_FLASH`].
    Held,
}

/// The pulse's shape, `(seconds since the strike, weight)`, straight between: up at once, half down, up again on
/// the return stroke, and away.
const PULSE: [(f32, f32); 6] =
    [(0.0, 0.0), (0.02, 1.0), (0.08, 0.35), (0.13, 0.85), (0.3, 0.15), (FLASH_SECONDS, 0.0)];

/// The flash's partial day, compiled in.
const FLASH_LOOK: &str = include_str!("../../lightning_flash.ron");

/// The flash's partial day (`lightning_flash.ron`): the sky, the clouds, the ambient and the characters' key a
/// strike lights. Parsed once, on first use, which allocates: call it before the first frame (`Scene::new` does).
pub fn flash_look() -> &'static TodTimeline {
    static FLASH: LazyLock<TodTimeline> = LazyLock::new(|| {
        TodTimeline::from_ron(FLASH_LOOK).expect("the shipped flash is checked by this module's tests")
    });
    &FLASH
}

/// The flash's pulse `since` seconds after its strike, 0 to 1: nothing before it and after [`FLASH_SECONDS`].
#[must_use]
pub fn flash_pulse(since: f32) -> f32 {
    if !(since > 0.0 && since < FLASH_SECONDS) {
        return 0.0;
    }
    let next = PULSE.iter().position(|&(at, _)| at > since).unwrap_or(PULSE.len() - 1);
    let ((from, a), (to, b)) = (PULSE[next - 1], PULSE[next]);
    a + (b - a) * (since - from) / (to - from)
}

/// The flash's pulse as one swell (M6 Z3): [`flash_pulse`] with its dip between the stroke and the return stroke
/// filled to the return stroke's height, so it rises once and falls once. What a held strike lights the clouds by.
#[must_use]
pub fn flash_swell(since: f32) -> f32 {
    let ((stroke, _), (back, height)) = (PULSE[1], PULSE[3]);
    let pulse = flash_pulse(since);
    if since > stroke && since < back { pulse.max(height) } else { pulse }
}

/// The cell of the ground `position` stands over, [`CELL_METRES`] a side: what seeds its strikes beside the clock.
#[must_use]
pub fn cell_of(position: Vec3) -> [i32; 2] {
    let cell = |metres: f32| (metres / CELL_METRES).floor() as i32;
    [cell(position.x), cell(position.z)]
}

/// One strike: when it falls on the world's clock and where, from the camera at the time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    /// The world's clock's seconds it falls at.
    pub at: f64,
    /// Where, as a share of [`HALF_SPREAD`]: -1 to its left of where the camera looks, 1 to its right.
    pub bearing: f32,
    /// How far from the camera, in metres.
    pub distance: f32,
}

impl Strike {
    /// Where it falls on the ground about `camera` looking along `looking` (only its turn about +Y counts): at the
    /// camera's height less [`FOOT_BELOW`].
    #[must_use]
    pub fn place(&self, camera: Vec3, looking: Vec3) -> Vec3 {
        let heading =
            if looking.x == 0.0 && looking.z == 0.0 { 0.0 } else { det::atan2(looking.x, looking.z) };
        let (sin, cos) = det::sin_cos(heading - self.bearing * HALF_SPREAD);
        camera + Vec3::new(sin * self.distance, -FOOT_BELOW, cos * self.distance)
    }

    /// Seconds after it falls that its thunder is heard: its distance over sound's speed.
    #[must_use]
    pub fn thunder_delay(&self) -> f32 {
        self.distance / SPEED_OF_SOUND
    }

    /// Its flash's weight at its peak: [`FLASH_PEAK`] at [`NEAREST`] or nearer, falling as the distance grows, to a
    /// third of it at three times as far and beyond.
    #[must_use]
    pub fn strength(&self) -> f32 {
        FLASH_PEAK * (NEAREST / self.distance.max(NEAREST)).max(1.0 / 3.0)
    }

    /// Its flash's weight at `now` on the world's clock.
    #[must_use]
    pub fn flash(&self, now: f64) -> f32 {
        flash_pulse((now - self.at) as f32) * self.strength()
    }

    /// Its flash's weight at `now` as one swell ([`flash_swell`]): a held strike's (M6 Z3).
    #[must_use]
    pub fn swell(&self, now: f64) -> f32 {
        flash_swell((now - self.at) as f32) * self.strength()
    }
}

/// The strike slot `slot` of the world's clock holds under a rate of `per_minute`, seeded by `seed` and the camera's
/// `cell`, if it holds one (see the [module docs](self)). Pure: integer hashing and IEEE arithmetic, the same on every
/// machine.
#[must_use]
pub fn strike_in(seed: u64, cell: [i32; 2], slot: i64, per_minute: f32) -> Option<Strike> {
    // No rate, or not a number: no strike.
    if per_minute.is_nan() || per_minute <= 0.0 {
        return None;
    }
    let draw = Draw::new(seed, cell, slot);
    let chance = f64::from(per_minute) / 60.0 * SLOT_SECONDS;
    if draw.unit(0) >= chance {
        return None;
    }
    let at = (slot as f64 + draw.unit(1)) * SLOT_SECONDS;
    let bearing = (draw.unit(2) * 2.0 - 1.0) as f32;
    // Evenly over the ground between the two rings: the square root of a share of their areas.
    let (near, far) = (f64::from(NEAREST), f64::from(FARTHEST));
    let distance = (near * near + draw.unit(3) * (far * far - near * near)).sqrt() as f32;
    Some(Strike { at, bearing, distance })
}

/// The first strike at or after `from` on the world's clock and before `from + within`, under a steady rate of
/// `per_minute`, seeded by `seed` and the camera's `cell`: when and where a state's first strike falls (Y9's
/// scripted day). Pure, as [`strike_in`] is.
#[must_use]
pub fn first_strike(seed: u64, cell: [i32; 2], per_minute: f32, from: f64, within: f64) -> Option<Strike> {
    let (first, last) = (slot_of(from), slot_of(from + within));
    (first..=last)
        .filter_map(|slot| strike_in(seed, cell, slot, per_minute))
        .find(|strike| strike.at >= from && strike.at < from + within)
}

/// The slot `seconds` of the world's clock lies in.
fn slot_of(seconds: f64) -> i64 {
    (seconds / SLOT_SECONDS).floor() as i64
}

/// A slot's draws: numbers from a hash of the seed, the cell and the slot alone.
#[derive(Clone, Copy, Debug)]
struct Draw {
    state: u64,
}

impl Draw {
    fn new(seed: u64, [x, z]: [i32; 2], slot: i64) -> Self {
        let cell = (u64::from(x as u32) << 32) | u64::from(z as u32);
        let state = mix(mix(seed ^ 0x6C69_6768_746E_696E) ^ cell.wrapping_mul(0xD1B5_4A32_D192_ED03));
        Self { state: mix(state ^ (slot as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)) }
    }

    /// Its `n`th number, from 0 up to 1, on a grid of 2^-53.
    fn unit(self, n: u64) -> f64 {
        let z = mix(self.state.wrapping_add(n.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15)));
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// SplitMix64's finalizer.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A strike's bolt, this frame: where it stands and how it turns to face the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bolt {
    pub strike: Strike,
    /// Its foot.
    pub place: Vec3,
    /// A turn about +Y that faces its +Z toward the camera.
    pub facing: Quat,
}

/// A strike's thunder, due this frame: where it fell, and how far that was from the camera when it fell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thunder {
    pub place: Vec3,
    pub distance: f32,
}

/// What lightning did (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LightningStats {
    /// The weather's rate the last frame read, strikes a minute.
    pub per_minute: f32,
    /// The last frame's flash weight, 0 with none.
    pub flash: f32,
    /// Strikes that fell, and the flashes and thunders they made, since the stage began. Every strike flashes, so
    /// `flashes` counts the frames a flash was laid on.
    pub strikes: u64,
    pub flashes: u64,
    /// Thunders that came due, handed to the audio: those it asked the mixer for are the stage audio's own count
    /// (`DeviceAudio::thunders_asked`), short of these while the mixer hasn't the thunder's cue.
    pub thunders: u64,
    /// Strikes whose flash over the whole frame the flash limiter held (M6 Z3), drawn under the flash threshold. Those
    /// held at reduced flashes, which never ask it, aren't counted.
    pub held: u64,
    /// Strikes in a region's state that fell outside the region, which fell nowhere.
    pub outside: u64,
    /// Strikes past [`MAX_FRAME_STRIKES`] in a frame, and thunders past [`MAX_THUNDERS`] waiting.
    pub dropped: u64,
}

/// What a frame's lightning reads: the world's clock and the weather's rate, and the camera it falls about.
#[derive(Clone, Copy, Debug)]
pub struct LightningView {
    /// The world's clock's seconds (the frame packet's `time_seconds`).
    pub seconds: f64,
    /// The weather's rate, strikes a minute.
    pub per_minute: f32,
    /// The weather plan's seed (0 with none).
    pub seed: u64,
    pub camera: Vec3,
    /// Where the camera looks.
    pub looking: Vec3,
}

/// The world's lightning: the strikes the clock passes, their flashes and their thunders (see the
/// [module docs](self)). The stage holds one.
#[derive(Clone, Debug, Default)]
pub struct Lightning {
    /// The clock the last frame read, none before the first.
    last: Option<f64>,
    /// The latest strikes, still flashing or done, with where each fell and how their screen flash shows: a new one
    /// takes the oldest's place.
    flashing: [Option<(Strike, Vec3, Screen)>; MAX_FRAME_STRIKES],
    /// The rule the next update draws strikes' screen flashes by, if a stage set one (M6 Z3).
    rule: Option<ScreenRule>,
    /// The rule the last update drew them by.
    ruled: Option<ScreenRule>,
    /// Where each strike still flashing fell, and its flash's weight this frame.
    lit: [Option<(Vec3, f32)>; MAX_FRAME_STRIKES],
    /// Thunders on their way, with when they're due.
    waiting: [Option<(f64, Thunder)>; MAX_THUNDERS],
    /// A strike of the caller's, laid beside the weather's.
    forced: Option<Strike>,
    bolts: [Option<Bolt>; MAX_FRAME_STRIKES],
    thunders: [Option<Thunder>; MAX_THUNDERS],
    flash: f32,
    stats: LightningStats,
}

impl Lightning {
    /// Lays `strike` beside the weather's: it falls when the clock next passes its time, whatever the rate (see the
    /// [module docs](self)). One at a time: a second replaces the first.
    pub fn strike(&mut self, strike: Strike) {
        self.forced = Some(strike);
    }

    /// A strike scheduled beside the weather's own, still ahead of the world clock.
    #[must_use]
    pub fn pending_strike(&self) -> bool {
        self.forced.is_some_and(|strike| self.last.is_none_or(|last| strike.at > last))
    }

    /// Keep the cue from the request through the frame that hands a due thunder to audio.
    #[must_use]
    pub fn needs_thunder(&self) -> bool {
        self.pending_strike() || self.waiting.iter().any(Option::is_some) || self.thunders[0].is_some()
    }

    /// Forgets every strike flashing, every thunder on its way and a strike laid, and the clock the last frame read,
    /// as a stage freshly stood has none (a game's run started over, after M6 Z3's review): the last run's storm
    /// neither flashes nor sounds in the new run. Its stats go on. Allocates nothing.
    pub fn forget(&mut self) {
        let stats = self.stats;
        *self = Self { stats, ..Self::default() };
    }

    /// Sets the rule the next [`Self::update`] draws strikes' flashes over the whole frame by (M6 Z3, see the
    /// [module docs](self)): a stage whose fight limits flashes sets it each frame. At reduced flashes any strike
    /// still waiting is settled as held, unasked and uncounted in [`LightningStats::held`].
    pub fn set_screen_rule(&mut self, rule: ScreenRule) {
        self.rule = Some(rule);
        if rule.reduced {
            for (_, _, screen) in self.flashing.iter_mut().flatten() {
                if *screen == Screen::Waiting {
                    *screen = Screen::Held;
                }
            }
        }
    }

    /// The strikes still flashing that fell under a rule and wait for the flash limiter to take them
    /// ([`Self::rule`]), oldest first.
    pub fn unruled(&self) -> impl Iterator<Item = Strike> + '_ {
        let mut waiting = [None; MAX_FRAME_STRIKES];
        for (slot, flashing) in waiting.iter_mut().zip(&self.flashing) {
            *slot = flashing.filter(|&(_, _, screen)| screen == Screen::Waiting).map(|(strike, _, _)| strike);
        }
        waiting.sort_by(|a, b| {
            let at = |strike: &Option<Strike>| strike.map_or(f64::INFINITY, |strike| strike.at);
            at(a).total_cmp(&at(b))
        });
        waiting.into_iter().flatten()
    }

    /// The flash limiter's word on the waiting strike that fell at `at` ([`Self::unruled`]): `shown`, its flash
    /// shows whole over the whole frame from the next update; held, under the flash threshold. A strike no longer
    /// waiting is left as it is.
    pub fn rule(&mut self, at: f64, shown: bool) {
        for flashing in self.flashing.iter_mut().flatten() {
            if flashing.0.at == at && flashing.2 == Screen::Waiting {
                flashing.2 = if shown { Screen::Shown } else { Screen::Held };
                self.stats.held += u64::from(!shown);
            }
        }
    }

    /// One frame: the strikes the clock passed since the last frame, the flash at `view`'s time, and the thunders now
    /// due. `inside` says whether a place lies in the region whose state strikes, if one does: a strike's is asked
    /// at the camera's height and at its foot. Allocates nothing.
    pub fn update(&mut self, view: LightningView, inside: Option<&dyn Fn(Vec3) -> bool>) {
        self.update_by(view, |_, place| inside.is_none_or(|test| test(place)));
    }

    /// Like [`Self::update`], with a separate source draw per natural strike, shared by
    /// all placement retries. Forced strikes bypass the test.
    pub fn update_by(&mut self, view: LightningView, inside: impl Fn(f64, Vec3) -> bool) {
        let now = view.seconds;
        self.ruled = self.rule.take();
        self.bolts = [None; MAX_FRAME_STRIKES];
        self.thunders = [None; MAX_THUNDERS];
        let last = self.last.replace(now);
        if let Some(last) = last.filter(|&last| now > last && now - last <= LONGEST_STEP) {
            let cell = cell_of(view.camera);
            for slot in slot_of(last)..=slot_of(now) {
                let strike = strike_in(view.seed, cell, slot, view.per_minute);
                if let Some(strike) = strike.filter(|strike| strike.at > last && strike.at <= now) {
                    let source = Draw::new(view.seed, cell, slot).unit(4);
                    self.fall(strike, view, Some(&|place| inside(source, place)));
                }
            }
            if let Some(strike) = self.forced.filter(|strike| strike.at > last && strike.at <= now) {
                self.forced = None;
                self.fall(strike, view, None);
            }
        }
        // A clock set back, or one that leapt, forgets what it waited for: nothing falls or sounds twice, and no
        // thunder of a strike long gone sounds at once.
        if last.is_some_and(|last| now < last || now - last > LONGEST_STEP) {
            self.flashing = [None; MAX_FRAME_STRIKES];
            self.waiting = [None; MAX_THUNDERS];
        }
        let mut heard = 0;
        for waiting in &mut self.waiting {
            if let Some((due, thunder)) = *waiting
                && due <= now
            {
                *waiting = None;
                self.thunders[heard] = Some(thunder);
                heard += 1;
            }
        }
        self.flash = 0.0;
        let reduced = self.ruled.is_some_and(|rule| rule.reduced);
        for (flashing, lit) in self.flashing.iter_mut().zip(&mut self.lit) {
            *lit = None;
            if let Some((strike, place, screen)) = flashing {
                if now - strike.at >= f64::from(FLASH_SECONDS) {
                    *flashing = None;
                } else {
                    // A strike left waiting by a stage that no longer rules shows whole.
                    if *screen == Screen::Waiting && self.ruled.is_none() {
                        *screen = Screen::Shown;
                    }
                    let held = reduced || *screen != Screen::Shown;
                    let weight = if held { strike.swell(now) } else { strike.flash(now) };
                    self.flash = self.flash.max(if held { weight.min(HELD_FLASH) } else { weight });
                    *lit = Some((*place, weight));
                }
            }
        }
        self.stats.per_minute = view.per_minute.max(0.0);
        self.stats.flash = self.flash;
        self.stats.flashes += u64::from(self.flash > 0.0);
        self.stats.thunders += heard as u64;
    }

    /// `strike` falling, seen from `view`'s camera: its bolt, its flash and its thunder on its way.
    fn fall(&mut self, strike: Strike, view: LightningView, inside: Option<&dyn Fn(Vec3) -> bool>) {
        let Some(strike) = Self::within(strike, view, inside) else {
            self.stats.outside += 1;
            return;
        };
        let (Some(bolt), Some(flashing)) = (
            self.bolts.iter_mut().find(|bolt| bolt.is_none()),
            self.flashing.iter_mut().min_by(|a, b| {
                let at = |strike: &Option<(Strike, Vec3, Screen)>| {
                    strike.map_or(f64::NEG_INFINITY, |(strike, _, _)| strike.at)
                };
                at(a).total_cmp(&at(b))
            }),
        ) else {
            self.stats.dropped += 1;
            return;
        };
        let place = strike.place(view.camera, view.looking);
        let toward = view.camera - place;
        let facing = det::quat_from_rotation_y(det::atan2(toward.x, toward.z));
        *bolt = Some(Bolt { strike, place, facing });
        // At reduced flashes it's held as it falls, never asking the limiter (M6 Z3).
        let screen = match self.ruled {
            None => Screen::Shown,
            Some(rule) if rule.reduced => Screen::Held,
            Some(_) => Screen::Waiting,
        };
        *flashing = Some((strike, place, screen));
        self.stats.strikes += 1;
        let thunder = Thunder { place, distance: strike.distance };
        match self.waiting.iter_mut().find(|waiting| waiting.is_none()) {
            Some(waiting) => *waiting = Some((strike.at + f64::from(strike.thunder_delay()), thunder)),
            None => self.stats.dropped += 1,
        }
    }

    /// `strike` held inside the region whose state strikes: drawn halfway toward the camera twice at most.
    fn within(strike: Strike, view: LightningView, inside: Option<&dyn Fn(Vec3) -> bool>) -> Option<Strike> {
        let Some(inside) = inside else { return Some(strike) };
        let mut drawn = strike;
        for _ in 0..3 {
            // At the camera's height, where the region was chosen: the foot may be under a shallow one's floor. Or at
            // the foot: the camera may have risen out of the region, whose weather strikes on as it fades.
            let foot = drawn.place(view.camera, view.looking);
            if inside(foot.with_y(view.camera.y)) || inside(foot) {
                return Some(drawn);
            }
            drawn.distance *= 0.5;
        }
        None
    }

    /// The flash's weight over the whole frame this frame, 0 to [`FLASH_PEAK`]: what
    /// [`TimeOfDay::set_lightning_flash`](crate::tod::TimeOfDay::set_lightning_flash) lays. A strike the flash
    /// limiter held or hasn't taken yet, and every strike at reduced flashes, weighs [`HELD_FLASH`] at most (M6 Z3).
    #[must_use]
    pub fn flash(&self) -> f32 {
        self.flash
    }

    /// Where each strike still flashing fell and its flash's weight this frame, at most [`MAX_FRAME_STRIKES`]: what
    /// lights the storm deck from within over it and the storm cells near it (M6 Y4), read, never stepped. Its
    /// whole pulse while its flash over the whole frame shows, and one swell while that is held (M6 Z3).
    pub fn flashes(&self) -> impl Iterator<Item = (Vec3, f32)> + '_ {
        self.lit.iter().flatten().copied()
    }

    /// The bolts of the strikes that fell this frame.
    pub fn bolts(&self) -> impl Iterator<Item = Bolt> + '_ {
        self.bolts.iter().flatten().copied()
    }

    /// The thunders due this frame.
    pub fn thunders(&self) -> impl Iterator<Item = Thunder> + '_ {
        self.thunders.iter().flatten().copied()
    }

    #[must_use]
    pub fn stats(&self) -> LightningStats {
        self.stats
    }
}

#[cfg(test)]
mod tests;
