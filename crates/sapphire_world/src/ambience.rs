//! A zone's ambient life (M6 V9): the motes its ambience lays about the eye, played as the world's own stateless
//! effects ([`WorldEffects`]), N8b's path, with no pipeline of their own.
//!
//! # Which kinds play
//!
//! A zone names an ambience of its own, and its atmosphere volumes may each name one (`sapphire_zone::ambience`).
//! Each step [`AmbientLife::step`] takes as candidates every volume naming one whose shape the eye is within that
//! ambience's `reach` of, and the zone's own; it keeps those whose hours hold the hour and that shun nothing falling,
//! and ranks them: the volumes before the zone's own, the nearest volume first (0 inside), of equally near the
//! highest priority (the most specific), then the document's order. The first [`LIVE_KINDS`] distinct kinds play.
//!
//! # How many motes
//!
//! Each kind lays whole copies of its effect, an instance each, all wrapping about the eye (the world's wrap centre,
//! which the stage sets each frame). A copy is laid at the whole number of wrap boxes from the world's origin nearest
//! the eye, seeded from its kind's and its own places in their lists and aged by the world's clock (M6 N16). So where
//! a copy's motes are depends on the world's clock and the eye that looks, never on where the eye was as it was laid,
//! the step that laid it or which of the world's slots it took; and its first frame, drawn before its bound is measured, is near the eye and never
//! thinned by the world's levels for its distance from the origin. A kind lays as many as fit in its
//! `motes` and in what the tier has left after the kinds ranked before it ([`AmbientLife::set_motes`],
//! `QualityTier::ambient_motes`: 1,500, 1,000, 600 and 250). A kind whose copy has more slots than it's left lays
//! none, and what a kind asks for past its whole copies is counted left out. The copies are effects of the world's,
//! so they count under its caps (`VfxBudget::max_effects` and `max_stateless`), and one the world has no room for is
//! counted dropped there and laid at a later step. Ambient life holds at most a quarter of the world's effects, its
//! copies kept and fading together ([`EFFECT_SHARE`]), so a zone's placed effects and the systems' spawns keep the
//! rest: the kinds ranked first take their copies within it, and what a kind asks for past it is counted left out.
//! The dev arm [`AmbienceArm::Cap`] passes the share, so it lays the tier's whole motes.
//!
//! A kind that stops ranking stops its copies, whose motes live out their lives, so it fades rather than vanishing;
//! one that starts lays copies whose slots are born over their period, so it fades in. A stopped copy draws until
//! its last mote's life ends, so it stays counted ([`AmbienceStats::fading`]) and its slots stay taken from the
//! tier's motes until then, new copies laid only in what's spare: the motes drawn never pass the tier's, a kind
//! that still ranks keeps its copies, and a kind arriving as another leaves fills in as the old one drains. A kind
//! chosen again while its copies fade takes them back, emitting again ([`WorldEffects::resume`]), rather than lay
//! copies of their keys, which would draw each of their live motes twice (after M6 Z3's review). A kind
//! whose effect the library hasn't, or whose effect has no stateless emitter, takes no place among the three and
//! is counted missing.
//!
//! # Presentation only
//!
//! Nothing here runs in the simulation or reads it, and no replay's checksum or zone's digest moves with it. It
//! runs on the world's clock, at each step, so a scene stepped at 30 frames a second and one at 60 lay the same
//! copies at the same ticks. [`AmbientLife::step`] allocates nothing once its copies have held as many.

use sapphire_math::Vec3;
use sapphire_vfx::{EffectHandle, EffectId, EmitterDesc, Placement};
use sapphire_zone::atmosphere::MAX_VOLUMES;
use sapphire_zone::{
    Ambience, ArchivedCookedAtmosphere, ArchivedCookedZoneAmbience, CookedZoneAmbience, Falling,
};

use crate::effects::WorldEffects;
use crate::tod::VolumeShape;

const LOG_TARGET: &str = "sapphire_world::ambience";

/// The most kinds of mote that play at once.
pub const LIVE_KINDS: usize = 3;

/// Ambient life's share of the world's effects (`VfxBudget::max_effects`), as a divisor: its copies, kept and fading,
/// hold at most a quarter of them (M6 V9's review), so the effects it lays before the placed ones each step never
/// take their slots. 16, 12, 8 and 6 copies from Desktop-High down.
pub const EFFECT_SHARE: u32 = 4;

/// The share of a falling kind's heaviest at which an ambience shunning it stops.
pub const SHUNNED_DENSITY: f32 = 0.05;

/// The stopped copies held while they fade, before the list grows: more than the world's effects hold at once
/// on any tier (`world_budget`), so it doesn't.
const FADING_COPIES: usize = 128;

/// How an [`AmbientLife`] lays its kinds (`--ambience`, the `ambient-life` probe's arms).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AmbienceArm {
    /// What the zone's ambience names.
    #[default]
    On,
    /// None.
    Off,
    /// The kinds that play, the first ranked asking for the tier's whole motes and each after it for what's left:
    /// what prices the tier's cap. It passes [`EFFECT_SHARE`], its copies held only by the world's effects, so it
    /// lays the tier's whole motes where a kind's copy is small: the share holds for the shipped arm, not this one.
    Cap,
}

/// A zone's ambience as [`AmbientLife`] reads it: its kinds and the volumes naming them, in the zone's space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ZoneAmbience {
    /// Each ambience the zone names, each once.
    pub kinds: Vec<Ambience>,
    /// Its own, in [`Self::kinds`].
    pub own: Option<usize>,
    /// The volumes that name one.
    pub volumes: Vec<AmbienceVolume>,
}

/// An atmosphere volume naming an ambience.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmbienceVolume {
    pub shape: VolumeShape,
    /// Its ambience, in [`ZoneAmbience::kinds`].
    pub kind: usize,
    /// Of equally near volumes, the highest plays first.
    pub priority: u8,
    /// Its place in the zone document's list: of equals, the earliest plays first.
    pub order: u32,
}

impl ZoneAmbience {
    /// A cooked zone's `ambience`, its volumes' shapes from its `atmosphere`, which its read checked agree.
    #[must_use]
    pub fn of(ambience: &ArchivedCookedZoneAmbience, atmosphere: &ArchivedCookedAtmosphere) -> Self {
        Self::from_native(&ambience.to_native(), atmosphere)
    }

    fn from_native(ambience: &CookedZoneAmbience, atmosphere: &ArchivedCookedAtmosphere) -> Self {
        let volumes = ambience
            .volumes
            .iter()
            .filter_map(|named| {
                let volume = atmosphere.volumes.get(named.volume as usize)?;
                let position = volume.position.each_ref().map(|value| value.to_native());
                Some(AmbienceVolume {
                    shape: VolumeShape::from_zone(position, volume.shape.to_native()),
                    kind: named.kind as usize,
                    priority: volume.priority,
                    order: volume.order.to_native(),
                })
            })
            .collect();
        Self {
            kinds: ambience.kinds.iter().map(|kind| kind.ambience.clone()).collect(),
            own: ambience.zone.map(|zone| zone as usize),
            volumes,
        }
    }

    /// Whether it names none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }
}

/// What the ambience reads of the world each step: where the eye is in the zone's space, the hour and what falls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AmbienceAir {
    pub eye: Vec3,
    /// 0 to 24.
    pub hour: f32,
    /// How much of each kind falls, 0 to 1, in [`Falling::ALL`]'s order.
    pub falling: [f32; 4],
}

impl AmbienceAir {
    /// Whether `kind` falls enough to stop an ambience that shuns it.
    #[must_use]
    pub fn falls(&self, kind: Falling) -> bool {
        let index = Falling::ALL.iter().position(|&each| each == kind).expect("every kind is in ALL");
        self.falling[index] > SHUNNED_DENSITY
    }
}

/// One kind's motes as the last step laid them (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LiveKind {
    /// Its place in the zone's kinds.
    pub kind: u32,
    /// Its copies playing, and the motes they draw: copies times a copy's slots.
    pub copies: u32,
    pub motes: u32,
}

/// What the ambience laid as of the last step (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AmbienceStats {
    /// The kinds playing, at most [`LIVE_KINDS`], highest ranked first.
    pub live: [Option<LiveKind>; LIVE_KINDS],
    /// Motes the live kinds draw, all told: within the tier's, with [`Self::fading`].
    pub motes: u32,
    /// Motes stopped copies still draw while their last motes live out, taken from the tier's.
    pub fading: u32,
    /// Motes the live kinds asked for past the copies due them: past what the tier had left them, or past their
    /// whole copies. Copies due but not yet laid are [`Self::waiting`], not here.
    pub left_out: u32,
    /// Copies not laid at the last step, laid at a later one: the world had no room, or fading motes still hold
    /// their slots.
    pub waiting: u32,
    /// Kinds that would play but whose effect the library hasn't, or that has no stateless emitter: they take no
    /// place among the live.
    pub missing: u32,
}

impl AmbienceStats {
    /// How many kinds draw: those live with a copy laid.
    #[must_use]
    pub fn kinds(&self) -> u32 {
        self.live.iter().flatten().filter(|live| live.copies > 0).count() as u32
    }
}

/// The most candidates a step ranks: every volume a zone may hold, and its own.
const MAX_CANDIDATES: usize = MAX_VOLUMES + 1;

/// A kind that may play this step, where it was found.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    kind: usize,
    /// The zone's own, which ranks after every volume.
    own: bool,
    /// Metres from the eye to the volume's shape, 0 inside.
    distance: f32,
    priority: u8,
    order: u32,
}

impl Candidate {
    const NONE: Self = Self { kind: 0, own: false, distance: 0.0, priority: 0, order: 0 };

    /// Which plays first: a volume before the zone's own, then the nearer, the higher priority, the earlier.
    fn rank(&self, other: &Self) -> std::cmp::Ordering {
        (self.own.cmp(&other.own))
            .then(self.distance.total_cmp(&other.distance))
            .then(other.priority.cmp(&self.priority))
            .then(self.order.cmp(&other.order))
    }
}

/// A kind of mote playing: see the [module docs](self).
#[derive(Debug, Default)]
struct Slot {
    kind: Option<usize>,
    /// Its effect, none where the library hasn't it.
    effect: Option<Found>,
    /// A copy's slots, 0 with no effect.
    slots: u32,
    /// Sorted by key. An expired effect leaves its key free for the next copy.
    copies: Vec<(u32, EffectHandle)>,
}

/// A kind's effect as the world's library has it.
#[derive(Clone, Copy, Debug)]
struct Found {
    effect: EffectId,
    /// A copy's slots: its stateless emitters' together.
    slots: u32,
    /// The whole box its motes wrap through, in metres: 0 where it wraps through none, or its emitters through
    /// different ones.
    span: Vec3,
}

impl Found {
    fn of(effects: &WorldEffects, name: &str) -> Option<Self> {
        let effect = effects.find(name)?;
        let emitters = &effects.library().effect(effect)?.emitters;
        let slots = emitters.iter().filter_map(EmitterDesc::stateless).map(|motes| motes.slots()).sum();
        let mut wraps = emitters.iter().filter_map(EmitterDesc::stateless).map(|motes| motes.wrap());
        let half = wraps.next().flatten().filter(|&first| wraps.all(|wrap| wrap == Some(first)));
        (slots > 0).then_some(Self { effect, slots, span: half.map_or(Vec3::ZERO, |half| half * 2.0) })
    }

    /// Where a copy is laid for `eye`: the nearest whole number of wrap boxes from the world's origin on each axis.
    /// Motes wrap, so a copy laid any whole boxes away draws the same ones, and what it draws doesn't depend on
    /// where the eye was at the step that laid it. At the eye for an effect that wraps through no one box.
    fn lay(&self, eye: Vec3) -> Vec3 {
        if self.span.cmpgt(Vec3::ZERO).all() { (eye / self.span).round() * self.span } else { eye }
    }
}

/// A stopped copy still drawing.
#[derive(Clone, Copy, Debug)]
struct Fading {
    copy: EffectHandle,
    slots: u32,
    effect: EffectId,
    /// Its key ([`WorldEffects::spawn_keyed`]): a kind chosen again takes it back rather than lay a copy of its key,
    /// which would draw each of its live motes twice (after M6 Z3's review).
    key: u32,
}

/// A copy's key: its kind and its place among the kind's copies.
fn copy_key(kind: usize, copy: usize) -> u32 {
    // Keep the old low byte. Effects have at most u16::MAX slots, and cooked kinds at most
    // sixteen entries, so the copy's next byte fits above a 16-bit kind without overlap.
    (copy as u32 & 0xff) | (kind as u32) << 8 | (copy as u32 >> 8) << 24
}

/// A zone's ambient life: see the [module docs](self).
#[derive(Debug, Default)]
pub struct AmbientLife {
    zone: ZoneAmbience,
    /// The tier's motes at most.
    motes: u32,
    slots: [Slot; LIVE_KINDS],
    /// Each of the zone's kinds' effects, found at the first step after the zone changed.
    found: Vec<Option<Found>>,
    /// Stopped copies still drawing: each with its slots, its effect and its key.
    fading: Vec<Fading>,
    arm: AmbienceArm,
    /// Whether the zone changed since the last step, whose kinds then all stop.
    zone_changed: bool,
    stats: AmbienceStats,
}

impl AmbientLife {
    /// No zone's ambience, laying at most `motes`.
    #[must_use]
    pub fn new(motes: u32) -> Self {
        Self { motes, fading: Vec::with_capacity(FADING_COPIES), ..Self::default() }
    }

    /// Takes a zone's ambience from the next step, the old zone's kinds stopping there.
    pub fn set_zone(&mut self, zone: ZoneAmbience) {
        self.zone = zone;
        self.zone_changed = true;
        // The last zone's effects name none of this one's kinds; the next step finds them again.
        self.found.clear();
    }

    /// Lays at most `motes` from the next step (the tier's `ambient_motes`).
    pub fn set_motes(&mut self, motes: u32) {
        self.motes = motes;
    }

    /// Lays its kinds as `arm` says from the next step (`--ambience`, the probe's arms): off, it plays none.
    pub fn set_arm(&mut self, arm: AmbienceArm) {
        self.arm = arm;
    }

    /// What it laid as of the last step.
    #[must_use]
    pub fn stats(&self) -> AmbienceStats {
        self.stats
    }

    /// The kinds that play in `air`, highest ranked first, at most [`LIVE_KINDS`]. Allocates nothing.
    #[must_use]
    pub fn choose(&self, air: &AmbienceAir) -> [Option<usize>; LIVE_KINDS] {
        self.choose_counting(air).0
    }

    /// [`Self::choose`], and how many kinds would have played but are missing (once the step has found them).
    fn choose_counting(&self, air: &AmbienceAir) -> ([Option<usize>; LIVE_KINDS], u32) {
        let mut chosen = [None; LIVE_KINDS];
        let mut missing = [None; LIVE_KINDS];
        if self.arm == AmbienceArm::Off {
            return (chosen, 0);
        }
        let plays = |kind: usize| {
            let ambience = self.zone.kinds.get(kind);
            ambience.is_some_and(|ambience| ambience.plays(air.hour, |falling| air.falls(falling)))
        };
        let mut candidates = [Candidate::NONE; MAX_CANDIDATES];
        let mut count = 0;
        let volumes = self.zone.volumes.iter().take(MAX_VOLUMES).filter_map(|volume| {
            let reach = self.zone.kinds.get(volume.kind)?.reach;
            let distance = volume.shape.distance(air.eye);
            let candidate = Candidate {
                kind: volume.kind,
                own: false,
                distance,
                priority: volume.priority,
                order: volume.order,
            };
            (distance <= reach).then_some(candidate)
        });
        let own = self.zone.own.map(|kind| Candidate { kind, own: true, ..Candidate::NONE });
        for candidate in volumes.chain(own).filter(|candidate| plays(candidate.kind)) {
            candidates[count] = candidate;
            count += 1;
        }
        let candidates = &mut candidates[..count];
        candidates.sort_unstable_by(Candidate::rank);
        let (mut found, mut lost) = (0, 0);
        for candidate in candidates.iter() {
            if found == LIVE_KINDS {
                break;
            }
            let kind = Some(candidate.kind);
            if chosen.contains(&kind) || missing.contains(&kind) {
                continue;
            }
            if self.found.get(candidate.kind).is_some_and(Option::is_none) {
                if lost < LIVE_KINDS {
                    missing[lost] = kind;
                    lost += 1;
                }
                continue;
            }
            chosen[found] = kind;
            found += 1;
        }
        (chosen, lost as u32)
    }

    /// One step: chooses the kinds that play in `air` and lays or stops their copies in `effects`, from the next
    /// step's advance. Call it before [`WorldEffects::step`]. Allocates nothing once its copies have held as many.
    pub fn step(&mut self, effects: &mut WorldEffects, air: &AmbienceAir) {
        profiling::scope!("AmbientLife::step");
        let changed = std::mem::take(&mut self.zone_changed);
        if changed {
            self.found.clear();
            for ambience in &self.zone.kinds {
                let found = Found::of(effects, &ambience.effect);
                if found.is_none() {
                    // Once a zone, whether or not it plays: a misspelled ambience lays nothing (counted missing).
                    tracing::warn!(
                        target: LOG_TARGET,
                        effect = ambience.effect.as_str(),
                        "a zone's ambience names an effect the world's library hasn't, or one with nothing stateless"
                    );
                }
                self.found.push(found);
            }
        }
        let (chosen, missing) = self.choose_counting(air);
        // Kinds no longer chosen stop, what they put out playing out; all of them when the zone changed.
        for slot in &mut self.slots {
            if slot.kind.is_some_and(|kind| changed || !chosen.contains(&Some(kind))) {
                let effect = slot.effect.map(|found| found.effect);
                for (key, copy) in slot.copies.drain(..) {
                    effects.stop(copy);
                    if let Some(effect) = effect {
                        self.fading.push(Fading { copy, slots: slot.slots, effect, key });
                    }
                }
                *slot = Slot { copies: std::mem::take(&mut slot.copies), ..Slot::default() };
            }
        }
        // Kinds newly chosen take a free slot, kept in rank order by the stats.
        for kind in chosen.into_iter().flatten() {
            if self.slots.iter().any(|slot| slot.kind == Some(kind)) {
                continue;
            }
            let slot =
                self.slots.iter_mut().find(|slot| slot.kind.is_none()).expect("as many slots as kinds");
            slot.kind = Some(kind);
            slot.effect = self.found.get(kind).copied().flatten();
            slot.slots = slot.effect.map_or(0, |effect| effect.slots);
        }
        // Each kind's whole copies within what the tier has left after the kinds ranked before it, and within
        // ambient life's share of the world's effects; a kind past them stops its extras, which then fade. What's
        // fading holds no kind's share, only room (below): a kind that still ranks keeps its copies while another
        // drains.
        self.fading.retain(|fading| effects.is_playing(fading.copy));
        let mut stats = AmbienceStats { missing, ..AmbienceStats::default() };
        let share = match self.arm {
            // The dev arm prices the tier's motes, so it passes the share: the world's own caps still hold.
            AmbienceArm::Cap => effects.budget().max_effects,
            AmbienceArm::On | AmbienceArm::Off => effects.budget().max_effects / EFFECT_SHARE,
        };
        let mut left = self.motes;
        let mut copies_left = share;
        let mut wanted = [0; LIVE_KINDS];
        let mut targets = [0; LIVE_KINDS];
        for (place, kind) in chosen.into_iter().enumerate() {
            let Some(kind) = kind else { break };
            let slot =
                self.slots.iter_mut().find(|slot| slot.kind == Some(kind)).expect("chosen kinds hold a slot");
            if slot.effect.is_none() {
                continue;
            }
            wanted[place] = match self.arm {
                AmbienceArm::Cap => left,
                AmbienceArm::On | AmbienceArm::Off => self.zone.kinds[kind].motes,
            };
            let copies = (wanted[place].min(left) / slot.slots).min(copies_left);
            targets[place] = copies;
            left -= copies * slot.slots;
            copies_left -= copies;
            slot.copies.retain(|&(_, copy)| effects.is_playing(copy));
            let effect = slot.effect.map(|found| found.effect);
            while slot.copies.len() > copies as usize {
                let (key, copy) = slot.copies.pop().expect("more than none");
                effects.stop(copy);
                if let Some(effect) = effect {
                    self.fading.push(Fading { copy, slots: slot.slots, effect, key });
                }
            }
        }
        // New copies only in what's spare once every copy kept and fading is counted, so the motes drawn never
        // pass the tier's, nor the copies ambient life's share of the world's effects.
        let fading: u32 = self.fading.iter().map(|fading| fading.slots).sum();
        let kept: u32 = self.slots.iter().map(|slot| slot.copies.len() as u32 * slot.slots).sum();
        let mut spare = self.motes.saturating_sub(fading + kept);
        let held =
            self.fading.len() as u32 + self.slots.iter().map(|slot| slot.copies.len() as u32).sum::<u32>();
        let mut room = share.saturating_sub(held);
        stats.fading = fading;
        for (place, kind) in chosen.into_iter().enumerate() {
            let Some(kind) = kind else { break };
            let slot =
                self.slots.iter_mut().find(|slot| slot.kind == Some(kind)).expect("chosen kinds hold a slot");
            let Some(effect) = slot.effect else { continue };
            let mut next = 0;
            while slot.copies.len() < targets[place] as usize {
                while slot.copies.get(next).is_some_and(|&(key, _)| key == copy_key(kind, next)) {
                    next += 1;
                }
                // A copy of this key still fading is taken back, its slots and its room already counted.
                let key = copy_key(kind, next);
                if let Some(at) =
                    self.fading.iter().position(|fading| fading.effect == effect.effect && fading.key == key)
                {
                    let back = self.fading.swap_remove(at);
                    if effects.resume(back.copy) {
                        stats.fading -= back.slots;
                        slot.copies.insert(next, (key, back.copy));
                        continue;
                    }
                }
                if slot.slots > spare || room == 0 {
                    stats.waiting += targets[place] - slot.copies.len() as u32;
                    break;
                }
                let placement = Placement::at(effect.lay(air.eye));
                let Some(copy) = effects.spawn_keyed(effect.effect, placement, key) else {
                    stats.waiting += targets[place] - slot.copies.len() as u32;
                    break;
                };
                effects.set_world_aged(copy);
                spare -= slot.slots;
                room -= 1;
                slot.copies.insert(next, (key, copy));
            }
            let laid = slot.copies.len() as u32;
            let motes = laid * slot.slots;
            stats.motes += motes;
            stats.left_out += wanted[place].saturating_sub(targets[place] * slot.slots);
            stats.live[place] = Some(LiveKind { kind: kind as u32, copies: laid, motes });
        }
        self.stats = stats;
    }
}

#[cfg(test)]
mod tests;
