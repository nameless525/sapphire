//! Falling leaves and petals (M6 G5, spec §5.21 "As built (M6 G5)"): which of a zone's trees shed, where and how
//! often. The world's own effects ([`WorldEffects`]) draw what falls; this is the rule.
//!
//! - **Who sheds:** a chunk of the field's plants (`sapphire_world::field`'s [`CellChunk`]) whose kind sheds
//!   (`sapphire_zone::foliage::Shed`, a tree's) and whose canopies come within [`SHED_REACH`] (30 m) of the eye,
//!   nearest first, as near is measured from [`LOOK_AHEAD`] metres before the eye along its view
//!   ([`Shedding::set_view`]): a chunk before the eye goes before one as near behind it, where its leaves are seen.
//!   A chunk in view (its canopies within [`VIEW_HALF_ANGLE`] of the way the eye looks, a margin past the widest
//!   view, so a turn of a degree or two changes nothing) goes before every one out of it.
//! - **In view first** (M6 N16): on a tier whose rate its cap cuts ([`LeafBudget::in_view`], all but Desktop-High),
//!   the chunks out of view give their rate to those in it, each in view taking a share of the rest by its own, at
//!   most [`MAX_VIEW_SHARE`] times its own; with none in view, each sheds its own. The leaves a step owes stay as
//!   many, so the cost is the same, and they fall where they're seen rather than behind the eye. A leaf falling
//!   falls on whichever way the eye turns, and nothing is remembered from a step to the next.
//! - **How often:** each such chunk at its kind's rate a second, times the tier's share of it
//!   ([`LeafBudget::rate_scale`]), times the gusts' share at its canopies' middle (Y1's
//!   [`WindState::gust`](sapphire_look::wind::WindState::gust), 1 in an even wind, from 1 − gustiness to
//!   1 + gustiness as fronts pass): a step owes the rate times its seconds, and sheds its whole leaves and one more
//!   where a hash of the chunk and the world's tick falls under the fraction left.
//! - **From where:** a point in the lower half of one of the chunk's plants' canopies, chosen by the same hash (the
//!   nearest of three it draws, so more fall where they're seen): its
//!   kind's canopy box ([`ShedKind::canopy`]), turned, scaled and placed as the plant stands. A tall tree's top is
//!   above the view, and a leaf loosed there would end before it fell into it. What falls there is one play of its
//!   kind's effect, its ground the plant's root, in its kind's leaf colour ([`Shed::color`], else [`LEAF_COLOR`])
//!   warmed a little toward autumn's by the same hash.
//! - **A play is a few leaves** (M6 N16): the shipped effects put out three, an emitter each with a share of the
//!   play's colour of its own, so a crown drops a mix of hues, and they part as they fall. A tier gives a play
//!   [`LeafBudget::leaves`] of them, three but on Mobile-Low, whose plays are one, whichever of the three the same
//!   hash chooses. A "leaf" of the rates, the caps and the stats here is a play.
//! - **In what air:** each leaf is carried by the wind field's air where it was loosed, set on its play at every step
//!   ([`WorldEffects::set_air`]): the world's other effects drift in the field's air at the eye, which the stage
//!   sets on them each frame (M6 V9).
//! - **For how long:** a leaf lives its fall, fading as it meets the ground (its effect's own), and is let go at once
//!   ([`WorldEffects::end`]) when its chunk's canopies are past [`LET_GO_REACH`] (35 m) from the eye, so the cap goes
//!   to leaves near the eye; the 5 m past the reach keep a leaf shed at its edge from being let go at the next step.
//! - **A blow** ([`Shedding::blow`]): a hit landing inside a shedding tree (its own whole box, trunk and crown,
//!   [`ShedKind::whole`], as it stands) shakes its kind's burst loose from that tree's crown, at the next step, before
//!   that step's shedding; where boxes overlap, the tree whose trunk is nearest takes it. A hit between trees bursts
//!   nothing.
//! - **How many:** at most the tier's [`leaf_cap`] plays falling at once (48, 32, 24 and 12), within the world's own
//!   budget: nearer chunks take them first, and a world with no room left sheds nothing more that step, counted. The
//!   tier's rate falls with its cap ([`leaf_budget`]), so a phone's few leaves sit as far under its cap as a
//!   desktop's many, and a gust or a blow shows on every tier. A blow at a full cap ends the oldest leaves falling,
//!   landing or fading by then, to make room for its whole burst, so a hit shows at a gust's peak too.
//!
//! Presentation only: its randomness is a hash of a chunk's kind, square and lowest root and the world's tick,
//! never the simulation's stream, so the same ticks shed the same leaves whatever order the chunks were laid in and
//! however long it has run; and nothing it does is read back, so no replay's checksum moves. [`Shedding::step`]
//! allocates nothing once laid.

use std::ops::Range;

use sapphire_look::wind::{MAX_WIND_VOLUMES, ResolvedWind};
use sapphire_math::{Quat, Vec3};
use sapphire_render::quality::TierId;
use sapphire_vfx::{EffectHandle, EffectId, Placement, WindSample};
use sapphire_zone::foliage::{ScatterInstance, Shed, chunk_of};

use crate::effects::WorldEffects;
use crate::field::CellChunk;

const LOG_TARGET: &str = "sapphire_world::shed";

/// How near the eye a chunk's canopies come for it to shed, in metres.
pub const SHED_REACH: f32 = 30.0;

/// How far from the eye a leaf's chunk's canopies go before the leaf is let go, in metres: 5 m past [`SHED_REACH`],
/// so a leaf shed at the reach's edge isn't let go as the eye steps back.
pub const LET_GO_REACH: f32 = SHED_REACH + 5.0;

/// How far before the eye, along its view, the chunks' nearness is measured from, in metres: the cap goes to the
/// leaves the eye sees first.
pub const LOOK_AHEAD: f32 = 10.0;

/// How far from the way the eye looks a chunk's canopies may be and be in view, in radians (45°): past the widest
/// half-view (about 35° across a 16:9 view at the orbit camera's 43° high), by a margin so a chunk at the view's
/// edge doesn't come and go as the eye turns a degree or two.
pub const VIEW_HALF_ANGLE: f32 = 45.0 * std::f32::consts::PI / 180.0;

/// The most a chunk in view sheds over its own rate when the chunks out of view give it theirs
/// ([`LeafBudget::in_view`]): so one sapling alone in view doesn't take a whole forest's leaves.
pub const MAX_VIEW_SHARE: f32 = 4.0;

/// The most blows a step shakes canopies by: more in one step are let go.
pub const MAX_BLOWS: usize = 8;

/// The colour a kind's leaves fall in where it names none ([`Shed::color`]): autumn's yellow.
pub const LEAF_COLOR: Vec3 = Vec3::new(0.86, 0.62, 0.16);

/// What a leaf's colour is warmed toward, as a factor on it, and the most of the way it goes: each leaf a share of
/// it its hash chooses, so a canopy's leaves fall in a little range of its colour, yellower and redder.
const AUTUMN: Vec3 = Vec3::new(1.12, 0.82, 0.5);
const WARMTH: f32 = 0.6;

/// The most plays of leaves a tier keeps falling at once (M6 G5's row): 48, 32, 24 and 12, under the world's own
/// budget ([`world_budget`](crate::effects::world_budget)'s 64, 48, 32 and 24 effects), so its placed effects keep
/// room. At [`LeafBudget::leaves`] a play they're at most 144, 96, 72 and 12 leaves, within its 256, 192, 96 and 48
/// mesh particles. On Mobile-High that leaves the rest of the world 24 beside a full forest: a placed burst of more
/// (`petal_burst`, `ice_shards`, 24 each) is refused whole while it's full, since an effect draws all of its mesh
/// particles or none. The walks peak at 66 (M6 N16's fresh review).
#[must_use]
pub fn leaf_cap(tier: TierId) -> u32 {
    match tier {
        TierId::DesktopHigh => 48,
        TierId::DesktopLow => 32,
        TierId::MobileHigh => 24,
        TierId::MobileLow => 12,
    }
}

/// What a tier gives falling leaves: how many plays at once, how many leaves each, and the share of each kind's rate
/// its chunks shed at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LeafBudget {
    /// The most plays falling at once: [`leaf_cap`]'s.
    pub cap: u32,
    /// The most leaves a play puts out (M6 N16): how many of its effect's emitters fire.
    pub leaves: u32,
    /// The share of each kind's rate a chunk sheds at: its cap over Desktop-High's (1, 0.67, 0.5 and 0.25), so the
    /// leaves falling sit at the same share of every tier's cap, with the same room over them for a gust or a blow.
    pub rate_scale: f32,
    /// Whether the chunks out of view give their rate to those in it (M6 N16): on a tier whose cap cuts its rate,
    /// all but Desktop-High, whose few leaves would otherwise fall mostly where they aren't seen.
    pub in_view: bool,
}

/// A tier's [`LeafBudget`]: its cap, which counts plays; the leaves a play puts out, three but on Mobile-Low, where
/// it's one; and its rate, which counts plays too, scaled from Desktop-High's by the cap, one from the other so the
/// two can't drift apart.
#[must_use]
pub fn leaf_budget(tier: TierId) -> LeafBudget {
    let cap = leaf_cap(tier);
    let leaves = if tier == TierId::MobileLow { 1 } else { 3 };
    let rate_scale = cap as f32 / leaf_cap(TierId::DesktopHigh) as f32;
    LeafBudget { cap, leaves, rate_scale, in_view: rate_scale < 1.0 }
}

/// One of a zone's foliage kinds as shedding reads it, in the zone's kinds' order.
#[derive(Clone, Debug, PartialEq)]
pub struct ShedKind {
    /// What falls from it: none for a kind that doesn't shed.
    pub shed: Option<Shed>,
    /// Its canopy's box in its mesh's space at scale 1, which leaves fall from: its canopy proxy's (M6 G3), or the
    /// top half of its mesh where it has none.
    pub canopy: [Vec3; 2],
    /// Its mesh's whole box, trunk and crown, which a blow lands in.
    pub whole: [Vec3; 2],
}

/// What shedding held and did (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShedStats {
    /// Chunks shedding at the last step: those of a kind that sheds within reach of the eye.
    pub chunks: u32,
    /// Plays of leaves falling after the last step, against the tier's [`leaf_cap`], each [`LeafBudget::leaves`].
    pub leaves: u32,
    /// Plays shed, blows that burst a canopy (shedding a leaf or more), and leaves the world had no room for,
    /// since it began.
    pub shed: u64,
    pub bursts: u64,
    pub dropped: u64,
    /// Leaves let go before their lives ended, their chunks out of reach or ended for a burst's room, since it began.
    pub left: u64,
}

/// A play of leaves falling.
#[derive(Clone, Copy, Debug)]
struct Leaf {
    handle: EffectHandle,
    /// Its chunk's key ([`Chunk::key`]), which outlives a lay where its place in the list doesn't.
    chunk: u64,
    /// Where it was loosed, which its air is read at, and the world's tick it was (which only the tests read).
    at: Vec3,
    #[cfg_attr(not(test), expect(dead_code, reason = "the determinism tests read when each leaf fell"))]
    tick: u64,
}

/// A chunk within reach at a step.
#[derive(Clone, Copy, Debug)]
struct Near {
    /// Its canopies' distance from [`Shedding::ahead`].
    ahead: f32,
    /// Its place in [`Shedding::chunks`].
    index: u32,
    /// Whether its canopies are in view ([`Shedding::in_view`]).
    seen: bool,
    /// The leaves its own rate owes this step, in the gusts over it.
    owed: f32,
}

/// A chunk of plants of a kind that sheds.
#[derive(Clone, Debug)]
struct Chunk {
    kind: u32,
    /// What its hashes start from: its kind, its square and its lowest root, so it's the same wherever the cell lies in
    /// the list, and two chunks a zone's offset puts in one square differ.
    key: u64,
    /// Its plants in [`Shedding::plants`].
    plants: Range<u32>,
    /// The box round its plants' canopies, which its distance from the eye and its gust are read at.
    canopies: [Vec3; 2],
    /// The box round its plants whole, which a blow lands in.
    whole: [Vec3; 2],
}

/// A kind that sheds, its effect found in the world's library.
#[derive(Clone, Debug)]
struct Kind {
    /// Its effect, if the world's library has it.
    effect: Option<EffectId>,
    /// How many emitters its effect has, a leaf each.
    emitters: u32,
    per_second: f32,
    burst: u32,
    color: Vec3,
    canopy: [Vec3; 2],
    whole: [Vec3; 2],
}

/// Falling leaves and petals: see the [module docs](self).
#[derive(Debug, Default)]
pub struct Shedding {
    /// By the zone's kinds' index: `None` for one that doesn't shed.
    kinds: Vec<Option<Kind>>,
    /// By their keys, so a leaf finds its chunk and the order they were laid in changes nothing.
    chunks: Vec<Chunk>,
    plants: Vec<ScatterInstance>,
    /// Each plant's whole box as it stands, which a blow lands in: [`Self::plants`]' own.
    wholes: Vec<[Vec3; 2]>,
    leaves: Vec<Leaf>,
    budget: LeafBudget,
    eye: Option<Vec3>,
    /// Where nearness is measured from: [`LOOK_AHEAD`] metres before the eye along its view, or the eye.
    ahead: Vec3,
    /// Which way the eye looks, of unit length, or zero for no way, where every chunk is in view.
    forward: Vec3,
    /// This step's chunks within reach: in view first, then by their distance from [`Self::ahead`].
    near: Vec<Near>,
    blows: [Vec3; MAX_BLOWS],
    blow_count: usize,
    stats: ShedStats,
}

impl Shedding {
    /// Sheds nothing until it's laid and an eye is set, within a tier's `budget` ([`leaf_budget`]).
    #[must_use]
    pub fn new(budget: LeafBudget) -> Self {
        let mut shedding = Self::default();
        shedding.set_budget(budget);
        shedding
    }

    /// Within `budget` from the next step, its cap and its rate together: a tier's change. Leaves falling past its cap
    /// fall on.
    pub fn set_budget(&mut self, budget: LeafBudget) {
        self.budget = budget;
        self.leaves.reserve(budget.cap as usize);
    }

    /// Where the eye is, which chunks shed within [`SHED_REACH`] of: none sheds nothing.
    pub fn set_eye(&mut self, eye: Option<Vec3>) {
        self.set_view(eye, Vec3::ZERO);
    }

    /// Where the eye is and which way it looks (of unit length, or zero for no way): chunks shed within
    /// [`SHED_REACH`] of the eye, nearest first as measured from [`LOOK_AHEAD`] metres before it.
    pub fn set_view(&mut self, eye: Option<Vec3>, forward: Vec3) {
        self.eye = eye.filter(|eye| eye.is_finite());
        let forward = if forward.is_finite() { forward.normalize_or_zero() } else { Vec3::ZERO };
        self.ahead = self.eye.map_or(Vec3::ZERO, |eye| eye + forward * LOOK_AHEAD);
        self.forward = forward;
    }

    /// Whether a chunk's `canopies` are in view of the eye at `eye`: within [`VIEW_HALF_ANGLE`] of the way it looks,
    /// as their box's bounding sphere is seen, or about the eye.
    fn in_view(&self, eye: Vec3, canopies: [Vec3; 2]) -> bool {
        if self.forward == Vec3::ZERO {
            return true;
        }
        let middle = (canopies[0] + canopies[1]) * 0.5;
        let radius = (canopies[1] - canopies[0]).length() * 0.5;
        let to = middle - eye;
        let distance = to.length();
        if distance <= radius {
            return true;
        }
        let off = self.forward.dot(to / distance).clamp(-1.0, 1.0).acos();
        off - (radius / distance).asin() <= VIEW_HALF_ANGLE
    }

    /// Takes the zone's `kinds` and the field's `chunks` (each a [`CellChunk`] and the plants of its cell it
    /// ranges over) from the next step, each kind's effect found in `effects`' library: a zone's cells or kinds
    /// changing. A kind whose effect the library hasn't sheds nothing, and is said. Leaves falling fall on.
    /// Allocates.
    pub fn lay<'a>(
        &mut self,
        kinds: &[ShedKind],
        chunks: impl IntoIterator<Item = (&'a CellChunk, &'a [ScatterInstance])>,
        effects: &WorldEffects,
    ) {
        self.kinds.clear();
        self.kinds.extend(kinds
            .iter()
            .map(|kind| {
                let shed = kind.shed.as_ref()?;
                let effect = effects.find(&shed.effect);
                if effect.is_none() {
                    let effect = shed.effect.as_str();
                    tracing::warn!(target: LOG_TARGET, effect, "a tree sheds an effect the world's library hasn't");
                }
                Some(Kind {
                    effect,
                    emitters: effect
                        .and_then(|id| effects.library().effect(id))
                        .map_or(0, |effect| effect.emitters.len() as u32),
                    per_second: shed.per_second,
                    burst: shed.burst,
                    color: shed.color.map_or(LEAF_COLOR, Vec3::from),
                    canopy: kind.canopy,
                    whole: kind.whole,
                })
            }));
        self.chunks.clear();
        self.plants.clear();
        self.wholes.clear();
        for (chunk, plants) in chunks {
            let Some(Some(kind)) = self.kinds.get(chunk.kind as usize) else { continue };
            let plants = plants.get(chunk.plants.clone()).unwrap_or_default();
            let Some(first) = plants.first() else { continue };
            let start = self.plants.len() as u32;
            let (mut canopies, mut whole) = (EMPTY, EMPTY);
            for &plant in plants {
                let placed = placed_box(plant, kind.whole);
                canopies = union(canopies, placed_box(plant, kind.canopy));
                whole = union(whole, placed);
                self.plants.push(plant);
                self.wholes.push(placed);
            }
            let [x, z] = chunk_of(first.position);
            let [low_x, _, low_z] = chunk.roots_min.map(f32::to_bits);
            let square = mix(mix(u64::from(chunk.kind), x as u32 as u64), z as u32 as u64);
            let key = mix(square, u64::from(low_x) << 32 | u64::from(low_z));
            self.chunks.push(Chunk {
                kind: chunk.kind,
                key,
                plants: start..self.plants.len() as u32,
                canopies,
                whole,
            });
        }
        self.chunks.sort_by_key(|chunk| chunk.key);
        self.near.clear();
        self.near.reserve(self.chunks.len());
    }

    /// Lets go of every chunk: a zone leaving. Leaves falling fall on.
    pub fn clear(&mut self) {
        self.kinds.clear();
        self.chunks.clear();
        self.plants.clear();
        self.wholes.clear();
        self.blow_count = 0;
    }

    /// A blow landed at `place`, in the world: a shedding chunk's trees it lands in burst at the next step. More than
    /// [`MAX_BLOWS`] before a step are let go.
    pub fn blow(&mut self, place: Vec3) {
        if place.is_finite() && self.blow_count < MAX_BLOWS {
            self.blows[self.blow_count] = place;
            self.blow_count += 1;
        }
    }

    /// One step of `seconds` at the world's `tick`, in `wind`, the wind field at the time the trees are drawn at:
    /// leaves whose chunks have left the reach are let go and the rest take the air where they were loosed, the blows
    /// since the last step burst their trees, then each chunk within reach, nearest first, sheds at its rate in the
    /// gusts over it, into `effects`, as long as the cap and the world have room. Allocates nothing.
    pub fn step(&mut self, effects: &mut WorldEffects, wind: &ResolvedWind, tick: u64, seconds: f32) {
        profiling::scope!("Shedding::step");
        let (chunks, eye, stats) = (&self.chunks, self.eye, &mut self.stats);
        self.leaves.retain(|leaf| {
            if !effects.is_playing(leaf.handle) {
                return false;
            }
            // Its chunk's canopies, or where it was loosed where a lay took its chunk away.
            let reach = chunks
                .binary_search_by_key(&leaf.chunk, |chunk| chunk.key)
                .map_or([leaf.at; 2], |index| chunks[index].canopies);
            if eye.is_some_and(|eye| eye.distance(eye.clamp(reach[0], reach[1])) > LET_GO_REACH) {
                effects.end(leaf.handle);
                stats.left += 1;
                return false;
            }
            effects.set_air(leaf.handle, WindSample { velocity: wind.air(leaf.at, MAX_WIND_VOLUMES) });
            true
        });
        let blows = std::mem::take(&mut self.blow_count);
        self.near.clear();
        let seconds = if seconds.is_finite() { seconds.max(0.0) } else { 0.0 };
        let (mut owed_all, mut owed_seen) = (0.0, 0.0);
        if let Some(eye) = self.eye {
            for (index, chunk) in self.chunks.iter().enumerate() {
                let Some(Kind { effect: Some(_), per_second, .. }) = &self.kinds[chunk.kind as usize] else {
                    continue;
                };
                let distance = eye.distance(eye.clamp(chunk.canopies[0], chunk.canopies[1]));
                if distance <= SHED_REACH {
                    let ahead = self.ahead.distance(self.ahead.clamp(chunk.canopies[0], chunk.canopies[1]));
                    let seen = self.in_view(eye, chunk.canopies);
                    let middle = (chunk.canopies[0] + chunk.canopies[1]) * 0.5;
                    let owed =
                        per_second * self.budget.rate_scale * wind.state.gust(middle).max(0.0) * seconds;
                    owed_all += owed;
                    if seen {
                        owed_seen += owed;
                    }
                    self.near.push(Near { ahead, index: index as u32, seen, owed });
                }
            }
        }
        // In view first, then nearest; the chunks are in their keys' order, so a tie goes the same way however they
        // were laid.
        self.near.sort_unstable_by(|a, b| {
            b.seen.cmp(&a.seen).then(a.ahead.total_cmp(&b.ahead)).then(a.index.cmp(&b.index))
        });
        // The chunks out of view give their rate to those in it, where the tier says so and any is in view.
        let share = if self.budget.in_view && owed_seen > 0.0 {
            Some((owed_all / owed_seen).clamp(1.0, MAX_VIEW_SHARE))
        } else {
            None
        };
        let mut room = true;
        for blow in 0..blows {
            let place = self.blows[blow];
            let Some((index, plant)) = self.struck(place) else { continue };
            let chunk = &self.chunks[index as usize];
            let Some(burst) = self.kinds[chunk.kind as usize].as_ref().map(|kind| kind.burst) else {
                continue;
            };
            let key = mix(mix(chunk.key ^ BLOW, tick), (plant - chunk.plants.start as usize) as u64);
            // Room for the whole burst under the cap, so a hit shows at a gust's peak: the oldest leaves falling,
            // landing or fading by now, end first. They are kept in the order they fell.
            let over = (self.leaves.len() + burst as usize).saturating_sub(self.budget.cap as usize);
            for leaf in self.leaves.drain(..over.min(self.leaves.len())) {
                effects.end(leaf.handle);
                self.stats.left += 1;
            }
            let shed = self.stats.shed;
            for leaf in 0..burst {
                room = self.fall(effects, index, plant, tick, mix(key, u64::from(leaf)));
                if !room {
                    break;
                }
            }
            self.stats.bursts += u64::from(self.stats.shed > shed);
        }
        for near in 0..self.near.len() {
            if !room {
                break;
            }
            let Near { index, seen, owed, .. } = self.near[near];
            let owed = match share {
                Some(share) if seen => owed * share,
                Some(_) => 0.0,
                None => owed,
            };
            let chunk = &self.chunks[index as usize];
            let key = mix(chunk.key, tick);
            let count = owed.floor() as u32 + u32::from(unit(key) < owed.fract());
            let (first, span) =
                (chunk.plants.start as usize, u64::from(chunk.plants.end - chunk.plants.start));
            for leaf in 0..count {
                let hash = mix(key, u64::from(leaf));
                let plant = self.pick(first, span, hash);
                room = self.fall(effects, index, plant, tick, mix(hash, PLACE));
                if !room {
                    break;
                }
            }
        }
        self.stats.chunks = self.near.len() as u32;
        self.stats.leaves = self.leaves.len() as u32;
    }

    /// The chunk within reach and the plant in it a blow at `place` lands in: the plant whose whole box holds it, the
    /// one whose root is nearest across the ground where several do. None between trees.
    fn struck(&self, place: Vec3) -> Option<(u32, usize)> {
        let inside = |[low, high]: [Vec3; 2]| place.cmpge(low).all() && place.cmple(high).all();
        let across = |plant: usize| {
            let [x, _, z] = self.plants[plant].position;
            (x - place.x).powi(2) + (z - place.z).powi(2)
        };
        let mut struck: Option<(u32, usize)> = None;
        for &Near { index, .. } in &self.near {
            let chunk = &self.chunks[index as usize];
            if !inside(chunk.whole) {
                continue;
            }
            for plant in chunk.plants.start as usize..chunk.plants.end as usize {
                if inside(self.wholes[plant]) && struck.is_none_or(|(_, held)| across(plant) < across(held)) {
                    struck = Some((index, plant));
                }
            }
        }
        struck
    }

    /// Which of the `span` plants from `first` a leaf `hash` names falls from: the nearer to where nearness is
    /// measured from of [`PICKS`] the hash chooses, so a chunk's leaves fall where they're seen more often than not
    /// and still from all its trees.
    fn pick(&self, first: usize, span: u64, hash: u64) -> usize {
        let across = |plant: usize| self.ahead.distance_squared(Vec3::from(self.plants[plant].position));
        (0..PICKS)
            .map(|pick| first + (mix(hash, pick) % span.max(1)) as usize)
            .min_by(|&a, &b| across(a).total_cmp(&across(b)))
            .unwrap_or(first)
    }

    /// Sheds a leaf of chunk `index`'s kind from plant `plant`'s canopy at `tick`, at a point and in a colour `hash`
    /// chooses. Whether there was room for it: the cap's and the world's.
    fn fall(&mut self, effects: &mut WorldEffects, index: u32, plant: usize, tick: u64, hash: u64) -> bool {
        if self.leaves.len() >= self.budget.cap as usize {
            return false;
        }
        let chunk = &self.chunks[index as usize];
        let (kind, key) = (chunk.kind as usize, chunk.key);
        let Some(Kind { effect: Some(effect), emitters, canopy, color, .. }) = self.kinds[kind] else {
            return true;
        };
        let plant = self.plants[plant];
        // From the crown's lower half: a tall tree's top is above the view, and a leaf loosed there would end before
        // it fell into it.
        let share = Vec3::new(unit(hash), 0.5 * unit(mix(hash, 1)), unit(mix(hash, 2)));
        let local = canopy[0] + (canopy[1] - canopy[0]) * share;
        let root = Vec3::from(plant.position);
        let at = root + Quat::from_rotation_y(plant.yaw()) * (local * plant.scale());
        match effects.spawn(effect, Placement::at(at)) {
            Some(handle) => {
                effects.set_ground(handle, root.y);
                effects.set_tint(handle, color.lerp(color * AUTUMN, WARMTH * unit(mix(hash, 3))));
                if self.budget.leaves < emitters {
                    effects.set_firing(handle, firing(self.budget.leaves, emitters, mix(hash, 4)));
                }
                self.leaves.push(Leaf { handle, chunk: key, at, tick });
                self.stats.shed += 1;
                true
            }
            None => {
                self.stats.dropped += 1;
                false
            }
        }
    }

    /// Whether any kind laid sheds an effect the world's library has: whether anything can fall.
    #[must_use]
    pub fn sheds(&self) -> bool {
        self.kinds.iter().flatten().any(|kind| kind.effect.is_some())
    }

    /// What it held and did as of the last step.
    #[must_use]
    pub fn stats(&self) -> ShedStats {
        self.stats
    }

    /// Where the leaves falling were loosed and the ticks they were, in the order they were (tests).
    #[cfg(test)]
    fn fallen(&self) -> impl Iterator<Item = (Vec3, u64)> + '_ {
        self.leaves.iter().map(|leaf| (leaf.at, leaf.tick))
    }
}

/// `leaves` of an effect's `emitters` as a play fires them, a bit each ([`WorldEffects::set_firing`]): as many in a
/// row from one `hash` chooses, round the list, so a tier whose plays are one leaf drops every hue its effect has.
fn firing(leaves: u32, emitters: u32, hash: u64) -> u8 {
    let first = (hash % u64::from(emitters.max(1))) as u32;
    (0..leaves).fold(0, |bits, leaf| bits | 1 << ((first + leaf) % emitters.max(1)))
}

/// How many of a chunk's plants a leaf's hash draws, of which the nearest sheds it ([`Shedding::pick`]).
const PICKS: u64 = 3;

/// What a blow's hashes are set apart from the rate's by, and a leaf's place from its plant.
const BLOW: u64 = 0x626C_6F77;
const PLACE: u64 = 0x706C_6163;

/// A box holding nothing, which a union replaces.
const EMPTY: [Vec3; 2] = [Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)];

fn union(a: [Vec3; 2], b: [Vec3; 2]) -> [Vec3; 2] {
    [a[0].min(b[0]), a[1].max(b[1])]
}

/// The world box round `local`, a box in a kind's mesh's space, as `plant` stands: turned by its yaw, scaled and moved
/// to its root.
fn placed_box(plant: ScatterInstance, local: [Vec3; 2]) -> [Vec3; 2] {
    let (turn, scale, root) = (Quat::from_rotation_y(plant.yaw()), plant.scale(), Vec3::from(plant.position));
    (0..8).fold(EMPTY, |held, corner| {
        let pick = |axis: usize| if corner & (1 << axis) == 0 { local[0][axis] } else { local[1][axis] };
        let point = root + turn * (Vec3::new(pick(0), pick(1), pick(2)) * scale);
        union(held, [point, point])
    })
}

/// SplitMix64's step and finalizer over `a` and `b`: a hash, the same on every machine (the step's increment keeps
/// `mix(0, 0)` from being 0).
fn mix(a: u64, b: u64) -> u64 {
    const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut z = (a ^ b.wrapping_mul(GOLDEN)).wrapping_add(GOLDEN);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A hash as a share from 0 up to 1.
fn unit(hash: u64) -> f32 {
    (hash >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests;
