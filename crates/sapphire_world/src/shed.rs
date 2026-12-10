//! Falling leaves and petals (M6 G5, spec §5.21 "As built (M6 G5)"): which of a zone's trees shed, where and how
//! often. The world's own effects ([`WorldEffects`]) draw what falls; this is the rule.
//!
//! - **Who sheds:** a chunk of the field's plants (`sapphire_world::field`'s [`CellChunk`]) whose kind sheds
//!   (`sapphire_zone::foliage::Shed`, a tree's) and whose canopies come within [`SHED_REACH`] (30 m) of the eye,
//!   nearest first.
//! - **How often:** each such chunk at its kind's rate a second, times the tier's share of it
//!   ([`LeafBudget::rate_scale`]), times the gusts' share at its canopies' middle (Y1's
//!   [`WindState::gust`](sapphire_look::wind::WindState::gust), 1 in an even wind, from 1 − gustiness to
//!   1 + gustiness as fronts pass): a step owes the rate times its seconds, and sheds its whole leaves and one more
//!   where a hash of the chunk and the world's tick falls under the fraction left.
//! - **From where:** a point in one of the chunk's plants' canopies, chosen by the same hash: its kind's canopy box
//!   ([`ShedKind::canopy`]), turned, scaled and placed as the plant stands. Each leaf is one play of its kind's
//!   effect there, its ground the plant's root.
//! - **In what air:** each leaf is carried by the wind field's air where it was loosed, set on its play at every step
//!   ([`WorldEffects::set_air`]): the world's other effects stay in calm air.
//! - **A blow** ([`Shedding::blow`]): a hit landing inside a shedding tree (its own whole box, trunk and crown,
//!   [`ShedKind::whole`], as it stands) shakes its kind's burst loose from that tree's crown, at the next step, before
//!   that step's shedding; where boxes overlap, the tree whose trunk is nearest takes it. A hit between trees bursts
//!   nothing.
//! - **How many:** at most the tier's [`leaf_cap`] falling at once (48, 32, 24 and 12), within the world's own
//!   budget: nearer chunks take them first, and a world with no room left sheds nothing more that step, counted. The
//!   tier's rate falls with its cap ([`leaf_budget`]), so a phone's few leaves sit as far under its cap as a
//!   desktop's many, and a gust or a blow shows on every tier.
//!
//! Presentation only: its randomness is a hash of a chunk and the world's tick, never the simulation's stream, and
//! nothing it does is read back, so no replay's checksum moves. [`Shedding::step`] allocates nothing once laid.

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

/// The most blows a step shakes canopies by: more in one step are let go.
pub const MAX_BLOWS: usize = 8;

/// The most leaves a tier keeps falling at once (M6 G5's row): 48, 32, 24 and 12, under the world's own budget
/// ([`world_budget`](crate::effects::world_budget)'s 64, 48, 32 and 24 effects), so its placed effects keep room.
#[must_use]
pub fn leaf_cap(tier: TierId) -> u32 {
    match tier {
        TierId::DesktopHigh => 48,
        TierId::DesktopLow => 32,
        TierId::MobileHigh => 24,
        TierId::MobileLow => 12,
    }
}

/// What a tier gives falling leaves: how many at once, and the share of each kind's rate its chunks shed at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LeafBudget {
    /// The most leaves falling at once: [`leaf_cap`]'s.
    pub cap: u32,
    /// The share of each kind's rate a chunk sheds at: its cap over Desktop-High's (1, 0.67, 0.5 and 0.25), so the
    /// leaves falling sit at the same share of every tier's cap, with the same room over them for a gust or a blow.
    pub rate_scale: f32,
}

/// A tier's [`LeafBudget`]: its cap, and its rate scaled from Desktop-High's by it, one from the other so the two
/// can't drift apart.
#[must_use]
pub fn leaf_budget(tier: TierId) -> LeafBudget {
    let cap = leaf_cap(tier);
    LeafBudget { cap, rate_scale: cap as f32 / leaf_cap(TierId::DesktopHigh) as f32 }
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
    /// Leaves falling after the last step, against the tier's [`leaf_cap`].
    pub leaves: u32,
    /// Leaves shed, blows that burst a canopy, and leaves the world had no room for, since it began.
    pub shed: u64,
    pub bursts: u64,
    pub dropped: u64,
}

/// A leaf falling.
#[derive(Clone, Copy, Debug)]
struct Leaf {
    handle: EffectHandle,
    /// The chunk it fell from, by its place in what was laid.
    chunk: u32,
    /// Where it was loosed, which its air is read at.
    at: Vec3,
}

/// A chunk of plants of a kind that sheds.
#[derive(Clone, Debug)]
struct Chunk {
    kind: u32,
    /// What its hashes start from: its kind and its square, so it's the same wherever the cell lies in the list.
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
    /// Its effect's name, and the effect, if the world's library has it.
    name: String,
    effect: Option<EffectId>,
    per_second: f32,
    burst: u32,
    canopy: [Vec3; 2],
    whole: [Vec3; 2],
}

/// Falling leaves and petals: see the [module docs](self).
#[derive(Debug, Default)]
pub struct Shedding {
    /// By the zone's kinds' index: `None` for one that doesn't shed.
    kinds: Vec<Option<Kind>>,
    chunks: Vec<Chunk>,
    plants: Vec<ScatterInstance>,
    /// Each plant's whole box as it stands, which a blow lands in: [`Self::plants`]' own.
    wholes: Vec<[Vec3; 2]>,
    leaves: Vec<Leaf>,
    budget: LeafBudget,
    eye: Option<Vec3>,
    /// This step's chunks within reach, by their distance from the eye.
    near: Vec<(f32, u32)>,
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
        self.eye = eye.filter(|eye| eye.is_finite());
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
        self.kinds = kinds
            .iter()
            .map(|kind| {
                let shed = kind.shed.as_ref()?;
                let effect = effects.find(&shed.effect);
                if effect.is_none() {
                    let effect = shed.effect.as_str();
                    tracing::warn!(target: LOG_TARGET, effect, "a tree sheds an effect the world's library hasn't");
                }
                Some(Kind {
                    name: shed.effect.clone(),
                    effect,
                    per_second: shed.per_second,
                    burst: shed.burst,
                    canopy: kind.canopy,
                    whole: kind.whole,
                })
            })
            .collect();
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
            let key = mix(mix(u64::from(chunk.kind), x as u32 as u64), z as u32 as u64);
            self.chunks.push(Chunk {
                kind: chunk.kind,
                key,
                plants: start..self.plants.len() as u32,
                canopies,
                whole,
            });
        }
        self.near = Vec::with_capacity(self.chunks.len());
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
    /// the leaves falling take the air where they were loosed, the blows since the last step burst their trees, then
    /// each chunk within reach, nearest first, sheds at its rate in the gusts over it, into `effects`, as long as the
    /// cap and the world have room. Allocates nothing.
    pub fn step(&mut self, effects: &mut WorldEffects, wind: &ResolvedWind, tick: u64, seconds: f32) {
        profiling::scope!("Shedding::step");
        self.leaves.retain(|leaf| {
            if !effects.is_playing(leaf.handle) {
                return false;
            }
            effects.set_air(leaf.handle, WindSample { velocity: wind.air(leaf.at, MAX_WIND_VOLUMES) });
            true
        });
        let blows = std::mem::take(&mut self.blow_count);
        self.near.clear();
        if let Some(eye) = self.eye {
            for (index, chunk) in self.chunks.iter().enumerate() {
                let sheds = matches!(&self.kinds[chunk.kind as usize], Some(Kind { effect: Some(_), .. }));
                let distance = eye.distance(eye.clamp(chunk.canopies[0], chunk.canopies[1]));
                if sheds && distance <= SHED_REACH {
                    self.near.push((distance, index as u32));
                }
            }
        }
        self.near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let seconds = if seconds.is_finite() { seconds.max(0.0) } else { 0.0 };
        let mut room = true;
        for blow in 0..blows {
            let place = self.blows[blow];
            let Some((index, plant)) = self.struck(place) else { continue };
            let chunk = &self.chunks[index as usize];
            let Some(burst) = self.kinds[chunk.kind as usize].as_ref().map(|kind| kind.burst) else {
                continue;
            };
            self.stats.bursts += 1;
            let key = mix(mix(chunk.key ^ BLOW, tick), (plant - chunk.plants.start as usize) as u64);
            for leaf in 0..burst {
                room = self.fall(effects, index, plant, mix(key, u64::from(leaf)));
                if !room {
                    break;
                }
            }
        }
        for near in 0..self.near.len() {
            if !room {
                break;
            }
            let index = self.near[near].1;
            let chunk = &self.chunks[index as usize];
            let Some(per_second) = self.kinds[chunk.kind as usize].as_ref().map(|kind| kind.per_second)
            else {
                continue;
            };
            let middle = (chunk.canopies[0] + chunk.canopies[1]) * 0.5;
            let owed = per_second * self.budget.rate_scale * wind.state.gust(middle).max(0.0) * seconds;
            let key = mix(chunk.key, tick);
            let count = owed.floor() as u32 + u32::from(unit(key) < owed.fract());
            let (first, span) =
                (chunk.plants.start as usize, u64::from(chunk.plants.end - chunk.plants.start));
            for leaf in 0..count {
                let hash = mix(key, u64::from(leaf));
                let plant = first + (hash % span.max(1)) as usize;
                room = self.fall(effects, index, plant, mix(hash, PLACE));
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
        for &(_, index) in &self.near {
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

    /// Sheds a leaf of chunk `index`'s kind from plant `plant`'s canopy, at a point `hash` chooses. Whether there was
    /// room for it: the cap's and the world's.
    fn fall(&mut self, effects: &mut WorldEffects, index: u32, plant: usize, hash: u64) -> bool {
        if self.leaves.len() >= self.budget.cap as usize {
            return false;
        }
        let kind = self.chunks[index as usize].kind as usize;
        let Some(Kind { effect: Some(effect), canopy, .. }) = self.kinds[kind] else { return true };
        let plant = self.plants[plant];
        let share = Vec3::new(unit(hash), unit(mix(hash, 1)), unit(mix(hash, 2)));
        let local = canopy[0] + (canopy[1] - canopy[0]) * share;
        let root = Vec3::from(plant.position);
        let at = root + Quat::from_rotation_y(plant.yaw()) * (local * plant.scale());
        match effects.spawn(effect, Placement::at(at)) {
            Some(handle) => {
                effects.set_ground(handle, root.y);
                self.leaves.push(Leaf { handle, chunk: index, at });
                self.stats.shed += 1;
                true
            }
            None => {
                self.stats.dropped += 1;
                false
            }
        }
    }

    /// The effects its kinds shed, by name, a kind's each: what a stage declares the pipelines of.
    pub fn effects(&self) -> impl Iterator<Item = &str> {
        self.kinds.iter().flatten().map(|kind| kind.name.as_str())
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

    /// The chunks the leaves falling fell from, by their place in what was laid (tests).
    #[cfg(test)]
    fn fallen_from(&self) -> impl Iterator<Item = u32> + '_ {
        self.leaves.iter().map(|leaf| leaf.chunk)
    }

    /// Where the leaves falling were loosed (tests).
    #[cfg(test)]
    fn fallen_at(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.leaves.iter().map(|leaf| leaf.at)
    }
}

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
