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
//! - **Waders** (M6 H6b, [`Scene::follow_wader`](crate::scene::Scene::follow_wader)): a body on its own feet
//!   with water over them by [`WADE_LEAST`] or more (and short of a swim) is followed each presented frame. Its
//!   legs ring the water where they stand, a leg a step ([`WADE_STEP`], the legs taking turns either side of its
//!   way), and stir it about them every [`WADE_STIR`] seconds while it stands; it leaves a wake as a swimmer does,
//!   weaker in shallower water; and stepping in or coming down into the water (faster than [`LAND_SPEED`]) marks
//!   it with W5's splashes, a run's steps ([`WADE_RUN`]) kicking up a stroke's. All on the same rings, cap and
//!   buffer, and the splashes on the world's budget: nothing new is drawn or declared. A body swimming or diving
//!   is followed afloat ([`Scene::follow_afloat`](crate::scene::Scene::follow_afloat)): no wader's marks, and back
//!   on its feet it starts afresh. `--wading off` (the sandbox) follows none.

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

/// The least water over a body's feet it wades in, metres (M6 H6b): shallower, it walks on the ground.
pub const WADE_LEAST: f32 = 0.1;
/// The depth under which a wader walks out of the water, metres: shallower than [`WADE_LEAST`], so a body hopping
/// or walking a bank along the line comes in once, not at every crossing.
pub const WADE_LEAVE: f32 = 0.07;
/// How far a wader walks between its legs' rings, metres: a step, the legs taking turns.
pub const WADE_STEP: f32 = 0.4;
/// How often a wader standing still stirs the water about its legs, seconds.
pub const WADE_STIR: f32 = 1.2;
/// How far either side of its way a wader's legs ring, metres.
const LEG_SPREAD: f32 = 0.1;
/// How fast a body's feet must come down into the water for it to land in it, metres a second: slower, it steps in.
pub const LAND_SPEED: f32 = 2.5;
/// The speed from which a wader's steps kick up a splash, metres a second: a run's (a walk is 2).
pub const WADE_RUN: f32 = 3.0;
/// The depth from which a wader's wake is as strong as a swimmer's, metres: about its knees; shallower, weaker.
const WADE_FULL_DEPTH: f32 = 0.4;
/// The most waders followed at once: bodies in the water first ([`Wakes::wade`]).
pub const MAX_WADERS: usize = 8;
/// The share of the tier's cap a wader's legs and wake keep live, at most: one wader within half of it, so two fill
/// it and no ring of a lone one is ranked out while it still shows.
const WADER_SHARE: usize = 2;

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
    /// A walker's first step into the water (M6 H6b).
    WadeIn,
    /// A body coming down into the water onto its feet, from a jump or a fall.
    Land,
    /// A wader's step, at its leg.
    Step,
    /// A wader's running step, kicking the water up.
    Kick,
    /// A wader standing still, stirring the water about its legs.
    Stir,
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
            Self::WadeIn => (1.0, 1.4),
            Self::Land => (1.0, 2.0),
            Self::Step => (1.0, 0.9),
            Self::Kick => (1.0, 1.1),
            Self::Stir => (0.6, 0.8),
        }
    }

    /// Whether a wader made it (M6 H6b), not a swimmer: what [`WakeStats::wading_marks`] counts.
    #[must_use]
    pub const fn wading(self) -> bool {
        matches!(self, Self::WadeIn | Self::Land | Self::Step | Self::Kick | Self::Stir)
    }

    /// Its splash among the world's effects, by name: none for a surfacing, which breaks the water quietly, nor a
    /// wader's walking step or stir. A wader's are W5's: a landing an entry's, a step in and a run's step a
    /// stroke's few droplets.
    #[must_use]
    pub const fn splash(self) -> Option<&'static str> {
        match self {
            Self::Enter | Self::Land => Some(SPLASH_ENTER),
            Self::Dive => Some(SPLASH_DIVE),
            Self::Leave => Some(SPLASH_LEAVE),
            Self::Stroke | Self::WadeIn | Self::Kick => Some(SPLASH_STROKE),
            Self::Surface | Self::Step | Self::Stir => None,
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
    /// Waders followed in the water this frame (M6 H6b).
    pub waders: u32,
    /// Waders' marks made since the last frame: steps in, landings, steps, kicks and stirs (not among `marks`).
    pub wading_marks: u32,
    /// Waders' wake rings started since the last frame (not among `wake_points`).
    pub wading_points: u32,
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

/// Where a followed body's last wake ring started, and when.
#[derive(Clone, Copy, Debug)]
struct Trail {
    last: Vec3,
    since: f64,
}

impl Trail {
    const fn at(at: Vec3, now: f64) -> Self {
        Self { last: at, since: now }
    }

    /// Followed to `at` at `now`: its wake ring's velocity and speed where it has gone [`WAKE_SPACING`] since its
    /// last, at [`WAKE_LEAST_SPEED`] or faster. A move past [`WAKE_JUMP`] starts it again from `at`.
    fn follow(&mut self, at: Vec3, now: f64) -> Option<(Vec3, f32)> {
        let moved = Vec3::new(at.x - self.last.x, 0.0, at.z - self.last.z);
        let distance = moved.length();
        if distance > WAKE_JUMP {
            *self = Self::at(at, now);
            return None;
        }
        if distance < WAKE_SPACING {
            return None;
        }
        let seconds = (now - self.since) as f32;
        let speed = if seconds > 0.0 { distance / seconds } else { 0.0 };
        *self = Self::at(at, now);
        (speed >= WAKE_LEAST_SPEED).then(|| (moved * (speed / distance), speed))
    }
}

/// A swimmer followed for its wake.
#[derive(Clone, Copy, Debug)]
struct Swimmer {
    id: u64,
    trail: Trail,
    seen: bool,
}

/// A body followed on its feet for what it stirs in the water (M6 H6b).
#[derive(Clone, Copy, Debug)]
struct Wader {
    id: u64,
    /// Its feet as last followed, and when.
    feet: Vec3,
    at: f64,
    /// Whether it stood in the water then.
    wading: bool,
    /// Whether it swam or dove then ([`Wakes::afloat`]): back on its feet, it starts afresh.
    afloat: bool,
    /// How fast its feet were coming down then, metres a second, from the frame before: a step down a bank into the
    /// water is a frame's drop, so what lands is how it was falling before it met the water.
    sinking: f32,
    /// Where its feet were at its last leg's ring, and when; and whether its left leg rings next.
    step: Vec3,
    stepped: f64,
    left: bool,
    trail: Trail,
    /// When its last wake ring started.
    waked: f64,
    seen: bool,
}

impl Wader {
    /// First followed at `feet`, `wading` or not, at `now`: no mark, since nothing was seen to come in.
    const fn new(id: u64, feet: Vec3, wading: bool, now: f64) -> Self {
        Self {
            id,
            feet,
            at: now,
            wading,
            afloat: false,
            sinking: 0.0,
            step: feet,
            stepped: now,
            left: true,
            trail: Trail::at(feet, now),
            waked: f64::NEG_INFINITY,
            seen: true,
        }
    }
}

/// The stage's rings on the water (see the [module docs](self)).
#[derive(Debug)]
pub(crate) struct Wakes {
    /// Whether marks and swimmers make rings and splashes (`--wakes`, development builds).
    pub on: bool,
    /// Whether waders do (M6 H6b, `--wading`): off, none is followed.
    pub wading: bool,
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
    waders: Vec<Wader>,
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
            wading: true,
            zone_water: false,
            water_drawn: true,
            cap: sapphire_render::MAX_RING_EVENTS,
            swim_events_dropped: 0,
            now: 0.0,
            live: Vec::with_capacity(MAX_LIVE),
            swimmers: Vec::with_capacity(MAX_SWIMMERS),
            waders: Vec::with_capacity(MAX_WADERS),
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
        for wader in &mut self.waders {
            wader.seen = false;
        }
    }

    /// Forgets the swimmers and waders followed (M6 H6b): the zone on stage changed, so where they were means
    /// nothing now, and each starts afresh where it is next followed. The rings already started play out.
    pub fn forget(&mut self) {
        self.swimmers.clear();
        self.waders.clear();
    }

    /// A new run clears even the rings still playing. Keep the tier, switches and pool storage.
    pub fn start_over(&mut self) {
        self.forget();
        self.live.clear();
        self.order.clear();
        self.swim_events_dropped = 0;
        self.counting = WakeStats::default();
        self.stats = WakeStats::default();
    }

    /// The least time between a wader's legs' rings and between its wake's, seconds: what keeps one wader's live
    /// rings within its share of the tier's cap ([`WADER_SHARE`]), half for its legs and half for its wake, each
    /// living [`RING_EVENT_LIFE`] (a step a quarter of a second on the desktops' 32, a second on Mobile-Low's 8).
    fn wader_gaps(&self) -> (f64, f64) {
        let share = (self.cap / WADER_SHARE).max(2);
        let legs = share / 2;
        let gap = |rings: usize| f64::from(RING_EVENT_LIFE) / rings as f64 + 1e-6;
        (gap(legs), gap(share - legs))
    }

    /// Where a body first followed takes a wader's slot: a free one, or, the table full and the body in the water,
    /// one held by a body that is neither (M6 H6b): only bodies in water need it.
    fn wader_slot(&self, wading: bool) -> Option<usize> {
        if self.waders.len() < MAX_WADERS {
            return Some(self.waders.len());
        }
        wading.then(|| self.waders.iter().position(|wader| !wader.wading && !wader.afloat)).flatten()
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
        if mark.wading() {
            self.counting.wading_marks += 1;
        } else {
            self.counting.marks += 1;
        }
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
                self.swimmers.push(Swimmer { id, trail: Trail::at(at, now), seen: true });
            }
            return;
        };
        swimmer.seen = true;
        let Some((velocity, speed)) = swimmer.trail.follow(at, now) else { return };
        self.wake(at, velocity, WAKE_STRENGTH * (speed / WAKE_FULL_SPEED).min(1.0));
        self.counting.wake_points += 1;
    }

    /// Follows body `id` on its feet at `feet` this frame (M6 H6b), `surface` the water's height over them where
    /// they stand in a body (`None` out of any), and spawns its splashes in `effects`: wading where the water stands
    /// [`WADE_LEAST`] or more over its feet. A body first followed in the water marks nothing that frame; one
    /// followed before and dry steps in (or lands, its feet coming down at [`LAND_SPEED`] or faster over the frames
    /// before); a wader rings
    /// at a leg every [`WADE_STEP`] it walks, the legs taking turns, a run's step kicking up a splash, stirs the water
    /// about its legs every [`WADE_STIR`] seconds it doesn't, and leaves a wake as a swimmer does, by its depth. The
    /// caller follows a body here only while it isn't swimming. A body not followed in a frame is forgotten at its
    /// [`Self::write`]. Allocates nothing.
    pub fn wade(
        &mut self,
        id: u64,
        feet: Vec3,
        surface: Option<f32>,
        mut effects: Option<&mut WorldEffects>,
    ) {
        if !self.on || !self.wading || !feet.is_finite() {
            return;
        }
        let now = self.now;
        let depth = surface.map_or(0.0, |surface| surface - feet.y);
        // A NaN depth wades none; a body comes in at `WADE_LEAST` and walks out under `WADE_LEAVE`.
        let entering = depth >= WADE_LEAST;
        let Some(index) = self.waders.iter().position(|wader| wader.id == id) else {
            if let Some(slot) = self.wader_slot(entering) {
                let wader = Wader::new(id, feet, entering, now);
                if slot == self.waders.len() {
                    self.waders.push(wader);
                } else {
                    self.waders[slot] = wader;
                }
                self.counting.waders += u32::from(entering);
            }
            return;
        };
        let was = self.waders[index];
        let across = Vec3::new(feet.x - was.feet.x, 0.0, feet.z - was.feet.z).length();
        if was.afloat || across > WAKE_JUMP {
            self.waders[index] = Wader::new(id, feet, entering, now);
            self.counting.waders += u32::from(entering);
            return;
        }
        let wading = if was.wading { depth >= WADE_LEAVE } else { entering };
        let seconds = (now - was.at) as f32;
        let sinking = if seconds > 0.0 { (was.feet.y - feet.y) / seconds } else { was.sinking };
        let mut wader = Wader { feet, at: now, wading, sinking, seen: true, ..was };
        if !wading {
            wader.trail = Trail::at(feet, now);
            self.waders[index] = wader;
            return;
        }
        self.counting.waders += 1;
        let water = Vec3::new(feet.x, feet.y + depth, feet.z);
        if was.wading {
            let (step_gap, wake_gap) = self.wader_gaps();
            let way = Vec3::new(feet.x - was.step.x, 0.0, feet.z - was.step.z);
            let walked = way.length();
            // A step too soon after the last for the tier's cap waits: the next ring is a longer stride's.
            if walked >= WADE_STEP && now - was.stepped >= step_gap {
                let seconds = (now - was.stepped) as f32;
                let speed = if seconds > 0.0 { walked / seconds } else { 0.0 };
                let leg = if was.left { LEG_SPREAD } else { -LEG_SPREAD };
                let side = Vec3::new(-way.z, 0.0, way.x) * (leg / walked);
                let mark = if speed >= WADE_RUN { WaterMark::Kick } else { WaterMark::Step };
                self.mark(mark, water + side, 0.0, effects.as_deref_mut());
                (wader.step, wader.stepped, wader.left) = (feet, now, !was.left);
            } else if walked < WADE_STEP && now - was.stepped >= f64::from(WADE_STIR) {
                self.mark(WaterMark::Stir, water, 0.0, effects.as_deref_mut());
                wader.stepped = now;
            }
            self.waders[index] = wader;
            self.wade_wake(index, water, depth, wake_gap);
            return;
        }
        let mark = if was.sinking >= LAND_SPEED { WaterMark::Land } else { WaterMark::WadeIn };
        self.mark(mark, water, 0.0, effects);
        (wader.step, wader.stepped, wader.trail) = (feet, now, Trail::at(water, now));
        self.waders[index] = wader;
    }

    /// Follows body `id` this frame while it swims or dives (M6 H6b): out of the waders' (its swim is
    /// [`Self::mark`]'s and [`Self::follow`]'s), but followed, so the stage doesn't take it for a wader of its own;
    /// back on its feet it starts afresh, as a body first followed, marking nothing (its leave is the swim's).
    /// Allocates nothing.
    pub fn afloat(&mut self, id: u64) {
        if !self.on || !self.wading {
            return;
        }
        if let Some(index) = self.waders.iter().position(|wader| wader.id == id) {
            (self.waders[index].afloat, self.waders[index].seen) = (true, true);
        } else if let Some(slot) = self.wader_slot(true) {
            let wader = Wader { afloat: true, ..Wader::new(id, Vec3::ZERO, false, self.now) };
            if slot == self.waders.len() {
                self.waders.push(wader);
            } else {
                self.waders[slot] = wader;
            }
        }
    }

    /// Whether body `id` was followed as a wader this frame, in the water or out of it, or afloat (M6 H6b).
    #[must_use]
    pub fn follows_wader(&self, id: u64) -> bool {
        self.waders.iter().any(|wader| wader.id == id && wader.seen)
    }

    /// Wader `index`'s wake, its trail followed to `water` (its feet's surface) `depth` deep: a ring where it has
    /// gone [`WAKE_SPACING`] since its last and `gap` seconds have passed, weaker in shallow water.
    fn wade_wake(&mut self, index: usize, water: Vec3, depth: f32, gap: f64) {
        let now = self.now;
        let wader = &mut self.waders[index];
        let Some((velocity, speed)) = wader.trail.follow(water, now) else { return };
        if now - wader.waked < gap {
            return;
        }
        wader.waked = now;
        let deep = (depth / WADE_FULL_DEPTH).min(1.0);
        self.wake(water, velocity, WAKE_STRENGTH * (speed / WAKE_FULL_SPEED).min(1.0) * deep);
        self.counting.wading_points += 1;
    }

    /// Starts a wake ring at `at` now, carrying `velocity`, of `strength`.
    fn wake(&mut self, at: Vec3, velocity: Vec3, strength: f32) {
        let start = self.now;
        self.start(Live { at, start, velocity: [velocity.x, velocity.z], strength, size: 1.0 });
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
        self.waders.retain(|wader| wader.seen);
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

    /// A body walking west along -X at `speed` from x = 3 on dry ground at 0 into a pond 0.3 m deep from x = 0 (its
    /// surface at 0, its bed at -0.3: the feet step down at the edge), followed at 60 frames a second for
    /// `seconds`, the frames' rings written from `eye`, with each frame's stats.
    fn wade(wakes: &mut Wakes, speed: f32, seconds: f64, eye: Vec3) -> Vec<(Vec<RingEvent>, WakeStats)> {
        let mut frames = Vec::new();
        for frame in 0..(seconds * 60.0) as u32 {
            let now = f64::from(frame) / 60.0;
            wakes.begin(now);
            let x = 3.0 - speed * now as f32;
            let (feet, surface) =
                if x > 0.0 { (Vec3::new(x, 0.0, 0.0), None) } else { (Vec3::new(x, -0.3, 0.0), Some(0.0)) };
            wakes.wade(9, feet, surface, None);
            let mut out = Vec::new();
            wakes.write(eye, &mut out);
            frames.push((out, wakes.stats));
        }
        frames
    }

    /// The marks' rings of a run of frames, by their strength and size: what tells a mark's kind.
    fn rings_of(frames: &[(Vec<RingEvent>, WakeStats)], mark: WaterMark) -> Vec<RingEvent> {
        let (strength, size) = mark.ring();
        let mut rings: Vec<RingEvent> = Vec::new();
        for (out, _) in frames {
            for event in out.iter().filter(|event| event.strength == strength && event.size == size) {
                if !rings.iter().any(|ring| ring.at == event.at) {
                    rings.push(*event);
                }
            }
        }
        rings
    }

    #[test]
    fn a_wader_steps_in_rings_at_its_legs_by_turns_and_leaves_a_wake() {
        let frames = wade(&mut Wakes { cap: 64, ..Wakes::default() }, 1.5, 4.0, Vec3::new(-3.0, 2.0, 4.0));
        let sum = |count: fn(&WakeStats) -> u32| frames.iter().map(|(_, stats)| count(stats)).sum::<u32>();
        // In at x = 0 after two seconds: one step in, then 3 m walked in the water over the last two.
        let stepped_in = rings_of(&frames, WaterMark::WadeIn);
        assert_eq!(stepped_in.len(), 1, "one step in");
        assert!(
            stepped_in[0].at.x <= 0.0 && stepped_in[0].at.y == 0.0,
            "on the surface: {:?}",
            stepped_in[0].at
        );
        // A leg a step (0.4 m), the legs taking turns either side of its way, on the surface.
        let steps = rings_of(&frames, WaterMark::Step);
        assert!((6..=8).contains(&steps.len()), "{}", steps.len());
        for pair in steps.windows(2) {
            assert!(pair[0].at.z * pair[1].at.z < 0.0, "the legs take turns: {:?}", pair);
            assert!((pair[0].at.z.abs() - LEG_SPREAD).abs() < 1e-5 && pair[0].at.y == 0.0);
        }
        assert!(rings_of(&frames, WaterMark::Kick).is_empty(), "a walk kicks none");
        // Its wake, as a swimmer's, weaker for the shallower water, carrying its velocity.
        let wake: Vec<&RingEvent> =
            frames.iter().flat_map(|(out, _)| out).filter(|event| event.velocity != [0.0; 2]).collect();
        assert!(!wake.is_empty());
        let full = WAKE_STRENGTH * 1.5 / WAKE_FULL_SPEED;
        assert!(wake.iter().all(|event| (event.strength - full * 0.3 / WADE_FULL_DEPTH).abs() < 1e-4));
        assert!(wake.iter().all(|event| (event.velocity[0] + 1.5).abs() < 0.05 && event.velocity[1] == 0.0));
        assert!((5..=6).contains(&sum(|stats| stats.wading_points)), "{}", sum(|stats| stats.wading_points));
        // Counted as a wader's, never a swimmer's.
        assert_eq!(sum(|stats| stats.wading_marks) as usize, 1 + steps.len());
        assert_eq!((sum(|stats| stats.marks), sum(|stats| stats.wake_points)), (0, 0));
        assert_eq!(frames.iter().filter(|(_, stats)| stats.waders == 1).count(), 120);
    }

    #[test]
    fn a_wader_standing_still_stirs_the_water_and_a_run_kicks_it_up() {
        let mut wakes = Wakes { cap: 64, ..Wakes::default() };
        let mut stirs = 0;
        for frame in 0..=600 {
            wakes.begin(f64::from(frame) / 60.0);
            wakes.wade(3, Vec3::new(0.0, -0.3, 0.0), Some(0.0), None);
            wakes.write(Vec3::ZERO, &mut Vec::new());
            stirs += wakes.stats.wading_marks;
            assert_eq!(wakes.stats.wading_points, 0, "a stand leaves no wake");
        }
        // First seen in the water, it marks nothing then, and stirs every 1.2 s of the ten after.
        assert_eq!(stirs, 8);
        let run = wade(&mut Wakes { cap: 64, ..Wakes::default() }, 5.0, 2.0, Vec3::ZERO);
        assert!(rings_of(&run, WaterMark::Step).is_empty() && rings_of(&run, WaterMark::Kick).len() >= 8);
    }

    #[test]
    fn a_body_coming_down_into_the_water_lands_and_one_too_shallow_wades_none() {
        let mut wakes = Wakes::default();
        // Falling at 4 m/s, its feet over the surface, then under it.
        for (frame, y) in [0.5_f32, 0.3, 0.1, -0.1, -0.3].into_iter().enumerate() {
            wakes.begin(frame as f64 / 20.0);
            wakes.wade(4, Vec3::new(0.0, y, 0.0), (y < 0.0).then_some(0.0), None);
            let mut out = Vec::new();
            wakes.write(Vec3::ZERO, &mut out);
            let landed = out.iter().any(|event| (event.strength, event.size) == WaterMark::Land.ring());
            assert_eq!(landed, y < 0.0, "at {y}");
        }
        let mut puddle = Wakes::default();
        for frame in 0..120 {
            puddle.begin(f64::from(frame) / 60.0);
            puddle.wade(5, Vec3::new(-0.03 * frame as f32, -(WADE_LEAST * 0.9), 0.0), Some(0.0), None);
            let mut out = Vec::new();
            puddle.write(Vec3::ZERO, &mut out);
            assert!(out.is_empty() && puddle.stats.waders == 0);
        }
        let off = wade(&mut Wakes { wading: false, ..Wakes::default() }, 1.5, 4.0, Vec3::ZERO);
        assert!(off.iter().all(|(out, stats)| out.is_empty() && *stats == WakeStats::default()));
    }

    #[test]
    fn a_body_afloat_is_followed_but_wades_none_and_stands_up_afresh() {
        let mut wakes = Wakes { cap: 64, ..Wakes::default() };
        for frame in 0..60 {
            wakes.begin(f64::from(frame) / 60.0);
            wakes.afloat(6);
            assert!(wakes.follows_wader(6));
            wakes.write(Vec3::ZERO, &mut Vec::new());
            assert_eq!(wakes.stats, WakeStats::default());
        }
        // Standing up in the shallows, then walking on: no step in, then its legs' rings.
        let mut frames = Vec::new();
        for frame in 60..120 {
            let now = f64::from(frame) / 60.0;
            wakes.begin(now);
            wakes.wade(6, Vec3::new(1.5 * (now as f32 - 1.0), -0.3, 0.0), Some(0.0), None);
            let mut out = Vec::new();
            wakes.write(Vec3::ZERO, &mut out);
            frames.push((out, wakes.stats));
        }
        assert_eq!(frames[0].1.wading_marks, 0, "standing up marks nothing");
        assert!(
            rings_of(&frames, WaterMark::WadeIn).is_empty() && rings_of(&frames, WaterMark::Step).len() >= 3
        );
        let mut off = Wakes { wading: false, ..Wakes::default() };
        off.afloat(6);
        assert!(!off.follows_wader(6));
    }

    #[test]
    fn the_same_presented_frames_make_the_same_rings_and_leave_the_swimmers_as_they_were() {
        let eye = Vec3::new(1.0, 2.0, 3.0);
        assert_eq!(wade(&mut Wakes::default(), 1.5, 4.0, eye), wade(&mut Wakes::default(), 1.5, 4.0, eye));
        // A swimmer's rings with a wader beside it: its own, ring for ring, as without one.
        let alone = swim(&mut Wakes { cap: 64, ..Wakes::default() }, 1.5, 3.0, eye);
        let mut wakes = Wakes { cap: 64, ..Wakes::default() };
        let mut beside = Vec::new();
        for frame in 0..180 {
            let now = f64::from(frame) / 60.0;
            wakes.begin(now);
            let at = Vec3::new(0.0, -0.25, -1.5 * now as f32);
            if frame % 60 == 30 {
                wakes.mark(WaterMark::Stroke, at, 0.0, None);
            }
            wakes.follow(7, at);
            wakes.wade(7, Vec3::new(20.0 - now as f32, -0.5, 0.0), Some(0.0), None);
            let mut out = Vec::new();
            wakes.write(eye, &mut out);
            out.retain(|event| event.at.x < 10.0);
            beside.push(out);
        }
        assert_eq!(alone, beside);
    }

    /// One wader running in the water for `seconds` on a tier capped at `cap`: the most rings live in a frame, and
    /// what the cap dropped.
    fn wader_on_a_tier(cap: usize, speed: f32, seconds: f64) -> (usize, u32) {
        let mut wakes = Wakes { cap, ..Wakes::default() };
        let (mut most, mut dropped) = (0, 0);
        for frame in 0..(seconds * 60.0) as u32 {
            let now = f64::from(frame) / 60.0;
            wakes.begin(now);
            wakes.wade(3, Vec3::new(speed * now as f32, -0.3, 0.0), Some(0.0), None);
            let mut out = Vec::new();
            wakes.write(Vec3::ZERO, &mut out);
            most = most.max(wakes.live.len());
            dropped += wakes.stats.dropped;
        }
        (most, dropped)
    }

    #[test]
    fn one_wader_keeps_within_half_the_tiers_cap_at_a_walk_and_a_run() {
        for cap in [32, 16, 8] {
            for speed in [1.0, 2.0, 4.0, 6.0] {
                let (most, dropped) = wader_on_a_tier(cap, speed, 6.0);
                assert!(most <= cap / 2 + 1, "cap {cap} at {speed} m/s: {most} live");
                assert_eq!(dropped, 0, "cap {cap} at {speed} m/s");
            }
        }
        // On a cap of 64 a walk keeps its stride: a ring every step.
        let frames = wade(&mut Wakes { cap: 64, ..Wakes::default() }, 1.5, 4.0, Vec3::ZERO);
        assert!(rings_of(&frames, WaterMark::Step).len() >= 6);
    }

    #[test]
    fn a_body_bobbing_at_the_line_or_walking_a_bank_along_it_comes_in_once() {
        // Hopping 3 cm in 0.105 m of water, and walking a bank whose depth wavers 0.08 to 0.11 m.
        let walks: [fn(f32) -> f32; 2] =
            [|t| -0.105 + 0.03 * (t * 9.0).sin().abs(), |t| -0.095 + 0.015 * (t * 3.0).sin()];
        for depth_at in walks {
            let mut wakes = Wakes { cap: 64, ..Wakes::default() };
            let mut frames = Vec::new();
            for frame in 0..360 {
                let now = f64::from(frame) / 60.0;
                wakes.begin(now);
                // Dry first, then on the line.
                let y = if frame < 30 { 0.0 } else { depth_at(now as f32) };
                wakes.wade(4, Vec3::new(0.5 * now as f32, y, 0.0), Some(0.0), None);
                let mut out = Vec::new();
                wakes.write(Vec3::ZERO, &mut out);
                frames.push((out, wakes.stats));
            }
            let came_in =
                rings_of(&frames, WaterMark::WadeIn).len() + rings_of(&frames, WaterMark::Land).len();
            assert_eq!(came_in, 1);
        }
    }

    #[test]
    fn bodies_in_the_water_take_a_full_tables_dry_slots_and_a_new_zone_forgets_them() {
        let mut wakes = Wakes { cap: 64, ..Wakes::default() };
        wakes.begin(0.0);
        for id in 0..MAX_WADERS as u64 {
            wakes.wade(id, Vec3::new(id as f32 * 10.0, 1.0, 0.0), Some(0.0), None);
        }
        wakes.wade(99, Vec3::new(-10.0, -0.3, 0.0), Some(0.0), None);
        assert!(wakes.follows_wader(99), "a body in the water takes a dry one's slot");
        wakes.wade(100, Vec3::new(-20.0, 1.0, 0.0), Some(0.0), None);
        assert!(!wakes.follows_wader(100), "a dry one doesn't");
        wakes.follow(5, Vec3::ZERO);
        wakes.forget();
        assert!(!wakes.follows_wader(99) && wakes.swimmers.is_empty());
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
