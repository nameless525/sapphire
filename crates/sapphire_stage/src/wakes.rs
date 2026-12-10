//! Rings, wakes and splashes on the water (M6 W5): what a swimmer leaves on the surface, as presentation alone.
//!
//! - **Marks** ([`WaterMark`], [`Scene::mark_water`](crate::scene::Scene::mark_water)): an entry, a leave, a dive, a
//!   surfacing or a stroke at a point on the surface, which its show drains from its fight once a presented frame
//!   (the arena's swim events, M6 A19), each as old as the steps since its tick. Each starts a ring on the water of
//!   its own strength and size, that long ago (none past [`RING_EVENT_LIFE`]), and all but a surfacing a splash
//!   (none later than [`SPLASH_LATE`]: a splash can't start partway) among the world's effects ([`SPLASH_ENTER`] and the rest, `sapphire_vfx`'s default
//!   library), on the world's budget and clock, never combat's: its droplets end where they fall back to the
//!   surface it was placed on (N2's ground).
//! - **Wakes** ([`Scene::follow_swimmer`](crate::scene::Scene::follow_swimmer)): a swimmer at the surface, followed
//!   each presented frame, leaves a ring every [`WAKE_SPACING`] metres it swims at [`WAKE_LEAST_SPEED`] or faster,
//!   carrying its velocity. The rings spread slower than it swims ([`RING_EVENT_SPEED`]), so behind it they meet
//!   in a V, and the water draws each weaker ahead of the way it went (`rings.wgsl`). No second shape, no texture.
//! - **What the water draws** ([`FramePacket::ring_events`](sapphire_render::FramePacket::ring_events)): the live
//!   rings, each until [`RING_EVENT_LIFE`] after it started, the ones that show most first (strength by what's
//!   left of its life squared, over its distance from the camera, at least a metre: the newest rings at a swimmer
//!   win over older, fainter ones nearer the camera), at most the tier's (`tiers.ron`'s `water.ring_events`: 32,
//!   32, 16 and 8); the rest are counted not sent this frame. At most [`MAX_LIVE`] are kept: past it the oldest go,
//!   counted.
//! - **A pure function of the marks and the clock:** a mark's ring starts at the frame's presented clock
//!   ([`Wakes::begin`]) less its age, a wake's at that clock, so two stages given the same marks and follows at the
//!   same clocks draw the same rings, and nothing reaches a step or a checksum.
//! - **Counters (R9):** [`WakeStats`]: the rings live, sent and not sent, the marks and wake points made, the
//!   splashes spawned and refused, and the swim events their list dropped. `--wakes off` (development builds)
//!   makes none of either.
//!
//! What H6b adds: a wading body's legs and a walker's wake are more marks and follows by the same calls, on the
//! same buffer and cap.

use sapphire_math::Vec3;
use sapphire_render::{RING_EVENT_LIFE, RING_EVENT_SPEED, RingEvent};
use sapphire_vfx::Placement;
use sapphire_world::effects::WorldEffects;

/// The world's splash where a swimmer enters the water: a crown of droplets and a white burst.
pub const SPLASH_ENTER: &str = "swim_splash_enter";
/// The world's splash where a swimmer dives under.
pub const SPLASH_DIVE: &str = "swim_splash_dive";
/// The world's splash where a swimmer climbs or steps out: water running off.
pub const SPLASH_LEAVE: &str = "swim_splash_leave";
/// The world's splash of a stroke at the surface: a few droplets off the hand.
pub const SPLASH_STROKE: &str = "swim_splash_stroke";

/// Every splash a mark may spawn, for a stage's pipeline inventory.
pub const SPLASHES: [&str; 4] = [SPLASH_ENTER, SPLASH_DIVE, SPLASH_LEAVE, SPLASH_STROKE];

/// The latest a mark's splash is spawned, seconds after its event: a splash plays from its start, so one from a
/// step no frame presented for this long is let go (its ring still starts that long ago).
pub const SPLASH_LATE: f32 = 0.25;

/// The most rings kept live: past it, the oldest are let go and counted.
pub const MAX_LIVE: usize = 64;
/// How far a swimmer swims between the rings of its wake, metres.
pub const WAKE_SPACING: f32 = 0.5;
/// The least speed a swimmer leaves a wake at, metres a second: treading water leaves none.
pub const WAKE_LEAST_SPEED: f32 = 0.3;
/// The speed at which a wake's rings are at their strongest, metres a second: a surface swim's.
const WAKE_FULL_SPEED: f32 = 2.5;
/// A wake ring's strength at [`WAKE_FULL_SPEED`].
const WAKE_STRENGTH: f32 = 0.6;
/// How far a followed swimmer may move between two frames before it's taken as a jump (a respawn, a cut) and its
/// wake starts again from where it is, metres.
const WAKE_JUMP: f32 = 3.0;
/// The most swimmers followed at once.
pub const MAX_SWIMMERS: usize = 8;

/// What happened on the water at a point (M6 W5): a swim event's kind, as a show drains them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterMark {
    /// Into the water, at the surface.
    Enter,
    /// Out of it.
    Leave,
    /// Under the surface, from it.
    Dive,
    /// Back up to the surface.
    Surface,
    /// A stroke's sweep.
    Stroke,
}

impl WaterMark {
    /// Its ring's strength, 0 to 1, and size (a stroke's 1).
    const fn ring(self) -> (f32, f32) {
        match self {
            Self::Enter => (1.0, 2.2),
            Self::Dive => (1.0, 1.8),
            Self::Leave => (0.8, 1.4),
            Self::Surface => (0.7, 1.4),
            Self::Stroke => (0.8, 1.0),
        }
    }

    /// Its splash among the world's effects, by name: none for a surfacing, which breaks the water quietly.
    #[must_use]
    pub const fn splash(self) -> Option<&'static str> {
        match self {
            Self::Enter => Some(SPLASH_ENTER),
            Self::Dive => Some(SPLASH_DIVE),
            Self::Leave => Some(SPLASH_LEAVE),
            Self::Stroke => Some(SPLASH_STROKE),
            Self::Surface => None,
        }
    }
}

/// What the water's marks did in the last frame (M6 W5, rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WakeStats {
    /// Rings live: started within their life.
    pub live: u32,
    /// Rings sent to the water this frame: those that show most ([`show`]), at most the tier's.
    pub sent: u32,
    /// Rings not sent: live but past the tier's this frame (a ring frame by frame, so a sum over frames counts
    /// ring-frames, not rings), and the oldest let go past [`MAX_LIVE`] since the last frame.
    pub dropped: u32,
    /// Marks made since the last frame: entries, leaves, dives, surfacings and strokes.
    pub marks: u32,
    /// Wake rings started since the last frame.
    pub wake_points: u32,
    /// Splashes spawned among the world's effects since the last frame.
    pub splashes: u32,
    /// Splashes the world's effects refused since the last frame: a budget full, or a library without the preset.
    pub splashes_dropped: u32,
    /// Swim events their list dropped since the last frame, before a presented frame drained them (more than
    /// `MAX_SWIM_EVENTS` between two presented frames).
    pub swim_events_dropped: u32,
}

/// A ring started on the water.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Live {
    at: Vec3,
    /// When, on the presented clock, seconds.
    start: f64,
    velocity: [f32; 2],
    strength: f32,
    size: f32,
}

/// A swimmer followed for its wake: where its last wake ring started, and when.
#[derive(Clone, Copy, Debug)]
struct Swimmer {
    id: u64,
    last: Vec3,
    since: f64,
    seen: bool,
}

/// The stage's rings on the water (see the [module docs](self)).
#[derive(Debug)]
pub(crate) struct Wakes {
    /// Whether marks and swimmers make rings and splashes (`--wakes`, development builds).
    pub on: bool,
    /// Whether the zone on stage holds water (its scene sets it as the zone opens), so the splashes' pipelines are
    /// declared before the water twin has its bodies.
    pub zone_water: bool,
    /// Whether the stage draws water at all (its scene sets it as a zone opens; `--water off` draws none): where it
    /// doesn't, nothing is marked or followed.
    pub water_drawn: bool,
    /// The tier's most sent a frame (`tiers.ron`'s `water.ring_events`).
    pub cap: usize,
    /// The swim events' list's dropped count as last read ([`Self::count_swim_events_dropped`]).
    swim_events_dropped: u64,
    now: f64,
    live: Vec<Live>,
    swimmers: Vec<Swimmer>,
    /// The live rings' negated shows ([`show`]) and places, those that show most first, rebuilt each frame.
    order: Vec<(f32, usize)>,
    /// What this frame has done so far; [`Self::stats`] the last frame's.
    counting: WakeStats,
    pub stats: WakeStats,
}

impl Default for Wakes {
    fn default() -> Self {
        Self {
            on: true,
            zone_water: false,
            water_drawn: true,
            cap: sapphire_render::MAX_RING_EVENTS,
            swim_events_dropped: 0,
            now: 0.0,
            live: Vec::with_capacity(MAX_LIVE),
            swimmers: Vec::with_capacity(MAX_SWIMMERS),
            order: Vec::with_capacity(MAX_LIVE),
            counting: WakeStats::default(),
            stats: WakeStats::default(),
        }
    }
}

impl Wakes {
    /// Starts a presented frame at `now`, seconds on the presented clock: the marks and follows until
    /// [`Self::write`] start their rings then.
    pub fn begin(&mut self, now: f64) {
        self.now = now;
        for swimmer in &mut self.swimmers {
            swimmer.seen = false;
        }
    }

    /// Starts a ring of `mark`'s at `at`, on the surface, `age` seconds ago, and its splash in `effects` if it has
    /// one and `age` is within [`SPLASH_LATE`]. A mark past [`RING_EVENT_LIFE`] makes neither. Allocates nothing.
    pub fn mark(&mut self, mark: WaterMark, at: Vec3, age: f32, effects: Option<&mut WorldEffects>) {
        // A NaN age reads as 0 (`max` takes the number).
        let age = age.max(0.0);
        if !self.on || !at.is_finite() || age >= RING_EVENT_LIFE {
            return;
        }
        let (strength, size) = mark.ring();
        self.start(Live { at, start: self.now - f64::from(age), velocity: [0.0; 2], strength, size });
        self.counting.marks += 1;
        if age > SPLASH_LATE {
            return;
        }
        let (Some(name), Some(effects)) = (mark.splash(), effects) else { return };
        match effects.find(name).and_then(|effect| effects.spawn(effect, Placement::at(at))) {
            Some(_) => self.counting.splashes += 1,
            None => self.counting.splashes_dropped += 1,
        }
    }

    /// Follows swimmer `id` at the surface at `at` this frame: a wake ring where it has swum [`WAKE_SPACING`] since
    /// its last at [`WAKE_LEAST_SPEED`] or faster. A swimmer not followed in a frame is forgotten at its
    /// [`Self::write`], and starts again from where it is next followed. Allocates nothing.
    pub fn follow(&mut self, id: u64, at: Vec3) {
        if !self.on || !at.is_finite() {
            return;
        }
        let now = self.now;
        let Some(swimmer) = self.swimmers.iter_mut().find(|swimmer| swimmer.id == id) else {
            if self.swimmers.len() < MAX_SWIMMERS {
                self.swimmers.push(Swimmer { id, last: at, since: now, seen: true });
            }
            return;
        };
        swimmer.seen = true;
        let moved = Vec3::new(at.x - swimmer.last.x, 0.0, at.z - swimmer.last.z);
        let distance = moved.length();
        if distance > WAKE_JUMP {
            *swimmer = Swimmer { id, last: at, since: now, seen: true };
            return;
        }
        if distance < WAKE_SPACING {
            return;
        }
        let seconds = (now - swimmer.since) as f32;
        let speed = if seconds > 0.0 { distance / seconds } else { 0.0 };
        *swimmer = Swimmer { id, last: at, since: now, seen: true };
        if speed < WAKE_LEAST_SPEED {
            return;
        }
        let velocity = moved * (speed / distance);
        let strength = WAKE_STRENGTH * (speed / WAKE_FULL_SPEED).min(1.0);
        self.start(Live { at, start: now, velocity: [velocity.x, velocity.z], strength, size: 1.0 });
        self.counting.wake_points += 1;
    }

    /// Counts what the swim events' list has dropped over its life, `total`, since it was last read: a new list
    /// (a new arena) counts from its own. Allocates nothing.
    pub fn count_swim_events_dropped(&mut self, total: u64) {
        let since = if total >= self.swim_events_dropped { total - self.swim_events_dropped } else { total };
        self.counting.swim_events_dropped += u32::try_from(since).unwrap_or(u32::MAX);
        self.swim_events_dropped = total;
    }

    /// Lets go of the rings past their life and the swimmers not followed this frame, and writes the frame's rings
    /// into `out`, those that show most from `eye` first ([`show`]), at most the tier's; then the frame's counts
    /// become [`Self::stats`]. Allocates nothing once `out` holds a frame's.
    pub fn write(&mut self, eye: Vec3, out: &mut Vec<RingEvent>) {
        let now = self.now;
        self.live.retain(|live| now - live.start < f64::from(RING_EVENT_LIFE));
        self.swimmers.retain(|swimmer| swimmer.seen);
        self.order.clear();
        self.order.extend(self.live.iter().enumerate().map(|(index, live)| {
            let age = (now - live.start) as f32;
            (-show(live.strength, age, live.at.distance(eye)), index)
        }));
        self.order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let sent = self.order.len().min(self.cap);
        out.extend(self.order[..sent].iter().map(|&(_, index)| {
            let live = &self.live[index];
            RingEvent {
                at: live.at,
                age: (now - live.start) as f32,
                velocity: live.velocity,
                strength: live.strength,
                size: live.size,
            }
        }));
        let counting = std::mem::take(&mut self.counting);
        self.stats = WakeStats {
            live: self.live.len() as u32,
            sent: sent as u32,
            dropped: counting.dropped + (self.order.len() - sent) as u32,
            ..counting
        };
    }

    /// Keeps `live`, letting the oldest go if [`MAX_LIVE`] are.
    fn start(&mut self, live: Live) {
        if self.live.len() == MAX_LIVE {
            self.live.remove(0);
            self.counting.dropped += 1;
        }
        self.live.push(live);
    }
}

/// How much a ring of `strength`, `age` seconds old, shows `distance` metres from the camera: what ranks the rings
/// sent when more are live than the tier draws. Its strength by what's left of its life squared (as its waves
/// fade), over its distance, at least a metre: so the newest rings at a swimmer outrank older, fainter ones between
/// it and the camera, and a ring leaves the drawn set as it fades rather than as the camera moves.
#[must_use]
pub fn show(strength: f32, age: f32, distance: f32) -> f32 {
    let left = (1.0 - age / RING_EVENT_LIFE).clamp(0.0, 1.0);
    strength * left * left / distance.max(1.0)
}

/// A wake's arms' half angle behind a swimmer at `speed` metres a second, degrees: where its rings, spreading at
/// [`RING_EVENT_SPEED`], meet (the sine of the angle is their speed over its). None at or under their speed.
#[must_use]
pub fn wake_half_angle(speed: f32) -> Option<f32> {
    (speed > RING_EVENT_SPEED).then(|| (RING_EVENT_SPEED / speed).asin().to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A swimmer swimming north along -Z at `speed`, followed at 60 frames a second for `seconds`, stroking every
    /// second, the frames' rings written from `eye`.
    fn swim(wakes: &mut Wakes, speed: f32, seconds: f64, eye: Vec3) -> Vec<Vec<RingEvent>> {
        let mut frames = Vec::new();
        let frame_count = (seconds * 60.0) as u32;
        for frame in 0..frame_count {
            let now = f64::from(frame) / 60.0;
            wakes.begin(now);
            let at = Vec3::new(0.0, -0.25, -speed * now as f32);
            if frame % 60 == 30 {
                wakes.mark(WaterMark::Stroke, at, 0.0, None);
            }
            wakes.follow(7, at);
            let mut out = Vec::new();
            wakes.write(eye, &mut out);
            frames.push(out);
        }
        frames
    }

    #[test]
    fn the_rings_are_a_pure_function_of_the_marks_and_the_clock() {
        let eye = Vec3::new(3.0, 2.0, 1.0);
        let first = swim(&mut Wakes::default(), 1.5, 4.0, eye);
        let second = swim(&mut Wakes::default(), 1.5, 4.0, eye);
        assert_eq!(first, second);
        assert!(first.iter().any(|frame| frame.len() > 4), "a swim leaves rings");
    }

    #[test]
    fn a_swimmer_leaves_a_wake_ring_every_spacing_and_none_treading_water() {
        let mut wakes = Wakes { cap: 64, ..Wakes::default() };
        let mut points = 0;
        for frame in 0..120 {
            let now = f64::from(frame) / 60.0;
            wakes.begin(now);
            wakes.follow(1, Vec3::new(0.0, 0.0, -1.5 * now as f32));
            wakes.write(Vec3::ZERO, &mut Vec::new());
            points += wakes.stats.wake_points;
        }
        // 3 m swum in two seconds: a ring every 0.5 m (or a frame's swim past it) after the first follow.
        assert!((5..=6).contains(&points), "{points}");
        let mut treading = Wakes::default();
        for frame in 0..120 {
            treading.begin(f64::from(frame) / 60.0);
            treading.follow(1, Vec3::new(0.1 * (frame % 2) as f32, 0.0, 0.0));
            treading.write(Vec3::ZERO, &mut Vec::new());
            assert_eq!(treading.stats.wake_points, 0);
        }
    }

    #[test]
    fn the_newest_rings_at_a_swimmer_outrank_older_fainter_ones_nearer_the_camera() {
        let mut wakes = Wakes { cap: 2, ..Wakes::default() };
        wakes.begin(10.0);
        // Two old strokes a metre and two from the camera, then two new ones at the swimmer, six metres off.
        wakes.mark(WaterMark::Stroke, Vec3::new(1.0, 0.0, 0.0), 1.6, None);
        wakes.mark(WaterMark::Stroke, Vec3::new(2.0, 0.0, 0.0), 1.6, None);
        wakes.mark(WaterMark::Stroke, Vec3::new(6.0, 0.0, 0.0), 0.1, None);
        wakes.mark(WaterMark::Enter, Vec3::new(6.5, 0.0, 0.0), 0.0, None);
        let mut out = Vec::new();
        wakes.write(Vec3::ZERO, &mut out);
        let xs: Vec<f32> = out.iter().map(|event| event.at.x).collect();
        assert_eq!(xs, [6.5, 6.0]);
        assert!(show(1.0, 0.0, 0.2) == show(1.0, 0.0, 1.0), "a metre at the least");
        assert_eq!(show(1.0, RING_EVENT_LIFE, 1.0), 0.0);
    }

    #[test]
    fn a_marks_ring_starts_as_long_ago_as_its_event_and_none_past_its_life() {
        let mut wakes = Wakes::default();
        wakes.begin(10.0);
        wakes.mark(WaterMark::Stroke, Vec3::ZERO, 0.5, None);
        wakes.mark(WaterMark::Stroke, Vec3::X, RING_EVENT_LIFE, None);
        wakes.mark(WaterMark::Stroke, Vec3::Z, -1.0, None);
        let mut out = Vec::new();
        wakes.write(Vec3::ZERO, &mut out);
        let ages: Vec<f32> = out.iter().map(|event| event.age).collect();
        assert_eq!(out.len(), 2, "{ages:?}");
        assert!(ages.iter().any(|age| (age - 0.5).abs() < 1e-6) && ages.contains(&0.0), "{ages:?}");
        assert_eq!(wakes.stats.marks, 2);
    }

    #[test]
    fn the_swim_events_dropped_are_counted_since_the_last_read() {
        let mut wakes = Wakes::default();
        wakes.count_swim_events_dropped(3);
        wakes.write(Vec3::ZERO, &mut Vec::new());
        assert_eq!(wakes.stats.swim_events_dropped, 3);
        wakes.count_swim_events_dropped(5);
        wakes.write(Vec3::ZERO, &mut Vec::new());
        assert_eq!(wakes.stats.swim_events_dropped, 2);
        // A new list (a new arena) counts from its own.
        wakes.count_swim_events_dropped(1);
        wakes.write(Vec3::ZERO, &mut Vec::new());
        assert_eq!(wakes.stats.swim_events_dropped, 1);
    }

    #[test]
    fn a_frame_sends_the_nearest_of_like_rings_under_the_tiers_cap_and_counts_the_rest() {
        let mut wakes = Wakes { cap: 8, ..Wakes::default() };
        wakes.begin(10.0);
        for index in 0..20 {
            wakes.mark(WaterMark::Stroke, Vec3::new(index as f32, 0.0, 0.0), 0.0, None);
        }
        let mut out = Vec::new();
        wakes.write(Vec3::new(20.0, 0.0, 0.0), &mut out);
        assert_eq!(out.len(), 8);
        let xs: Vec<f32> = out.iter().map(|event| event.at.x).collect();
        assert_eq!(xs, [19.0, 18.0, 17.0, 16.0, 15.0, 14.0, 13.0, 12.0]);
        assert_eq!(
            wakes.stats,
            WakeStats { live: 20, sent: 8, dropped: 12, marks: 20, ..WakeStats::default() }
        );
    }

    #[test]
    fn a_ring_goes_at_the_end_of_its_life_and_the_oldest_past_the_most_kept() {
        let mut wakes = Wakes::default();
        wakes.begin(0.0);
        wakes.mark(WaterMark::Enter, Vec3::ZERO, 0.0, None);
        let mut out = Vec::new();
        wakes.begin(f64::from(RING_EVENT_LIFE) - 0.01);
        wakes.write(Vec3::ZERO, &mut out);
        assert_eq!(out.len(), 1);
        assert!((out[0].age - (RING_EVENT_LIFE - 0.01)).abs() < 1e-4);
        out.clear();
        wakes.begin(f64::from(RING_EVENT_LIFE));
        wakes.write(Vec3::ZERO, &mut out);
        assert!(out.is_empty());
        assert_eq!(wakes.stats.live, 0);

        wakes.begin(100.0);
        for index in 0..MAX_LIVE + 3 {
            wakes.mark(WaterMark::Stroke, Vec3::new(index as f32, 0.0, 0.0), 0.0, None);
        }
        wakes.write(Vec3::ZERO, &mut out);
        assert_eq!(wakes.stats.live, MAX_LIVE as u32);
        assert_eq!(wakes.stats.dropped, 3 + (MAX_LIVE - wakes.cap) as u32);
    }

    #[test]
    fn off_makes_no_ring() {
        let mut wakes = Wakes { on: false, ..Wakes::default() };
        let frames = swim(&mut wakes, 1.5, 2.0, Vec3::ZERO);
        assert!(frames.iter().all(Vec::is_empty));
        assert_eq!(wakes.stats, WakeStats::default());
    }

    #[test]
    fn a_surface_swims_wake_opens_in_a_v() {
        // A surface swim (2.5 m/s) against the rings' 0.8 m/s: arms about 18.7° each side, near a boat's Kelvin
        // wedge (19.5°).
        let angle = wake_half_angle(2.5).expect("faster than the rings");
        assert!((18.0..19.5).contains(&angle), "{angle}");
        assert_eq!(wake_half_angle(RING_EVENT_SPEED), None);
    }

    #[test]
    fn a_stroke_carries_no_heading_and_a_wake_point_its_swimmers() {
        let frames = swim(&mut Wakes { cap: 64, ..Wakes::default() }, 1.5, 1.0, Vec3::ZERO);
        let last = frames.last().expect("frames");
        let stroke = last.iter().find(|event| event.size == 1.0 && event.velocity == [0.0; 2]);
        assert!(stroke.is_some(), "the stroke's ring");
        let wake = last.iter().find(|event| event.velocity != [0.0; 2]).expect("a wake ring");
        assert!(
            wake.velocity[0].abs() < 1e-5 && (wake.velocity[1] + 1.5).abs() < 0.05,
            "{:?}",
            wake.velocity
        );
    }
}
