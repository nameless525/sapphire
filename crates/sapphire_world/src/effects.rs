//! The world's own effects (M6 N9, spec §5.16's "two worlds"): a second [`VfxWorld`], apart from combat's, playing
//! on [`OwnerId::WORLD`]'s clock within a budget of its own ([`world_budget`]), so a character's hitstop holds
//! combat's sparks and never a brazier's embers.
//!
//! # What plays here
//!
//! - **A zone's placed effects** (`sapphire_zone::effects`): the streamer places each with its cell
//!   ([`CellHost::place_effect`](crate::streaming::CellHost::place_effect)), which comes here as
//!   [`WorldEffects::place`], and takes it away as the cell goes ([`WorldEffects::release`]), which stops it: what it
//!   has already put out plays out. It starts at the first step after its placement that its hours hold (so a
//!   capture that draws every frame after its steps shows none). A looped one starts again each time it ends while
//!   its place is active; one that isn't plays once each time its place comes in. One with a window of hours starts
//!   only inside it and is stopped as it closes, by the hour the caller gives ([`WorldEffects::set_hour`]).
//!   A river's sites cook in among them (M6 H3b, `sapphire_zone::water::river`): each its kind's effect, looped,
//!   counted apart as the water's sites ([`WorldEffectStats::water_sites`]). A fall's mist is kept in sight past
//!   its tier's stop line, played thinned (M6 H8b, [`VfxWorld::keep_in_sight`]), so the fall reads from across a
//!   valley; a rapids' spray stops there.
//! - **What other systems start in the world** ([`WorldEffects::spawn`]): a lightning bolt, a splash where something
//!   meets water, spray off a fall, leaves, motes, breath. Each is an effect of the world's library by its
//!   [`EffectId`] ([`WorldEffects::find`] looks one up by name), at a [`Placement`] in the world, on the world's
//!   clock, ended by its own course or by [`WorldEffects::stop`].
//!
//! # One frame from two worlds
//!
//! Combat's world writes the frame's effects first and this world appends its own after them
//! ([`WorldEffects::append_frame`], [`VfxWorld::append_frame`]): its bounds after combat's and each thing it writes
//! owned by its own bound's place, so the renderer's view test (M6 E1) culls each world's effects as it would that
//! world's alone. A frame with no world effects is left exactly as combat wrote it.
//!
//! # Presentation only
//!
//! Nothing here runs in the simulation or reads it, and no replay's checksum or zone's digest moves with it.
//! [`WorldEffects::step`] allocates nothing.

use sapphire_assets::AssetId;
use sapphire_look::{VfxFrame, VfxStats};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_render::quality::TierId;
use sapphire_time::Stopwatch;
use sapphire_vfx::{
    EffectHandle, EffectId, EffectLibrary, OwnerId, OwnerSteps, Placement, VfxBudget, VfxLevel, VfxWorld,
    WindSample,
};
use sapphire_zone::water::{FALL_FOOT_EFFECT, RAPIDS_EFFECT};
use sapphire_zone::{ArchivedCookedEffect, Hours};

const LOG_TARGET: &str = "sapphire_world::effects";

/// What the world's random streams start from: two stages placing the same effects in the same order draw the
/// same particles, as a golden image needs.
const WORLD_SEED: u64 = 0x776F_726C_6421;

/// The world's row of a quality tier: N0's world limits ([`VfxBudget::WORLD_DESKTOP_HIGH`] and the rest), each
/// enforced where the world spends it (M6 N10): effects as they spawn, CPU particles as they're born, events as a
/// step fires them and stateless instances as a frame writes them, each past its cap refused and counted in
/// [`WorldEffectStats::vfx`]; and its levels by distance.
#[must_use]
pub fn world_budget(tier: TierId) -> VfxBudget {
    match tier {
        TierId::DesktopHigh => VfxBudget::WORLD_DESKTOP_HIGH,
        TierId::DesktopLow => VfxBudget::WORLD_DESKTOP_LOW,
        TierId::MobileHigh => VfxBudget::WORLD_MOBILE_HIGH,
        TierId::MobileLow => VfxBudget::WORLD_MOBILE_LOW,
    }
}

/// What the world's effects hold and did (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldEffectStats {
    /// Placed effects whose places are active.
    pub resident: u32,
    /// Placed effects started, and stopped by their place going or their hours closing, since the last frame
    /// written ([`WorldEffects::append_frame`]).
    pub spawned: u32,
    pub stopped: u32,
    /// The same, since it began.
    pub total_spawned: u64,
    pub total_stopped: u64,
    /// Placed effects naming an effect the world's library hasn't, which play nothing: those resident now.
    pub missing: u32,
    /// Of the resident placed effects, a river's sites (M6 H3b: a rapids' spray, a fall's mist), and those of them
    /// firing: playing and not stopped by their distance from the eye (M6 N10, [`VfxLevel::Stopped`]), since a site
    /// past its tier's stop line keeps its slot and fires nothing. A site is known by its effect's name
    /// (`RAPIDS_EFFECT`, `FALL_FOOT_EFFECT`), since a cooked effect doesn't say where it came from: a document placing
    /// either effect by hand counts here too.
    pub water_sites: u32,
    pub water_sites_playing: u32,
    /// What its world holds and has dropped, and what it appended to the last frame (effects playing, placed or
    /// spawned, among them), with the time of its steps since the frame before and of the write.
    pub vfx: VfxStats,
}

/// One of a zone's placed effects, while its place is active.
#[derive(Clone, Copy, Debug)]
struct Resident {
    live: bool,
    generation: u32,
    /// None where the library has no effect by its name.
    effect: Option<EffectId>,
    placement: Placement,
    hours: Option<Hours>,
    looped: bool,
    zone: Option<AssetId>,
    /// A loop with endless stateless emitters shares its history with its previous play.
    history: bool,
    /// The whole play shares that history, without other layers to restart.
    resumable: bool,
    /// It's a river's site (M6 H3b).
    site: bool,
    /// It's a fall's mist, which plays thinned however far the eye goes, never stopped (M6 H8b): it marks the fall
    /// from across the valley.
    in_sight: bool,
    /// It has started since its place came in: one that isn't looped starts once a stay.
    started: bool,
    /// It found its world full when it was to start, which counted it dropped: it waits for room, and isn't
    /// counted again for each step it waits.
    waiting: bool,
    playing: Option<EffectHandle>,
    /// What its plays draw from ([`VfxWorld::spawn_keyed`]): its cooked placement's, so neither the slot a play
    /// takes nor the order its cell streamed in among others' moves what it draws, its stateless emitters' (M6 N16)
    /// or its CPU emitters' (M6 S1e). A step starts its placements in the order of their keys.
    key: u32,
    /// Its plays since its place came in, which its next one's CPU emitters draw by (M6 S1e): a looped one's every
    /// loop draws other particles, the same from run to run.
    plays: u32,
    /// Its sheets drawn thinned however near on the smallest tier: its effect's own field (M6 N16, after M6 Z3's
    /// review, `Effect::thinned_on_mobile_low`), as a ground mist's are, so an author's mist needs no code.
    thinned: bool,
}

/// A stopped loop whose old particles may still be visible. Random keys are not unique.
struct Fading {
    zone: Option<AssetId>,
    effect: EffectId,
    key: u32,
    placement: Placement,
    handle: EffectHandle,
}

impl Resident {
    fn stop(&mut self, world: &mut VfxWorld, fading: &mut Vec<Fading>, handle: EffectHandle) {
        world.stop(handle);
        self.playing = None;
        if self.history
            && let Some(effect) = self.effect
        {
            // Each record owns one live slot, so there can be no more than the world's budget.
            fading.push(Fading { zone: self.zone, effect, key: self.key, placement: self.placement, handle });
        }
    }

    fn start(
        &self,
        world: &mut VfxWorld,
        fading: &mut Vec<Fading>,
        effect: EffectId,
    ) -> Option<EffectHandle> {
        let previous = fading.iter().position(|play| {
            self.history
                && play.zone == self.zone
                && play.effect == effect
                && play.key == self.key
                && play.placement == self.placement
        });
        if let Some(index) = previous
            && self.resumable
            && world.resume(fading[index].handle)
        {
            return Some(fading.swap_remove(index).handle);
        }
        if self.waiting && !world.has_room() {
            return None;
        }
        // CPU emitters use the placement key and play number, endless stateless ones the key alone.
        let handle = world.spawn_keyed(effect, OwnerId::WORLD, self.placement, self.key, self.plays)?;
        if let Some(index) = previous {
            // A mixed effect restarts its finite layers. Leave their old particles to fade, but only
            // the new play should draw the endless emitters' shared world history.
            world.end_world_history(fading.swap_remove(index).handle);
        }
        Some(handle)
    }
}

/// A placed effect [`WorldEffects::place`] gave: what [`WorldEffects::release`] takes back. One released does
/// nothing more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlacedEffect {
    index: u32,
    generation: u32,
}

/// The world's own effects: see the [module docs](self).
pub struct WorldEffects {
    world: VfxWorld,
    residents: Vec<Resident>,
    fading: Vec<Fading>,
    /// Residents' places not in use.
    free: Vec<u32>,
    /// The residents a step starts, in the order of their keys (M6 S1e): kept, so a step allocates nothing.
    starting: Vec<u32>,
    /// The hour of the day a window of hours is read at.
    hour: f32,
    stats: WorldEffectStats,
    /// Placed effects started and stopped since the last frame written.
    since: (u32, u32),
    /// The time of the steps since the last frame written.
    stepping: std::time::Duration,
}

impl WorldEffects {
    /// The world's effects of `library`, within `budget` ([`world_budget`]), with nothing placed.
    #[must_use]
    pub fn new(library: EffectLibrary, budget: VfxBudget) -> Self {
        Self {
            world: VfxWorld::new(library, budget, WORLD_SEED),
            residents: Vec::new(),
            fading: Vec::with_capacity(budget.max_effects.min(u32::from(u16::MAX)) as usize),
            free: Vec::new(),
            starting: Vec::new(),
            hour: 12.0,
            stats: WorldEffectStats::default(),
            since: (0, 0),
            stepping: std::time::Duration::ZERO,
        }
    }

    /// Plays within `budget` from now on (a quality tier's change): the effects playing end, as
    /// [`VfxWorld::set_budget`] says, and the placed ones that loop start again at the next step. Those of ground
    /// decals alone play on, a placed one still its place's, so it doesn't start twice. Allocates, so it's for a
    /// pause or a wipe.
    pub fn set_budget(&mut self, budget: VfxBudget) {
        if self.budget() != budget {
            self.fading = Vec::with_capacity(budget.max_effects.min(u32::from(u16::MAX)) as usize);
            self.world.set_budget(budget);
        }
    }

    pub fn budget(&self) -> VfxBudget {
        self.world.budget()
    }

    /// The effect of the world's library called `name`.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<EffectId> {
        self.world.library().find(name)
    }

    /// The hour of the day, 0 to 24, that placed effects' windows are read at from the next step.
    pub fn set_hour(&mut self, hour: f32) {
        if hour.is_finite() {
            self.hour = hour.rem_euclid(24.0);
        }
    }

    /// The wind its `Wind` forces carry particles by, from the next step ([`VfxWorld::set_wind`]).
    pub fn set_wind(&mut self, wind: WindSample) {
        self.world.set_wind(wind);
    }

    /// Where its wrapping stateless emitters' boxes are centred from the next frame written (M6 N8b,
    /// [`VfxWorld::set_wrap_center`]): the eye, which the stage sets each frame.
    pub fn set_wrap_center(&mut self, center: Vec3) {
        self.world.set_wrap_center(center);
    }

    /// Where the eye is, which each effect's level by distance is measured from (M6 N10, [`VfxWorld::set_eye`] and
    /// its budget's [`VfxBudget::levels`]): the stage sets it each frame with the wrap centre. `None` plays every
    /// effect whole.
    pub fn set_eye(&mut self, eye: Option<Vec3>) {
        self.world.set_eye(eye);
    }

    /// Starts `effect` at `placement` in the world, on the world's clock: for a system that plays one where
    /// something happens (see the [module docs](self)). `None` if the library has no such effect or the budget's cap
    /// on effects is full, which is counted. Allocates nothing.
    pub fn spawn(&mut self, effect: EffectId, placement: Placement) -> Option<EffectHandle> {
        self.world.spawn(effect, OwnerId::WORLD, placement)
    }

    /// Stops `handle`'s effect: what it has put out plays out.
    pub fn stop(&mut self, handle: EffectHandle) {
        self.world.stop(handle);
    }

    /// Starts `handle`'s stopped effect emitting again while what it put out still plays ([`VfxWorld::resume`]):
    /// an ambient kind chosen again while its copy fades (after M6 Z3's review). Whether it did.
    pub fn resume(&mut self, handle: EffectHandle) -> bool {
        self.world.resume(handle)
    }

    /// Moves where `handle`'s effect emits from, from now on.
    pub fn set_placement(&mut self, handle: EffectHandle, placement: Placement) {
        self.world.set_placement(handle, placement);
    }

    /// Says the height of the level ground `handle`'s particles meet from the next step ([`VfxWorld::set_ground`]):
    /// where a falling leaf comes to rest (M6 G5).
    pub fn set_ground(&mut self, handle: EffectHandle, height: f32) {
        self.world.set_ground(handle, height);
    }

    /// Ends `handle`'s effect now, its particles gone and its slot free at once ([`VfxWorld::end`]): a
    /// falling leaf left behind (M6 G5).
    pub fn end(&mut self, handle: EffectHandle) {
        self.world.end(handle);
    }

    /// The wind `handle`'s particles are carried by from the next step ([`VfxWorld::set_air`]): a falling leaf's, in
    /// the air where it was loosed (M6 G5), where every other play drifts in the field's air at the eye, which the
    /// stage sets each frame (M6 V9).
    pub fn set_air(&mut self, handle: EffectHandle, wind: WindSample) {
        self.world.set_air(handle, wind);
    }

    /// Multiplies the colours `handle`'s particles draw in by `tint` ([`VfxWorld::set_tint`]): a falling leaf's tree's
    /// leaf colour (M6 G5).
    pub fn set_tint(&mut self, handle: EffectHandle, tint: Vec3) {
        self.world.set_tint(handle, tint);
    }

    /// Has only those of `handle`'s emitters fire that `emitters` has a bit for ([`VfxWorld::set_firing`]): a falling
    /// leaf's play on a tier it gives fewer leaves (M6 N16).
    pub fn set_firing(&mut self, handle: EffectHandle, emitters: u8) {
        self.world.set_firing(handle, emitters);
    }

    /// As [`Self::spawn`], drawn from `key` alone ([`VfxWorld::spawn_keyed`], its first play's): its stateless
    /// emitters seeded from it, not from the slot it took, and its CPU emitters from a stream of its own, not from how
    /// many the world spawned before it (M6 N16, S1e): ambient life's copies, which the zones' placements draw as too.
    pub fn spawn_keyed(&mut self, effect: EffectId, placement: Placement, key: u32) -> Option<EffectHandle> {
        self.world.spawn_keyed(effect, OwnerId::WORLD, placement, key, 0)
    }

    /// Ages `handle`'s stateless emitters by the world's clock, not its own start ([`VfxWorld::set_world_aged`]):
    /// ambient life's copies and the zones' looped placements (M6 N16).
    pub fn set_world_aged(&mut self, handle: EffectHandle) {
        self.world.set_world_aged(handle);
    }

    /// Whether `handle`'s effect still plays.
    #[must_use]
    pub fn is_playing(&self, handle: EffectHandle) -> bool {
        self.world.is_playing(handle)
    }

    /// Makes `effect`, one of a zone's placed effects whose place has come in, resident, `to_world` taking the
    /// zone's space to the world's: it starts at the next step its hours hold. Allocates only while its residents
    /// grow past their most yet.
    pub fn place(&mut self, effect: &ArchivedCookedEffect, to_world: Mat4) -> PlacedEffect {
        self.place_in_zone(effect, to_world, None)
    }

    /// Like [`Self::place`], with the zone that owns the placement so adjacent zones cannot resume each other's loops.
    pub fn place_in_zone(
        &mut self,
        effect: &ArchivedCookedEffect,
        to_world: Mat4,
        zone: Option<AssetId>,
    ) -> PlacedEffect {
        let name = effect.effect.as_str();
        let found = self.find(name);
        if found.is_none() {
            tracing::warn!(target: LOG_TARGET, effect = name, "a zone places an effect the world's library hasn't");
        }
        let (_, turn, _) = to_world.to_scale_rotation_translation();
        let placement = Placement::turned(
            to_world.transform_point3(Vec3::from(effect.position())),
            (turn * Quat::from_array(effect.rotation())).normalize(),
        );
        let desc = found.and_then(|id| self.world.library().effect(id));
        let endless = desc.filter(|_| effect.looped).map_or(0, |desc| {
            desc.emitters
                .iter()
                .filter(|emitter| emitter.stateless().is_some_and(|form| form.is_endless()))
                .count()
        });
        let resident = Resident {
            live: true,
            generation: 0,
            effect: found,
            placement,
            hours: effect.hours(),
            looped: effect.looped,
            zone,
            history: endless > 0,
            resumable: desc.is_some_and(|desc| {
                desc.trail.is_none()
                    && desc.meshes.is_empty()
                    && desc.decals.is_empty()
                    && endless == desc.emitters.len()
            }),
            site: [RAPIDS_EFFECT, FALL_FOOT_EFFECT].contains(&name),
            in_sight: name == FALL_FOOT_EFFECT,
            started: false,
            waiting: false,
            playing: None,
            key: placement_key(name, effect.position()),
            plays: 0,
            thinned: desc.is_some_and(|effect| effect.thinned_on_mobile_low),
        };
        let index = match self.free.pop() {
            Some(index) => {
                let slot = &mut self.residents[index as usize];
                *slot = Resident { generation: slot.generation, ..resident };
                index
            }
            None => {
                self.residents.push(resident);
                (self.residents.len() - 1) as u32
            }
        };
        PlacedEffect { index, generation: self.residents[index as usize].generation }
    }

    /// Takes a placed effect away as its place goes: it stops, and what it has put out plays out.
    pub fn release(&mut self, placed: PlacedEffect) {
        let Some(resident) = self.residents.get_mut(placed.index as usize) else { return };
        if !resident.live || resident.generation != placed.generation {
            return;
        }
        if let Some(handle) = resident.playing.take()
            && self.world.is_playing(handle)
        {
            resident.stop(&mut self.world, &mut self.fading, handle);
            self.since.1 += 1;
            self.stats.total_stopped += 1;
        }
        resident.live = false;
        resident.generation = resident.generation.wrapping_add(1);
        self.free.push(placed.index);
    }

    /// One step of `seconds` on the world's clock: placed effects start and stop by their hours and their loops,
    /// then every effect moves on. Allocates nothing once a step has started as many.
    pub fn step(&mut self, seconds: f32) {
        profiling::scope!("WorldEffects::step");
        let stopwatch = Stopwatch::start();
        let Self { world, residents, fading, starting, hour, stats, since, .. } = self;
        starting.clear();
        for (index, resident) in residents.iter_mut().enumerate().filter(|(_, resident)| resident.live) {
            let playing = resident.playing.filter(|&handle| world.is_playing(handle));
            resident.playing = playing;
            let open = resident.hours.is_none_or(|hours| hours.holds(*hour));
            match playing {
                Some(handle) if !open => {
                    resident.stop(world, fading, handle);
                    since.1 += 1;
                    stats.total_stopped += 1;
                }
                None if open && (resident.looped || !resident.started) && resident.effect.is_some() => {
                    starting.push(index as u32);
                }
                _ => {}
            }
        }
        // Started in the order of their keys, not their places' (M6 S1e): those follow the order their cells streamed
        // in, and the slot a play takes, so which births the world's cap on particles admits first and which play the
        // cap on effects turns away, follows the order plays start in. Two effects whose keys collide go by their
        // effect; the same effect at the same centimetre draws the same whichever starts first.
        starting.sort_unstable_by_key(|&index| {
            let resident = &residents[index as usize];
            (resident.key, resident.effect.map(|effect| effect.0), index)
        });
        for &index in starting.iter() {
            let resident = &mut residents[index as usize];
            let Some(effect) = resident.effect else { continue };
            resident.playing = resident.start(world, fading, effect);
            if let Some(handle) = resident.playing.filter(|_| resident.in_sight) {
                world.keep_in_sight(handle);
            }
            resident.waiting = resident.playing.is_none();
            if let Some(handle) = resident.playing {
                // A looped one's stateless emitters aged by the world's clock: a cell that streams in a frame later
                // draws them the same (M6 N16).
                if resident.looped {
                    world.set_world_aged(handle);
                }
                if resident.thinned && world.budget() == VfxBudget::WORLD_MOBILE_LOW {
                    world.set_thinned(handle);
                }
                resident.started = true;
                resident.plays = resident.plays.wrapping_add(1);
                since.0 += 1;
                stats.total_spawned += 1;
            }
        }
        world.advance(&OwnerSteps { world: seconds, owners: &[] });
        fading.retain(|play| world.is_playing(play.handle));
        self.stepping += stopwatch.elapsed();
    }

    /// Appends this world's effects to `frame`, which combat's world has written this frame, `alpha` of the way from
    /// the step before the latest to the latest ([`VfxWorld::append_frame`]), and publishes its stats. A frame with
    /// nothing of the world's is left as it was. Allocates nothing once `frame` has held as much.
    pub fn append_frame(&mut self, frame: &mut VfxFrame, alpha: f32) {
        let stopwatch = Stopwatch::start();
        let mut vfx = self.world.append_frame(frame, alpha);
        vfx.simulation = std::mem::take(&mut self.stepping) + stopwatch.elapsed();
        let live = self.residents.iter().filter(|resident| resident.live);
        // A site past its tier's stop line keeps its slot, stopped: it fires nothing, so it isn't counted playing.
        let firing =
            |handle: EffectHandle| self.world.level(handle).is_some_and(|level| level != VfxLevel::Stopped);
        let (resident, missing, water_sites, water_sites_playing) =
            live.fold((0, 0, 0, 0), |(all, missing, sites, playing), each| {
                (
                    all + 1,
                    missing + u32::from(each.effect.is_none()),
                    sites + u32::from(each.site),
                    playing + u32::from(each.site && each.playing.is_some_and(firing)),
                )
            });
        let (spawned, stopped) = std::mem::take(&mut self.since);
        self.stats = WorldEffectStats {
            resident,
            spawned,
            stopped,
            missing,
            water_sites,
            water_sites_playing,
            vfx,
            ..self.stats
        };
    }

    /// What it held and did as of the last frame written.
    #[must_use]
    pub fn stats(&self) -> WorldEffectStats {
        self.stats
    }

    /// Its library, which a zone's placed effects are found in by name.
    #[must_use]
    pub fn library(&self) -> &EffectLibrary {
        self.world.library()
    }
}

/// A placed effect's key ([`VfxWorld::spawn_keyed`], M6 N16): FNV-1a over its effect's name and its cooked position,
/// to the centimetre, so it's the same on every machine and whenever its cell streams in.
fn placement_key(name: &str, position: [f32; 3]) -> u32 {
    let centimetres = position.map(|axis| (axis * 100.0).round() as i32);
    let bytes = name.bytes().chain(centimetres.into_iter().flat_map(i32::to_le_bytes));
    bytes.fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

#[cfg(test)]
mod tests;
