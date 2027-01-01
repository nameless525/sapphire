//! [`CueDispatcher`]: a table's names resolved, and each step's cues fired through it.

use sapphire_assets::AssetId;
use sapphire_audio::{
    CueRequest, CueTarget, Emitter, EmitterId, LineKey, LineRequest, ParameterValue, SURFACE,
};
use sapphire_camera::{CameraDirector, CameraTuning, ShakeId};
use sapphire_core::Name;
use sapphire_ecs::prelude::{EntityClock, WorldClock};
use sapphire_gameplay::{
    About, ActorId, ActorTable, ActorView, CueEvent, CueFrom, EncounterPhase, HitCue, PropHitCue, PropId,
    PropLandedCue, Simulation,
};
use sapphire_math::{Mat4, Quat, Vec2, Vec3};
use sapphire_moves::{EnemyPhase, Weight};
use sapphire_render::PostVariants;
use sapphire_vfx::{
    Effect, EffectId, EffectLibrary as VfxLibrary, OwnerId, OwnerSteps, Placement, VfxWorld, on_ground,
};
use sapphire_world::screen_effects::{
    EffectLibrary as ScreenLibrary, EffectPreset, EffectPresetId, EffectStack, UNDER_FLASH_TINT,
};

use crate::contacts::Contact;
use crate::marks::{CROWN_CLEARANCE, Stand};
use crate::props::{HeardProp, Knocks, MOMENTUM};
use crate::rumble::{RumbleMixer, RumbleSink};
use crate::{
    CueRow, CueTable, CueTableError, EffectFire, EffectOwner, EffectPlace, EventRow, FlashRank,
    MAX_ROW_EFFECTS, MAX_ROW_SOUNDS, Rumble, ScreenCenter, Side,
};

/// The most sounds a frame can ask for: as many voices as the mixer keeps live, real and virtual, so up to 320 a
/// frame it's the mixer's ranking (M6 U3) that chooses which play, by each cue's priority, and not the order a
/// frame's cues fired in (fixed after M6 U3's review: at 32, a boss's roar fired after 32 footsteps was dropped
/// here unranked). Past 320 a frame, event order decides: what's past it is counted and dropped, unranked. The
/// room is made once, so the table never allocates. `sapphire_stage`'s audio restates it as `FIGHT_SOUNDS`, its room
/// for a frame's starts (M6 Z3), so a change here moves that too.
pub const MAX_FRAME_SOUNDS: usize = sapphire_audio::MAX_VOICES + sapphire_audio::MAX_VIRTUAL_VOICES;

/// The most voice lines a frame can start: more at once is a crowd, not a voice. Past it they're
/// counted and dropped.
pub const MAX_FRAME_LINES: usize = 4;
/// The most cut-ins a frame's steps ask for (M5 L10); past it they're dropped and counted.
pub const MAX_FRAME_CUTINS: usize = 2;
/// The most clip events' contacts a frame keeps for what reads them after (M6 A6, V7's prints): a crowd's feet
/// at a run. Past it their rows still fire, and they're counted.
pub const MAX_FRAME_CONTACTS: usize = 128;

/// A cut-in a frame's steps asked for (M5 L10): its name's place in [`CueDispatcher::cutin_names`], and the
/// actor whose cue it was, or none for a cue at a place, such as a timeline's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CutInRequest {
    pub name: u16,
    pub actor: Option<ActorId>,
}

/// The score phase and named boss override requested by both combat and offline replay audio.
/// Duels always run. A zone waits between encounters and clears once all have finished.
/// Only a running fight can substitute a named phase from the first live boss past one.
#[must_use]
pub fn music_phases(sim: &Simulation) -> (&'static str, Option<Name>) {
    let phase = music_phase(sim);
    let instead = if phase == "running" { boss_phase(sim) } else { None };
    (phase, instead)
}

fn music_phase(sim: &Simulation) -> &'static str {
    let Some(zone) = sim.zone() else { return "running" };
    let encounters = zone.encounters();
    if encounters.iter().any(|encounter| encounter.phase() == EncounterPhase::Running) {
        "running"
    } else if !encounters.is_empty()
        && encounters.iter().all(|encounter| encounter.phase() == EncounterPhase::Cleared)
    {
        "cleared"
    } else {
        "waiting"
    }
}

fn boss_phase(sim: &Simulation) -> Option<Name> {
    let library = sim.move_library();
    sim.actors().find_map(|actor| {
        let set = actor.moves.set.filter(|_| !actor.fighter.is_defeated())?;
        let mind = library.mind(set).filter(|mind| mind.boss().is_some())?;
        let past = library.phases(Some(set)).phase_of(actor.fighter.health(), actor.fighter.max_health())?;
        let crossed = mind.phases().get(..usize::from(past)).unwrap_or_default();
        crossed.iter().rev().find_map(EnemyPhase::name)
    })
}

/// Whose clock an actor's effects run on.
#[must_use]
pub fn owner_of(actor: ActorId) -> OwnerId {
    OwnerId(u64::from(actor.raw()))
}

/// The emitter an actor's sounds follow. An ID never reads 0, so [`EmitterId`] 0 stays an app's own.
#[must_use]
pub fn emitter_of(actor: ActorId) -> EmitterId {
    EmitterId(actor.raw())
}

/// An actor as `sapphire_audio` hears it: what an app adds to each frame's
/// [`AudioFrame::emitters`](sapphire_audio::AudioFrame::emitters).
#[must_use]
pub fn actor_emitter(actor: &ActorView) -> Emitter {
    Emitter::new(emitter_of(actor.id), actor.position, actor.hitstop_ticks > 0)
}

/// What fires a camera shake: `sapphire_camera`'s director, or whatever else an app's view plays them
/// on.
pub trait ShakeSink {
    fn fire_shake(&mut self, id: ShakeId, strength: f32);
}

impl ShakeSink for CameraDirector {
    fn fire_shake(&mut self, id: ShakeId, strength: f32) {
        CameraDirector::fire_shake(self, id, strength);
    }
}

/// What a step's cues fire into. Everything here takes a cue in a step without allocating; what can't,
/// sound and SDL's rumble, waits for [`CueDispatcher::end_frame`].
pub struct CueStep<'a> {
    pub vfx: &'a mut VfxWorld,
    pub screen: &'a mut EffectStack,
    /// The presets [`CueDispatcher::new`] resolved.
    pub presets: &'a ScreenLibrary,
    pub shakes: &'a mut dyn ShakeSink,
    /// The view's world-to-clip, which puts a hit's point on screen.
    pub view_projection: Mat4,
    /// Where an actor stands ([`Stand::of`], for the simulation's). `None` for one that's gone, whose
    /// effects but a hit's don't play.
    pub stand_of: &'a dyn Fn(ActorId) -> Option<Stand>,
    /// A prop of the zone on stage, one that has just fallen out of the world too. `None` for one that's elsewhere, whose
    /// cues play nothing.
    pub prop_of: &'a dyn Fn(PropId) -> Option<HeardProp>,
}

/// Who or where a cue happens.
#[derive(Clone, Copy)]
enum Site {
    Actor {
        actor: ActorId,
        hit: Option<HitCue>,
    },
    Place(Vec3),
    /// Where something happened to a prop, and how hard, in kg·m/s.
    Prop {
        at: Vec3,
        momentum: f32,
        surface: Option<Name>,
    },
}

impl Site {
    fn hit(self) -> Option<HitCue> {
        match self {
            Self::Actor { hit, .. } => hit,
            Self::Place(_) | Self::Prop { .. } => None,
        }
    }

    fn actor(self) -> Option<ActorId> {
        match self {
            Self::Actor { actor, .. } => Some(actor),
            Self::Place(_) | Self::Prop { .. } => None,
        }
    }
}

/// What's been fired so far (rule R9). Nothing here reads a clock: whoever runs it times it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CueStats {
    /// Cues read.
    pub cues: u64,
    /// Cues with no row, which fire nothing.
    pub unmatched: u64,
    pub effects: u64,
    /// Effects the budget refused, or whose actor is gone.
    pub effects_dropped: u64,
    pub sounds: u64,
    /// Sounds past [`MAX_FRAME_SOUNDS`] in a frame.
    pub sounds_dropped: u64,
    /// Voice lines asked for (M3 A1).
    pub lines: u64,
    /// Lines past [`MAX_FRAME_LINES`] in a frame.
    pub lines_dropped: u64,
    pub shakes: u64,
    pub screens: u64,
    /// Full-screen flashes held back (M4 A3) by the limiter's rule, and tints at the frame's edge held or drawn under the
    /// flash threshold (M6 W27).
    pub flashes_held: u64,
    pub rumbles: u64,
    /// Cut-ins asked for (M5 L10), and those past [`MAX_FRAME_CUTINS`] in a frame.
    pub cutins: u64,
    pub cutins_dropped: u64,
    /// Clip events fired (M6 A6), those with no row, and contacts past [`MAX_FRAME_CONTACTS`] in a frame.
    pub clip_events: u64,
    pub clip_events_unmatched: u64,
    pub contacts_dropped: u64,
    /// Props' knocks and landings that weren't let through, among so many (M7 D3b).
    pub knocks_held: u64,
}

#[derive(Clone, Copy, Debug)]
struct RowEffect {
    effect: EffectId,
    at: EffectPlace,
    clock: EffectOwner,
}

/// A voice line a step asked for, by its key in the table, and who said it (M4 A2): what a caption shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaidLine<'a> {
    /// The line's key, as the table's row names it.
    pub key: &'a str,
    /// The actor whose cue it was, or none for a cue at a place.
    pub actor: Option<ActorId>,
}

/// A line a row speaks: its key hashed for the voice route, and where its text is in the dispatcher's keys.
#[derive(Clone, Copy, Debug)]
struct RowLine {
    key: LineKey,
    text: u16,
}

/// A table's row with its names resolved. Plain data, so firing touches no heap.
#[derive(Clone, Copy, Debug)]
struct Row {
    cue: Name,
    weight: Option<Weight>,
    on: Option<Side>,
    effects: [Option<RowEffect>; MAX_ROW_EFFECTS],
    sounds: [Option<AssetId>; MAX_ROW_SOUNDS],
    line: Option<RowLine>,
    /// The cut-in it asks for, by its name's place in the dispatcher's names (M5 L10).
    cutin: Option<u16>,
    shake: Option<(ShakeId, f32)>,
    screen: Option<(EffectPresetId, ScreenCenter)>,
    /// How long its screen effect changes the whole frame's light, if it's a full-screen flash (M4 A3).
    flash: Option<f32>,
    /// What that flash is to the limiter (M6 N15).
    rank: FlashRank,
    /// How long it tints the frame's edge, if it's no flash and does, and whether the tint is strong enough to be a
    /// flash on a pale frame (M6 W27).
    tint: Option<RowTint>,
    rumble: Option<Rumble>,
}

impl Row {
    fn resolve(
        row: &CueRow,
        effects: &VfxLibrary,
        presets: &ScreenLibrary,
        camera: &CameraTuning,
        line_keys: &mut Vec<Box<str>>,
        cutin_names: &mut Vec<Box<str>>,
    ) -> Result<Self, CueTableError> {
        let place = |names: &mut Vec<Box<str>>, name: &str| {
            names.iter().position(|known| **known == *name).unwrap_or_else(|| {
                names.push(name.into());
                names.len() - 1
            }) as u16
        };
        let line =
            row.line.as_deref().map(|line| RowLine { key: LineKey::of(line), text: place(line_keys, line) });
        let cutin = row.cutin.as_deref().map(|name| place(cutin_names, name));
        let mut resolved = Self {
            cue: Name::intern(&row.cue),
            weight: row.weight,
            on: row.on,
            effects: [None; MAX_ROW_EFFECTS],
            sounds: [None; MAX_ROW_SOUNDS],
            line,
            cutin,
            shake: None,
            screen: None,
            flash: None,
            rank: FlashRank::Ordinary,
            tint: None,
            rumble: row.rumble,
        };
        for (slot, EffectFire { effect, at, clock }) in resolved.effects.iter_mut().zip(&row.effects) {
            let found = effects
                .find(effect)
                .ok_or_else(|| CueTableError::UnknownEffect { row: row.label(), name: effect.clone() })?;
            // Firing keeps no handle, so nothing could stop one, and each would hold its place for good.
            if effects.effect(found).is_some_and(Effect::is_endless) {
                return Err(CueTableError::EndlessEffect { row: row.label(), name: effect.clone() });
            }
            *slot = Some(RowEffect { effect: found, at: *at, clock: *clock });
        }
        for (slot, sound) in resolved.sounds.iter_mut().zip(&row.sounds) {
            *slot = Some(*sound);
        }
        if let Some(shake) = &row.shake {
            let id = camera.shake_id(&shake.preset).ok_or_else(|| CueTableError::UnknownShake {
                row: row.label(),
                name: shake.preset.clone(),
            })?;
            resolved.shake = Some((id, shake.strength));
        }
        if let Some(screen) = &row.screen {
            let id = presets.find(&screen.preset).ok_or_else(|| CueTableError::UnknownPreset {
                row: row.label(),
                name: screen.preset.clone(),
            })?;
            if let Some(layer) = presets
                .preset(id)
                .and_then(|preset| preset.layers.iter().position(|layer| layer.end(None).is_infinite()))
            {
                return Err(CueTableError::SustainedPreset {
                    row: row.label(),
                    name: screen.preset.clone(),
                    layer,
                });
            }
            resolved.screen = Some((id, screen.center));
            resolved.flash = presets.preset(id).and_then(EffectPreset::flash_seconds);
            resolved.rank = screen.rank;
            resolved.tint = presets.preset(id).and_then(|preset| {
                let length = preset.tint_seconds()?;
                let flashes = preset.tint_amount().is_some_and(|amount| amount > UNDER_FLASH_TINT);
                Some(RowTint { length, flashes })
            });
        }
        Ok(resolved)
    }
}

/// A clip event's row with its names resolved (M6 A6). Plain data, so firing touches no heap.
#[derive(Clone, Copy, Debug)]
struct EventFire {
    event: Name,
    sounds: [Option<AssetId>; MAX_ROW_SOUNDS],
    effects: [Option<EffectId>; MAX_ROW_EFFECTS],
}

impl EventFire {
    fn resolve(row: &EventRow, effects: &VfxLibrary) -> Result<Self, CueTableError> {
        let label = || format!("event `{}`", row.event);
        let mut resolved = Self {
            event: Name::intern(&row.event),
            sounds: [None; MAX_ROW_SOUNDS],
            effects: [None; MAX_ROW_EFFECTS],
        };
        for (slot, sound) in resolved.sounds.iter_mut().zip(&row.sounds) {
            *slot = Some(*sound);
        }
        for (slot, name) in resolved.effects.iter_mut().zip(&row.effects) {
            let found = effects
                .find(name)
                .ok_or_else(|| CueTableError::UnknownEffect { row: label(), name: name.clone() })?;
            if effects.effect(found).is_some_and(Effect::is_endless) {
                return Err(CueTableError::EndlessEffect { row: label(), name: name.clone() });
            }
            *slot = Some(found);
        }
        Ok(resolved)
    }
}

/// Fires a table's rows for the cues a simulation publishes. See the [crate docs](crate).
#[derive(Clone, Debug)]
pub struct CueDispatcher {
    rows: Vec<Row>,
    /// What clip events fire (M6 A6).
    events: Vec<EventFire>,
    /// This frame's contacts (M6 A6). Reserved, and never grown past that.
    contacts: Vec<Contact>,
    /// This frame's sounds. Reserved, and never grown past that.
    sounds: Vec<CueRequest>,
    /// This frame's voice lines, the same.
    lines: Vec<LineRequest>,
    /// Who said each of them, and where its key is in `line_keys`.
    said: Vec<(Option<ActorId>, u16)>,
    /// The keys of the lines the rows speak, each once.
    line_keys: Vec<Box<str>>,
    /// This frame's cut-ins (M5 L10). Reserved, and never grown past that.
    cutins: Vec<CutInRequest>,
    /// The names of the cut-ins the rows ask for, each once.
    cutin_names: Vec<Box<str>>,
    mixer: RumbleMixer,
    /// The tick last read, so a step with nothing after it isn't read twice.
    read_tick: Option<u64>,
    /// Each actor's step, for [`Self::advance_effects`].
    owners: Vec<(OwnerId, f32)>,
    knocks: Knocks,
    /// The full-screen flashes let through of late (M4 A3).
    flashes: FlashRate,
    /// When the last tint at the frame's edge started, in real seconds (M6 W27): tints come once a second at most. One
    /// strong enough to be a flash on a pale frame (over [`UNDER_FLASH_TINT`]; it can change most of a corner field)
    /// also counts into [`Self::flashes`] as an ordinary flash, and one the flashes hold is drawn at
    /// [`UNDER_FLASH_TINT`] rather than dropped, so a blow taken still reads (after M6 Z3's review).
    last_tint: Option<f64>,
    /// Real seconds since it was made, from [`Self::end_frame`]'s.
    seconds: f64,
    stats: CueStats,
}

impl CueDispatcher {
    /// `table`, with every name it holds resolved, or an error naming the first one that isn't there.
    pub fn new(
        table: &CueTable,
        effects: &VfxLibrary,
        presets: &ScreenLibrary,
        camera: &CameraTuning,
    ) -> Result<Self, CueTableError> {
        let mut dispatcher = Self {
            rows: Vec::new(),
            events: Vec::new(),
            contacts: Vec::with_capacity(MAX_FRAME_CONTACTS),
            sounds: Vec::with_capacity(MAX_FRAME_SOUNDS),
            lines: Vec::with_capacity(MAX_FRAME_LINES),
            said: Vec::with_capacity(MAX_FRAME_LINES),
            line_keys: Vec::new(),
            cutins: Vec::with_capacity(MAX_FRAME_CUTINS),
            cutin_names: Vec::new(),
            mixer: RumbleMixer::new(),
            read_tick: None,
            owners: Vec::new(),
            knocks: Knocks::default(),
            flashes: FlashRate::default(),
            last_tint: None,
            seconds: 0.0,
            stats: CueStats::default(),
        };
        dispatcher.resolve(table, effects, presets, camera)?;
        Ok(dispatcher)
    }

    /// Reserves the simulation's complete actor pool before fixed stepping begins.
    pub fn reserve_actors(&mut self, capacity: usize) {
        self.owners.reserve(capacity.saturating_sub(self.owners.len()));
    }

    /// Begins another fight without discarding resolved rows or their allocated storage.
    /// Pending rumble is released at the next frame, where a pad is available. Lifetime
    /// statistics remain cumulative, so callers can count cues across restart boundaries. The flash rate
    /// starts over too: the restart clears the screen's effects, the last flash's with them.
    pub fn start_over(&mut self) {
        self.read_tick = None;
        self.knocks = Knocks::default();
        self.flashes = FlashRate::default();
        self.last_tint = None;
        self.owners.clear();
        self.clear_requests();
        self.mixer.release();
    }

    /// Takes a new table, or new libraries for this one: IDs hold for the libraries they came from, so
    /// a reload of either comes through here. On an error it keeps what it has, which holds only for
    /// the libraries it had.
    pub fn resolve(
        &mut self,
        table: &CueTable,
        effects: &VfxLibrary,
        presets: &ScreenLibrary,
        camera: &CameraTuning,
    ) -> Result<(), CueTableError> {
        let (mut line_keys, mut cutin_names) = (Vec::new(), Vec::new());
        let rows = table
            .rows()
            .iter()
            .map(|row| Row::resolve(row, effects, presets, camera, &mut line_keys, &mut cutin_names));
        let events =
            table.events().iter().map(|row| EventFire::resolve(row, effects)).collect::<Result<_, _>>()?;
        self.rows = rows.collect::<Result<_, _>>()?;
        // Index each cue's rows contiguously, with any side-specific rows last.
        self.rows.sort_unstable_by_key(|row| (row.cue, row.on.is_some()));
        self.events = events;
        // What was said, and the cut-ins asked for, point into the old names.
        self.lines.clear();
        self.said.clear();
        self.cutins.clear();
        self.line_keys = line_keys;
        self.cutin_names = cutin_names;
        Ok(())
    }

    /// The post variants the table's screen effects draw through: what a game prewarms at load
    /// ([`Renderer::prewarm_post`](sapphire_render::Renderer::prewarm_post)), so a hit's first effect
    /// shows on its frame rather than after a compile stall. Fewer than the whole library's, which
    /// holds presets nothing here pushes.
    #[must_use]
    pub fn post_variants(&self, presets: &ScreenLibrary) -> PostVariants {
        let pushed = self.rows.iter().filter_map(|row| row.screen).filter_map(|(id, _)| presets.preset(id));
        pushed.fold(PostVariants::NONE, |variants, preset| variants | preset.post_variants())
    }

    /// Fires one step's cues: call it after each `Simulation::step`, since the next step's start clears
    /// them, and before [`Self::advance_effects`], so what a hit starts shows on this tick's frame.
    /// Allocates nothing.
    ///
    /// `tick` is `Simulation::tick`: the same tick read again fires nothing, as when a replay has run out
    /// and its last step's cues are still there to read.
    pub fn read_step(&mut self, tick: u64, cues: impl IntoIterator<Item = CueEvent>, step: &mut CueStep<'_>) {
        profiling::scope!("CueDispatcher::read_step");
        if self.read_tick == Some(tick) {
            return;
        }
        self.read_tick = Some(tick);
        for event in cues {
            self.fire(&event, step);
        }
    }

    /// Fires a cue with no actor behind it, at `place`: what a timeline's cue track does (M3 Q1). Its row is
    /// looked up as a cue with no hit's would be, and its effects run on the world's clock. Allocates nothing.
    pub fn fire_at(&mut self, cue: Name, place: Vec3, step: &mut CueStep<'_>) {
        self.fire_on(cue, Site::Place(place), step);
    }

    /// Fires a cue on `actor` that the simulation didn't publish, as if it had with no hit: what
    /// [`CueMarks`](crate::CueMarks) finds (M4 A5). Allocates nothing.
    pub fn fire_on_actor(&mut self, cue: Name, actor: ActorId, step: &mut CueStep<'_>) {
        self.fire_on(cue, Site::Actor { actor, hit: None }, step);
    }

    pub(crate) fn fire(&mut self, event: &CueEvent, step: &mut CueStep<'_>) {
        let site = match event.from {
            // An outcome's row plays where its hit landed, as the hit's own does.
            CueFrom::Actor(actor) => Site::Actor { actor, hit: event.about.hit_behind() },
            CueFrom::Prop(prop) => {
                let Some(HeardProp { surface }) = (step.prop_of)(prop) else { return };
                let (at, momentum) = match event.about {
                    About::PropHit(PropHitCue { point, impulse, .. })
                    | About::PropLanded(PropLandedCue { point, impulse }) => (point, impulse),
                    // Nothing else is told of a prop, and this doesn't say where it is.
                    About::Nothing | About::Hit(_) | About::Outcome(_) => return,
                };
                if !self.knocks.lets(prop, event.tick, momentum) {
                    self.stats.knocks_held += 1;
                    return;
                }
                Site::Prop { at, momentum, surface }
            }
        };
        self.fire_on(event.cue, site, step);
    }

    /// Asks for the sounds of `cue`'s row on `emitter`, which the frame has to have: loops that go on for as long as the
    /// emitter is there and it's asked each step, by what it's made of. A frame of several steps asks once. Allocates
    /// nothing.
    pub(crate) fn fire_on_emitter(&mut self, cue: Name, emitter: EmitterId, surface: Option<Name>) {
        let sounds = self.rows.iter().find(|row| row.cue == cue).map(|row| row.sounds);
        for sound in sounds.into_iter().flatten().flatten() {
            let target = CueTarget::On(emitter);
            if !self.sounds.iter().any(|asked| asked.cue == sound && asked.target == target) {
                self.push_sound(CueRequest::new(sound, target).going(), surface);
            }
        }
    }

    fn fire_on(&mut self, cue: Name, site: Site, step: &mut CueStep<'_>) {
        self.stats.cues += 1;
        let hit = site.hit();
        let weight = hit.map(|hit| hit.weight);
        let first = self.rows.partition_point(|row| row.cue < cue);
        let candidates = &self.rows[first..];
        let rows = &candidates[..candidates.partition_point(|row| row.cue == cue)];
        let subject = std::cell::LazyCell::new(|| match site {
            Site::Actor { actor, hit } => (step.stand_of)(hit.map_or(actor, |hit| hit.target)),
            Site::Place(_) | Site::Prop { .. } => None,
        });
        let side = if rows.last().is_some_and(|row| row.on.is_some()) {
            subject.and_then(|stand| stand.side)
        } else {
            None
        };
        let Some(row) = find_row(rows, weight, side).copied() else {
            self.stats.unmatched += 1;
            return;
        };
        if row.effects[0].is_some() {
            let stand = *subject;
            let striker = match site {
                Site::Actor { actor, hit: Some(hit) } if actor != hit.target => (step.stand_of)(actor),
                _ => stand,
            };
            for effect in row.effects.iter().flatten() {
                self.fire_effect(effect, site, stand, striker, step);
            }
        }
        for sound in row.sounds.iter().flatten() {
            self.queue_sound(*sound, site);
        }
        if let Some(line) = row.line {
            self.queue_line(line, site.actor());
        }
        if let Some(name) = row.cutin {
            let actor = site.actor();
            if self.cutins.len() == MAX_FRAME_CUTINS {
                self.stats.cutins_dropped += 1;
            } else {
                self.cutins.push(CutInRequest { name, actor });
                self.stats.cutins += 1;
            }
        }
        if let Some((id, strength)) = row.shake {
            step.shakes.fire_shake(id, strength);
            self.stats.shakes += 1;
        }
        if let Some((id, center)) = row.screen
            && let Some(preset) = step.presets.preset(id)
        {
            // A full-screen flash near others shows nothing, at every setting, by `FlashRate`'s rule; the rest of
            // its row still fires. A tint at the frame's edge comes once a second at most, and one that can be a
            // flash counts into the flashes' limiter: held there, it's drawn under the flash threshold (M6 W27).
            let shown = match (row.flash, row.tint) {
                (Some(length), _) => Shown::admitted(self.flashes.admit(self.seconds, length, row.rank)),
                (None, Some(tint)) => {
                    if self.last_tint.is_some_and(|last| self.seconds - last < 1.0) {
                        Shown::Held
                    } else {
                        self.last_tint = Some(self.seconds);
                        let full = !tint.flashes
                            || self.flashes.admit(self.seconds, tint.length, FlashRank::Ordinary);
                        if full { Shown::Full } else { Shown::UnderFlash }
                    }
                }
                (None, None) => Shown::Full,
            };
            if shown != Shown::Full {
                self.stats.flashes_held += 1;
            }
            if shown != Shown::Held {
                let center = center_of(center, hit, step.view_projection);
                match (shown, center) {
                    (Shown::UnderFlash, center) => step.screen.push_under_flash(preset, center),
                    (_, Some(center)) => step.screen.push_at(preset, center),
                    (_, None) => step.screen.push(preset),
                };
                self.stats.screens += 1;
            }
        }
        if let Some(rumble) = row.rumble {
            self.mixer.start(rumble);
            self.stats.rumbles += 1;
        }
    }

    fn fire_effect(
        &mut self,
        effect: &RowEffect,
        site: Site,
        stand: Option<Stand>,
        striker: Option<Stand>,
        step: &mut CueStep<'_>,
    ) {
        let (placement, owner, strike, ground, tint) = match site {
            Site::Actor { actor, hit } => {
                let subject = hit.map_or(actor, |hit| hit.target);
                let facing = |stand: Stand| {
                    Placement::turned(stand.feet, sapphire_math::det::quat_from_rotation_y(stand.yaw))
                };
                let placement = match (effect.at, hit) {
                    (EffectPlace::Hit, Some(hit)) => {
                        let at = along_normal(&hit);
                        Some(stand.map_or(at, |stand| stand.clear_of_the_face(at)))
                    }
                    (EffectPlace::Crown, _) => {
                        stand.map(|stand| Placement::at(stand.crown + Vec3::Y * CROWN_CLEARANCE))
                    }
                    (EffectPlace::Facing, _) => stand.map(facing),
                    (EffectPlace::Striker, _) => striker.map(facing),
                    (EffectPlace::Ground, _) => {
                        stand.map(|stand| on_ground(stand.feet, stand.yaw, stand.ground))
                    }
                    _ => stand.map(|stand| Placement::at(stand.feet)),
                };
                // Where its beams reach (M6 N6): the blow's other end, where it lands, or from where it lands, the
                // middle of the one who struck it. A cue without a hit knows no other end.
                let target = hit.and_then(|hit| match effect.at {
                    EffectPlace::Hit => striker.map(|stand| stand.feet.lerp(stand.crown, 0.5)),
                    _ => Some(hit.point),
                });
                let placement = placement.map(|placement| match target {
                    Some(target) => placement.with_target(target),
                    None => placement,
                });
                let owner = match effect.clock {
                    EffectOwner::World => OwnerId::WORLD,
                    EffectOwner::Subject => owner_of(subject),
                    EffectOwner::Actor => owner_of(actor),
                };
                let on_its_clock = owner == owner_of(subject);
                let strike = stand
                    .and_then(|stand| stand.strike)
                    .filter(|_| effect.at == EffectPlace::Ground && on_its_clock);
                // Whose colour it is (M6 N15): the one the cue is about, a blow's striker, wherever it plays.
                let tint = striker.map_or(Vec3::ONE, |stand| stand.tint);
                // Its floor is where it stands: the striker's for one at the striker.
                let floor = if effect.at == EffectPlace::Striker { striker } else { stand };
                (placement, owner, strike, floor.and_then(|stand| stand.floor), tint)
            }
            Site::Place(place) | Site::Prop { at: place, .. } => {
                (Some(Placement::at(place)), OwnerId::WORLD, None, None, Vec3::ONE)
            }
        };
        let spawned = placement.and_then(|placement| step.vfx.spawn(effect.effect, owner, placement));
        // A ground effect on its subject's own clock learns when the subject next strikes, on that clock.
        if let (Some(handle), Some(strike)) = (spawned, strike) {
            step.vfx.set_strike(handle, strike);
        }
        // Its particles' ground (M6 N2) is the floor its subject stands on, wherever on the subject it plays.
        // A subject in the air has none to give, and the effect keeps its own: the height it was placed at.
        if let (Some(handle), Some(ground)) = (spawned, ground) {
            step.vfx.set_ground(handle, ground);
        }
        // A mark's colour is its warning's (M4 A5), whoever it stands over.
        let marks = step.vfx.library().effect(effect.effect).is_some_and(|effect| effect.mark);
        if let Some(handle) = spawned.filter(|_| !marks) {
            step.vfx.set_tint(handle, tint);
        }
        match spawned {
            Some(_) => self.stats.effects += 1,
            None => self.stats.effects_dropped += 1,
        }
    }

    fn queue_sound(&mut self, cue: AssetId, site: Site) {
        // No parameters but a prop's: a move's cue (a `step` a move publishes) doesn't know the ground under the foot, so
        // a cue switching on `sapphire_audio::SURFACE` plays its default. A clip event's does ([`Self::fire_contact`]).
        match site {
            Site::Actor { hit: Some(hit), .. } => {
                self.push_sound(CueRequest::new(cue, CueTarget::At(hit.point)), None);
            }
            Site::Actor { actor, hit: None } => {
                self.push_sound(CueRequest::new(cue, CueTarget::On(emitter_of(actor))), None);
            }
            Site::Place(place) => self.push_sound(CueRequest::new(cue, CueTarget::At(place)), None),
            Site::Prop { at, momentum, surface } => {
                let request = CueRequest::new(cue, CueTarget::At(at));
                self.push_sound(request.with(MOMENTUM, ParameterValue::Number(momentum)), surface);
            }
        }
    }

    /// Asks for a sound of a thing made of `surface`, if that's known: with none, a cue that switches on it plays its
    /// default.
    fn push_sound(&mut self, request: CueRequest, surface: Option<Name>) {
        if self.sounds.len() == MAX_FRAME_SOUNDS {
            self.stats.sounds_dropped += 1;
            return;
        }
        self.sounds.push(match surface {
            Some(surface) => request.with(SURFACE, ParameterValue::Case(surface)),
            None => request,
        });
        self.stats.sounds += 1;
    }

    /// A line is spoken flat, as the player's ear hears a voice: it names no emitter, so a fighter gone
    /// before the frame's audio still has it said.
    fn queue_line(&mut self, line: RowLine, actor: Option<ActorId>) {
        if self.lines.len() == MAX_FRAME_LINES {
            self.stats.lines_dropped += 1;
            return;
        }
        self.lines.push(LineRequest { line: line.key, target: CueTarget::Flat });
        self.said.push((actor, line.text));
        self.stats.lines += 1;
    }

    /// Fires a clip event's row (M6 A6) at its contact: its sounds there, following its actor, with the kind of
    /// ground under it as their `surface` (none plays the switch's default), and its effects on the ground there,
    /// on the actor's clock. Keeps the contact for the frame ([`Self::contacts`]). An event with no row fires
    /// nothing and is counted. Allocates nothing.
    ///
    /// What sends events is presentation's ([`crate::contacts_of`]), once a frame after the poses, so each fires once
    /// whatever the frame's steps were: nothing here reads the simulation's cues or reaches its checksum.
    pub fn fire_contact(&mut self, contact: Contact, vfx: &mut VfxWorld) {
        self.stats.clip_events += 1;
        if self.contacts.len() == MAX_FRAME_CONTACTS {
            self.stats.contacts_dropped += 1;
        } else {
            self.contacts.push(contact);
        }
        let Some(fire) = self.events.iter().find(|fire| fire.event == contact.event).copied() else {
            self.stats.clip_events_unmatched += 1;
            return;
        };
        let target = match contact.actor {
            Some(actor) => CueTarget::On(emitter_of(actor)),
            None => CueTarget::At(contact.at),
        };
        for cue in fire.sounds.iter().flatten() {
            self.push_sound(CueRequest::new(*cue, target), contact.ground.map(|ground| ground.name));
        }
        let owner = contact.actor.map_or(OwnerId::WORLD, owner_of);
        for effect in fire.effects.iter().flatten() {
            let placement = on_ground(contact.at, contact.yaw, contact.normal);
            let spawned = vfx.spawn(*effect, owner, placement);
            if let Some(handle) = spawned {
                vfx.set_ground(handle, contact.at.y);
                self.stats.effects += 1;
            } else {
                self.stats.effects_dropped += 1;
            }
        }
    }

    /// This frame's clip events where they happened (M6 A6), in the order they fired: what V7's prints read.
    #[must_use]
    pub fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    /// Moves `vfx` by the step `sim` just took: the world's effects by the world clock, and each
    /// actor's by its own, so its hitstop holds them. Allocates nothing once it has seen every actor.
    pub fn advance_effects(&mut self, sim: &Simulation, vfx: &mut VfxWorld) {
        let world = sim.world();
        self.owners.clear();
        for (id, entity) in world.resource::<ActorTable>().iter() {
            if let Some(clock) = world.get::<EntityClock>(entity) {
                self.owners.push((owner_of(id), clock.0.last_delta().as_secs_f32()));
            }
        }
        let world_step = world.resource::<WorldClock>().0.last_delta().as_secs_f32();
        vfx.advance(&OwnerSteps { world: world_step, owners: &self.owners });
    }

    /// The sounds this frame's steps asked for: [`AudioFrame::cues`](sapphire_audio::AudioFrame::cues).
    #[must_use]
    pub fn sounds(&self) -> &[CueRequest] {
        &self.sounds
    }

    /// The cut-ins this frame's steps asked for (M5 L10), in order: each names one of [`Self::cutin_names`].
    #[must_use]
    pub fn cutins(&self) -> &[CutInRequest] {
        &self.cutins
    }

    /// The names of the cut-ins the table's rows ask for, each once: what a game looks up in its library.
    #[must_use]
    pub fn cutin_names(&self) -> &[Box<str>] {
        &self.cutin_names
    }

    /// Queues `cue`, an audio cue, played flat this frame, as a cut-in's sound is (M5 L10), within the frame's
    /// sounds: dropped and counted past them.
    pub fn queue_flat_sound(&mut self, cue: AssetId) {
        if self.sounds.len() == MAX_FRAME_SOUNDS {
            self.stats.sounds_dropped += 1;
            return;
        }
        self.sounds.push(CueRequest::new(cue, CueTarget::Flat));
        self.stats.sounds += 1;
    }

    /// The voice lines this frame's steps asked for: [`AudioFrame::lines`](sapphire_audio::AudioFrame::lines).
    #[must_use]
    pub fn lines(&self) -> &[LineRequest] {
        &self.lines
    }

    /// The same lines, in the same order, by their keys and who said them: what a caption shows (M4 A2),
    /// whether or not anything is heard. Allocates nothing.
    pub fn said(&self) -> impl ExactSizeIterator<Item = SaidLine<'_>> + '_ {
        self.said.iter().map(|&(actor, text)| SaidLine { key: &self.line_keys[usize::from(text)], actor })
    }

    /// Once a frame, after the frame's `AudioSystem::update` took [`Self::sounds`] and [`Self::lines`], `dt`
    /// real seconds after the last: forgets them, so a capture or a bench with no audio just never hears them,
    /// and tells `rumble` what changed. `()` is no rumble.
    pub fn end_frame(&mut self, dt: f32, rumble: &mut dyn RumbleSink) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.seconds += f64::from(dt);
        self.clear_requests();
        self.mixer.update(dt, rumble);
    }

    fn clear_requests(&mut self) {
        self.forget_sounds();
        self.cutins.clear();
        self.contacts.clear();
    }

    /// Stops any rumble at once: the app lost focus or the foreground.
    pub fn stop_rumble(&mut self, rumble: &mut dyn RumbleSink) {
        self.mixer.stop(rumble);
    }

    /// Stops any rumble by the next [`Self::end_frame`], which has a pad to tell: a fight started over
    /// in a step, which doesn't.
    pub fn release_rumble(&mut self) {
        self.mixer.release();
    }

    /// Makes room for this many actors' effects to advance, so that the next ones' first steps allocate nothing.
    pub fn stand_by(&mut self, actors: usize) {
        self.owners.reserve(actors);
    }

    /// Forgets the sounds and lines this frame's steps asked for, before any of them started: a fight
    /// started over after they fired.
    pub fn forget_sounds(&mut self) {
        self.sounds.clear();
        self.lines.clear();
        self.said.clear();
    }

    /// The player's rumble setting, 0 (none, for accessibility) to 1 (as authored). What's playing takes it
    /// at the next [`Self::end_frame`], and 0 stops a pad that's running.
    pub fn set_rumble_setting(&mut self, setting: f32) {
        self.mixer.set_setting(setting);
    }

    /// Every effect its rows and its clip events' rows can play, by their IDs in the library it resolved them
    /// against, each as often as a row names it (M6 N11): what a show declares its pipelines from, so a family the
    /// library has and no row plays is never built. An effect's sub-emitters are its own emitters, so they're in it.
    pub fn effects(&self) -> impl Iterator<Item = EffectId> + '_ {
        let rows = self.rows.iter().flat_map(|row| row.effects.iter().flatten().map(|effect| effect.effect));
        rows.chain(self.events.iter().flat_map(|event| event.effects.iter().flatten().copied()))
    }

    #[must_use]
    pub fn stats(&self) -> CueStats {
        self.stats
    }

    /// Notes a cut-in's panel, sweeping across the frame for `length` seconds from now, as a full-screen flash
    /// it let through (M6 N15). Never held. A flash of its own near it is held as near any, and the ultimate's
    /// own (`FlashRank::Ultimate`) within its second, so the chop doesn't count again in the second its
    /// cut-in already counted in.
    pub fn note_cutin(&mut self, length: f32) {
        if !length.is_finite() || length <= 0. {
            return;
        }
        self.flashes.note(self.seconds, length, FlashRank::Ordinary);
        self.flashes.cutin = Some(self.seconds);
    }

    /// Asks the limiter for a full-screen flash from outside the table, `length` seconds long from now, ruled as an
    /// ordinary flash of the table's is ([`FlashRank::Ordinary`]), and taken as let through if it may show: a
    /// lightning strike's, its stroke and return stroke together (M6 Z3).
    pub fn admit_flash(&mut self, length: f32) -> bool {
        length.is_finite() && length > 0. && self.flashes.admit(self.seconds, length, FlashRank::Ordinary)
    }
}

/// The last two full-screen flashes let through, oldest first, each by when it started and ended in real
/// seconds and how long it changed the frame's light (M4 A3), and when the last cut-in started (M6 N15). A flash is
/// two transitions, its start and its end, and WCAG 2.3.1 allows six in any second. One is near another when it
/// starts within a second of the other's start, or ends within a second of its end. The rule, as one (M6 N15,
/// line 47's reviews):
/// - **Two at most:** an ordinary flash near two others is held, whatever its length or whether it blends, so a
///   ladder of ever-longer
///   beats (a skill's flash, a heavy hit's, a guard break's, a finish, a perfect dodge) shows two in its second,
///   four transitions, leaving the rest of the six to the fight itself, its camera, its fighters and their effects.
///   Measured on the stress fight, a camera passing a pillar takes four on its own.
/// - **Near one:** an ordinary flash near one other shows only if it's longer, so a fight's bigger moment is never
///   lost to a smaller one before it; near none, it shows.
/// - **Blended:** one starting while the last still shows blends into it, one longer change on screen (a finish's
///   on a perfect dodge's), so it shows if it's the second.
/// - **A finish or an ultimate** ([`FlashRank`]) shows near one other whatever its length, holding what would
///   come third, but never as a third itself, and one a second at most: one near a finish's or an ultimate's
///   flash already shown is held, so a group kill spread over frames, a finish an enemy, shows the first
///   (line 47's re-review). An ultimate's within the second of its cut-in ([`CueDispatcher::note_cutin`]), whose
///   panel already changed the frame, is held.
///
/// Speed lines are flashes (M6 W27), a heavy hit's and a guard break's as well: a fight with a blow landing on
/// every foe at once draws one set of them a second. The three lines (a skill's, a heavy hit's, a guard break's) are
/// one length, so none rises over another, and a finish after them is never a third.
#[derive(Clone, Copy, Debug, Default)]
struct FlashRate {
    last: [Option<Flash>; 2],
    /// When the last cut-in's panel started, in real seconds.
    cutin: Option<f64>,
}

/// A row's tint at the frame's edge (M6 W27).
#[derive(Clone, Copy, Debug)]
struct RowTint {
    /// Seconds it tints.
    length: f32,
    /// Strong enough to be a flash on a pale frame (over [`UNDER_FLASH_TINT`]).
    flashes: bool,
}

/// How a row's screen effect shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Full,
    /// A tint the flashes' limiter held, drawn under the flash threshold.
    UnderFlash,
    Held,
}

impl Shown {
    fn admitted(admitted: bool) -> Self {
        if admitted { Self::Full } else { Self::Held }
    }
}

/// A flash [`FlashRate`] let through.
#[derive(Clone, Copy, Debug)]
struct Flash {
    start: f64,
    end: f64,
    length: f32,
    /// A cut-in's panel is [`FlashRank::Ordinary`]'s: its ultimate's own flash is held by its own rule.
    rank: FlashRank,
}

impl Flash {
    fn is_near(&self, start: f64, end: f64) -> bool {
        start - self.start < 1.0 || end - self.end < 1.0
    }
}

impl FlashRate {
    /// Whether a flash `length` seconds long, of `rank`, may start at `now`, which it then does.
    fn admit(&mut self, now: f64, length: f32, rank: FlashRank) -> bool {
        let end = now + f64::from(length);
        let near = |flash: &Option<Flash>| flash.is_some_and(|flash| flash.is_near(now, end));
        match rank {
            FlashRank::Ultimate if self.cutin.is_some_and(|cutin| now - cutin < 1.0) => return false,
            FlashRank::Finish | FlashRank::Ultimate => {
                let ranked = |flash: &Option<Flash>| {
                    near(flash) && flash.is_some_and(|f| f.rank != FlashRank::Ordinary)
                };
                let admitted = !self.last.iter().all(near) && !self.last.iter().any(ranked);
                if admitted {
                    self.note(now, length, rank);
                }
                return admitted;
            }
            FlashRank::Ordinary => {}
        }
        let longer = |flash: &Option<Flash>| !near(flash) || flash.is_some_and(|flash| length > flash.length);
        // One starting while the last still shows blends into it, one longer change on screen.
        let over = self.last[1].is_some_and(|last| now < last.end);
        let admitted = !self.last.iter().all(near) && (over || self.last.iter().all(longer));
        if admitted {
            self.note(now, length, rank);
        }
        admitted
    }

    /// Takes a flash `length` seconds long of `rank`, starting at `now`, as let through.
    fn note(&mut self, now: f64, length: f32, rank: FlashRank) {
        let end = now + f64::from(length);
        self.last = [self.last[1], Some(Flash { start: now, end, length, rank })];
    }
}

/// The most exact row of `cue`'s for a hit of `weight` about a fighter on `side`: one with both, then one with the side
/// (M6 W27), then one with the weight, then one with neither. A row never fires for a weight or a side it doesn't say.
/// Two rows never tie: `CueTable::new` refuses a second row of one cue, weight and side, and the dispatcher reads
/// only tables it made. Rows are few, and a frame's cues fewer.
fn find_row(rows: &[Row], weight: Option<Weight>, side: Option<Side>) -> Option<&Row> {
    let takes =
        |row: &&Row| (row.weight.is_none() || row.weight == weight) && (row.on.is_none() || row.on == side);
    rows.iter().filter(takes).max_by_key(|row| (row.on.is_some(), row.weight.is_some()))
}

/// A hit's effect, at its point and with +Y out of the surface. A normal with no direction leaves it upright.
fn along_normal(hit: &HitCue) -> Placement {
    let normal = hit.normal.normalize_or_zero();
    let rotation =
        if normal == Vec3::ZERO { Quat::IDENTITY } else { Quat::from_rotation_arc(Vec3::Y, normal) };
    Placement::turned(hit.point, rotation)
}

/// Where a screen effect centers, in texture coordinates, or `None` for the preset's own.
fn center_of(center: ScreenCenter, hit: Option<HitCue>, view_projection: Mat4) -> Option<Vec2> {
    match center {
        ScreenCenter::Preset => None,
        ScreenCenter::Hit => screen_point(view_projection, hit?.point),
    }
}

/// `point` on screen, in texture coordinates, held to the frame. `None` behind the camera.
fn screen_point(view_projection: Mat4, point: Vec3) -> Option<Vec2> {
    let clip = view_projection * point.extend(1.0);
    if !clip.is_finite() || clip.w <= 0.0 {
        return None;
    }
    let (x, y) = (clip.x / clip.w, clip.y / clip.w);
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some(Vec2::new(x * 0.5 + 0.5, 0.5 - y * 0.5).clamp(Vec2::ZERO, Vec2::ONE))
}

#[cfg(test)]
mod tests {
    use sapphire_gameplay::About;
    use sapphire_gameplay::HitOutcome;
    use sapphire_look::VfxFrame;
    use sapphire_math::Vec4;
    use sapphire_time::{ScaledClock, SimDuration, SimTime};
    use sapphire_vfx::{EmitterDesc, Spawn, VfxBudget};
    use sapphire_world::screen_effects::EffectKind;

    use super::*;
    use crate::{ScreenFire, ShakeFire};

    const ATTACKER: ActorId = ActorId::from_raw(1).expect("not zero");
    const TARGET: ActorId = ActorId::from_raw(2).expect("not zero");
    const SOUND: AssetId = AssetId::from_text("11111111-2222-4333-8444-555555555555");
    const TICK: f32 = 1.0 / 60.0;

    /// Writes down what it's told.
    #[derive(Default)]
    struct Shakes(Vec<(ShakeId, f32)>);

    impl ShakeSink for Shakes {
        fn fire_shake(&mut self, id: ShakeId, strength: f32) {
            self.0.push((id, strength));
        }
    }

    /// Everything a step fires into.
    struct Sinks {
        vfx: VfxWorld,
        screen: EffectStack,
        presets: ScreenLibrary,
        shakes: Shakes,
        _world: ScaledClock,
    }

    impl Sinks {
        fn new() -> Self {
            let mut world = ScaledClock::new();
            Self {
                vfx: VfxWorld::new(VfxLibrary::default_effects(), VfxBudget::DESKTOP_LOW, 7),
                screen: EffectStack::new(world.new_local_clock()),
                presets: ScreenLibrary::default_effects(),
                shakes: Shakes::default(),
                _world: world,
            }
        }

        fn read(&mut self, dispatcher: &mut CueDispatcher, tick: u64, cues: &[CueEvent]) {
            // The attacker stands two metres tall, the target one.
            let stand_of = |actor: ActorId| match actor {
                // Facing +X.
                ATTACKER => {
                    Some(Stand::standing(Vec3::new(0.0, 0.0, -1.0), 2.0, std::f32::consts::FRAC_PI_2))
                }
                TARGET => Some(Stand::standing(Vec3::new(0.0, 0.0, 1.0), 1.0, 0.0)),
                _ => None,
            };
            let mut step = CueStep {
                vfx: &mut self.vfx,
                screen: &mut self.screen,
                presets: &self.presets,
                shakes: &mut self.shakes,
                view_projection: Mat4::IDENTITY,
                stand_of: &stand_of,
                prop_of: &|_| None,
            };
            dispatcher.read_step(tick, cues.iter().copied(), &mut step);
        }

        /// Sprites after a tick on the world's clock, and on `owner`'s.
        fn sprites_after(&mut self, owners: &[(OwnerId, f32)]) -> usize {
            self.vfx.advance(&OwnerSteps { world: TICK, owners });
            let mut frame = VfxFrame::default();
            self.vfx.write_frame(&mut frame, 1.0);
            frame.sprites.len()
        }
    }

    fn row(cue: &str) -> CueRow {
        CueRow {
            cue: cue.to_owned(),
            weight: None,
            on: None,
            effects: Vec::new(),
            sounds: Vec::new(),
            shake: None,
            screen: None,
            rumble: None,
            line: None,
            cutin: None,
        }
    }

    fn dispatcher(rows: Vec<CueRow>) -> CueDispatcher {
        let table = CueTable::new(rows).expect("valid");
        let (effects, presets) = (VfxLibrary::default_effects(), ScreenLibrary::default_effects());
        CueDispatcher::new(&table, &effects, &presets, &CameraTuning::default_tuning()).expect("resolves")
    }

    fn event(cue: &str, hit: Option<HitCue>) -> CueEvent {
        CueEvent {
            from: CueFrom::Actor(ATTACKER),
            cue: Name::new(cue),
            tick: 0,
            local_time: SimTime::ZERO,
            move_time: SimDuration::ZERO,
            about: hit.map_or(About::Nothing, About::Hit),
        }
    }

    fn hit(weight: Weight) -> HitCue {
        HitCue {
            target: TARGET,
            hurtbox: 0,
            point: Vec3::new(0.25, 0.5, 0.0),
            normal: Vec3::X,
            weight,
            damage: 1,
            poise: 1,
            hitstop: 3,
            outcome: HitOutcome::Flinched,
        }
    }

    fn with_sound(cue: &str) -> CueRow {
        CueRow { sounds: vec![SOUND], ..row(cue) }
    }

    fn with_effect(cue: &str, at: EffectPlace, clock: EffectOwner) -> CueRow {
        CueRow { effects: vec![EffectFire { effect: "dust_puff".to_owned(), at, clock }], ..row(cue) }
    }

    /// A timeline's cue has no one behind it: its effect stands at the place, on the world's clock whatever
    /// the row says, its sound is at the place, and an unknown name fires nothing, as any other does.
    #[test]
    fn a_placed_cue_needs_no_actor() {
        let place = Vec3::new(4.0, 2.0, -1.0);
        let row =
            CueRow { sounds: vec![SOUND], ..with_effect("bell", EffectPlace::Feet, EffectOwner::Actor) };
        let mut dispatcher = dispatcher(vec![row]);
        let mut sinks = Sinks::new();
        let stand_of = |_| panic!("a placed cue asks for no actor");
        let mut step = CueStep {
            vfx: &mut sinks.vfx,
            screen: &mut sinks.screen,
            presets: &sinks.presets,
            shakes: &mut sinks.shakes,
            view_projection: Mat4::IDENTITY,
            stand_of: &stand_of,
            prop_of: &|_| None,
        };
        dispatcher.fire_at(Name::new("bell"), place, &mut step);
        dispatcher.fire_at(Name::new("nothing"), place, &mut step);
        assert_eq!(dispatcher.sounds(), &[CueRequest::new(SOUND, CueTarget::At(place))]);
        assert_eq!(
            (dispatcher.stats().cues, dispatcher.stats().unmatched, dispatcher.stats().effects),
            (2, 1, 1)
        );
        // An owner in hitstop holds nothing of it.
        assert!(sinks.sprites_after(&[(owner_of(ATTACKER), 0.0)]) > 0);
    }

    #[test]
    fn a_row_with_the_weight_wins_over_one_without() {
        let shaking = |weight, strength| CueRow {
            weight,
            shake: Some(ShakeFire { preset: "hit_light".to_owned(), strength }),
            ..row("hit")
        };
        let strength_of = |shakes: &Shakes| shakes.0.last().map(|shake| shake.1);
        let mut dispatcher = dispatcher(vec![shaking(None, 1.0), shaking(Some(Weight::Heavy), 2.0)]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("hit", Some(hit(Weight::Heavy)))]);
        assert_eq!(strength_of(&sinks.shakes), Some(2.0), "the weight's row");
        sinks.read(&mut dispatcher, 2, &[event("hit", Some(hit(Weight::Light)))]);
        assert_eq!(strength_of(&sinks.shakes), Some(1.0), "the row with none");
        sinks.read(&mut dispatcher, 3, &[event("hit", None)]);
        assert_eq!(strength_of(&sinks.shakes), Some(1.0), "a cue with no hit has no weight");
    }

    /// The most exact row fires (M6 W27): the side's and the weight's, then the side's, then the weight's, then the
    /// name's. A cue whose rows name no side never has its subject looked up, and fires as it did before sides.
    #[test]
    fn a_row_for_a_side_takes_the_hits_on_it() {
        use Side::{Ours, Theirs};
        let shaking = |weight, on, strength| CueRow {
            weight,
            on,
            shake: Some(ShakeFire { preset: "hit_light".to_owned(), strength }),
            ..row("hit")
        };
        let heavy = Some(Weight::Heavy);
        let mut rows = vec![shaking(None, None, 1.0), shaking(heavy, None, 2.0)];
        // Which row fires for a hit of `weight` on a fighter on `side`.
        let fired = |rows: &[CueRow], weight, side: Option<Side>, hits: bool| {
            let mut dispatcher = dispatcher(rows.to_vec());
            let mut sinks = Sinks::new();
            let asked = std::cell::Cell::new(0);
            let stand_of = |actor| {
                asked.set(asked.get() + 1);
                // The striker's side is the other one's, which chooses nothing.
                let side = if actor == TARGET || !hits { side } else { side.map(|_| Theirs) };
                Some(Stand::standing(Vec3::ZERO, 1.0, 0.0).on_side(side))
            };
            let mut step = CueStep {
                vfx: &mut sinks.vfx,
                screen: &mut sinks.screen,
                presets: &sinks.presets,
                shakes: &mut sinks.shakes,
                view_projection: Mat4::IDENTITY,
                stand_of: &stand_of,
                prop_of: &|_| None,
            };
            let cue = event("hit", hits.then(|| hit(weight)));
            dispatcher.read_step(1, [cue], &mut step);
            (sinks.shakes.0.last().map(|shake| shake.1), asked.get())
        };
        for side in [None, Some(Ours), Some(Theirs)] {
            assert_eq!(fired(&rows, Weight::Heavy, side, true), (Some(2.0), 0), "{side:?}: as before sides");
            assert_eq!(fired(&rows, Weight::Light, side, true), (Some(1.0), 0), "{side:?}");
        }
        rows.extend([shaking(None, Some(Ours), 3.0), shaking(heavy, Some(Ours), 4.0)]);
        let row = |weight, side| fired(&rows, weight, side, true).0;
        assert_eq!(row(Weight::Heavy, Some(Ours)), Some(4.0), "both");
        assert_eq!(row(Weight::Light, Some(Ours)), Some(3.0), "the side's");
        assert_eq!(row(Weight::Heavy, Some(Theirs)), Some(2.0), "the weight's");
        assert_eq!(row(Weight::Light, Some(Theirs)), Some(1.0), "the name's");
        assert_eq!(row(Weight::Heavy, None), Some(2.0), "a fight with no sides");
        assert_eq!(fired(&rows, Weight::Heavy, Some(Ours), false).0, Some(3.0), "a cue of its own actor's");
        let only = [shaking(heavy, Some(Theirs), 3.5)];
        assert_eq!(fired(&only, Weight::Heavy, Some(Ours), true).0, None, "a row takes no side but its own");
    }

    /// The shipped table's rows for a blow the player's side takes (M6 W27): at each weight the shake, the sounds, the
    /// rumble and the effects of the one it lands, with a tint at the frame's edge alone for its screen; and a member
    /// down has none of the last blow's ink or burst.
    #[test]
    fn a_blow_taken_sounds_as_one_landed_and_shows_at_the_edge() {
        let (table, presets) = (crate::default_table(), ScreenLibrary::default_effects());
        let find = |cue: &str, weight, on| {
            let mut rows = table.rows().iter();
            rows.find(|row| row.cue == cue && row.weight == weight && row.on == on).expect("a row")
        };
        let kinds = |row: &CueRow| -> Vec<EffectKind> {
            let name = &row.screen.as_ref().expect("a screen effect").preset;
            let preset = presets.preset(presets.find(name).expect(name)).expect("there");
            preset.layers.iter().map(|layer| layer.effect.kind()).collect()
        };
        let mut blows = vec![("hit_heavy", None), ("hit_spin", None), ("poise_broken", None)];
        blows.extend(
            [Weight::Light, Weight::Medium, Weight::Heavy].map(|weight| ("hit_landed", Some(weight))),
        );
        for (cue, weight) in blows {
            let (landed, taken) = (find(cue, weight, None), find(cue, weight, Some(Side::Ours)));
            let same = CueRow { on: None, screen: landed.screen.clone(), ..taken.clone() };
            assert_eq!(&same, landed, "{cue} {weight:?}");
            assert_eq!(kinds(taken), [EffectKind::Vignette], "{cue} {weight:?}");
        }
        assert!(kinds(find("defeated", None, None)).contains(&EffectKind::Duotone), "the player's finish");
        let down = find("defeated", None, Some(Side::Ours));
        assert_eq!(kinds(down), [EffectKind::Desaturation]);
        assert!(down.effects.iter().all(|fire| fire.effect != "finish_burst"));
    }

    /// M6 W27: every kind of blow whose screen is lines is under the flashes' rate, so a heavy blow on each of fifteen
    /// foes over a second and a half draws one set of them a second; and a run of them each landing in the last one's
    /// tail isn't let through whole. A guard broken by a heavy hit is longer, so it still shows its own.
    #[test]
    fn the_busiest_second_draws_one_set_of_lines() {
        let mut dispatcher = CueDispatcher::new(
            &crate::default_table(),
            &VfxLibrary::default_effects(),
            &ScreenLibrary::default_effects(),
            &CameraTuning::default_tuning(),
        )
        .expect("resolves");
        let mut sinks = Sinks::new();
        let mut tick = 0;
        let mut beat = |dispatcher: &mut CueDispatcher, cues: &[&str], frames: u32| {
            tick += 1;
            let cues: Vec<CueEvent> = cues.iter().map(|cue| event(cue, Some(hit(Weight::Heavy)))).collect();
            sinks.read(dispatcher, tick, &cues);
            for _ in 0..frames {
                dispatcher.end_frame(TICK, &mut ());
            }
        };
        // Ten frames apart: each starts while the one before would still show, 0.18 s long.
        for _ in 0..6 {
            beat(&mut dispatcher, &["hit_landed"], 10);
        }
        let stats = dispatcher.stats();
        assert_eq!((stats.screens, stats.flashes_held), (2, 4), "the first, and one that blends into it");
        for _ in 0..60 {
            dispatcher.end_frame(TICK, &mut ());
        }
        beat(&mut dispatcher, &["hit_landed"], 20);
        beat(&mut dispatcher, &["hit_landed", "poise_broken"], 20);
        beat(&mut dispatcher, &["hit_landed", "poise_broken"], 20);
        let stats = dispatcher.stats();
        assert_eq!((stats.screens, stats.flashes_held), (3, 8), "the hit alone: lines never rise over lines");
    }

    /// The flash ladder (M6 W27's review): a skill, a heavy blow, a guard giving way, a foe down and a perfect dodge,
    /// one every 12 frames, on the shipped table. At most two full-screen flashes show in that second, by line 47's
    /// rule in [`FlashRate`], and the finish is one of them: the three lines are one length, so none rises over
    /// another and the finish never comes third.
    #[test]
    fn a_mixed_ladder_shows_at_most_two_flashes_a_second_and_the_finish() {
        let mut dispatcher = CueDispatcher::new(
            &crate::default_table(),
            &VfxLibrary::default_effects(),
            &ScreenLibrary::default_effects(),
            &CameraTuning::default_tuning(),
        )
        .expect("resolves");
        let mut sinks = Sinks::new();
        let ladder = [
            ("skill_flash", None),
            ("hit_landed", Some(Weight::Heavy)),
            ("poise_broken", Some(Weight::Heavy)),
            ("defeated", Some(Weight::Heavy)),
            ("perfect_dodge", None),
        ];
        let mut shown = Vec::new();
        for (tick, (cue, weight)) in ladder.into_iter().enumerate() {
            let before = dispatcher.stats().screens;
            sinks.read(&mut dispatcher, 1 + tick as u64, &[event(cue, weight.map(hit))]);
            shown.push((cue, dispatcher.stats().screens > before));
            for _ in 0..12 {
                dispatcher.end_frame(TICK, &mut ());
            }
        }
        let flashes = shown.iter().filter(|(_, shown)| *shown).count();
        assert!(flashes <= 2, "{shown:?}");
        assert!(shown.contains(&("defeated", true)), "the finish: {shown:?}");
    }

    /// Flashes and tints at the frame's edge together never make a third flash in a second (M6 W27, after M6 Z3's
    /// review): a heavy hit's lines and a finish, then a light blow taken and a heavy one, all within a second. A tint
    /// shown at full can be a flash on a pale frame, so it counts into the flashes' limiter; one the limiter holds is
    /// drawn under the flash threshold instead, so the blow still reads, and tints come once a second at most. The
    /// dispatcher holds alike at every setting (reduced flashes only halve what post draws, `PostEffects::scaled`), so
    /// this covers Normal and Reduced.
    #[test]
    fn flashes_and_tints_together_never_make_a_third_flash_in_a_second() {
        let pushing = |cue: &str, rank: FlashRank| CueRow {
            screen: Some(ScreenFire { preset: cue.to_owned(), center: ScreenCenter::Preset, rank }),
            ..row(cue)
        };
        let rows = vec![
            pushing("heavy_hit", FlashRank::Ordinary),
            pushing("finish", FlashRank::Finish),
            pushing("hurt_light", FlashRank::Ordinary),
            pushing("hurt_heavy", FlashRank::Ordinary),
        ];
        let mut dispatcher = dispatcher(rows);
        let mut sinks = Sinks::new();
        // Beats 12 frames apart, then the heavy blow taken 32 frames after the light one: 0.93 s in all.
        let beats = [("heavy_hit", 12), ("finish", 12), ("hurt_light", 32), ("hurt_heavy", 12)];
        let mut full = Vec::new();
        for (tick, (cue, frames)) in beats.into_iter().enumerate() {
            let before = dispatcher.stats();
            sinks.read(&mut dispatcher, 1 + tick as u64, &[event(cue, None)]);
            let after = dispatcher.stats();
            // Drawn, and not held as a flash: shown at full.
            if after.screens > before.screens && after.flashes_held == before.flashes_held {
                full.push(cue);
            }
            for _ in 0..frames {
                dispatcher.end_frame(TICK, &mut ());
            }
        }
        assert!(full.len() <= 2, "{full:?} at full within a second");
        assert_eq!(full, ["heavy_hit", "finish"]);
    }

    /// A tint at the frame's edge comes once a second at most (M6 W27, after M6 Z3's review): a string of blows taken a
    /// quarter of a second apart shows the first and the one a second on, a heavier one between them included. A tint
    /// that can be a flash counts into the flashes' limiter, so a blow landed just after one draws no lines of its own.
    #[test]
    fn a_string_of_blows_taken_tints_the_edge_once_a_second() {
        let pushing = |cue: &str, preset: &str| CueRow {
            screen: Some(ScreenFire {
                preset: preset.to_owned(),
                center: ScreenCenter::Hit,
                rank: FlashRank::Ordinary,
            }),
            ..row(cue)
        };
        let rows = ["hurt_light", "hurt_heavy", "heavy_hit"].map(|preset| pushing(preset, preset));
        let mut dispatcher = dispatcher(rows.to_vec());
        let mut sinks = Sinks::new();
        dispatcher.end_frame(f32::INFINITY, &mut ());
        let cues = ["hurt_light", "hurt_light", "hurt_heavy", "heavy_hit", "hurt_light", "hurt_heavy"];
        let mut shown = Vec::new();
        for (tick, cue) in cues.into_iter().enumerate() {
            let before = dispatcher.stats().screens;
            sinks.read(&mut dispatcher, 1 + tick as u64, &[event(cue, None)]);
            shown.push(dispatcher.stats().screens > before);
            for _ in 0..16 {
                dispatcher.end_frame(TICK, &mut ());
            }
        }
        assert_eq!(shown, [true, false, false, false, true, false]);
        assert_eq!(dispatcher.stats().flashes_held, 4);
    }

    /// An effect at the striker stands at who struck, turned as they are, where `Facing` is who was hit (M6 W27).
    #[test]
    fn an_effect_at_the_striker_stands_where_the_blow_came_from() {
        let mut dispatcher = dispatcher(vec![with_effect("cut", EffectPlace::Striker, EffectOwner::World)]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("cut", Some(hit(Weight::Heavy)))]);
        sinks.vfx.advance(&OwnerSteps { world: TICK, owners: &[] });
        let mut frame = VfxFrame::default();
        sinks.vfx.write_frame(&mut frame, 1.0);
        let (striker, target) = (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0));
        assert!(!frame.sprites.is_empty());
        for sprite in &frame.sprites {
            assert!(sprite.position.distance(striker) < sprite.position.distance(target));
        }
    }

    #[test]
    fn a_weighted_row_alone_takes_only_its_weight() {
        let heavy = CueRow { weight: Some(Weight::Heavy), ..with_sound("hit") };
        let mut dispatcher = dispatcher(vec![heavy]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("hit", Some(hit(Weight::Light)))]);
        assert!(dispatcher.sounds().is_empty());
        assert_eq!(dispatcher.stats().unmatched, 1);
    }

    #[test]
    fn a_cue_with_no_row_is_counted_and_fires_nothing() {
        let mut dispatcher = dispatcher(vec![with_sound("known")]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("unknown", None)]);
        let stats = dispatcher.stats();
        assert_eq!((stats.cues, stats.unmatched), (1, 1));
        assert!(dispatcher.sounds().is_empty());
        assert_eq!(sinks.screen.len(), 0);
        assert!(sinks.shakes.0.is_empty());
    }

    /// A replay that has run out leaves its last step's cues there to read.
    #[test]
    fn the_same_tick_read_again_fires_nothing() {
        let mut dispatcher = dispatcher(vec![with_sound("swing")]);
        let mut sinks = Sinks::new();
        let cues = [event("swing", None)];
        sinks.read(&mut dispatcher, 5, &cues);
        sinks.read(&mut dispatcher, 5, &cues);
        assert_eq!(dispatcher.sounds().len(), 1);
        assert_eq!(dispatcher.stats().cues, 1);
        sinks.read(&mut dispatcher, 6, &cues);
        assert_eq!(dispatcher.sounds().len(), 2, "both steps' sounds wait for the frame");
    }

    /// A hit is heard where it lands. Anything else follows whoever made it, so hitstop can freeze it.
    #[test]
    fn sounds_play_at_a_hit_or_on_the_actor() {
        let mut dispatcher = dispatcher(vec![with_sound("hit"), with_sound("swing")]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("hit", Some(hit(Weight::Light))), event("swing", None)]);
        let targets: Vec<_> = dispatcher.sounds().iter().map(|request| request.target).collect();
        assert_eq!(targets, [CueTarget::At(hit(Weight::Light).point), CueTarget::On(emitter_of(ATTACKER))]);
    }

    #[test]
    fn a_frame_keeps_its_sounds_until_it_ends_and_counts_what_doesnt_fit() {
        let mut dispatcher = dispatcher(vec![with_sound("swing")]);
        let mut sinks = Sinks::new();
        let cues = vec![event("swing", None); MAX_FRAME_SOUNDS + 3];
        sinks.read(&mut dispatcher, 1, &cues);
        assert_eq!(dispatcher.sounds().len(), MAX_FRAME_SOUNDS);
        let stats = dispatcher.stats();
        assert_eq!((stats.sounds, stats.sounds_dropped), (MAX_FRAME_SOUNDS as u64, 3));
        dispatcher.end_frame(TICK, &mut ());
        assert!(dispatcher.sounds().is_empty(), "with no audio, quietly gone");
    }

    #[test]
    fn a_rows_line_is_asked_for_by_its_key_and_a_crowd_of_them_is_counted() {
        let mut dispatcher =
            dispatcher(vec![CueRow { line: Some("perfect-dodge".to_owned()), ..row("dodge") }]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &vec![event("dodge", None); MAX_FRAME_LINES + 2]);
        assert_eq!(dispatcher.lines().len(), MAX_FRAME_LINES);
        let said = LineRequest { line: LineKey::of("perfect-dodge"), target: CueTarget::Flat };
        assert!(dispatcher.lines().iter().all(|line| *line == said));
        let stats = dispatcher.stats();
        assert_eq!((stats.lines, stats.lines_dropped), (MAX_FRAME_LINES as u64, 2));
        dispatcher.end_frame(TICK, &mut ());
        assert!(dispatcher.lines().is_empty());
    }

    /// A row's cut-in (M5 L10) is only asked for: by its name's place, with whose cue it was, until the frame
    /// ends, two a frame at most.
    #[test]
    fn a_cut_in_is_asked_for_by_name_until_the_frame_ends() {
        let rows = vec![
            CueRow { cutin: Some("ultimate".to_owned()), ..row("big") },
            CueRow { cutin: Some("other".to_owned()), ..row("small") },
            CueRow { cutin: Some("ultimate".to_owned()), ..row("again") },
        ];
        let mut dispatcher = dispatcher(rows);
        assert_eq!(dispatcher.cutin_names(), [Box::from("ultimate"), Box::from("other")]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("big", None), event("small", None), event("again", None)]);
        let asked: Vec<u16> = dispatcher.cutins().iter().map(|request| request.name).collect();
        assert_eq!(asked, [0, 1]);
        assert!(dispatcher.cutins().iter().all(|request| request.actor.is_some()));
        let stats = dispatcher.stats();
        assert_eq!((stats.cutins, stats.cutins_dropped), (2, 1));
        dispatcher.end_frame(TICK, &mut ());
        assert!(dispatcher.cutins().is_empty());
        // Its sound is played flat with the frame's.
        dispatcher.queue_flat_sound(SOUND);
        assert_eq!(dispatcher.sounds()[0].target, CueTarget::Flat);
    }

    /// What a caption reads (M4 A2): each line by its key, and who said it, as long as the frame's lines last.
    #[test]
    fn what_was_said_names_its_line_and_who_said_it_until_the_frame_ends() {
        let rows = vec![
            CueRow { line: Some("perfect-dodge".to_owned()), ..row("dodge") },
            CueRow { line: Some("swap-in".to_owned()), ..row("swap") },
            CueRow { line: Some("perfect-dodge".to_owned()), ..row("dodge-again") },
        ];
        let mut dispatcher = dispatcher(rows);
        let mut sinks = Sinks::new();
        sinks.read(
            &mut dispatcher,
            1,
            &[event("dodge", None), event("swap", None), event("dodge-again", None)],
        );
        let keys: Vec<_> = dispatcher.said().map(|line| line.key).collect();
        assert_eq!(keys, ["perfect-dodge", "swap-in", "perfect-dodge"]);
        assert!(dispatcher.said().all(|line| line.actor == Some(ATTACKER)));
        assert_eq!(dispatcher.said().len(), dispatcher.lines().len());
        dispatcher.end_frame(TICK, &mut ());
        assert_eq!(dispatcher.said().len(), 0);
    }

    #[test]
    fn restarting_discards_every_unconsumed_request_and_accepts_the_new_runs_first_step() {
        let mut dispatcher = dispatcher(vec![CueRow {
            line: Some("swap-in".to_owned()),
            cutin: Some("ultimate".to_owned()),
            ..with_sound("swing")
        }]);
        let mut sinks = Sinks::new();
        let contact = Contact {
            event: Name::new("foot"),
            actor: Some(ATTACKER),
            foot: None,
            at: Vec3::ZERO,
            yaw: 0.0,
            normal: Vec3::Y,
            ground: None,
        };
        for _ in 0..2 {
            sinks.read(&mut dispatcher, 1, &[event("swing", None)]);
            dispatcher.fire_contact(contact, &mut sinks.vfx);
            assert_eq!(dispatcher.sounds().len(), 1);
            assert_eq!(dispatcher.lines().len(), 1);
            assert_eq!(dispatcher.said().len(), 1);
            assert_eq!(dispatcher.cutins().len(), 1);
            assert_eq!(dispatcher.contacts().len(), 1);
            dispatcher.start_over();
            assert!(dispatcher.sounds().is_empty());
            assert!(dispatcher.lines().is_empty());
            assert_eq!(dispatcher.said().len(), 0);
            assert!(dispatcher.cutins().is_empty());
            assert!(dispatcher.contacts().is_empty());
        }
    }

    /// A fight starting over takes back what it hadn't started, and goes on from there.
    #[test]
    fn forgetting_sounds_leaves_the_steps_after_it_theirs() {
        let mut dispatcher = dispatcher(vec![with_sound("swing")]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("swing", None)]);
        dispatcher.forget_sounds();
        assert!(dispatcher.sounds().is_empty());
        sinks.read(&mut dispatcher, 2, &[event("swing", None)]);
        assert_eq!(dispatcher.sounds().len(), 1);
    }

    #[test]
    fn effects_play_at_the_hit_or_at_the_subjects_feet_or_over_its_head() {
        let mut dispatcher = dispatcher(vec![
            with_effect("at_hit", EffectPlace::Hit, EffectOwner::World),
            with_effect("at_feet", EffectPlace::Feet, EffectOwner::World),
            with_effect("over", EffectPlace::Crown, EffectOwner::World),
        ]);
        // Dust rises and drifts, but not far on its first tick.
        let middle = |frame: &VfxFrame| {
            let total: Vec3 = frame.sprites.iter().map(|sprite| sprite.position).sum();
            total / frame.sprites.len() as f32
        };
        let mut frame = VfxFrame::default();
        let mut place = |name: &str, hit| {
            let mut sinks = Sinks::new();
            dispatcher.read_tick = None;
            sinks.read(&mut dispatcher, 1, &[event(name, hit)]);
            sinks.vfx.advance(&OwnerSteps { world: TICK, owners: &[] });
            sinks.vfx.write_frame(&mut frame, 1.0);
            assert!(!frame.sprites.is_empty(), "{name}");
            middle(&frame)
        };
        let some_hit = Some(hit(Weight::Light));
        assert!(place("at_hit", some_hit).z.abs() < 0.3, "at the hit, z = 0");
        assert!((place("at_feet", some_hit).z - 1.0).abs() < 0.3, "at the target, z = 1");
        assert!((place("at_feet", None).z + 1.0).abs() < 0.3, "at the actor, z = -1");
        assert!((place("at_hit", None).z + 1.0).abs() < 0.3, "with no hit, at the actor");
        // Over the subject's crown: the target's one metre, the actor's two.
        let over = Vec3::new(0.0, 1.0 + CROWN_CLEARANCE, 1.0);
        assert!(place("over", some_hit).distance(over) < 0.3, "over the target");
        assert!(place("over", None).distance(over + Vec3::new(0.0, 1.0, -2.0)) < 0.3, "over the actor");
    }

    /// `Facing` stands an effect at its subject's feet turned the way it faces: the skill's arc, whose front is
    /// its +Z, fronts the attacker's +X (M5 L5).
    #[test]
    fn a_facing_effect_turns_with_its_subject() {
        let fire =
            EffectFire { effect: "skill_arc".to_owned(), at: EffectPlace::Facing, clock: EffectOwner::Actor };
        let mut dispatcher = dispatcher(vec![CueRow { effects: vec![fire], ..row("cut") }]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("cut", None)]);
        let mut frame = VfxFrame::default();
        sinks.vfx.write_frame(&mut frame, 1.0);
        let arc = frame.meshes.first().expect("the arc");
        assert!((arc.position - Vec3::new(0.0, 1.0, -1.0)).length() < 1e-4, "{}", arc.position);
        assert!((arc.rotation * Vec3::Z - Vec3::X).length() < 1e-4, "{}", arc.rotation * Vec3::Z);
    }

    /// A blow on a face to keep clear draws over its hair, opening upward (M6 N15), and one just under the chin off
    /// the body, level, the way the blow's normal leans; one lower on the body, one well over the head and any on a foe draw where
    /// they land.
    #[test]
    fn a_blow_on_a_face_draws_over_the_hair() {
        let foe = Stand::standing(Vec3::new(1.0, 2.0, 0.0), 1.66, 0.0);
        let character = foe.with_face(1.66);
        let at =
            |height: f32| Placement::turned(Vec3::new(1.2, 2.0 + height, 0.1), Quat::from_rotation_x(1.0));
        for height in [0.5, 1.0, 1.75, 2.0] {
            assert_eq!(character.clear_of_the_face(at(height)), at(height), "{height} up");
        }
        let under = character.clear_of_the_face(at(1.2));
        assert_eq!(under, Placement { position: under.position, ..at(1.2) }, "turned as it landed");
        let off = under.position - at(1.2).position;
        assert!(off.length() > 0.2 && off.normalize().dot(Vec3::Z) > 0.999 && off.y == 0.0, "{off}");
        // Off a shoulder's top, as an overhead lands: never up into the face, and nowhere where it has no way out.
        for (lean, moves) in [(0.2, true), (-2.5, true), (0.0, false)] {
            let blow = Placement { rotation: Quat::from_rotation_x(lean), ..at(1.2) };
            let off = character.clear_of_the_face(blow).position - blow.position;
            assert!(off.y == 0.0 && (off.length() > 0.2) == moves, "{lean}: {off}");
        }
        for height in [1.35, 1.5, 1.66, 1.7] {
            assert_eq!(foe.clear_of_the_face(at(height)), at(height), "a foe's, {height} up");
            let clear = character.clear_of_the_face(at(height));
            assert!(clear.position.y > 2.0 + 1.66 + 0.05, "{clear:?}");
            assert_eq!((clear.position.x, clear.position.z), (1.2, 0.1), "over where it landed");
            assert_eq!(clear.rotation, Quat::IDENTITY);
        }
    }

    /// Each effect takes the tint of the one its cue is about, a blow's striker, wherever it plays, on every layer
    /// that takes one (M6 N15); a mark keeps its warning's colour, and one at a place, with no actor, its own.
    #[test]
    fn an_effect_is_tinted_by_whoever_its_cue_is_about() {
        let tint_of =
            |actor| if actor == ATTACKER { Vec3::new(0.5, 0.25, 1.0) } else { Vec3::new(1.0, 0.5, 0.125) };
        let colors = |effect: &str, cue: CueEvent, tinted: bool| {
            let mut dispatcher = dispatcher(vec![CueRow {
                effects: vec![EffectFire {
                    effect: effect.to_owned(),
                    at: EffectPlace::Hit,
                    clock: EffectOwner::World,
                }],
                ..row("hit")
            }]);
            let mut sinks = Sinks::new();
            let stand_of = |actor| {
                let stand = Stand::standing(Vec3::ZERO, 2.0, 0.0);
                Some(if tinted { stand.tinted(tint_of(actor)) } else { stand })
            };
            let mut step = CueStep {
                vfx: &mut sinks.vfx,
                screen: &mut sinks.screen,
                presets: &sinks.presets,
                shakes: &mut sinks.shakes,
                view_projection: Mat4::IDENTITY,
                stand_of: &stand_of,
                prop_of: &|_| None,
            };
            dispatcher.read_step(1, [cue], &mut step);
            sinks.vfx.advance(&OwnerSteps { world: TICK, owners: &[] });
            let mut frame = VfxFrame::default();
            sinks.vfx.write_frame(&mut frame, 1.0);
            frame.sprites.iter().map(|sprite| sprite.color).collect::<Vec<_>>()
        };
        let by_attacker = event("hit", Some(hit(Weight::Light)));
        // The same blow struck back: the target's, landing on the attacker.
        let struck = HitCue { target: ATTACKER, ..hit(Weight::Light) };
        let by_target = CueEvent { from: CueFrom::Actor(TARGET), about: About::Hit(struck), ..by_attacker };
        for (cue, whose) in [(by_attacker, ATTACKER), (by_target, TARGET)] {
            let (plain, tinted) = (colors("cut_spark", cue, false), colors("cut_spark", cue, true));
            let told = plain.iter().zip(&tinted).filter(|(a, b)| **b == **a * tint_of(whose)).count();
            let kept = plain.iter().zip(&tinted).filter(|(a, b)| a == b).count();
            assert!(
                told > 0 && kept > 0 && told + kept == plain.len(),
                "{told} and {kept} of {}",
                plain.len()
            );
        }
        assert_eq!(
            colors("dodge_glint", by_attacker, true),
            colors("dodge_glint", by_attacker, false),
            "a mark"
        );
    }

    /// `Ground` lays an effect on the ground under its subject, its +Y the ground's normal and its front the
    /// subject's; on the subject's own clock its decal learns when the subject next strikes and fills until then,
    /// and on the world's it plays its own length (M5 L7).
    #[test]
    fn a_ground_effect_lies_on_the_ground_and_fills_until_its_subjects_strike() {
        let slope = Vec3::new(-0.5, 1.0, 0.0).normalize();
        let fills = |clock: EffectOwner| {
            let fire = EffectFire { effect: "telegraph_ground".to_owned(), at: EffectPlace::Ground, clock };
            let mut dispatcher = dispatcher(vec![CueRow { effects: vec![fire], ..row("telegraph") }]);
            let mut sinks = Sinks::new();
            let stand_of = |_| {
                let stand = Stand::standing(Vec3::new(1.0, 0.5, 0.0), 2.0, std::f32::consts::FRAC_PI_2);
                Some(Stand { ground: slope, strike: Some(0.5), ..stand })
            };
            let mut step = CueStep {
                vfx: &mut sinks.vfx,
                screen: &mut sinks.screen,
                presets: &sinks.presets,
                shakes: &mut sinks.shakes,
                view_projection: Mat4::IDENTITY,
                stand_of: &stand_of,
                prop_of: &|_| None,
            };
            dispatcher.read_step(1, [event("telegraph", None)], &mut step);
            let mut frame = VfxFrame::default();
            let mut fills = Vec::new();
            for _ in 0..2 {
                sinks.vfx.advance(&OwnerSteps { world: 0.25, owners: &[(owner_of(ATTACKER), 0.25)] });
                sinks.vfx.write_frame(&mut frame, 1.0);
                let decal = frame.decals.first().expect("the telegraph");
                assert!((decal.position - Vec3::new(1.0, 0.5, 0.0)).length() < 1e-4, "{}", decal.position);
                assert!((decal.rotation * Vec3::Y - slope).length() < 1e-4, "{}", decal.rotation * Vec3::Y);
                // Its front is the subject's, +X, lifted into the slope's plane.
                assert!((decal.rotation * Vec3::Z).dot(Vec3::X) > 0.85, "{}", decal.rotation * Vec3::Z);
                fills.push(decal.fill);
            }
            fills
        };
        let on_its_clock = fills(EffectOwner::Actor);
        assert!((on_its_clock[0] - 0.5).abs() < 1e-4 && on_its_clock[1] == 1.0, "{on_its_clock:?}");
        let on_the_worlds = fills(EffectOwner::World);
        let own_length = 0.75;
        assert!((on_the_worlds[1] - 0.5 / own_length).abs() < 1e-4, "{on_the_worlds:?}");
    }

    /// The lowest of the bouncing sparks a second after they're fired, at the hit on a target that stands as
    /// `target` says, or at `place` if one is given.
    fn lowest_spark(target: Stand, place: Option<Vec3>) -> f32 {
        // The shipped sparks, once: a cue can't fire an effect that repeats until it's stopped.
        let shipped = VfxLibrary::default_effects();
        let mut sparks =
            shipped.effect(shipped.find("spark_bounce").expect("shipped")).expect("found").clone();
        sparks.emitters[0].spawn = Spawn::Repeat { count: 14, interval: 0.5, times: 1 };
        let library = VfxLibrary::new(vec![sparks]).expect("valid");
        let fire =
            EffectFire { effect: "spark_bounce".to_owned(), at: EffectPlace::Hit, clock: EffectOwner::World };
        let table = CueTable::new(vec![CueRow { effects: vec![fire], ..row("spark") }]).expect("valid");
        let mut sinks = Sinks::new();
        let mut dispatcher =
            CueDispatcher::new(&table, &library, &sinks.presets, &CameraTuning::default_tuning())
                .expect("resolves");
        sinks.vfx = VfxWorld::new(library, VfxBudget::DESKTOP_LOW, 7);
        let stand_of = |_| Some(target);
        let mut step = CueStep {
            vfx: &mut sinks.vfx,
            screen: &mut sinks.screen,
            presets: &sinks.presets,
            shakes: &mut sinks.shakes,
            view_projection: Mat4::IDENTITY,
            stand_of: &stand_of,
            prop_of: &|_| None,
        };
        match place {
            Some(place) => dispatcher.fire_at(Name::new("spark"), place, &mut step),
            None => dispatcher.read_step(1, [event("spark", Some(hit(Weight::Light)))], &mut step),
        }
        assert_eq!(dispatcher.stats().effects, 1);
        for _ in 0..60 {
            sinks.vfx.advance(&OwnerSteps { world: TICK, owners: &[] });
        }
        let mut frame = VfxFrame::default();
        sinks.vfx.write_frame(&mut frame, 1.0);
        assert!(frame.sprites.len() >= 14, "{}", frame.sprites.len());
        frame.sprites.iter().map(|sprite| sprite.position.y).fold(f32::INFINITY, f32::min)
    }

    /// A colliding effect's particles land on the floor its subject stands on (M6 N2): sparks from a hit half a
    /// metre up fall to the target's feet and rest there. A subject in the air has no floor to give, so its
    /// sparks keep the effect's own ground, the hit's height; and an effect at a place keeps the place's.
    #[test]
    fn a_hits_sparks_land_on_the_floor_its_subject_stands_on() {
        // `hit` strikes at (0.25, 0.5, 0); the target's feet are at y = 0 under it.
        let standing = Stand::standing(Vec3::new(0.0, 0.0, 1.0), 1.0, 0.0);
        let on_the_floor = lowest_spark(standing, None);
        assert!((0.0..0.03).contains(&on_the_floor), "{on_the_floor}");
        let airborne = Stand { feet: Vec3::new(0.0, 0.3, 1.0), floor: None, ..standing };
        let in_the_air = lowest_spark(airborne, None);
        assert!((0.5..0.53).contains(&in_the_air), "{in_the_air}");
        let at_a_place = lowest_spark(standing, Some(Vec3::new(4.0, 2.0, -1.0)));
        assert!((2.0..2.03).contains(&at_a_place), "{at_a_place}");
    }

    /// A cue the simulation didn't publish fires on its actor as one with no hit would (M4 A5).
    #[test]
    fn a_cue_fired_on_an_actor_plays_its_row_there() {
        let mut dispatcher =
            dispatcher(vec![with_effect("dodge_window", EffectPlace::Crown, EffectOwner::World)]);
        let mut sinks = Sinks::new();
        let stand_of = |_| Some(Stand::standing(Vec3::ZERO, 1.0, 0.0));
        let mut step = CueStep {
            vfx: &mut sinks.vfx,
            screen: &mut sinks.screen,
            presets: &sinks.presets,
            shakes: &mut sinks.shakes,
            view_projection: Mat4::IDENTITY,
            stand_of: &stand_of,
            prop_of: &|_| None,
        };
        dispatcher.fire_on_actor(Name::new("dodge_window"), ATTACKER, &mut step);
        dispatcher.fire_on_actor(Name::new("nothing"), ATTACKER, &mut step);
        let stats = dispatcher.stats();
        assert_eq!((stats.cues, stats.unmatched, stats.effects), (2, 1, 1));
    }

    #[test]
    fn an_effect_with_nowhere_to_play_is_counted() {
        let mut dispatcher = dispatcher(vec![with_effect("gone", EffectPlace::Feet, EffectOwner::World)]);
        let mut sinks = Sinks::new();
        let stranger = ActorId::from_raw(9).expect("not zero");
        sinks.read(&mut dispatcher, 1, &[CueEvent { from: CueFrom::Actor(stranger), ..event("gone", None) }]);
        assert_eq!(dispatcher.stats().effects_dropped, 1);
        assert_eq!(dispatcher.stats().effects, 0);
    }

    /// Hitstop holds what's on an actor's clock and leaves the world's alone.
    #[test]
    fn an_effect_runs_on_the_clock_its_row_names() {
        let frozen = |clock: EffectOwner, owner: ActorId| {
            let mut dispatcher = dispatcher(vec![with_effect("x", EffectPlace::Feet, clock)]);
            let mut sinks = Sinks::new();
            sinks.read(&mut dispatcher, 1, &[event("x", Some(hit(Weight::Light)))]);
            sinks.sprites_after(&[(owner_of(owner), 0.0)])
        };
        assert_eq!(frozen(EffectOwner::Subject, TARGET), 0, "the target's frozen: nothing's emitted");
        assert_eq!(frozen(EffectOwner::Actor, ATTACKER), 0, "the attacker's frozen");
        assert!(frozen(EffectOwner::Subject, ATTACKER) > 0, "not the target's own clock");
        assert!(frozen(EffectOwner::Actor, TARGET) > 0, "not the attacker's own clock");
        assert!(frozen(EffectOwner::World, TARGET) > 0, "nobody's");
    }

    /// A screen effect pushed on a hit centers on it, unless the row says otherwise.
    #[test]
    fn a_screen_effect_centers_on_the_hit() {
        // A preset with no attack, so it shows at once.
        let split = |center| CueRow {
            screen: Some(ScreenFire {
                preset: "chromatic_aberration".to_owned(),
                center,
                rank: FlashRank::Ordinary,
            }),
            ..row("hit")
        };
        let center_after = |row: CueRow, hit: Option<HitCue>| {
            let mut dispatcher = dispatcher(vec![row]);
            let mut sinks = Sinks::new();
            sinks.read(&mut dispatcher, 1, &[event("hit", hit)]);
            assert_eq!(sinks.screen.len(), 1);
            sinks.screen.resolve(0.0).chromatic_aberration.center
        };
        // Under an identity view, (0.25, 0.5) in clip space is at (0.625, 0.25) on screen.
        let some_hit = Some(hit(Weight::Light));
        assert_eq!(center_after(split(ScreenCenter::Hit), some_hit), Vec2::new(0.625, 0.25));
        assert_eq!(center_after(split(ScreenCenter::Preset), some_hit), Vec2::splat(0.5));
        assert_eq!(center_after(split(ScreenCenter::Hit), None), Vec2::splat(0.5), "no hit");
    }

    #[test]
    fn a_point_behind_the_camera_has_no_place_on_screen_and_an_edge_holds_it() {
        let turned = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::Z, Vec4::NEG_W);
        assert_eq!(screen_point(turned, Vec3::ZERO), None);
        assert_eq!(screen_point(Mat4::IDENTITY, Vec3::new(5.0, -5.0, 0.0)), Some(Vec2::new(1.0, 1.0)));
    }

    #[test]
    fn a_one_shot_cue_refuses_sustained_layers_at_load_and_reload() {
        use sapphire_world::screen_effects::Envelope;
        let tuning = CameraTuning::default_tuning();
        let effects = VfxLibrary::default_effects();
        let defaults = ScreenLibrary::default_effects();
        let preset = defaults.preset(defaults.find("inversion").unwrap()).unwrap();
        let screen = ScreenFire {
            preset: preset.name.clone(),
            center: ScreenCenter::Preset,
            rank: FlashRank::Ordinary,
        };
        let table = CueTable::new(vec![CueRow { screen: Some(screen), ..row("hit") }]).unwrap();
        let mut live = dispatcher(vec![with_sound("swing")]);
        for (delay, mixed) in [(0.0, false), (0.5, false), (0.5, true)] {
            let mut edited = preset.clone();
            let mut layer = edited.layers[0];
            layer.envelope = Envelope::Sustain { attack: 0.1, release: 0.1 };
            layer.delay = delay;
            if !mixed {
                edited.layers.clear();
            }
            let index = edited.layers.len();
            edited.layers.push(layer);
            let presets = ScreenLibrary::new(vec![edited]).expect("valid for a stack owner");
            let error =
                CueTableError::SustainedPreset { row: "hit".into(), name: preset.name.clone(), layer: index };
            assert_eq!(CueDispatcher::new(&table, &effects, &presets, &tuning).unwrap_err(), error);
            assert_eq!(live.resolve(&table, &effects, &presets, &tuning), Err(error));
        }
        let mut sinks = Sinks::new();
        sinks.read(&mut live, 1, &[event("swing", None)]);
        assert_eq!(live.sounds().len(), 1);
    }

    /// A table that names what isn't there fails at load, naming the row.
    #[test]
    fn an_unknown_name_fails_at_load_and_keeps_what_it_had() {
        let tuning = CameraTuning::default_tuning();
        let (effects, presets) = (VfxLibrary::default_effects(), ScreenLibrary::default_effects());
        let resolve = |row: CueRow| {
            let table = CueTable::new(vec![row]).expect("valid");
            CueDispatcher::new(&table, &effects, &presets, &tuning).expect_err("refused")
        };
        let effect = with_effect("a", EffectPlace::Hit, EffectOwner::World);
        let effect = CueRow {
            effects: vec![EffectFire { effect: "nope".to_owned(), ..effect.effects[0].clone() }],
            ..effect
        };
        assert!(matches!(resolve(effect), CueTableError::UnknownEffect { .. }));
        let screen =
            ScreenFire { preset: "nope".to_owned(), center: ScreenCenter::Hit, rank: FlashRank::Ordinary };
        assert!(matches!(
            resolve(CueRow { screen: Some(screen), ..row("a") }),
            CueTableError::UnknownPreset { .. }
        ));
        let shake = ShakeFire { preset: "nope".to_owned(), strength: 1.0 };
        let error = resolve(CueRow { shake: Some(shake), ..row("a") });
        assert!(matches!(error, CueTableError::UnknownShake { .. }), "{error:?}");
        assert!(error.to_string().contains("nope") && error.to_string().contains("`a`"), "{error}");

        let mut kept = dispatcher(vec![with_sound("swing")]);
        let bad = CueTable::new(vec![CueRow {
            shake: Some(ShakeFire { preset: "nope".to_owned(), strength: 1.0 }),
            ..row("swing")
        }])
        .expect("valid");
        assert!(kept.resolve(&bad, &effects, &presets, &tuning).is_err());
        let mut sinks = Sinks::new();
        sinks.read(&mut kept, 1, &[event("swing", None)]);
        assert_eq!(kept.sounds().len(), 1, "what it had still fires");
    }

    /// A library of the shipped dust's emitter, spawning each way named.
    fn effects_spawning(effects: &[(&str, &[Spawn])]) -> VfxLibrary {
        let shipped = VfxLibrary::default_effects();
        let dust = shipped.effect(shipped.find("dust_puff").expect("shipped")).expect("found");
        let effects = effects.iter().map(|(name, spawns)| Effect {
            name: (*name).to_owned(),
            emitters: spawns.iter().map(|&spawn| EmitterDesc { spawn, ..dust.emitters[0].clone() }).collect(),
            trail: None,
            mark: false,
            meshes: Vec::new(),
            decals: Vec::new(),
            thinned_on_mobile_low: false,
        });
        VfxLibrary::new(effects.collect()).expect("valid")
    }

    const ENDLESS: Spawn = Spawn::Rate { per_second: 1.0, duration: 0.0 };
    const ONE_SECOND: Spawn = Spawn::Rate { per_second: 1.0, duration: 1.0 };
    const ONCE: Spawn = Spawn::Burst { count: 1 };

    fn naming(effect: &str) -> CueRow {
        let fire = EffectFire { effect: effect.to_owned(), at: EffectPlace::Hit, clock: EffectOwner::World };
        CueRow { effects: vec![fire], ..row("hit") }
    }

    /// A cue keeps no handle, so nothing could ever stop an effect that plays until it's stopped: each
    /// one fired would hold its place in the budget for good.
    #[test]
    fn a_row_cant_fire_an_effect_that_plays_until_its_stopped() {
        let tuning = CameraTuning::default_tuning();
        let presets = ScreenLibrary::default_effects();
        let resolve = |effect: &str, library: &VfxLibrary| {
            let table = CueTable::new(vec![naming(effect)]).expect("valid");
            CueDispatcher::new(&table, library, &presets, &tuning).map(|_| ())
        };
        let refused =
            |name: &str| CueTableError::EndlessEffect { row: "hit".to_owned(), name: name.to_owned() };

        let shipped = VfxLibrary::default_effects();
        assert_eq!(resolve("sword_trail", &shipped), Err(refused("sword_trail")), "a trail");
        let error = resolve("sword_trail", &shipped).unwrap_err().to_string();
        assert!(error.contains("sword_trail") && error.contains("`hit`"), "{error}");

        let library = effects_spawning(&[
            ("endless", &[ENDLESS]),
            ("mixed", &[ONCE, ENDLESS]),
            ("finite", &[ONCE, ONE_SECOND]),
        ]);
        assert_eq!(resolve("endless", &library), Err(refused("endless")));
        assert_eq!(resolve("mixed", &library), Err(refused("mixed")), "one emitter is enough");
        assert_eq!(resolve("finite", &library), Ok(()));
    }

    /// A reload goes through the same check: a table naming one is refused, and so is a library that
    /// turns a name the table holds into one. The dispatcher keeps what it has.
    #[test]
    fn a_reload_cant_bring_in_an_effect_that_plays_until_its_stopped() {
        let tuning = CameraTuning::default_tuning();
        let presets = ScreenLibrary::default_effects();
        let finite = effects_spawning(&[("spark", &[ONCE]), ("endless", &[ENDLESS])]);
        let table = CueTable::new(vec![naming("spark")]).expect("valid");
        let mut dispatcher = CueDispatcher::new(&table, &finite, &presets, &tuning).expect("resolves");

        let bad_table = CueTable::new(vec![naming("endless")]).expect("valid");
        assert!(matches!(
            dispatcher.resolve(&bad_table, &finite, &presets, &tuning),
            Err(CueTableError::EndlessEffect { .. })
        ));
        let bad_library = effects_spawning(&[("spark", &[ENDLESS])]);
        assert!(matches!(
            dispatcher.resolve(&table, &bad_library, &presets, &tuning),
            Err(CueTableError::EndlessEffect { .. })
        ));

        let mut sinks = Sinks::new();
        sinks.vfx = VfxWorld::new(finite, VfxBudget::DESKTOP_LOW, 7);
        sinks.read(&mut dispatcher, 1, &[event("hit", Some(hit(Weight::Light)))]);
        assert_eq!(dispatcher.stats().effects, 1, "what it had still fires");
    }

    /// More one-shot cues than the budget holds: the ones that fit play out and give their places back.
    #[test]
    fn what_a_cue_fires_gives_its_place_back() {
        let mut dispatcher = dispatcher(vec![naming("dust_puff")]);
        let budget = VfxBudget::MOBILE_LOW;
        let mut sinks = Sinks::new();
        sinks.vfx = VfxWorld::new(VfxLibrary::default_effects(), budget, 7);
        let cues = vec![event("hit", Some(hit(Weight::Light))); budget.max_effects as usize + 12];
        sinks.read(&mut dispatcher, 1, &cues);
        let stats = dispatcher.stats();
        assert_eq!((stats.effects, stats.effects_dropped), (u64::from(budget.max_effects), 12));
        assert_eq!(sinks.vfx.stats().effects, budget.max_effects);

        for _ in 0..600 {
            sinks.vfx.advance(&OwnerSteps { world: TICK, owners: &[] });
        }
        assert_eq!(sinks.vfx.stats().effects, 0);
        assert_eq!(sinks.vfx.stats().particles, 0);

        sinks.read(&mut dispatcher, 2, &cues[..1]);
        assert_eq!(sinks.vfx.stats().effects, 1, "there's room again");
    }

    /// A full-screen flash comes at most once a second at every setting (M4 A3), its start and its end a
    /// second past the last one's, unless it's longer than that one, while what isn't a flash and the rest
    /// of a held flash's row fire as ever.
    #[test]
    fn a_full_screen_flash_a_second_comes_through() {
        let pushing = |cue: &str, preset: &str| CueRow {
            screen: Some(ScreenFire {
                preset: preset.to_owned(),
                center: ScreenCenter::Hit,
                rank: FlashRank::Ordinary,
            }),
            shake: Some(ShakeFire { preset: "hit_light".to_owned(), strength: 1.0 }),
            ..row(cue)
        };
        // `inversion` is a sample three frames long: no hit under a finish flashes since M6 N15.
        let rows =
            vec![pushing("heavy", "inversion"), pushing("light", "light_hit"), pushing("finish", "finish")];
        // Fires `cue` at each frame of `frames`, 60 a second, from where the dispatcher's clock is, and says how
        // many shakes fired. Each firing is a step of its own: a dispatcher reads a step once.
        let mut ticks = 0;
        let mut fire = |dispatcher: &mut CueDispatcher, cue: &str, frames: &[u32]| {
            let mut sinks = Sinks::new();
            let mut frame = 0;
            for &at in frames {
                for _ in frame..at {
                    dispatcher.end_frame(TICK, &mut ());
                }
                frame = at;
                ticks += 1;
                sinks.read(dispatcher, ticks, &[event(cue, Some(hit(Weight::Heavy)))]);
            }
            sinks.shakes.0.len()
        };
        let mut apart = dispatcher(rows.clone());
        fire(&mut apart, "heavy", &[0, 61, 122]);
        assert_eq!((apart.stats().screens, apart.stats().flashes_held), (3, 0), "a second apart");

        let mut busy = dispatcher(rows.clone());
        // A heavy hit every sixth of a second: the next to show waits for a second after the first.
        let shaken = fire(&mut busy, "heavy", &[0, 10, 20, 30, 40, 50, 61, 71]);
        assert_eq!(shaken, 8, "each row's shake still fires");
        let stats = busy.stats();
        assert_eq!((stats.screens, stats.flashes_held), (2, 6), "frames 0 and 61");
        // A light hit's pull isn't a flash.
        fire(&mut busy, "light", &[0, 1, 2, 3, 4, 5]);
        assert_eq!((busy.stats().screens, busy.stats().flashes_held), (8, 6));

        // A long flash's end counts too: a short one a second after a finish's start waits until it ends a second
        // after the finish's 0.7 s fall.
        let mut busy = dispatcher(rows.clone());
        fire(&mut busy, "finish", &[0]);
        fire(&mut busy, "heavy", &[61, 100]);
        let stats = busy.stats();
        assert_eq!((stats.screens, stats.flashes_held), (2, 1), "the one at 61 ends 0.37 s past the finish");

        // A longer flash after a heavy hit still shows, the one it's near being shorter; a third in their second
        // doesn't, though it would blend into the second (M6 N15), and nor does one no longer than the one it's near.
        let mut rising = dispatcher(rows.clone());
        fire(&mut rising, "heavy", &[0]);
        fire(&mut rising, "finish", &[20]);
        fire(&mut rising, "heavy", &[10]);
        fire(&mut rising, "finish", &[35]);
        let stats = rising.stats();
        assert_eq!((stats.screens, stats.flashes_held), (2, 2), "the first two");
        // One starting while the last still shows blends into it, as the second in its second.
        let mut blend = dispatcher(rows.clone());
        fire(&mut blend, "finish", &[0]);
        fire(&mut blend, "heavy", &[30]);
        assert_eq!(
            (blend.stats().screens, blend.stats().flashes_held),
            (2, 0),
            "the heavy hit within the finish"
        );

        // A cut-in's panel, 0.84 s across the frame, is noted as a flash let through (M6 N15): a heavy hit's
        // flash within its second is held, and one past it shows.
        let mut cut = dispatcher(rows.clone());
        cut.note_cutin(0.84);
        fire(&mut cut, "heavy", &[57, 125]);
        let stats = cut.stats();
        assert_eq!((stats.screens, stats.flashes_held), (1, 1), "the one at 57 is near the cut-in");

        // A finish and an ultimate show near one other, holding what comes third, but the ultimate's own within its
        // cut-in's second is held: the panel was its flash. Past that second it shows, near one other.
        let ranked = |cue: &str, rank: FlashRank| CueRow {
            screen: Some(ScreenFire { preset: "finish".to_owned(), center: ScreenCenter::Hit, rank }),
            ..row(cue)
        };
        let mut rows = rows;
        rows.extend([ranked("defeated", FlashRank::Finish), ranked("chop", FlashRank::Ultimate)]);
        let mut big = dispatcher(rows.clone());
        fire(&mut big, "finish", &[0]);
        fire(&mut big, "defeated", &[12]);
        fire(&mut big, "heavy", &[12]);
        assert_eq!(
            (big.stats().screens, big.stats().flashes_held),
            (2, 1),
            "the finish near one, the heavy hit third in the second"
        );
        // A group kill spread over frames, a finish an enemy (line 47's re-review): the first shows, and the two
        // near it are held, one finish or ultimate a second.
        let mut group = dispatcher(rows.clone());
        fire(&mut group, "defeated", &[0, 15, 30]);
        assert_eq!((group.stats().screens, group.stats().flashes_held), (1, 2), "the first enemy's");
        // A finish on two ordinary flashes in its second would be a third start: held, the cap first.
        let mut capped = dispatcher(rows.clone());
        fire(&mut capped, "heavy", &[0]);
        fire(&mut capped, "finish", &[20]);
        fire(&mut capped, "defeated", &[20]);
        assert_eq!((capped.stats().screens, capped.stats().flashes_held), (2, 1), "two starts in the second");
        // Past its second, the next enemy's shows.
        fire(&mut group, "defeated", &[50]);
        assert_eq!((group.stats().screens, group.stats().flashes_held), (2, 2), "a second on");
        let mut ultimate = dispatcher(rows);
        ultimate.note_cutin(0.84);
        fire(&mut ultimate, "chop", &[57]);
        fire(&mut ultimate, "chop", &[10]);
        let stats = ultimate.stats();
        assert_eq!(
            (stats.screens, stats.flashes_held),
            (1, 1),
            "the chop at 57 held, the one past the second shown"
        );
    }

    /// A ladder of ever-longer full-screen beats, one every 12 frames (M6 N15, W27's review): at most two flashes
    /// start in any second, at the shipped table's lengths and at six rising ones. Before, each longer beat came
    /// through, up to ten transitions a second.
    #[test]
    fn a_ladder_of_rising_flashes_shows_two_a_second() {
        let presets = ScreenLibrary::default_effects();
        let table = crate::default_table();
        let flash_of = |cue: &str, weight: Option<Weight>| {
            // The row for a blow on the other side: the player's own side's take a tint (M6 W27).
            let row = table
                .rows()
                .iter()
                .find(|row| row.cue == cue && row.weight == weight && row.on.is_none())
                .expect(cue);
            let screen = row.screen.as_ref()?;
            let preset =
                presets.preset(presets.find(&screen.preset).expect("shipped")).expect("in the library");
            Some((preset.flash_seconds()?, screen.rank))
        };
        let shipped = [
            flash_of("skill_flash", None),
            flash_of("hit_landed", Some(Weight::Heavy)),
            flash_of("poise_broken", None),
            flash_of("defeated", None),
            flash_of("perfect_dodge", None),
        ];
        let rising = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6].map(|length| Some((length, FlashRank::Ordinary)));
        for ladder in [&shipped[..], &rising[..]] {
            let mut rate = FlashRate::default();
            let shown: Vec<f64> = (0..3)
                .flat_map(|_| ladder)
                .enumerate()
                .filter_map(|(beat, flash)| {
                    let at = beat as f64 * 0.2;
                    flash.filter(|&(length, rank)| rate.admit(at, length, rank)).map(|_| at)
                })
                .collect();
            for (place, start) in shown.iter().enumerate() {
                let within = shown[place..].iter().take_while(|&&later| later - start < 1.0).count();
                assert!(within <= 2, "{within} start within a second of {start}: {shown:?} of {ladder:?}");
            }
            assert!(shown.len() >= 3, "a ladder still flashes: {shown:?}");
        }
        // At N15's lengths the skill's flash and the lines aren't flashes; W27's longer ones may make them so.
        assert!(shipped.iter().flatten().count() >= 2, "the shipped ladder has flashes: {shipped:?}");
    }

    /// Fights made up at random of the shipped table's cues whose screen shows, cut-ins and lightning among them: by the
    /// limiter's own books no second of any holds more than WCAG 2.3.1's three flashes, six transitions, on any path a
    /// player takes. A flash is two, up as it starts and down as it ends, and what isn't in the books is none
    /// (`ScreenEffect::flashes`). A cut-in's panel is one, though it shows whatever came before it: it closes where it
    /// stands (`sapphire_world::cutin`'s tests hold the shipped ones to that).
    #[test]
    fn no_made_up_fight_flashes_more_than_three_times_a_second() {
        const PANEL: f32 = 0.84;
        // The ultimate it opens, whose own steps can't be left (`ultimate.timeline.ron`): the soonest the next can come.
        const ULTIMATE: f64 = 2.4;
        let table = crate::default_table();
        let mut cues: Vec<(&str, Option<Weight>)> = Vec::new();
        for row in table.rows().iter().filter(|row| row.screen.is_some()) {
            if !cues.contains(&(&row.cue, row.weight)) {
                cues.push((&row.cue, row.weight));
            }
        }
        assert!(cues.len() > 8, "{cues:?}");
        let (mut worst, mut shown) = (0, 0);
        for seed in 1..=200_u32 {
            let mut random = seed.wrapping_mul(0x9e37_79b9);
            let mut below = |most: u32| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                random % most
            };
            let mut dispatcher = dispatcher(table.rows().to_vec());
            let mut sinks = Sinks::new();
            // When each transition fell, in real seconds.
            let mut transitions: Vec<f64> = Vec::new();
            let mut next_panel = 0.0;
            // A calm fight, or one with something in every few frames.
            let gap = 4 + below(40);
            for tick in 1..=120 {
                let before = dispatcher.flashes.last[1].map(|flash| flash.start);
                match below(20) {
                    0 if dispatcher.seconds >= next_panel => {
                        dispatcher.note_cutin(PANEL);
                        next_panel = dispatcher.seconds + ULTIMATE;
                    }
                    1 => _ = dispatcher.admit_flash(0.55),
                    _ => {
                        let (cue, weight) = cues[below(cues.len() as u32) as usize];
                        sinks.read(&mut dispatcher, tick, &[event(cue, weight.map(hit))]);
                    }
                }
                if let Some(flash) = dispatcher.flashes.last[1].filter(|flash| Some(flash.start) != before) {
                    shown += 1;
                    transitions.push(flash.start);
                    transitions.push(flash.end);
                }
                for _ in 0..=below(gap) {
                    dispatcher.end_frame(TICK, &mut ());
                }
            }
            transitions.sort_by(f64::total_cmp);
            for (place, start) in transitions.iter().enumerate() {
                let within = transitions[place..].iter().take_while(|&&later| later - start < 1.0).count();
                worst = worst.max(within);
                assert!(within <= 6, "fight {seed}: {within} in the second from {start}: {transitions:?}");
            }
        }
        assert!(shown > 2000 && worst >= 4, "they do flash: {shown} shown, {worst} at the worst");
    }

    /// An ultimate's second has room for two flashes, its cut-in's panel and its finish (`ultimate.timeline.ron`'s
    /// beats): its dots show and are none, and its chop is held.
    #[test]
    fn an_ultimates_dots_leave_room_for_its_finish() {
        let mut dispatcher = dispatcher(crate::default_table().rows().to_vec());
        let mut sinks = Sinks::new();
        let run = |dispatcher: &mut CueDispatcher, frames: u32| {
            for _ in 0..frames {
                dispatcher.end_frame(TICK, &mut ());
            }
        };
        dispatcher.note_cutin(0.84);
        run(&mut dispatcher, 18);
        sinks.read(&mut dispatcher, 1, &[event("ultimate_raise", None)]);
        let stats = dispatcher.stats();
        assert_eq!((stats.screens, stats.flashes_held), (1, 0), "its dots show");
        assert!(dispatcher.flashes.last[0].is_none(), "and spend none of its flashes");
        run(&mut dispatcher, 39);
        sinks.read(&mut dispatcher, 2, &[event("ultimate_chop", None)]);
        assert_eq!(dispatcher.stats().flashes_held, 1, "the chop is held by its cut-in");
        sinks.read(&mut dispatcher, 3, &[event("defeated", Some(hit(Weight::Heavy)))]);
        assert_eq!(dispatcher.stats().screens, 2, "the finish shows");
    }

    /// A lightning strike asked of the limiter as an ordinary flash (M6 Z3, as the strike's flash had bypassed it): a
    /// strike alone shows; within a second of a flash shown it shows only if it's longer or blends into it; and near
    /// two it's held, so a storm in a fight never makes a third flash in a second.
    #[test]
    fn lightning_asks_the_limiter_as_an_ordinary_flash() {
        let run = |dispatcher: &mut CueDispatcher, seconds: f32| {
            for _ in 0..(seconds / TICK).round() as u32 {
                dispatcher.end_frame(TICK, &mut ());
            }
        };
        let strike = 0.55;
        let mut storm = dispatcher(Vec::new());
        assert!(storm.admit_flash(strike), "a strike alone shows");
        // Past its flash, within its second, and no longer: held (one starting while it shows blends into it).
        run(&mut storm, 0.6);
        assert!(!storm.admit_flash(strike), "one no longer within its second is held");
        run(&mut storm, 1.2);
        assert!(storm.admit_flash(strike), "and one past its second shows");
        // A cut-in's panel, then two strikes: the first shows as the panel's second flash, longer; the next, near
        // two, is held whatever its length.
        let mut fight = dispatcher(Vec::new());
        fight.note_cutin(0.3);
        run(&mut fight, 0.25);
        assert!(fight.admit_flash(strike), "the second flash of its second");
        run(&mut fight, 0.25);
        assert!(!fight.admit_flash(1.0), "never a third");
    }

    /// Every ink the shipped table's cues take the world to keeps its hue on screen (M6 N15): its luminance, each channel
    /// rounded down to a display code, stays over the flash analyser's black, under which a colour counts as having no
    /// hue. Over a red field an ink near red in hue makes no red transition, and a blacker one may. The library's
    /// `duotone` and `impact_frame` samples, which no cue plays, are darker.
    #[test]
    fn an_ink_a_cue_plays_stays_over_the_flash_analysers_black() {
        use sapphire_math::color::{linear_to_srgb, srgb_to_linear};
        use sapphire_testkit::flashes::BLACK;
        use sapphire_world::screen_effects::ScreenEffect;

        let presets = ScreenLibrary::default_effects();
        let table = crate::default_table();
        let mut inks = std::collections::BTreeMap::new();
        for fire in table.rows().iter().filter_map(|row| row.screen.as_ref()) {
            let preset =
                presets.preset(presets.find(&fire.preset).expect("shipped")).expect("in the library");
            for layer in &preset.layers {
                let ink = match &layer.effect {
                    ScreenEffect::Duotone(duotone) => duotone.dark,
                    ScreenEffect::Halftone(halftone) => halftone.ink,
                    _ => continue,
                };
                let code = |linear: f32| srgb_to_linear((linear_to_srgb(linear) * 255.0).floor() / 255.0);
                let [r, g, b] = ink.map(code);
                inks.insert(preset.name.as_str(), 0.2126 * r + 0.7152 * g + 0.0722 * b);
            }
        }
        assert!(inks.contains_key("finish"), "{inks:?}");
        assert!(inks.values().all(|&luminance| luminance > BLACK), "over {BLACK}: {inks:?}");
    }

    /// The table's screen presets draw through these, and a preset nothing pushes adds nothing.
    #[test]
    fn post_variants_cover_what_the_table_pushes_and_no_more() {
        let presets = ScreenLibrary::default_effects();
        let pushing = |preset: &str| {
            dispatcher(vec![CueRow {
                screen: Some(ScreenFire {
                    preset: preset.to_owned(),
                    center: ScreenCenter::Hit,
                    rank: FlashRank::Ordinary,
                }),
                ..row("hit")
            }])
            .post_variants(&presets)
        };
        let of = |name: &str| {
            presets.preset(presets.find(name).expect("a preset")).expect("found").post_variants()
        };
        assert_eq!(pushing("radial_blur"), of("radial_blur"));
        assert_eq!(pushing("duotone"), of("duotone"));
        assert_eq!(dispatcher(vec![row("hit")]).post_variants(&presets), PostVariants::NONE);
    }

    /// Every preset the shipped table pushes is covered, so nothing it fires compiles on the frame it
    /// shows.
    #[test]
    fn the_shipped_table_resolves_against_the_shipped_libraries() {
        let table = crate::default_table();
        let (effects, presets) = (VfxLibrary::default_effects(), ScreenLibrary::default_effects());
        let dispatcher = CueDispatcher::new(&table, &effects, &presets, &CameraTuning::default_tuning())
            .expect("every name it holds is there");
        let variants = dispatcher.post_variants(&presets);
        for row in table.rows() {
            if let Some(screen) = &row.screen {
                let preset = presets.preset(presets.find(&screen.preset).expect("found")).expect("found");
                assert_eq!(variants | preset.post_variants(), variants, "{}", screen.preset);
            }
        }
    }

    #[test]
    fn public_flashes_and_projection_ignore_invalid_samples() {
        let mut dispatch = dispatcher(vec![with_sound("hit")]);
        for length in [0., -1., f32::NAN, f32::INFINITY] {
            dispatch.note_cutin(length);
            assert!(!dispatch.admit_flash(length));
        }
        dispatch.end_frame(f32::INFINITY, &mut ());
        assert!(dispatch.admit_flash(0.02));
        for _ in 0..5 {
            dispatch.end_frame(0.1, &mut ());
            assert!(!dispatch.admit_flash(0.02));
        }
        for w in [f32::NAN, f32::INFINITY, f32::MIN_POSITIVE] {
            let mut matrix = Mat4::IDENTITY;
            matrix.w_axis.w = w;
            assert_eq!(screen_point(matrix, Vec3::X * 10.), None);
        }
    }

    #[test]
    fn a_table_change_retires_pending_speech_and_caption_together() {
        let mut dispatcher = dispatcher(vec![CueRow { line: Some("before".into()), ..row("speak") }]);
        let mut sinks = Sinks::new();
        sinks.read(&mut dispatcher, 1, &[event("speak", None)]);
        for valid in [false, true] {
            let mut next = CueRow { line: Some("after".into()), ..row("speak") };
            if !valid {
                next.shake = Some(ShakeFire { preset: "missing".into(), strength: 1. });
            }
            let table = CueTable::new(vec![next]).unwrap();
            let result = dispatcher.resolve(
                &table,
                &VfxLibrary::default_effects(),
                &sinks.presets,
                &CameraTuning::default_tuning(),
            );
            assert_eq!(result.is_ok(), valid);
            if valid {
                assert!(dispatcher.lines().is_empty() && dispatcher.said().len() == 0);
                sinks.read(&mut dispatcher, 2, &[event("speak", None)]);
            }
            let key = if valid { "after" } else { "before" };
            assert_eq!(dispatcher.lines().len(), 1);
            assert_eq!(dispatcher.lines()[0].line, LineKey::of(key));
            assert_eq!(dispatcher.said().next().unwrap().key, key);
        }
    }

    #[test]
    fn a_sided_hit_reads_each_actor_once_across_effects() {
        let mut action = with_effect("cut", EffectPlace::Hit, EffectOwner::World);
        action.on = Some(Side::Ours);
        action.effects.push(EffectFire { at: EffectPlace::Striker, ..action.effects[0].clone() });
        let mut dispatcher = dispatcher(vec![with_sound("unrelated"), action]);
        let mut sinks = Sinks::new();
        let asked = std::cell::Cell::new([0; 2]);
        let stand_of = |actor| {
            let mut counts = asked.get();
            counts[usize::from(actor == TARGET)] += 1;
            asked.set(counts);
            Some(Stand::standing(Vec3::ZERO, 1., 0.).on_side(Some(Side::Ours)))
        };
        let mut step = CueStep {
            vfx: &mut sinks.vfx,
            screen: &mut sinks.screen,
            presets: &sinks.presets,
            shakes: &mut sinks.shakes,
            view_projection: Mat4::IDENTITY,
            stand_of: &stand_of,
            prop_of: &|_| None,
        };
        dispatcher.read_step(1, [event("cut", Some(hit(Weight::Heavy)))], &mut step);
        assert_eq!(asked.get(), [1, 1]);
        assert_eq!(dispatcher.stats().effects, 2);
    }
}
