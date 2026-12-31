//! `--cues`: the cues of a `--replay` or a `--record`ed fight fired as a game fires them, through
//! `sapphire_cues` (M2 E3): effects, the scene's screen effects, a shake on its camera, sound and rumble.
//!
//! - **Where it lands** ([`CueStage`]). The arena draws the simulation's actors, so a cue lands where
//!   the simulation has them. The look-dev stage draws none of them, and its character stands at the
//!   origin in a held pose, so [`on_stage`] carries a fight to it: what lands on an actor lands on the
//!   scene's character, wherever the fight has walked to, at that place on its own surface.
//! - **The camera.** With a `sapphire_camera::CameraDirector` on, shakes are its own. Any other view is
//!   `OrbitCamera`, so a [`ShakeStack`] plays shakes on it, from the director's own tuning.
//! - **Sound and rumble are the windowed app's.** A capture or a bench never mounts `audio.spack`
//!   (`audio.rs`), and has no pad. Their frames just forget what the steps asked for.
//! - **It reads the simulation and changes nothing in it,** so a replay's checksums still hold, and a
//!   capture's check still refuses another fight.
//! - **Its clocks are the simulation's,** for effects and sound, which is what freezes them. The scene's
//!   effect stack is on the scene's own world clock, which [`Scene::follow_simulation`] keeps with the
//!   fight's slow motion, so a screen effect and a spark take the same time.
//! - **A frame reads them all as it reads a pose** (review WA-3): `alpha` of the way from the step before
//!   the latest to the latest, each by its own clock, and what began on the latest step from where it
//!   begins. Shakes stay on the real clock, as the director's do, and start when what's drawn reaches
//!   their step, so none of it leads the blow.
//! - **Sword trails** have no row, because a row keeps no handle to stop one with. [`BladeTrails`] runs
//!   them in the same world of effects, from what the blades are doing.
//!
//! [`Scene::follow_simulation`]: crate::fight::FightShow::follow_simulation

use std::time::Duration;

use sapphire_anim::GraphPlayer;
use sapphire_audio::{Emitter, EmitterId, HeardLine, LineKey};
use sapphire_camera::{CameraDirector, CameraTuning, ShakeId, ShakeStack};
use sapphire_core::Name;
use sapphire_cues::{
    CueDispatcher, CueMarks, CueStats, CueStep, CueTable, CueTableError, HeardProp, MAX_RUBS, PropRubs,
    RumbleSink, ShakeSink, Stand, Underfoot, actor_emitter, contacts_of, emitter_of, music_phases, owner_of,
};
use sapphire_ecs::prelude::WorldClock;
use sapphire_gameplay::{About, ActorId, ActorView, CueEvent, HitCue, Prop, RunKey, Simulation};
use sapphire_math::{Affine3A, Mat4, Quat, Vec3};
use sapphire_physics::RayTally;
use sapphire_platform::{GamepadId, Platform};
use sapphire_render::{PostVariants, VfxFrame};
use sapphire_sequencer::FiredCue;
use sapphire_time::{Stopwatch, TICK_HZ};
use sapphire_vfx::{EffectLibrary as VfxLibrary, MAX_PARTY, OwnerId, OwnerSteps, VfxBudget, VfxWorld};
use sapphire_world::screen_effects::{EffectLibrary as ScreenLibrary, EffectStack};
use sapphire_zone::SurfaceMap;

use crate::elements::Elements;
use crate::trails::BladeTrails;
use sapphire_stage::audio::{CueSounds, ShowSounds};

/// Seeded, so a capture's sparks land the same way in every run, and so do its shakes.
const SEED: u64 = 0x5EED;

/// What a fight's voice line is captioned by (M4 A2): its key under this, a string the HUD's subtitle shows
/// as it shows a cutscene's line (`content/loc/*/cutscenes.ftl`).
pub const CAPTION_PREFIX: &str = "subtitle-";
/// How long a caption stays up past the end of its line, in real seconds (M6 U14): a heard line's caption is up
/// while it plays, as long as the audio says its sound plays (`sapphire_audio::HeardLine`), in the voice
/// language or, where that lacks the line, the base language's take that stands in (M6 U13a), and this long
/// after, to finish reading.
pub const CAPTION_TAIL: f32 = 0.5;
/// How long the caption of a line nobody hears stays up, in real seconds: long enough to read the fight's
/// short lines twice over. A line isn't heard with no audio (a capture, a bench, a device still opening), with
/// none in the voice language or the base language, or with its cue refused; its caption still shows, for this
/// long.
pub const UNHEARD_CAPTION_SECONDS: f32 = 2.5;
/// How many of a fight's lines are captioned at once (M4 A8): lines said together, in one step or close by,
/// stack, the earlier above, each up for its own time; one more takes the oldest's place.
pub const CAPTION_LINES: usize = 2;

/// How a hurtbox's surface maps onto the character's: the test moves' capsule is 0.7 m across and 1.75 m
/// tall, and the character about half as wide and 1.55 m tall, so a hit on one's edge lands on the other's.
const ON_THE_CHARACTER: Vec3 = Vec3::new(0.5, 0.88, 0.5);

/// The top of that capsule, over its feet.
const HURTBOX_TOP: f32 = 1.75;

/// How high over its feet the face kept clear on one character's stage ends (M6 N15): the character stands in for
/// whichever fighter a blow lands on, so it's where the top of that fighter's hurtbox maps to, as its blows do.
const CHARACTER_TOP: f32 = HURTBOX_TOP * ON_THE_CHARACTER.y;

/// How many seconds a frame `alpha` of the way between its last two steps draws behind the latest:
/// what a shake fired since the last frame starts from. Not a number draws the step before, as
/// `presented_ticks` does.
pub(crate) fn behind_latest(alpha: f32) -> f32 {
    (1.0 - if alpha >= 0.0 { alpha.min(1.0) } else { 0.0 }) / TICK_HZ as f32
}

/// Where a fight's cues land.
pub(crate) enum CueStage<'a> {
    /// On the one character that stands here, whichever actor they name ([`on_stage`]).
    OneCharacter { stand: Vec3 },
    /// Where the simulation has its actors, which are drawn there: the arena. With a director on, it plays
    /// their shakes. `fighters` are those drawn, the player first, each a warrior's blade to leave a trail,
    /// and the player only with `player_blade`. `elements` says whose colours their effects are in (M6 N15).
    Actors {
        director: Option<&'a mut CameraDirector>,
        fighters: &'a [Option<ActorView>],
        player_blade: bool,
        elements: Elements<'a>,
        /// What the zone's props are made of, while the simulation is in the zone on stage. `None` while it's elsewhere, or
        /// for a stage with no props: none is heard then (M7 D3b).
        props: Option<&'a SurfaceMap>,
    },
}

/// A fight's voice line on screen (M4 A2): its caption's key, whether the player's side said it, and how
/// long it has left.
#[derive(Debug)]
struct Caption {
    /// Under [`CAPTION_PREFIX`], written in place, so a line no longer than the last allocates nothing.
    key: String,
    /// The line's key, hashed as the audio hears it.
    line: LineKey,
    by_player: bool,
    left: f32,
    /// Said this frame, so the frame's audio may yet say how long it plays.
    fresh: bool,
}

impl Default for Caption {
    fn default() -> Self {
        Self { key: String::new(), line: LineKey::of(""), by_player: false, left: 0.0, fresh: false }
    }
}

/// The fight's lines on screen (M4 A8), oldest first: up to [`CAPTION_LINES`], their strings written in place,
/// so they allocate nothing once each has held a line as long as any said.
#[derive(Debug, Default)]
struct Captions {
    lines: [Caption; CAPTION_LINES],
    /// How many of `lines` are up, from the first.
    up: usize,
}

impl Captions {
    /// `key`, said now by the player's side or not, goes up under the rest. The same line said again while
    /// it's up moves to the bottom and starts its time again, rather than showing twice.
    fn say(&mut self, key: &str, by_player: bool) {
        let same = |caption: &Caption| caption.key.strip_prefix(CAPTION_PREFIX) == Some(key);
        let at = match self.lines[..self.up].iter().position(|line| same(line) && line.by_player == by_player)
        {
            Some(at) => {
                self.lines[at..self.up].rotate_left(1);
                self.up - 1
            }
            None => {
                if self.up == CAPTION_LINES {
                    self.lines.rotate_left(1);
                    self.up -= 1;
                }
                let line = &mut self.lines[self.up];
                line.key.clear();
                line.key.push_str(CAPTION_PREFIX);
                line.key.push_str(key);
                self.up += 1;
                self.up - 1
            }
        };
        let line = &mut self.lines[at];
        (line.line, line.by_player, line.left, line.fresh) =
            (LineKey::of(key), by_player, UNHEARD_CAPTION_SECONDS, true);
    }

    /// The frame's audio started `heard` (M6 U14): each line said this frame that it heard is up as long as it
    /// plays and [`CAPTION_TAIL`] more, in place of [`UNHEARD_CAPTION_SECONDS`]. The newest caption of a line
    /// takes the newest hearing of it.
    fn hear(&mut self, heard: &[HeardLine]) {
        for heard in heard.iter().rev() {
            let mut lines = self.lines[..self.up].iter_mut().rev();
            if let Some(line) = lines.find(|line| line.fresh && line.line == heard.line) {
                line.left = heard.seconds.max(0.0) + CAPTION_TAIL;
                line.fresh = false;
            }
        }
    }

    /// `dt` of the view's time goes by: what's had its time comes down, and the rest keep their order. What
    /// the frame's audio didn't hear keeps the time of a line unheard.
    fn advance(&mut self, dt: f32) {
        let mut kept = 0;
        for at in 0..self.up {
            let line = &mut self.lines[at];
            line.fresh = false;
            line.left = (line.left - dt).max(0.0);
            if line.left > 0.0 {
                self.lines.swap(kept, at);
                kept += 1;
            }
        }
        self.up = kept;
    }

    fn clear(&mut self) {
        self.up = 0;
    }

    fn shown(&self) -> impl Iterator<Item = Captioned<'_>> {
        self.lines[..self.up].iter().map(|line| Captioned { key: &line.key, by_player: line.by_player })
    }
}

/// What a caption shows: the string key of the line, and whether the player's side said it, which names
/// the player's character as its speaker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Captioned<'a> {
    pub key: &'a str,
    pub by_player: bool,
}

/// The camera's shakes, for a view that plays them itself.
struct OrbitShakes {
    stack: ShakeStack,
    tuning: CameraTuning,
}

impl ShakeSink for OrbitShakes {
    fn fire_shake(&mut self, id: ShakeId, strength: f32) {
        if let Some(preset) = self.tuning.shakes.presets.get(usize::from(id.0)) {
            self.stack.fire(preset.shake, strength);
        }
    }
}

/// The pad in the player's hands, if there is one: nothing on the keyboard, on touch, or on a pad with
/// no motors, which SDL tells [`Platform::rumble_gamepad`] and nothing needs to hear. No phone's haptics
/// here, by choice: they aren't SDL's, and a fight on touch has enough to prove first.
pub struct PadRumble<'a> {
    pub platform: &'a mut Platform,
    pub pad: Option<GamepadId>,
}

impl RumbleSink for PadRumble<'_> {
    fn rumble(&mut self, low: f32, high: f32, duration: Duration) {
        if let Some(pad) = self.pad {
            self.platform.rumble_gamepad(pad, low, high, duration);
        }
    }
}

/// A move's cue for a foot taking the weight (M6 A6).
const STEP: &str = "step";

/// The skills a dev build's heavy load lays in turn (M6 N10, `CueShow::set_heavy`): the shipped preset library's
/// combat and magic sets (M6 N11, `sapphire_vfx::presets`), so `fight-effects-heavy` plays the library: sparks with
/// sub-emitters and stars, crescents, a dash's ribbon, shards as mesh particles, dust in banded light, a charge and its
/// release with its bend, a lance and a chain as beams to the next fighter, a fireball, heat shimmer, an aura and a
/// rune circle's decal and stateless motes.
#[cfg(any(test, feature = "dev"))]
fn heavy_effects() -> impl Iterator<Item = &'static str> {
    use sapphire_vfx::presets::{PresetSet, of};
    of(PresetSet::Combat).chain(of(PresetSet::Magic))
}

/// The fighters whose feet a fight's cues hold room for without allocating.
const FOOTED: usize = 16;

/// Whether a simulation's cue plays (M6 A6): all do but a move's `step` for an actor in `footed`, whose graph
/// presentation plays and judged a foot's markers this frame, so its plants are heard from those. A fixed body is
/// never footed.
fn plays(cue: &CueEvent, footed: &[ActorId]) -> bool {
    cue.cue != Name::new(STEP) || !cue.from.actor().is_some_and(|actor| footed.contains(&actor))
}

/// The requested dev loads, independent of which optional names the current library can resolve.
#[cfg(any(test, feature = "dev"))]
#[derive(Default)]
struct Loads {
    heavy: bool,
    ribbons: bool,
    meshes: bool,
    lit: bool,
    hazy: bool,
}

/// What's firing, and what it fires into that the scene doesn't hold itself.
pub struct CueShow {
    table: CueTable,
    /// The sounds of the table it started with: what an app loads for it, once.
    #[cfg(any(test, feature = "dev"))]
    loaded_sounds: Vec<sapphire_assets::AssetId>,
    #[cfg(any(test, feature = "dev"))]
    loads: Loads,
    /// The presets a dev build lays on every fighter each step (M6 N10, [`Self::set_heavy`]): none, off.
    #[cfg(any(test, feature = "dev"))]
    heavy: Vec<sapphire_vfx::EffectId>,
    /// The events the world had fired by the heavy load's last step: what a step's are counted from.
    #[cfg(any(test, feature = "dev"))]
    heavy_events: u64,
    /// The shipped strips a dev build lays on the first fighters (M6 N6, [`Self::set_ribbons`]): `energy_ribbon` and
    /// `arc_beam`, or none, off.
    #[cfg(any(test, feature = "dev"))]
    ribbons: Option<[sapphire_vfx::EffectId; 2]>,
    /// How many fighters the strips are laid on: as many as three quarters of the tier's caps hold.
    #[cfg(any(test, feature = "dev"))]
    ribbon_fighters: usize,
    /// Each fighter's ribbon and arc, as laid: held for [`FOOTED`] fighters without allocating.
    #[cfg(any(test, feature = "dev"))]
    ribboned: Vec<(ActorId, [Option<sapphire_vfx::EffectHandle>; 2])>,
    /// The shipped mesh particles a dev build lays on the first fighters (M6 N7, [`Self::set_mesh_particles`]):
    /// `ice_shards` and `petal_burst`, or none, off; how many fighters, as many as the tier's cap holds; and each
    /// one's two, as laid, held for [`FOOTED`] fighters without allocating.
    #[cfg(any(test, feature = "dev"))]
    meshes: Option<[sapphire_vfx::EffectId; 2]>,
    #[cfg(any(test, feature = "dev"))]
    mesh_fighters: usize,
    #[cfg(any(test, feature = "dev"))]
    meshed: Vec<(ActorId, [Option<sapphire_vfx::EffectHandle>; 2])>,
    /// The shipped lit effect a dev build lays on the first fighters (M6 N13, [`Self::set_lit`]): `fireball_glow`, or
    /// none, off.
    #[cfg(any(test, feature = "dev"))]
    lit: Option<sapphire_vfx::EffectId>,
    /// How many fighters it's laid on: one more than the tier's cap on effects' lights, so the cap binds.
    #[cfg(any(test, feature = "dev"))]
    lit_fighters: usize,
    /// Each lit fighter's fireball, as laid: held for [`FOOTED`] fighters without allocating.
    #[cfg(any(test, feature = "dev"))]
    lit_laid: Vec<(ActorId, Option<sapphire_vfx::EffectHandle>)>,
    /// The shipped bending effect a dev build lays on the first fighters (M6 N13, [`Self::set_hazy`]): `heat_haze`,
    /// or none, off; on how many, and each one's, as laid.
    #[cfg(any(test, feature = "dev"))]
    hazy: Option<sapphire_vfx::EffectId>,
    #[cfg(any(test, feature = "dev"))]
    hazy_fighters: usize,
    #[cfg(any(test, feature = "dev"))]
    hazy_laid: Vec<(ActorId, Option<sapphire_vfx::EffectHandle>)>,
    dispatcher: CueDispatcher,
    /// The cues no document names: a perfect dodge's window and a named phase, for their marks (M4 A5).
    marks: CueMarks,
    /// The props heard sliding and rolling (M7 D3b).
    rubs: PropRubs,
    world: VfxWorld,
    trails: BladeTrails,
    shakes: OrbitShakes,
    emitters: Vec<Emitter>,
    controlled: Option<EmitterId>,
    world_time_scale: f32,
    /// The run last presented and its tick then: a step is read once.
    presented: Option<(RunKey, u64)>,
    /// The time spent in steps since the last frame was written.
    stepping: Duration,
    /// A new fight began since the last frame ended.
    started_over: bool,
    /// The phase the score plays, as of the latest step: none before one.
    music_phase: Option<&'static str>,
    /// A boss's named phase, as of the latest step, which the score plays in its place if it has it.
    boss_phase: Option<Name>,
    /// The lines said last, while their captions are up.
    captions: Captions,
    /// The actors whose graphs presentation plays and whose poses judged their feet (M6 A6), as of the last
    /// poses: a move's `step` isn't played for them, since their plants are heard from the graph's events.
    footed: Vec<ActorId>,
}

impl CueShow {
    /// The shipped table, within `budget`. An error names a row it can't resolve, and a test holds the
    /// shipped libraries to it.
    pub(crate) fn new(budget: VfxBudget, presets: &ScreenLibrary) -> Result<Self, CueTableError> {
        Self::with_table(sapphire_cues::default_table(), VfxLibrary::default_effects(), budget, presets)
    }

    /// Loads the cooked effects named by the shipped cue table before resolving its rows. Both the
    /// game and the sandbox use the compiled-in library only when the table names none.
    pub fn load_effects(
        content: &mut sapphire_stage::Content,
    ) -> Result<VfxLibrary, sapphire_platform::AppInitError> {
        Self::effects_for(&sapphire_cues::default_table(), |id| content.load_effects(id))
    }

    fn effects_for<E>(
        table: &CueTable,
        load: impl FnOnce(sapphire_assets::AssetId) -> Result<VfxLibrary, E>,
    ) -> Result<VfxLibrary, E> {
        match table.effect_library() {
            Some(id) => load(id),
            None => Ok(VfxLibrary::default_effects()),
        }
    }

    /// The shipped table, firing `effects` within `budget`. An error names a row they don't have.
    pub(crate) fn with_effects(
        effects: VfxLibrary,
        budget: VfxBudget,
        presets: &ScreenLibrary,
    ) -> Result<Self, CueTableError> {
        Self::with_table(sapphire_cues::default_table(), effects, budget, presets)
    }

    /// `table`, firing `effects` within `budget`. An error names a row it can't resolve.
    pub(crate) fn with_table(
        table: CueTable,
        effects: VfxLibrary,
        budget: VfxBudget,
        presets: &ScreenLibrary,
    ) -> Result<Self, CueTableError> {
        let tuning = CameraTuning::default_tuning();
        let dispatcher = CueDispatcher::new(&table, &effects, presets, &tuning)?;
        Ok(Self {
            #[cfg(any(test, feature = "dev"))]
            loaded_sounds: table.sound_cues(),
            #[cfg(any(test, feature = "dev"))]
            loads: Loads::default(),
            #[cfg(any(test, feature = "dev"))]
            heavy: Vec::new(),
            #[cfg(any(test, feature = "dev"))]
            heavy_events: 0,
            #[cfg(any(test, feature = "dev"))]
            ribbons: None,
            #[cfg(any(test, feature = "dev"))]
            ribbon_fighters: 0,
            #[cfg(any(test, feature = "dev"))]
            ribboned: Vec::with_capacity(FOOTED),
            #[cfg(any(test, feature = "dev"))]
            meshes: None,
            #[cfg(any(test, feature = "dev"))]
            mesh_fighters: 0,
            #[cfg(any(test, feature = "dev"))]
            meshed: Vec::with_capacity(FOOTED),
            #[cfg(any(test, feature = "dev"))]
            lit: None,
            #[cfg(any(test, feature = "dev"))]
            lit_fighters: 0,
            #[cfg(any(test, feature = "dev"))]
            lit_laid: Vec::with_capacity(FOOTED),
            #[cfg(any(test, feature = "dev"))]
            hazy: None,
            #[cfg(any(test, feature = "dev"))]
            hazy_fighters: 0,
            #[cfg(any(test, feature = "dev"))]
            hazy_laid: Vec::with_capacity(FOOTED),
            table,
            dispatcher,
            marks: CueMarks::default(),
            rubs: PropRubs::default(),
            trails: BladeTrails::new(&effects),
            world: VfxWorld::new(effects, budget, SEED),
            shakes: OrbitShakes { stack: ShakeStack::new(SEED), tuning },
            emitters: Vec::new(),
            controlled: None,
            world_time_scale: 1.0,
            presented: None,
            stepping: Duration::ZERO,
            started_over: false,
            music_phase: None,
            boss_phase: None,
            captions: Captions::default(),
            footed: Vec::with_capacity(FOOTED),
        })
    }

    /// The effects it can play, alone, as a library (M6 N11): its rows' and clip events' (`CueDispatcher::effects`),
    /// its blades' trails, and a dev build's loads that are on (the heavy load's presets, the strips', the mesh
    /// particles', and the lit and bending effects', M6 N13), so set a load before the fight declares. What the fight
    /// declares its pipelines from: a family the library has and nothing here plays (the presets' banded light with the
    /// load off, the shipped `drift_motes`' stateless motes, which no cue fires) is never built. Made at the
    /// declaration, not per frame. None when it can play nothing (no row names an effect, its library has no trails, no
    /// load is on): then it declares no family at all.
    pub(crate) fn playable(&self) -> Option<VfxLibrary> {
        let library = self.world.library();
        let mut ids: Vec<sapphire_vfx::EffectId> =
            self.dispatcher.effects().chain(self.trails.effects()).collect();
        #[cfg(any(test, feature = "dev"))]
        {
            ids.extend(&self.heavy);
            ids.extend(self.ribbons.iter().flatten());
            ids.extend(self.meshes.iter().flatten());
            ids.extend(self.lit.iter().chain(&self.hazy));
        }
        ids.sort_unstable_by_key(|id| id.0);
        ids.dedup();
        let effects = ids.into_iter().filter_map(|id| library.effect(id).cloned()).collect();
        // Each effect of a valid library is valid alone, its events naming its own emitters, so the one error left is
        // an empty library: nothing to play.
        VfxLibrary::new(effects).ok()
    }

    /// The active effects library for uploading its painted sheets to a new renderer.
    pub fn effect_library(&self) -> &VfxLibrary {
        self.world.library()
    }

    /// Shows `sheets`, its library's atlas as loaded (M6 N4b, `VfxWorld::set_sheets`).
    pub(crate) fn set_sheets(&mut self, sheets: &[(sapphire_assets::AssetId, sapphire_render::VfxSheet)]) {
        self.world.set_sheets(sheets);
    }

    /// Plays effects within `budget` from now on: a quality tier's change, at a pause or a wipe (M4 T3). Effects
    /// playing end, but a telegraph's mark on the ground, which still warns of the blow to come
    /// ([`VfxWorld::set_budget`]).
    pub(crate) fn set_budget(&mut self, budget: VfxBudget) {
        if self.world.budget() != budget {
            self.world.set_budget(budget);
            #[cfg(any(test, feature = "dev"))]
            self.refresh_loads();
        }
    }

    /// Reserves actor-owned presentation storage before the first fixed step.
    pub(crate) fn prepare(&mut self, sim: &Simulation) {
        let capacity = sim.world().resource::<sapphire_gameplay::ActorRequests>().capacity() as usize;
        self.emitters.reserve((capacity + MAX_RUBS).saturating_sub(self.emitters.len()));
        self.dispatcher.reserve_actors(capacity);
        self.marks.reserve_actors(capacity);
    }

    /// The post variants the table's screen effects draw through.
    pub(crate) fn post_variants(&self, presets: &ScreenLibrary) -> PostVariants {
        self.dispatcher.post_variants(presets)
    }

    /// The table, for what an app loads for it.
    pub fn table(&self) -> &CueTable {
        &self.table
    }

    /// What an app that plays sound loads for the table: its cues, its score, its voice lines and its mix.
    pub fn sounds_to_load(&self) -> ShowSounds {
        ShowSounds {
            cues: self.table.sound_cues(),
            score: self.table.music(),
            voices: self.table.voices().to_vec(),
            mix: self.table.mix(),
            ambience: Vec::new(),
        }
    }

    /// Fires what the simulation's latest step published, and moves the effects by its clocks: call it
    /// after each step. Allocates nothing once warmed.
    pub(crate) fn step(
        &mut self,
        sim: &Simulation,
        screen: &mut EffectStack,
        presets: &ScreenLibrary,
        view_projection: Mat4,
        stage: CueStage<'_>,
    ) {
        let tick = sim.tick();
        let run = sim.run();
        if self.presented.is_some_and(|(presented, _)| presented != run) {
            self.start_over(screen);
        }
        if self.presented == Some((run, tick)) {
            return;
        }
        self.presented = Some((run, tick));
        let stopwatch = Stopwatch::start();
        // One character plays every actor's part, on a stage with no zone of its own to have props.
        let (stand, director, fighters, player_blade, elements, props) = match stage {
            CueStage::OneCharacter { stand } => {
                (Some(stand), None, &[][..], false, Elements::default(), None)
            }
            CueStage::Actors { director, fighters, player_blade, elements, props } => {
                (None, director, fighters, player_blade, elements, props)
            }
        };
        let shakes: &mut dyn ShakeSink = match director {
            Some(director) => director,
            None => &mut self.shakes,
        };
        let stand_of = |id| standing(sim, id, stand).map(|at| at.tinted(elements.tint(sim, id)));
        let surface_of = |prop, surfaces: &SurfaceMap| surfaces.prop(sim.prop_name(prop)?.as_u64());
        let prop_of = |prop| props.map(|surfaces| HeardProp { surface: surface_of(prop, surfaces) });
        let mut step = CueStep {
            vfx: &mut self.world,
            screen,
            presets,
            shakes,
            view_projection,
            stand_of: &stand_of,
            prop_of: &prop_of,
        };
        // A move's `step` for a fighter whose pose judged its feet is heard from those (M6 A6), never twice.
        let footed = &self.footed;
        let cues = sim
            .cues()
            .filter(|cue| plays(cue, footed))
            .map(|cue| stand.map_or(cue, |stand| on_stage(cue, sim, stand)));
        let said_before = self.dispatcher.said().len();
        self.dispatcher.read_step(tick, cues, &mut step);
        let player = fighters.first().and_then(|player| Some(player.as_ref()?.id));
        // Effects on the party's own clocks play whole however far the camera is (M6 N10): the player's and each party slot's.
        let mut party = [OwnerId::WORLD; MAX_PARTY];
        let members = player.into_iter().chain(sim.party().slots().map(|slot| slot.actor));
        let kept = party.iter_mut().zip(members).map(|(owner, actor)| *owner = owner_of(actor)).count();
        step.vfx.set_party(&party[..kept]);
        self.marks.read_step(sim, player, &mut self.dispatcher, &mut step);
        // Every line the step said is captioned, in order (M4 A8): on the one character every line is the
        // player's.
        for said in self.dispatcher.said().skip(said_before) {
            let by_player = stand.is_some()
                || said.actor.is_some_and(|actor| {
                    Some(actor) == player || sim.party().slots().any(|slot| slot.actor == actor)
                });
            self.captions.say(said.key, by_player);
        }
        let blades = fighters.iter().enumerate();
        let blades = blades.map(|(place, view)| view.as_ref().filter(|_| place > 0 || player_blade));
        let tint = |actor| elements.tint(sim, actor);
        self.trails.read_step(blades, sim.move_library(), &mut self.world, tint);
        self.dispatcher.advance_effects(sim, &mut self.world);
        #[cfg(any(test, feature = "dev"))]
        self.lay_heavy(sim);
        #[cfg(any(test, feature = "dev"))]
        self.lay_ribbons(sim);
        #[cfg(any(test, feature = "dev"))]
        self.lay_mesh_particles(sim);
        #[cfg(any(test, feature = "dev"))]
        self.lay_lit(sim);
        #[cfg(any(test, feature = "dev"))]
        self.lay_hazy(sim);
        self.emitters.clear();
        self.controlled = if stand.is_some() {
            CueSounds::NONE.controlled
        } else {
            sim.party().active().or(player).map(emitter_of)
        };
        self.emitters.extend(sim.actors().map(|actor| {
            let emitter = actor_emitter(&actor);
            Emitter { position: stand.unwrap_or(emitter.position), ..emitter }
        }));
        let heard = if props.is_some() { sim.props() } else { &[] };
        let surface = |prop: &Prop| props.and_then(|surfaces| surface_of(prop.id, surfaces));
        self.rubs.step(heard.iter(), surface, &mut self.dispatcher, &mut self.emitters);
        self.world_time_scale = sim.world().resource::<WorldClock>().0.effective_scale();
        let (phase, instead) = music_phases(sim);
        self.music_phase = Some(phase);
        self.boss_phase = instead;
        self.stepping += stopwatch.elapsed();
    }

    /// Fires what a timeline's playhead reached this frame, at the places it says: effects into this show's
    /// world, and sounds with the next frame's audio, since a frame's audio runs before its draw. Allocates
    /// nothing.
    pub(crate) fn fire_placed(
        &mut self,
        fired: impl Iterator<Item = FiredCue>,
        screen: &mut EffectStack,
        presets: &ScreenLibrary,
        director: Option<&mut CameraDirector>,
    ) {
        let shakes: &mut dyn ShakeSink = match director {
            Some(director) => director,
            None => &mut self.shakes,
        };
        let mut step = CueStep {
            vfx: &mut self.world,
            screen,
            presets,
            shakes,
            view_projection: Mat4::IDENTITY,
            stand_of: &|_| None,
            prop_of: &|_| None,
        };
        let said_before = self.dispatcher.said().len();
        for cue in fired {
            self.dispatcher.fire_at(cue.cue, cue.place, &mut step);
        }
        // A placed cue has no actor to identify as the player. Its line goes to the next audio
        // update even on a frame without a simulation step.
        for said in self.dispatcher.said().skip(said_before) {
            self.captions.say(said.key, false);
        }
    }

    /// The actors whose poses judged their feet, as of the last poses (M6 A6).
    #[cfg(test)]
    pub(crate) fn footed(&self) -> &[ActorId] {
        &self.footed
    }

    /// Forgets which fighters' poses judged their feet (M6 A6), before the poses say again with [`Self::foot`].
    pub(crate) fn forget_footed(&mut self) {
        self.footed.clear();
    }

    /// `actor`'s graph is played by presentation and its pose judged its feet this frame (M6 A6): its move's
    /// `step` is dropped, since its footsteps are heard from the graph. Allocates nothing for the fighters
    /// [`FOOTED`] covers.
    pub(crate) fn foot(&mut self, actor: ActorId) {
        if !self.footed.contains(&actor) {
            self.footed.push(actor);
        }
    }

    /// Fires the clip events `player`'s evaluation this frame sent (M6 A6), for a fighter drawn at
    /// `world_from_model` whose actor is `actor`: each at its foot, on the ground `underfoot` names, its sounds
    /// with the next frame's audio, as a timeline's are, since a frame's audio runs before its poses. Call it once
    /// an evaluation, after the pose is finished. Its rays go into `tally`, never a step's counters. Allocates
    /// nothing.
    pub(crate) fn fire_contacts(
        &mut self,
        player: &GraphPlayer,
        world_from_model: Affine3A,
        actor: Option<ActorId>,
        underfoot: Underfoot<'_>,
        tally: &mut RayTally,
    ) {
        let (dispatcher, world) = (&mut self.dispatcher, &mut self.world);
        contacts_of(player, world_from_model, actor, Some(underfoot), tally, |contact| {
            dispatcher.fire_contact(contact, world);
        });
    }

    /// This frame's clip events where they happened (M6 A6), until the frame's end: what the stage's footprints
    /// take their feet's from (M6 V7).
    pub(crate) fn contacts(&self) -> &[sapphire_cues::Contact] {
        self.dispatcher.contacts()
    }

    /// Plays the world's sounds at their own speed, whatever slowed the last step, until the next one's told.
    pub(crate) fn let_go_of_slow_motion(&mut self) {
        self.world_time_scale = 1.0;
    }

    /// Moves the effects by `dt` seconds with the simulation held under a cutscene, which has no step to
    /// move them, and which holds no one's clock: what's running plays out.
    pub(crate) fn advance_held(&mut self, dt: f32) {
        self.world.advance(&OwnerSteps { world: dt, owners: &[] });
    }

    /// Whether a frame has a blade's trail to tell of where it's drawn.
    pub(crate) fn trails_are_running(&self) -> bool {
        self.trails.are_running()
    }

    /// Whether the trail of the fighter at `place`, the player first, plays now.
    #[cfg(test)]
    pub(crate) fn trail_runs_at(&self, place: usize) -> bool {
        self.trails.runs_at(place)
    }

    /// Takes where this frame draws each blade, the player's first, `alpha` of the way from the step
    /// before the latest to the latest, for the trails: before [`Self::write`].
    pub(crate) fn follow_blades(&mut self, drawn: impl IntoIterator<Item = Option<Mat4>>, alpha: f32) {
        let stopwatch = Stopwatch::start();
        self.trails.follow_frame(drawn, alpha, &mut self.world);
        self.stepping += stopwatch.elapsed();
    }

    /// Lays the preset library's combat and magic skills on every fighter each step from now on, or none (M6 N10, a
    /// dev build's `--effects-heavy on`; M6 N11's library): one a fighter a step, each at its feet on its own clock,
    /// its beams reaching for the next fighter, in turn through [`heavy_effects`]. It stops laying at three quarters
    /// of each of combat's caps (its effects, live CPU particles, the last step's events, and the last frame's
    /// stateless instances, mesh particles and ribbon points, which the fight's blade trails share and take first),
    /// and lays no more than three quarters of its effects. What it has laid keeps emitting after it stops, so its
    /// particles can reach the cap on the phones, where a fight's own spark can be refused. So the fight's effects
    /// and particles stand near their caps (with its meshes, strips, decals and bends) under its own cues,
    /// `fight-effects-heavy`'s load. Their bursts end by themselves; a library without one of them lays the rest.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn set_heavy(&mut self, on: bool) {
        self.loads.heavy = on;
        self.heavy.clear();
        self.heavy_events = self.world.stats().events;
        if on {
            let library = self.world.library();
            self.heavy.extend(heavy_effects().filter_map(|name| library.find(name)));
        }
    }

    /// One step's heavy load: see [`Self::set_heavy`]. Allocates nothing.
    #[cfg(any(test, feature = "dev"))]
    fn lay_heavy(&mut self, sim: &Simulation) {
        if self.heavy.is_empty() {
            return;
        }
        // Laying stops at three quarters of each cap, so the fight's own cues start with a quarter of each free.
        let (budget, stats) = (self.world.budget(), self.world.stats());
        let fired = stats.events.saturating_sub(self.heavy_events);
        self.heavy_events = stats.events;
        let under = |used: u64, cap: u32| used < u64::from(cap) * 3 / 4;
        let particles = under(u64::from(stats.particles), budget.max_particles);
        if !(particles
            && under(u64::from(stats.stateless), budget.max_stateless)
            && under(fired, budget.max_events)
            && under(u64::from(stats.mesh_particles), budget.max_mesh_particles)
            && under(u64::from(stats.ribbon_points), budget.max_ribbon_points))
        {
            return;
        }
        let room = (budget.max_effects * 3 / 4).saturating_sub(stats.effects);
        let turn = sim.tick() as usize;
        // A beam reaches for the next fighter's middle, the last one's for the first's.
        let middle = |actor: &ActorView| actor.position + Vec3::Y;
        let first = sim.actors().next().map(|actor| middle(&actor));
        let mut actors = sim.actors().take(room as usize).enumerate().peekable();
        while let Some((place, actor)) = actors.next() {
            if !self.world.has_room() {
                return;
            }
            let effect = self.heavy[(turn + place) % self.heavy.len()];
            let mut at = sapphire_vfx::Placement::at(actor.position);
            if let Some(target) = actors.peek().map(|(_, next)| middle(next)).or(first) {
                at = at.with_target(target);
            }
            let _ = self.world.spawn(effect, owner_of(actor.id), at);
        }
    }

    /// Lays the shipped strips on the fight's first fighters from now on, or stops them (M6 N6, a dev build's
    /// `--vfx-ribbons on`): `energy_ribbon` swirling at each one's middle and `arc_beam` striking from it to the next
    /// one's (the last to the first), each on the fighter's own clock and following it, so a fight's ribbon points
    /// stand under load beside its own effects: the `ribbons-beams` probe's on against off. As many fighters as
    /// three quarters of the tier's particles and ribbon points hold, by the most each pair keeps alive
    /// (`EmitterDesc::most_alive` and `strip_points`), at most [`FOOTED`]: 12, 6, 4 and 2 down the tiers, so the
    /// fight's own sparks keep their room. `energy_ribbon` plays until stopped; `arc_beam` ends, and is laid again.
    /// A library without either lays none.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn set_ribbons(&mut self, on: bool) {
        self.loads.ribbons = on;
        for (_, handles) in self.ribboned.drain(..) {
            for handle in handles.into_iter().flatten() {
                self.world.stop(handle);
            }
        }
        let (library, budget) = (self.world.library(), self.world.budget());
        self.ribbons = match (on, library.find("energy_ribbon"), library.find("arc_beam")) {
            (true, Some(ribbon), Some(arc)) => Some([ribbon, arc]),
            _ => None,
        };
        let (mut particles, mut points) = (0_u64, 0_u64);
        let emitters = self.ribbons.iter().flatten().filter_map(|&id| library.effect(id));
        for emitter in emitters.flat_map(|effect| &effect.emitters) {
            particles = particles.saturating_add(emitter.most_alive().unwrap_or(0));
            points = points.saturating_add(emitter.strip_points().unwrap_or(0));
        }
        let room = |cap: u32, each: u64| (u64::from(cap) * 3 / 4).checked_div(each).unwrap_or(u64::MAX);
        let fighters = room(budget.max_particles, particles).min(room(budget.max_ribbon_points, points));
        self.ribbon_fighters = usize::try_from(fighters).unwrap_or(usize::MAX).min(FOOTED);
    }

    /// One step's strips: see [`Self::set_ribbons`]. A fighter's strips follow its middle; a fighter that's gone
    /// keeps them until they're refused or stopped, and no fighter after it takes its place, so the load never passes
    /// its sizing. Allocates nothing.
    #[cfg(any(test, feature = "dev"))]
    fn lay_ribbons(&mut self, sim: &Simulation) {
        let Some(effects) = self.ribbons else { return };
        let middle = |actor: &ActorView| actor.position + Vec3::Y;
        let first = sim.actors().next().map(|actor| middle(&actor));
        let mut actors = sim.actors().take(self.ribbon_fighters).peekable();
        while let Some(actor) = actors.next() {
            let at = middle(&actor);
            let Some(next) = actors.peek().map(middle).or(first) else { return };
            let place = match self.ribboned.iter().position(|(laid, _)| *laid == actor.id) {
                Some(place) => place,
                None if self.ribboned.len() < self.ribbon_fighters => {
                    self.ribboned.push((actor.id, [None; 2]));
                    self.ribboned.len() - 1
                }
                None => continue,
            };
            let placements =
                [sapphire_vfx::Placement::at(at), sapphire_vfx::Placement::at(at).with_target(next)];
            let (_, handles) = &mut self.ribboned[place];
            for ((handle, effect), placement) in handles.iter_mut().zip(effects).zip(placements) {
                match *handle {
                    Some(laid) if self.world.is_playing(laid) => self.world.set_placement(laid, placement),
                    _ => *handle = self.world.spawn(effect, owner_of(actor.id), placement),
                }
            }
        }
    }

    /// Lays the shipped mesh particles on the fight's first fighters from now on, or stops them (M6 N7, a dev build's
    /// `--vfx-mesh-particles on`): `ice_shards` bursting at each one's middle and `petal_burst` rising at its feet,
    /// each on the fighter's own clock and laid again as it ends, so the fight's mesh particles stand at the tier's
    /// cap beside its own effects: the `mesh-particles` probe's on against off. As many fighters as the tier's mesh
    /// particles hold, by the most each pair keeps alive (`EmitterDesc::most_alive`, 48), and three quarters of its
    /// particles, at most [`FOOTED`]: 5, 4, 2 and 1 down the tiers. A library without either lays none.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn set_mesh_particles(&mut self, on: bool) {
        self.loads.meshes = on;
        for (_, handles) in self.meshed.drain(..) {
            for handle in handles.into_iter().flatten() {
                self.world.stop(handle);
            }
        }
        let (library, budget) = (self.world.library(), self.world.budget());
        self.meshes = match (on, library.find("ice_shards"), library.find("petal_burst")) {
            (true, Some(ice), Some(petals)) => Some([ice, petals]),
            _ => None,
        };
        let (mut particles, mut meshes) = (0_u64, 0_u64);
        let emitters = self.meshes.iter().flatten().filter_map(|&id| library.effect(id));
        for emitter in emitters.flat_map(|effect| &effect.emitters) {
            let alive = emitter.most_alive().unwrap_or(0);
            particles = particles.saturating_add(alive);
            meshes = meshes.saturating_add(if emitter.render.is_mesh() { alive } else { 0 });
        }
        let room = |cap: u64, each: u64| cap.checked_div(each).unwrap_or(u64::MAX);
        let fighters = room(u64::from(budget.max_mesh_particles), meshes)
            .min(room(u64::from(budget.max_particles) * 3 / 4, particles));
        self.mesh_fighters = usize::try_from(fighters).unwrap_or(usize::MAX).min(FOOTED);
    }

    /// One step's mesh particles: see [`Self::set_mesh_particles`]. A fighter's follow it while they play, and are
    /// laid again where it is once they end; a fighter that's gone keeps its own until they end, and no fighter
    /// after it takes its place. Allocates nothing.
    #[cfg(any(test, feature = "dev"))]
    fn lay_mesh_particles(&mut self, sim: &Simulation) {
        let Some(effects) = self.meshes else { return };
        for actor in sim.actors().take(self.mesh_fighters) {
            let place = match self.meshed.iter().position(|(laid, _)| *laid == actor.id) {
                Some(place) => place,
                None if self.meshed.len() < self.mesh_fighters => {
                    self.meshed.push((actor.id, [None; 2]));
                    self.meshed.len() - 1
                }
                None => continue,
            };
            let placements = [actor.position + Vec3::Y, actor.position].map(sapphire_vfx::Placement::at);
            let (_, handles) = &mut self.meshed[place];
            for ((handle, effect), placement) in handles.iter_mut().zip(effects).zip(placements) {
                match *handle {
                    Some(laid) if self.world.is_playing(laid) => self.world.set_placement(laid, placement),
                    _ => *handle = self.world.spawn(effect, owner_of(actor.id), placement),
                }
            }
        }
    }

    /// Lays the shipped lit effect on the fight's first fighters from now on, or stops it (M6 N13, a dev build's
    /// `--vfx-lights on|off`): `fireball_glow` at each one's middle on its own clock, following it and laid again as
    /// each burns out, on one more fighter than the tier's cap on effects' lights (5, 5, 3 and 1), so the cap stands
    /// full and refuses one each frame a fireball burns: the `effect-lights` probe's load. A library without it lays
    /// none.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn set_lit(&mut self, on: bool) {
        self.loads.lit = on;
        for (_, handle) in self.lit_laid.drain(..) {
            if let Some(handle) = handle {
                self.world.stop(handle);
            }
        }
        self.lit = on.then(|| self.world.library().find("fireball_glow")).flatten();
        self.lit_fighters = (self.world.budget().max_lights as usize + 1).min(FOOTED);
    }

    /// One step's lit load: see [`Self::set_lit`]. Allocates nothing.
    #[cfg(any(test, feature = "dev"))]
    fn lay_lit(&mut self, sim: &Simulation) {
        let Some(fireball) = self.lit else { return };
        lay_on(&mut self.world, sim, (fireball, self.lit_fighters), &mut self.lit_laid);
    }

    /// Lays the shipped bending effect on the fight's first fighters from now on, or stops it (M6 N13, a dev build's
    /// `--vfx-bends on|off`): `heat_haze` at each one's middle on its own clock, following it, on one more fighter
    /// than the tier's cap on particles' bends has room for. Each haze holds 26 places under the cap, the most
    /// rounds it keeps alive (`Effect::most_bending`), of which about 20 live at once, so the cap admits 2, 2, 1 and
    /// none of 3, 3, 2 and none (64, 64, 32 and 0): about 40, 40 and 20 bends drawn, and one haze waiting, counted.
    /// The `sprite-bends` probe's load. A library without it lays none.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn set_hazy(&mut self, on: bool) {
        self.loads.hazy = on;
        for (_, handle) in self.hazy_laid.drain(..) {
            if let Some(handle) = handle {
                self.world.stop(handle);
            }
        }
        let library = self.world.library();
        self.hazy = on.then(|| library.find("heat_haze")).flatten();
        let places = self.hazy.and_then(|haze| library.effect(haze)).map_or(0, |haze| haze.most_bending());
        let cap = u64::from(self.world.budget().max_sprite_bends);
        self.hazy_fighters =
            if cap == 0 || places == 0 { 0 } else { (cap / places + 1).min(FOOTED as u64) as usize };
    }

    /// One step's bending load: see [`Self::set_hazy`]. Allocates nothing.
    #[cfg(any(test, feature = "dev"))]
    fn lay_hazy(&mut self, sim: &Simulation) {
        let Some(haze) = self.hazy else { return };
        lay_on(&mut self.world, sim, (haze, self.hazy_fighters), &mut self.hazy_laid);
    }

    /// Where the camera's eye is for the frames from now on, which each effect's level by distance is measured from
    /// (M6 N10, `VfxWorld::set_eye`): a far enemy's skills thin, and effects on the party's own clocks never do.
    pub(crate) fn set_eye(&mut self, eye: Vec3) {
        self.world.set_eye(Some(eye));
    }

    /// Writes the effects to `frame`, `alpha` of the way from the step before the latest to the latest,
    /// with the time this frame's steps and the write took.
    pub(crate) fn write(&mut self, frame: &mut VfxFrame, alpha: f32) {
        let stopwatch = Stopwatch::start();
        self.world.write_frame(frame, alpha);
        frame.stats.simulation = self.stepping + stopwatch.elapsed();
        self.stepping = Duration::ZERO;
    }

    /// What this frame's steps asked of the audio system. Whether one was held is [`FightShow`](crate::fight::FightShow)'s
    /// to say.
    pub(crate) fn sounds(&self) -> CueSounds<'_> {
        CueSounds {
            requests: self.dispatcher.sounds(),
            lines: self.dispatcher.lines(),
            speech: None,
            emitters: &self.emitters,
            held: false,
            controlled: self.controlled,
            world_time_scale: self.world_time_scale,
            started_over: self.started_over,
            music_phase: self.music_phase,
            boss_phase: self.boss_phase,
            paused: false,
            ground: None,
            parameters: sapphire_audio::FrameParameters::NONE,
        }
    }

    /// Ends the frame's steps, `dt` real seconds after the last frame's, for a frame drawn at `alpha`:
    /// forgets its sounds, tells `rumble` what changed, and returns where its shakes turn and move the
    /// view, having played them by `view_dt`, which a pause holds at zero. A pad's rumble runs on: it's in
    /// the player's hands, not on the screen.
    pub(crate) fn end_frame(
        &mut self,
        dt: f32,
        view_dt: f32,
        alpha: f32,
        rumble: &mut dyn RumbleSink,
    ) -> (Vec3, Vec3) {
        self.dispatcher.end_frame(dt, rumble);
        self.started_over = false;
        self.captions.advance(view_dt);
        self.shakes.stack.advance(view_dt, behind_latest(alpha));
        self.shakes.stack.sample(&self.shakes.tuning.shakes)
    }

    /// The fight's voice lines still to be read, oldest first, [`CAPTION_LINES`] at most: each up for as long
    /// as it's heard and [`CAPTION_TAIL`] more, or [`UNHEARD_CAPTION_SECONDS`] if nothing hears it, of the view's
    /// time after it's said, so a pause holds them.
    pub(crate) fn captions(&self) -> impl Iterator<Item = Captioned<'_>> {
        self.captions.shown()
    }

    /// The lines this frame's audio started, after its update and before [`Self::end_frame`] (M6 U14): how long
    /// the captions of the lines this frame's steps said stay up. A frame not told keeps them up for
    /// [`UNHEARD_CAPTION_SECONDS`].
    pub(crate) fn hear_lines(&mut self, heard: &[HeardLine]) {
        self.captions.hear(heard);
    }

    /// The player's shake setting, 0 to 1: the shakes this plays on a view of its own, and every rumble.
    pub(crate) fn set_shake(&mut self, share: f32) {
        self.shakes.stack.set_setting(share);
        self.dispatcher.set_rumble_setting(share);
    }

    /// Stops any rumble at once: the app lost focus or the foreground.
    pub(crate) fn stop_rumble(&mut self, rumble: &mut dyn RumbleSink) {
        self.dispatcher.stop_rumble(rumble);
    }

    pub fn stats(&self) -> CueStats {
        self.dispatcher.stats()
    }

    /// The cut-ins this frame's steps and timeline asked for (M5 L10), until the frame ends.
    pub(crate) fn cutin_requests(&self) -> &[sapphire_cues::CutInRequest] {
        self.dispatcher.cutins()
    }

    /// Notes a cut-in's panel, `seconds` long from now, as a flash let through (M6 N15), so a screen flash of the
    /// table's near it is held as near any, and the ultimate's own within its second.
    pub(crate) fn note_cutin(&mut self, seconds: f32) {
        self.dispatcher.note_cutin(seconds);
    }

    /// Asks the flash limiter for an ordinary flash from outside the table, `seconds` long from now: a lightning
    /// strike's (M6 Z3, [`sapphire_cues::CueDispatcher::admit_flash`]).
    pub(crate) fn admit_flash(&mut self, seconds: f32) -> bool {
        self.dispatcher.admit_flash(seconds)
    }

    /// The names of the cut-ins its table's rows ask for, each once.
    pub(crate) fn cutin_names(&self) -> &[Box<str>] {
        self.dispatcher.cutin_names()
    }

    /// Plays `cue`, an audio cue, flat with this frame's sounds: a cut-in's (M5 L10).
    pub(crate) fn queue_flat_sound(&mut self, cue: sapphire_assets::AssetId) {
        self.dispatcher.queue_flat_sound(cue);
    }

    /// Gets ready for this many fighters, the player among them: see [`BladeTrails::stand_by`].
    pub(crate) fn stand_by(&mut self, fighters: usize) {
        self.trails.stand_by(fighters);
        self.emitters.reserve(fighters + MAX_RUBS);
        self.dispatcher.stand_by(fighters);
    }

    /// A new fight: what the last one set going ends here, rather than playing out over ground its
    /// actors have left. Every screen effect goes, `--post-effect`'s among them. A rumble stops at the
    /// next [`Self::end_frame`], which has a pad to tell, and sounds at the audio system's next update,
    /// which [`Self::sounds`] tells, along with any the last fight had yet to start.
    pub(crate) fn start_over(&mut self, screen: &mut EffectStack) {
        self.world.start_over();
        self.trails.start_over();
        self.shakes.stack = ShakeStack::new(SEED);
        self.dispatcher.start_over();
        self.marks.start_over();
        self.rubs = PropRubs::default();
        self.emitters.clear();
        self.controlled = None;
        self.world_time_scale = 1.0;
        self.presented = None;
        self.music_phase = None;
        self.boss_phase = None;
        self.started_over = true;
        self.captions.clear();
        screen.start_over();
    }

    /// Takes `presets`, or says why not: the table names a preset they don't have. Nothing changes then,
    /// and the caller keeps its presets too.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn take_presets(&mut self, presets: &ScreenLibrary) -> Result<(), CueTableError> {
        self.dispatcher.resolve(&self.table, self.world.library(), presets, &self.shakes.tuning)
    }

    /// Takes new effects, or says why not: the table names one they don't have. Every effect playing ends,
    /// since their places in the library may have moved, and a sword trail begins again at the next cut.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn take_effects(
        &mut self,
        effects: VfxLibrary,
        presets: &ScreenLibrary,
    ) -> Result<(), CueTableError> {
        self.dispatcher.resolve(&self.table, &effects, presets, &self.shakes.tuning)?;
        self.trails.take_effects(&effects);
        self.world.set_library(effects);
        self.refresh_loads();
        Ok(())
    }

    /// After the world clears its old handles, resolve every active load and size it again against
    /// the new emitter counts and the current tier, before the renderer asks what can play.
    #[cfg(any(test, feature = "dev"))]
    fn refresh_loads(&mut self) {
        self.set_heavy(self.loads.heavy);
        self.set_ribbons(self.loads.ribbons);
        self.set_mesh_particles(self.loads.meshes);
        self.set_lit(self.loads.lit);
        self.set_hazy(self.loads.hazy);
    }

    /// Takes new camera tuning, or says why not: the table names a shake it doesn't have. A shake's ID is
    /// its place in the tuning's list, so the table's are resolved again, through the dispatcher's one
    /// route for that. Shakes playing finish as they were fired.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn take_camera_tuning(
        &mut self,
        tuning: CameraTuning,
        presets: &ScreenLibrary,
    ) -> Result<(), CueTableError> {
        self.dispatcher.resolve(&self.table, self.world.library(), presets, &tuning)?;
        self.shakes.tuning = tuning;
        Ok(())
    }

    /// Takes a new table, or says why not: it names what its libraries don't have, or a sound that wasn't
    /// loaded as the app started, which would otherwise be dropped each time it fired.
    #[cfg(any(test, feature = "dev"))]
    pub(crate) fn take_table(
        &mut self,
        table: CueTable,
        presets: &ScreenLibrary,
    ) -> Result<(), CueTableError> {
        table.check_sounds(&self.loaded_sounds)?;
        self.dispatcher.resolve(&table, self.world.library(), presets, &self.shakes.tuning)?;
        self.table = table;
        Ok(())
    }
}

/// Where `actor` stands for its cues, and the face a blow's light keeps clear of (M6 N15). On one character's stage,
/// at `stand`, everyone stands where the character does, as tall as they are, with the character's face. In a fight the
/// player's side has faces, each as high as its own body; a foe takes a blow where it lands. Only there has anyone a
/// side (M6 W27): the one character shows every blow, landed or taken, so it plays the rows that name none.
fn standing(sim: &Simulation, actor: ActorId, stand: Option<Vec3>) -> Option<Stand> {
    let at = Stand::of(sim, actor);
    match stand {
        Some(feet) => {
            let at = at.map_or(Stand::standing(feet, 0.0, 0.0), |at| at.moved_to(feet));
            Some(at.with_face(CHARACTER_TOP))
        }
        None => at.map(|at| {
            let at = at.on_side(Elements::side(sim, actor));
            match Elements::ours(sim, actor) {
                true => at.with_face(at.crown.y - at.feet.y),
                false => at,
            }
        }),
    }
}

/// `event` on the scene's character: a hit lands where it would on its target's own surface, with the
/// target turned to face the way the character does. See the [module docs](self).
fn on_stage(event: CueEvent, sim: &Simulation, stand: Vec3) -> CueEvent {
    let moved = |mut hit: HitCue| {
        if let Some(target) = sim.actor(hit.target) {
            let turn = Quat::from_rotation_y(-target.yaw);
            hit.point = stand + (turn * (hit.point - target.position)) * ON_THE_CHARACTER;
            hit.normal = turn * hit.normal;
        }
        hit
    };
    let about = match event.about {
        About::Nothing => About::Nothing,
        About::Hit(hit) => About::Hit(moved(hit)),
        About::Outcome(hit) => About::Outcome(moved(hit)),
        // The one character's stage has no props.
        about @ (About::PropHit(_) | About::PropLanded(_)) => about,
    };
    CueEvent { about, ..event }
}

/// Lays `effect` at the middle of each of the fight's first `fighters` on its own clock (a dev build's loads, M6
/// N13): following each as it moves, and laid again as it ends. `laid` holds each fighter's, at most `fighters`.
/// Allocates nothing once `laid` holds as many.
#[cfg(any(test, feature = "dev"))]
fn lay_on(
    world: &mut VfxWorld,
    sim: &Simulation,
    (effect, fighters): (sapphire_vfx::EffectId, usize),
    laid: &mut Vec<(ActorId, Option<sapphire_vfx::EffectHandle>)>,
) {
    for actor in sim.actors().take(fighters) {
        let placement = sapphire_vfx::Placement::at(actor.position + Vec3::Y);
        let place = match laid.iter().position(|(on, _)| *on == actor.id) {
            Some(place) => place,
            None if laid.len() < fighters => {
                laid.push((actor.id, None));
                laid.len() - 1
            }
            None => continue,
        };
        let (_, handle) = &mut laid[place];
        match *handle {
            Some(playing) if world.is_playing(playing) => world.set_placement(playing, placement),
            _ => *handle = world.spawn(effect, owner_of(actor.id), placement),
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_cues::Side;
    use sapphire_gameplay::{CueFrom, HitOutcome};
    use sapphire_moves::Weight;
    use sapphire_stage::audio::RUNNING;
    use sapphire_time::{SimDuration, SimTime};
    use sapphire_world::screen_effects::EffectKind;

    use super::*;

    /// Restarting at the same public tick must fire the new fight's cues and use its actors.
    #[test]
    fn restarting_at_the_same_tick_matches_a_fresh_show() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
        let (mut sim, _) = scenario.start(scenario.config).expect("sets up");
        for _ in 0..600 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            if sim.cues().any(|cue| cue.about.landed().is_some()) {
                break;
            }
        }
        assert!(sim.cues().any(|cue| cue.about.landed().is_some()), "the fixture reaches a hit");
        let screen = || EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let (mut old_screen, mut fresh_screen) = (screen(), screen());
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let mut fresh = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        show.prepare(&sim);
        fresh.prepare(&sim);
        let fire = |show: &mut CueShow, screen: &mut EffectStack, stand| {
            show.step(&sim, screen, &presets, Mat4::IDENTITY, CueStage::OneCharacter { stand });
        };
        fire(&mut show, &mut old_screen, Vec3::ZERO);
        assert!(!show.sounds().requests.is_empty(), "the old fight published sound");
        show.start_over(&mut old_screen);
        assert!(show.sounds().emitters.is_empty(), "no positions from the old fight");
        assert!(show.sounds().requests.is_empty());
        assert!(old_screen.is_empty());
        fire(&mut show, &mut old_screen, Vec3::X);
        fire(&mut fresh, &mut fresh_screen, Vec3::X);
        assert_eq!(show.sounds().requests, fresh.sounds().requests);
        assert!(!show.sounds().requests.is_empty(), "the same tick fired again after reset");
        assert!(show.emitters.iter().all(|emitter| emitter.position == Vec3::X));
        let (mut a, mut b) = (VfxFrame::default(), VfxFrame::default());
        show.write(&mut a, 1.0);
        fresh.write(&mut b, 1.0);
        assert!(!a.is_empty(), "the hit made effects");
        assert_eq!(a.sprites, b.sprites, "the reset uses the original random stream");
        assert_eq!(a.ribbon_points, b.ribbon_points);
        assert_eq!(old_screen.resolve(1.0), fresh_screen.resolve(1.0));
        for _ in 0..2 {
            assert_eq!(
                show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ()),
                fresh.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ())
            );
        }
    }

    /// The heavy load (M6 N10; the presets since N11) alone, no cue firing, on every tier on the suite's fight of 15
    /// (a fighter's preset a step is lighter than N10's skills, so the arena's two fill no cap): it never takes more
    /// than three quarters of combat's effects, stops laying once three quarters of the particles are live, and still
    /// fills at least half of them; off, it lays nothing more.
    #[test]
    fn the_heavy_load_stops_laying_at_three_quarters_of_its_caps() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, crate::arena::THREE_KINDS_SCENARIO).expect("listed");
        let (sim, _) = scenario.start(scenario.config).expect("sets up");
        // Whether some tier's load reached its mesh particles' line, and its ribbon points': so the line is met, and
        // laying stopped there is what held it.
        let mut reached = (false, false);
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let mut show = CueShow::new(budget, &presets).expect("resolves");
            show.set_heavy(true);
            assert_eq!(show.heavy.len(), heavy_effects().count(), "the shipped library has every one");
            let (mut most, mut frame) = ((0, 0), VfxFrame::default());
            for _ in 0..600 {
                let before = show.world.stats();
                show.lay_heavy(&sim);
                let after = show.world.stats();
                if after.effects > before.effects {
                    assert!(before.particles < budget.max_particles * 3 / 4, "laid past the particles' line");
                    let lines = (budget.max_mesh_particles * 3 / 4, budget.max_ribbon_points * 3 / 4);
                    assert!(
                        before.mesh_particles < lines.0,
                        "laid past the mesh particles' line: {before:?}"
                    );
                    assert!(before.ribbon_points < lines.1, "laid past the ribbon points' line: {before:?}");
                }
                show.advance_held(1.0 / 60.0);
                show.write(&mut frame, 1.0);
                let wrote = show.world.stats();
                most = (most.0.max(after.effects), most.1.max(wrote.particles));
                reached.0 |= wrote.mesh_particles >= budget.max_mesh_particles * 3 / 4;
                reached.1 |= wrote.ribbon_points >= budget.max_ribbon_points * 3 / 4;
            }
            assert!(most.0 > 0 && most.0 <= budget.max_effects * 3 / 4, "{most:?} of {budget:?}");
            assert!(most.1 >= budget.max_particles / 2, "{most:?} of {budget:?}");
            show.set_heavy(false);
            assert!(show.heavy.is_empty());
        }
        assert!(reached.0 && reached.1, "some tier's load reaches each line: {reached:?}");
    }

    /// A show declares only what it can play (M6 N11): the shipped library holds the presets' banded light and
    /// `drift_motes`' stateless motes, which no row of the shipped table plays, so the fight that ships builds neither
    /// family; its rows' meshes, decals and bends it does. The heavy load, set before the declaration, adds the
    /// presets' families, and set off again takes them away; the lit and bending loads (M6 N13) likewise.
    #[test]
    fn a_show_declares_only_what_it_can_play() {
        let presets = ScreenLibrary::default_effects();
        let mut show = CueShow::new(VfxBudget::DESKTOP_HIGH, &presets).expect("resolves");
        let library = show.world.library();
        assert!(library.has_banded() && library.has_stateless(), "the shipped library holds both");
        let playable = show.playable().expect("the rows and trails play");
        assert!(!playable.has_banded() && !playable.has_stateless(), "no row plays them");
        assert!(playable.find("blade_trail").is_some(), "the trails play");
        assert!(playable.find("dash_streak").is_none() && playable.find("drift_motes").is_none());
        assert!(
            playable.find("impact_spark").is_some() && playable.find("crit_burst").is_some(),
            "N15's rows"
        );
        assert!(playable.find("slash_crescent").is_some(), "the ultimate's landing (M6 W27)");
        assert!(playable.has_decals() && playable.has_distortion() && playable.has_meshes(), "the rows' own");
        // Each family past the sprites' own that a fight's inventory declares (`FightShow::declare_pipelines`). Three
        // before combat's effects were redrawn in lines (M6 N15), shards and the ultimate's landing among them since.
        let families = [
            playable.has_meshes(),
            playable.has_sheets(),
            playable.has_banded(),
            playable.has_banded_meshes(),
            playable.has_banded_strips(),
            playable.has_stateless(),
            playable.has_decals(),
            playable.has_distortion(),
        ];
        assert_eq!(families.into_iter().filter(|&declared| declared).count(), 3, "{families:?}");
        // The fight that ships declares no more families since the world's effects were redrawn (M6 N16): their banded
        // breath, mesh leaves and stateless mist play in the world, never from a row, so none is playable here and the
        // three families above are N15's.
        let world = ["falling_leaf", "petal", "mist_bank", "fall_mist", "breath", "breath_faint"];
        assert!(world.iter().all(|name| playable.find(name).is_none()), "no row plays the world's effects");
        show.set_heavy(true);
        let heavy = show.playable().expect("the load plays");
        assert!(heavy.has_banded() && heavy.has_banded_meshes() && heavy.has_stateless(), "the presets'");
        assert!(heavy_effects().all(|name| heavy.find(name).is_some()));
        show.set_heavy(false);
        assert!(!show.playable().expect("the rows play").has_banded());
        // The lit and bending loads (M6 N13): what no row plays, declared while each is on.
        let loaded = |show: &CueShow| {
            let playable = show.playable().expect("the rows play");
            (playable.find("fireball_glow").is_some(), playable.find("heat_haze").is_some())
        };
        assert_eq!(loaded(&show), (false, false), "no row plays them");
        show.set_lit(true);
        show.set_hazy(true);
        assert_eq!(loaded(&show), (true, true), "the loads' own");
        show.set_lit(false);
        show.set_hazy(false);
        assert_eq!(loaded(&show), (false, false));
    }

    /// A show that can play nothing (no row names an effect, no trail in its library, no load on) declares no
    /// effect family (M6 N11), never its whole library's.
    #[test]
    fn a_show_that_plays_nothing_declares_no_family() {
        let presets = ScreenLibrary::default_effects();
        let silent =
            CueTable::from_ron(r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: []))"#)
                .expect("valid with no row");
        let trails = [crate::trails::PLAYER_TRAIL, crate::trails::WARRIOR_TRAIL];
        let shipped = VfxLibrary::default_effects();
        let untrailed = shipped.effects().iter().filter(|effect| !trails.contains(&effect.name.as_str()));
        let untrailed = VfxLibrary::new(untrailed.cloned().collect()).expect("valid without its trails");
        assert!(untrailed.has_banded() && untrailed.has_meshes(), "the library still holds families");
        let show =
            CueShow::with_table(silent, untrailed, VfxBudget::DESKTOP_HIGH, &presets).expect("resolves");
        assert!(show.playable().is_none(), "nothing to play, nothing declared");
    }

    /// The heavy load (M6 N11) takes no point from the fight's blade trails: a trail drawn each frame under the load
    /// on every tier, on the suite's fight of 15, draws every point it draws without it, the strips' points past the
    /// cap being the load's own, which a row with two thirds of Mobile-Low's points refuses some of.
    #[test]
    fn the_heavy_load_leaves_the_blade_trails_every_point() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, crate::arena::THREE_KINDS_SCENARIO).expect("listed");
        let (sim, _) = scenario.start(scenario.config).expect("sets up");
        let trail_points = |budget: VfxBudget, heavy: bool| {
            let mut show = CueShow::new(budget, &presets).expect("resolves");
            show.set_heavy(heavy);
            let blade = show.world.library().find("blade_trail").expect("shipped");
            let handle =
                show.world.spawn(blade, OwnerId(1), sapphire_vfx::Placement::default()).expect("spawned");
            let (mut drawn, mut frame) = (Vec::new(), VfxFrame::default());
            for step in 0..300 {
                show.lay_heavy(&sim);
                show.advance_held(1.0 / 60.0);
                let x = (step as f32 * 0.1).sin();
                show.world.sample_trail(handle, Vec3::new(x, 1.0, 0.0), Vec3::new(x, 2.0, 0.5), 0.0);
                show.write(&mut frame, 1.0);
                drawn.push(frame.stats.ribbon_points - frame.stats.strip_points);
            }
            (drawn, show.world.stats())
        };
        // Mobile-Low's particles run out before its points do, so a row with fewer points shows the cap met.
        let tight = VfxBudget { max_ribbon_points: 256, ..VfxBudget::MOBILE_LOW };
        for budget in [
            VfxBudget::DESKTOP_HIGH,
            VfxBudget::DESKTOP_LOW,
            VfxBudget::MOBILE_HIGH,
            VfxBudget::MOBILE_LOW,
            tight,
        ] {
            let (alone, _) = trail_points(budget, false);
            let (loaded, stats) = trail_points(budget, true);
            assert!(alone.iter().any(|&points| points > 0), "the trail draws");
            assert!(stats.ribbon_points > 0, "the load draws strips: {stats:?}");
            // There the strips meet the cap, so the trail kept its points where points were refused.
            if budget == tight {
                assert!(stats.dropped_ribbon_points > 0, "the load's strips meet the cap: {stats:?}");
            }
            assert_eq!(loaded, alone, "{budget:?}");
        }
    }

    /// The strips' load (M6 N6) alone: a ribbon and an arc on as many of the first fighters as three quarters of each
    /// tier's caps hold (12, 6, 4 and 2), laid once each and moved with them after, the arcs drawing to the next one;
    /// its particles and strip points stay under three quarters of their caps, on the suite's fight of 15 (every tier's
    /// whole count laid); off, they stop and nothing more is laid.
    #[test]
    fn the_strips_load_lays_a_ribbon_and_an_arc_within_its_tiers_caps() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, crate::arena::THREE_KINDS_SCENARIO).expect("listed");
        let (sim, _) = scenario.start(scenario.config).expect("sets up");
        assert!(sim.actors().len() >= 12, "a fight of {}", sim.actors().len());
        let tiers = [
            (VfxBudget::DESKTOP_HIGH, 12),
            (VfxBudget::DESKTOP_LOW, 6),
            (VfxBudget::MOBILE_HIGH, 4),
            (VfxBudget::MOBILE_LOW, 2),
        ];
        for (budget, laid) in tiers {
            let mut show = CueShow::new(budget, &presets).expect("resolves");
            show.set_ribbons(true);
            assert!(show.ribbons.is_some(), "the shipped library has both");
            assert_eq!(show.ribbon_fighters, laid, "{budget:?}");
            let fighters = laid as u32;
            let mut frame = VfxFrame::default();
            for _ in 0..240 {
                show.lay_ribbons(&sim);
                show.advance_held(1.0 / 60.0);
                show.world.write_frame(&mut frame, 1.0);
                let stats = frame.stats;
                assert!(stats.particles <= budget.max_particles * 3 / 4, "{budget:?}: {stats:?}");
                assert!(stats.strip_points <= budget.max_ribbon_points * 3 / 4, "{budget:?}: {stats:?}");
                assert_eq!(stats.dropped_ribbon_points, 0, "{budget:?}");
            }
            assert_eq!(show.ribboned.len(), laid, "{budget:?}");
            assert_eq!(show.world.stats().effects, 2 * fighters, "laid once each");
            assert!(fighters < 2 || frame.stats.strips > fighters, "{:?}", frame.stats);
            show.set_budget(budget);
            assert_eq!(show.ribboned.len(), laid);
            for next in [VfxBudget::MOBILE_LOW, VfxBudget::DESKTOP_HIGH, budget] {
                let mut fresh = CueShow::new(next, &presets).unwrap();
                fresh.set_ribbons(true);
                fresh.lay_ribbons(&sim);
                show.set_budget(next);
                show.lay_ribbons(&sim);
                assert_eq!(show.ribboned.len(), fresh.ribboned.len());
                assert_eq!(show.world.stats().effects, fresh.world.stats().effects);
                assert!(show.lit.is_none() && show.meshes.is_none() && show.hazy.is_none());
            }
            show.set_ribbons(false);
            show.lay_ribbons(&sim);
            assert!(show.ribbons.is_none() && show.ribboned.is_empty());
            for _ in 0..120 {
                show.advance_held(1.0 / 60.0);
            }
            assert_eq!(show.world.stats().effects, 0, "stopped, they end");
        }
    }

    /// The mesh particles' load (M6 N7) alone: the ice and the petals on as many of the first fighters as each tier's
    /// mesh particles hold (5, 4, 2 and 1), laid again as they end; the mesh particles stay at or under the cap and
    /// none is dropped, and they reach it; off, they stop and nothing more is laid.
    #[test]
    fn the_mesh_particles_load_fills_its_tiers_cap() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, crate::arena::THREE_KINDS_SCENARIO).expect("listed");
        let (sim, _) = scenario.start(scenario.config).expect("sets up");
        let tiers = [
            (VfxBudget::DESKTOP_HIGH, 5),
            (VfxBudget::DESKTOP_LOW, 4),
            (VfxBudget::MOBILE_HIGH, 2),
            (VfxBudget::MOBILE_LOW, 1),
        ];
        for (budget, laid) in tiers {
            let mut show = CueShow::new(budget, &presets).expect("resolves");
            show.set_mesh_particles(true);
            assert!(show.meshes.is_some(), "the shipped library has both");
            assert_eq!(show.mesh_fighters, laid, "{budget:?}");
            let (mut frame, mut most) = (VfxFrame::default(), 0);
            for _ in 0..240 {
                show.lay_mesh_particles(&sim);
                show.advance_held(1.0 / 60.0);
                show.world.write_frame(&mut frame, 1.0);
                let stats = frame.stats;
                assert!(stats.mesh_particles <= budget.max_mesh_particles, "{budget:?}: {stats:?}");
                assert_eq!((stats.dropped_mesh_particles, stats.dropped_particles), (0, 0), "{budget:?}");
                most = most.max(stats.mesh_particles);
            }
            assert_eq!(most, 48 * laid as u32, "{budget:?}: every pair whole at once");
            assert_eq!(show.meshed.len(), laid, "{budget:?}");
            show.set_mesh_particles(false);
            show.lay_mesh_particles(&sim);
            assert!(show.meshes.is_none() && show.meshed.is_empty());
            for _ in 0..180 {
                show.advance_held(1.0 / 60.0);
            }
            assert_eq!(show.world.stats().effects, 0, "stopped, they end");
        }
    }

    /// The bending load (M6 N13): the haze on one more fighter than each tier's cap on particles' bends has room for,
    /// each holding its most alive (25 rounds) as its places, so the cap admits all but the last whole and draws
    /// no more than their places; Mobile-Low lays none; off, they stop.
    #[test]
    fn the_hazy_load_holds_each_tiers_cap_on_particles_bends() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, crate::arena::THREE_KINDS_SCENARIO).expect("listed");
        let (sim, _) = scenario.start(scenario.config).expect("sets up");
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let mut show = CueShow::new(budget, &presets).expect("resolves");
            show.set_hazy(true);
            assert!(show.hazy.is_some(), "the shipped library has it");
            let mut frame = VfxFrame::default();
            for _ in 0..150 {
                show.lay_hazy(&sim);
                show.advance_held(1.0 / 60.0);
            }
            show.world.write_frame(&mut frame, 1.0);
            let library = show.world.library();
            let places =
                library.effect(show.hazy.expect("laid")).expect("its effect").most_bending() as usize;
            assert_eq!(places, 26, "12 rounds a second, living at most 2 s and a step, and one more");
            let cap = budget.max_sprite_bends as usize;
            let admitted = cap / places;
            let laid = if cap == 0 { 0 } else { admitted + 1 };
            assert_eq!(show.hazy_laid.len(), laid, "{budget:?}");
            let stats = frame.stats;
            assert_eq!(stats.reserved_sprite_bends as usize, admitted * places, "{budget:?}");
            assert!(frame.sprite_bends.len() <= admitted * places, "{budget:?}: {stats:?}");
            // Every admitted haze draws, and the one waiting is counted as it plays.
            let mut owners = frame.owners.sprite_bends.clone();
            owners.sort_unstable();
            owners.dedup();
            assert_eq!(owners.len(), admitted, "{budget:?}");
            assert_eq!(stats.dropped_sprite_bends > 0, cap > 0, "{budget:?}: {stats:?}");
            show.set_hazy(false);
            assert!(show.hazy.is_none() && show.hazy_laid.is_empty());
            for _ in 0..150 {
                show.advance_held(1.0 / 60.0);
            }
            show.world.write_frame(&mut frame, 1.0);
            assert!(frame.sprite_bends.is_empty(), "stopped, they fade");
        }
    }

    /// The lit load (M6 N13): a fireball on one more fighter than each tier's cap on effects' lights, laid again as
    /// each burns out, so the cap stands full and refuses the rest, Mobile-Low's every one; off, they stop.
    #[test]
    fn the_lit_load_holds_each_tiers_cap_on_effects_lights_full() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, crate::arena::THREE_KINDS_SCENARIO).expect("listed");
        let (sim, _) = scenario.start(scenario.config).expect("sets up");
        for budget in
            [VfxBudget::DESKTOP_HIGH, VfxBudget::DESKTOP_LOW, VfxBudget::MOBILE_HIGH, VfxBudget::MOBILE_LOW]
        {
            let mut show = CueShow::new(budget, &presets).expect("resolves");
            show.set_lit(true);
            assert!(show.lit.is_some(), "the shipped library has it");
            let laid = budget.max_lights + 1;
            let mut frame = VfxFrame::default();
            // Past a fireball's life, so each has been laid again. A fireball laid again lights from the step after
            // the last one's flame died, so for a step or two of each life the cap may stand a light short: it
            // stands full on nearly every step, refusing the rest.
            let mut full = 0;
            for _ in 0..120 {
                show.lay_lit(&sim);
                show.advance_held(1.0 / 60.0);
                show.world.write_frame(&mut frame, 1.0);
                let stats = frame.stats;
                assert!(
                    stats.lights <= budget.max_lights && stats.refused_lights <= 1,
                    "{budget:?}: {stats:?}"
                );
                assert_eq!(frame.lights.len(), stats.lights as usize, "{budget:?}");
                full += u32::from(stats.lights == budget.max_lights && stats.refused_lights == 1);
            }
            assert!(full >= 100, "{budget:?}: the cap stood full on {full} of 120 steps");
            assert_eq!(show.lit_laid.len(), laid as usize, "{budget:?}");
            show.set_lit(false);
            show.lay_lit(&sim);
            assert!(show.lit.is_none() && show.lit_laid.is_empty());
            for _ in 0..90 {
                show.advance_held(1.0 / 60.0);
            }
            show.world.write_frame(&mut frame, 1.0);
            assert!(frame.lights.is_empty(), "stopped, they burn out");
        }
    }

    /// The heavy load's stateless line (M6 N10): with three quarters of combat's stateless instances drawing (copies
    /// of the shipped `drift_motes`, since no heavy skill is stateless), it lays nothing; one fewer, it lays.
    #[test]
    fn the_heavy_load_stops_at_three_quarters_of_the_stateless_instances() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
        let (sim, _) = scenario.start(scenario.config).expect("sets up");
        let actor = sim.actors().next().expect("a fighter").id;
        for budget in [VfxBudget::DESKTOP_HIGH, VfxBudget::MOBILE_LOW] {
            let line = budget.max_stateless * 3 / 4;
            for (motes, lays) in [(line, false), (line - 1, true)] {
                let mut show = CueShow::new(budget, &presets).expect("resolves");
                let id = show.world.library().find("drift_motes").expect("shipped");
                for _ in 0..motes {
                    assert!(
                        show.world.spawn(id, owner_of(actor), sapphire_vfx::Placement::default()).is_some()
                    );
                }
                show.advance_held(1.0 / 60.0);
                show.write(&mut VfxFrame::default(), 1.0);
                assert_eq!(show.world.stats().stateless, motes, "{budget:?}");
                show.set_heavy(true);
                let before = show.world.stats().effects;
                show.lay_heavy(&sim);
                assert_eq!(show.world.stats().effects > before, lays, "{motes} of {budget:?}");
            }
        }
    }

    #[test]
    fn an_independent_simulation_at_the_same_tick_starts_fresh_cues() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
        let (mut previous, _) = scenario.start(scenario.config).expect("sets up");
        for _ in 0..600 {
            previous.step(&sapphire_gameplay::TickActions::NEUTRAL);
            if previous.cues().any(|cue| cue.about.landed().is_some()) {
                break;
            }
        }
        assert!(previous.cues().any(|cue| cue.about.landed().is_some()));
        let boundary = (previous.run(), previous.tick());
        let screen = || EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let (mut old_screen, mut fresh_screen) = (screen(), screen());
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let mut fresh = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        show.prepare(&previous);
        show.step(
            &previous,
            &mut old_screen,
            &presets,
            Mat4::IDENTITY,
            CueStage::OneCharacter { stand: Vec3::ZERO },
        );
        assert!(!show.sounds().requests.is_empty());
        drop(previous);

        let (mut replacement, _) = scenario.start(scenario.config).expect("sets up");
        for _ in 0..boundary.1 {
            replacement.step(&sapphire_gameplay::TickActions::NEUTRAL);
        }
        assert_ne!(replacement.run(), boundary.0);
        assert_eq!(replacement.tick(), boundary.1);
        fresh.prepare(&replacement);
        let fire = |show: &mut CueShow, screen: &mut EffectStack| {
            show.step(
                &replacement,
                screen,
                &presets,
                Mat4::IDENTITY,
                CueStage::OneCharacter { stand: Vec3::X },
            );
        };
        fire(&mut show, &mut old_screen);
        fire(&mut fresh, &mut fresh_screen);
        assert!(show.sounds().started_over);
        assert!(!show.sounds().requests.is_empty());
        assert_eq!(show.sounds().requests, fresh.sounds().requests);
        assert!(show.emitters.iter().all(|emitter| emitter.position == Vec3::X));
        let fired = show.stats();
        fire(&mut show, &mut old_screen);
        assert_eq!(show.stats(), fired, "the replacement's first cues fire exactly once");
        let (mut a, mut b) = (VfxFrame::default(), VfxFrame::default());
        show.write(&mut a, 1.0);
        fresh.write(&mut b, 1.0);
        assert!(!a.is_empty());
        assert_eq!(a.sprites, b.sprites);
        assert_eq!(a.ribbon_points, b.ribbon_points);
        assert_eq!(old_screen.resolve(1.0), fresh_screen.resolve(1.0));
    }

    #[test]
    fn a_rewound_simulation_clears_cues_without_an_arena() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
        let (mut previous, _) = scenario.start(scenario.config).expect("sets up");
        let (mut next, _) = scenario.start(scenario.config).expect("sets up");
        for _ in 0..140 {
            previous.step(&sapphire_gameplay::TickActions::NEUTRAL);
        }
        next.step(&sapphire_gameplay::TickActions::NEUTRAL);
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        show.step(
            &previous,
            &mut screen,
            &presets,
            Mat4::IDENTITY,
            CueStage::OneCharacter { stand: Vec3::X },
        );
        show.step(&next, &mut screen, &presets, Mat4::IDENTITY, CueStage::OneCharacter { stand: Vec3::Y });
        assert!(show.sounds().started_over);
        assert_eq!(show.presented, Some((next.run(), next.tick())));
        assert!(show.emitters.iter().all(|emitter| emitter.position == Vec3::Y));
        assert!(show.sounds().requests.is_empty(), "the first step has no old hit sounds");
        assert!(screen.is_empty(), "the old fight's screen effects are gone");
    }

    #[test]
    fn a_prepared_show_and_its_restart_do_not_allocate_in_a_step() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        assert!(sapphire_core::alloc::is_installed());
        let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
        let (mut sim, _) = scenario.start(scenario.config).expect("sets up");
        let presets = ScreenLibrary::default_effects();
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        show.prepare(&sim);
        for tick in 0..300 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
                if tick == 150 {
                    show.start_over(&mut screen);
                }
                let stage = CueStage::Actors {
                    director: None,
                    fighters: &[None; 2],
                    player_blade: false,
                    elements: Elements::default(),
                    props: None,
                };
                show.step(&sim, &mut screen, &presets, Mat4::IDENTITY, stage);
                let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
            });
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0, "presentation step {tick}");
            }
        }
    }

    #[test]
    fn preparing_a_larger_actor_pool_survives_effect_reload() {
        assert!(sapphire_core::alloc::is_installed());
        let small = Simulation::new(sapphire_gameplay::SimConfig { max_actors: 8, ..Default::default() });
        let large = Simulation::new(sapphire_gameplay::SimConfig { max_actors: 128, ..Default::default() });
        let presets = ScreenLibrary::default_effects();
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        show.prepare(&small);
        show.prepare(&large);
        assert!(show.emitters.capacity() >= 128);
        show.take_effects(VfxLibrary::default_effects(), &presets).expect("the same names");
        let ((), counts) = sapphire_core::alloc::count_in_scope(|| show.prepare(&large));
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0);
        }
    }

    #[test]
    fn a_fight_loads_the_named_library_before_resolving_its_rows() {
        let id = sapphire_assets::AssetId::from_bytes([7; 16]);
        let table = CueTable::from_ron(
            r#"(type: "sapphire::cues::CueTable", version: 1, data: (
            rows: [(cue: "hit_landed", effects: [(effect: "ember_hit")])]))"#,
        )
        .expect("a table");
        let fallback = CueShow::effects_for::<()>(&table, |_| panic!("no ID")).expect("built in");
        assert_eq!(fallback, VfxLibrary::default_effects());
        let table = table.with_effect_library(Some(id));
        assert_eq!(CueShow::effects_for(&table, Err).expect_err("missing asset"), id);
        let effects = CueShow::effects_for::<()>(&table, |asked| {
            assert_eq!(asked, id);
            let mut effects = fallback.effects().to_vec();
            let mut ember =
                effects.iter().find(|effect| effect.name == "cut_spark").expect("shipped").clone();
            ember.name = "ember_hit".into();
            effects.push(ember);
            Ok(VfxLibrary::new(effects).expect("custom"))
        })
        .expect("loads");
        let presets = ScreenLibrary::default_effects();
        let show = CueShow::with_table(table, effects, VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        assert!(show.playable().expect("a row").find("ember_hit").is_some());
    }

    #[test]
    fn edited_loads_match_a_fresh_fight_after_reordering_removal_and_a_tier_change() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, crate::arena::THREE_KINDS_SCENARIO).expect("listed");
        let (sim, _) = scenario.start(scenario.config).expect("sets up");
        let loaded = |library, budget| {
            let mut show = CueShow::with_table(sapphire_cues::default_table(), library, budget, &presets)
                .expect("resolves");
            show.set_heavy(true);
            show.set_ribbons(true);
            show.set_mesh_particles(true);
            show.set_lit(true);
            show.set_hazy(true);
            show
        };
        let high = VfxBudget::DESKTOP_HIGH;
        let mut show = loaded(VfxLibrary::default_effects(), high);
        show.lay_hazy(&sim);
        assert!(!show.hazy_laid.is_empty());
        let mut effects = show.world.library().effects().to_vec();
        effects.reverse();
        let haze = effects.iter_mut().find(|effect| effect.name == "heat_haze").expect("shipped");
        haze.emitters[0].spawn = sapphire_vfx::Spawn::Rate { per_second: 6.0, duration: 0.0 };
        let edited = VfxLibrary::new(effects.clone()).expect("valid");
        effects.retain(|effect| effect.name != "heat_haze");
        let absent = VfxLibrary::new(effects).expect("optional load removed");
        for library in [edited.clone(), absent, edited] {
            show.take_effects(library.clone(), &presets).expect("rows still resolve");
            assert!(show.hazy_laid.is_empty());
            for budget in [high, VfxBudget::MOBILE_HIGH] {
                show.set_budget(budget);
                let fresh = loaded(library.clone(), budget);
                assert_eq!(show.playable(), fresh.playable());
                assert_eq!(show.heavy, fresh.heavy);
                assert_eq!((show.ribbons, show.ribbon_fighters), (fresh.ribbons, fresh.ribbon_fighters));
                assert_eq!((show.meshes, show.mesh_fighters), (fresh.meshes, fresh.mesh_fighters));
                assert_eq!((show.lit, show.lit_fighters), (fresh.lit, fresh.lit_fighters));
                assert_eq!((show.hazy, show.hazy_fighters), (fresh.hazy, fresh.hazy_fighters));
            }
        }
        show.lay_hazy(&sim);
        assert!(!show.hazy_laid.is_empty(), "the missing name came back");
    }

    /// New effects reach what plays a fight's, as long as the table still finds its names.
    #[test]
    fn new_effects_are_taken_if_the_table_finds_its_names() {
        let presets = ScreenLibrary::default_effects();
        let shipped = VfxLibrary::default_effects;
        let mut show =
            CueShow::with_table(sapphire_cues::default_table(), shipped(), VfxBudget::DESKTOP_LOW, &presets)
                .expect("the shipped table finds them");
        show.take_effects(shipped(), &presets).expect("the same names");
        let without = VfxLibrary::from_ron(
            "(type: \"sapphire::vfx::EffectLibrary\", version: 1, data: (effects: [(name: \"other\", \
             emitters: [(name: \"flies\", spawn: Burst(count: 1), lifetime: (1.0, 1.0), \
             motion: (speed: (1.0, 1.0)), size: [(0.0, 0.1)], color: [(0.0, (1.0, 1.0, 1.0))])])]))",
        )
        .expect("valid");
        assert!(show.take_effects(without, &presets).is_err(), "the table's sparks are gone");
        assert!(show.world.library().find("hit_spark").is_some(), "and it keeps what it has");
    }

    /// A hit on the target's chest, a little off its middle, lands there on the character, whichever
    /// way and wherever the fight had the target stand.
    #[test]
    fn a_hit_lands_on_the_character_as_on_its_target() {
        let scenario =
            sapphire_gameplay::replay::find_scenario(&sapphire_gameplay::replay::SCENARIOS, "duel")
                .expect("a scenario");
        let (sim, cast) = scenario.start(scenario.config).expect("sets up");
        // The opponent stands 4 m along +Z, half a turn round, facing the player.
        let target = sim.actor(cast[1]).expect("there");
        assert!((target.yaw.abs() - std::f32::consts::PI).abs() < 1e-5);
        let event = CueEvent {
            from: CueFrom::Actor(cast[0]),
            cue: Name::new("hit_landed"),
            tick: 0,
            local_time: SimTime::ZERO,
            move_time: SimDuration::ZERO,
            about: About::Hit(HitCue {
                target: cast[1],
                hurtbox: 0,
                // In front of it, as it faces, a little to its left, and turned toward its front.
                point: target.position + Vec3::new(0.25, 1.4, -0.3),
                normal: Vec3::NEG_Z,
                weight: Weight::Heavy,
                damage: 1,
                poise: 1,
                hitstop: 1,
                outcome: HitOutcome::Flinched,
            }),
        };
        let stand = Vec3::new(1.0, 0.0, 2.0);
        let hit = on_stage(event, &sim, stand).about.landed().expect("still a hit");
        // The character faces +Z: its front is toward +Z.
        let on_it = stand + Vec3::new(-0.25, 1.4, 0.3) * ON_THE_CHARACTER;
        assert!(hit.point.abs_diff_eq(on_it, 1e-4), "{}", hit.point);
        assert!(hit.normal.abs_diff_eq(Vec3::Z, 1e-4), "{}", hit.normal);
    }

    /// A face is kept clear at its own height (M6 N15). On the look-dev character's stage that's where the top of the
    /// hurtbox a blow landed on maps to, so a blow at the very top of one counts as at the top of the face. In the arena
    /// it's the player's own body, and a foe has none.
    #[test]
    fn a_face_is_kept_clear_at_its_own_height() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let start = |name| {
            let scenario = find_scenario(&SCENARIOS, name).expect("listed");
            scenario.start(scenario.config).expect("sets up")
        };
        let (sim, cast) = start("duel");
        let feet = Vec3::new(1.0, 0.5, 2.0);
        for &actor in &cast {
            let body = Stand::of(&sim, actor).expect("there");
            assert!((body.crown.y - body.feet.y - HURTBOX_TOP).abs() < 1e-5, "{body:?}");
            let on_it = standing(&sim, actor, Some(feet)).expect("there");
            assert_eq!((on_it.feet, on_it.face), (feet, Some(CHARACTER_TOP)));
            let top = (body.crown - body.feet) * ON_THE_CHARACTER;
            assert!((top.y - CHARACTER_TOP).abs() < 1e-5 && (1.5..1.6).contains(&CHARACTER_TOP), "{top}");
        }
        let (sim, cast) = start("arena-fight");
        let (mut faces, mut foes) = (0, 0);
        for &actor in &cast {
            let at = standing(&sim, actor, None).expect("there");
            match at.face {
                // The player's capsule, 1.62 m.
                Some(top) => {
                    assert!((top - 1.62).abs() < 0.01, "{top}");
                    faces += 1;
                }
                None => foes += 1,
            }
            assert_eq!(at.face.is_some(), Elements::ours(&sim, actor));
        }
        assert!(faces == 1 && foes >= 1, "{faces} and {foes}");
    }

    #[test]
    fn a_cue_with_no_hit_is_left_as_it_is() {
        let scenario =
            sapphire_gameplay::replay::find_scenario(&sapphire_gameplay::replay::SCENARIOS, "duel")
                .expect("a scenario");
        let (sim, cast) = scenario.start(scenario.config).expect("sets up");
        let event = CueEvent {
            from: CueFrom::Actor(cast[0]),
            cue: Name::new("swing"),
            tick: 0,
            local_time: SimTime::ZERO,
            move_time: SimDuration::ZERO,
            about: About::Nothing,
        };
        assert_eq!(on_stage(event, &sim, Vec3::ONE), event);
    }

    #[test]
    fn the_controlled_emitter_follows_party_swaps() {
        use sapphire_gameplay::replay::{Player, Replay, SCENARIOS};

        let presets = ScreenLibrary::default_effects();
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let bytes = include_bytes!("../../../tests/replays/party-swap.sreplay");
        let mut player = Player::new(Replay::decode(bytes).unwrap(), &SCENARIOS).unwrap();
        let mut first = None;
        while player.step() {
            let sim = player.simulation();
            let stage = CueStage::Actors {
                director: None,
                fighters: &[],
                player_blade: false,
                elements: Elements::default(),
                props: None,
            };
            show.step(sim, &mut screen, &presets, Mat4::IDENTITY, stage);
            let own = emitter_of(sim.party().active().expect("an active party member"));
            assert_eq!(show.sounds().controlled, Some(own));
            if *first.get_or_insert(own) != own {
                return;
            }
            let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
        }
        panic!("the replay did not change the controlled fighter");
    }

    /// The cooper's yard, played as its script plays it: what its document says a prop is made of is what its sound is told.
    /// While the zone on stage is another one, none is heard, and a run that starts over keeps no loop.
    #[test]
    fn the_yards_props_sound_of_what_theyre_made_of() {
        use std::collections::BTreeSet;

        use sapphire_audio::{ParameterValue, SURFACE};
        use sapphire_gameplay::replay::{Recording, SCENARIOS, find_scenario, find_script};
        use sapphire_zone::{PropKind, SurfaceMap, Zone, ZoneDocument, ZoneGeometry};

        const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../content/zones/coopers_yard/");
        let read = |file: &str| std::fs::read_to_string(format!("{FOLDER}{file}")).expect("there");
        let document = ZoneDocument::from_ron(&read("coopers_yard.zone.ron")).expect("reads");
        let prop_kinds = (document.prop_kinds().into_iter())
            .map(|kind| PropKind::from_ron(&read(kind)).expect("reads"))
            .collect();
        let zone = document.cook(ZoneGeometry { prop_kinds, ..ZoneGeometry::default() }).expect("cooks");
        let bytes = zone.to_cooked().expect("writes");
        let made_of = &Zone::read(&bytes).expect("reads back").presentation.props;
        let surfaces = SurfaceMap::default().with_props(made_of);

        let scenario = find_scenario(&SCENARIOS, "coopers-yard").expect("listed");
        let script = find_script("coopers-yard").expect("listed");
        let presets = ScreenLibrary::default_effects();
        // What sounds of props the yard asked for in `ticks`, by what they say they're made of, and the most loops at once and
        // at the end.
        let play = |on_stage: bool, ticks: u32, show: &mut CueShow| {
            let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
            let mut run = Recording::new(scenario, scenario.config).expect("starts");
            let (mut kinds, mut most, mut loops) = (BTreeSet::new(), 0, 0);
            for tick in 1..=ticks {
                run.run_script(script, tick).expect("runs");
                let sim = run.simulation();
                let stage = CueStage::Actors {
                    director: None,
                    fighters: &[],
                    player_blade: false,
                    elements: Elements::default(),
                    props: on_stage.then_some(&surfaces),
                };
                show.step(sim, &mut screen, &presets, Mat4::IDENTITY, stage);
                let sounds = show.sounds();
                for request in sounds.requests {
                    if let Some(ParameterValue::Case(surface)) = request.parameters.get(SURFACE) {
                        kinds.insert(surface);
                    }
                }
                loops = sounds.emitters.len() - sim.actors().count();
                most = most.max(loops);
                let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
            }
            (kinds, most, loops)
        };
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        // Until the crate's being pushed.
        let named = |names: &[&str]| names.iter().map(|&name| Name::new(name)).collect::<BTreeSet<_>>();
        let (kinds, most, loops) = play(true, 150, &mut show);
        assert_eq!(kinds, named(&["wicker", "wood"]));
        assert!(most <= MAX_RUBS && loops > 0, "the crate slides still: {loops} of {most}");
        // Another run: nothing slides in its first step.
        assert_eq!(play(true, 1, &mut show).2, 0, "nothing of the last run's is left");

        let mut elsewhere = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        assert_eq!(play(false, 150, &mut elsewhere), (BTreeSet::new(), 0, 0));
    }

    /// In the arena a cue lands where the simulation has its actor, no shake goes near the orbit camera's
    /// stack while a director's on, and the sound is heard from there too.
    #[test]
    fn a_fights_cues_land_where_its_actors_are() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let run = |director: Option<&mut CameraDirector>| {
            let presets = ScreenLibrary::default_effects();
            let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
            let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
            let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
            let (mut sim, _) = scenario.start(scenario.config).expect("sets up");
            let mut director = director;
            for _ in 0..140 {
                sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
                let stage = CueStage::Actors {
                    director: director.as_deref_mut(),
                    fighters: &[],
                    player_blade: false,
                    elements: Elements::default(),
                    props: None,
                };
                show.step(&sim, &mut screen, &presets, Mat4::IDENTITY, stage);
            }
            let places: Vec<Vec3> = sim.actors().map(|actor| actor.position).collect();
            let heard: Vec<Vec3> = show.emitters.iter().map(|emitter| emitter.position).collect();
            assert_eq!(heard, places, "heard from where they stand");
            let stats = show.stats();
            assert!(stats.effects > 0 && stats.shakes > 0, "the overhead landed: {stats:?}");
            show
        };

        let mut director = CameraDirector::new(CameraTuning::default_tuning(), SEED).expect("it's good");
        let mut with_director = run(Some(&mut director));
        assert!(director.take_stats().shakes_fired > 0, "its shakes are the director's");
        let shaken = |show: &mut CueShow| {
            // A shake reads from where it begins on the frame it fires, and moves the view from the next.
            let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
            show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ())
        };
        assert_eq!(shaken(&mut with_director), (Vec3::ZERO, Vec3::ZERO));

        let mut plain = run(None);
        let moved = shaken(&mut plain);
        assert_ne!(moved, (Vec3::ZERO, Vec3::ZERO), "the plain view's shake");
        assert_eq!(plain.end_frame(1.0 / 60.0, 0.0, 1.0, &mut ()), moved, "a pause holds it");
        assert_ne!(
            plain.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ()),
            moved,
            "and it plays on from there"
        );
    }

    /// A fight with two kinds of enemy (M6 N15): on the step a blow lands, what it plays is in its striker's element,
    /// the player's, a warrior's and the captain's each seen.
    #[test]
    fn a_blows_effects_are_in_its_strikers_element() {
        use sapphire_gameplay::replay::{Player, Replay, SCENARIOS};

        let presets = ScreenLibrary::default_effects();
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let mut show = CueShow::new(VfxBudget::DESKTOP_HIGH, &presets).expect("resolves");
        let bytes = include_bytes!("../../../tests/replays/arena-captain.sreplay");
        let replay = Replay::decode(bytes).expect("reads");
        let kinds: Vec<_> = crate::combat::kinds_of_enemy_in(replay.scenario())
            .expect("its kinds")
            .into_iter()
            .enumerate()
            .map(|(place, kind)| crate::arena::StagedKind {
                set: kind.set,
                place,
                name: kind.name,
                boss: kind.boss,
            })
            .collect();
        assert!(kinds.len() > 1, "{kinds:?}");
        let elements = Elements { kinds: &kinds, ..Elements::default() };
        let mut player = Player::new(replay, &SCENARIOS).expect("recorded on these");
        let mut seen = Vec::new();
        while player.step() {
            let sim = player.simulation();
            let stage = CueStage::Actors {
                director: None,
                fighters: &[],
                player_blade: false,
                elements,
                props: None,
            };
            show.step(sim, &mut screen, &presets, Mat4::IDENTITY, stage);
            let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
            let mut frame = VfxFrame::default();
            show.write(&mut frame, 1.0);
            for cue in sim.cues().filter(|cue| cue.about.hit_behind().is_some()) {
                let by = cue.from.actor().expect("an actor's");
                let tint = elements.tint(sim, by);
                let in_it =
                    |color: Vec3| color.length() > 0.0 && color.normalize().dot(tint.normalize()) > 0.9999;
                assert!(
                    frame.sprites.iter().any(|sprite| in_it(sprite.color)),
                    "{by:?} at {}: nothing in {tint}",
                    sim.tick()
                );
                if !seen.contains(&tint) {
                    seen.push(tint);
                }
            }
        }
        assert!(seen.len() >= 3, "the player's and two kinds of foe's: {seen:?}");
    }

    /// Whose blow it is, in a recorded fight (M6 W27). Played to the player's fall with a foe's blows alone landing:
    /// every one tints the frame's edge or is held, none draws lines, ink or a split, and the fall drains the world's
    /// colour and no more. Played to the player's win: the finish still takes the world to ink.
    #[test]
    fn a_blow_taken_and_a_fall_never_play_the_ink_and_a_finish_does() {
        use sapphire_gameplay::replay::{Player, Replay, SCENARIOS};

        let presets = ScreenLibrary::default_effects();
        // The kinds that played, by whose hit or fall was the step's, and whether our side and theirs fell.
        let play = |bytes: &[u8]| {
            let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
            let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
            let mut player =
                Player::new(Replay::decode(bytes).expect("reads"), &SCENARIOS).expect("recorded");
            let (mut kinds, mut fell) = ([Vec::new(), Vec::new()], [false; 2]);
            while player.step() {
                let sim = player.simulation();
                let stage = CueStage::Actors {
                    director: None,
                    fighters: &[],
                    player_blade: false,
                    elements: Elements::default(),
                    props: None,
                };
                screen.clear();
                show.step(sim, &mut screen, &presets, Mat4::IDENTITY, stage);
                let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
                let mut on = [false; 2];
                for cue in sim.cues() {
                    let by = cue.from.actor().expect("an actor's");
                    let hit = cue.about.hit_behind();
                    let subject = hit.map_or(by, |hit| hit.target);
                    let theirs = usize::from(Elements::side(sim, subject) != Some(Side::Ours));
                    on[theirs] |= hit.is_some();
                    fell[theirs] |= cue.cue == Name::new("defeated");
                }
                // A step with both sides hit tells nothing apart.
                if on[0] != on[1] {
                    kinds[usize::from(on[1])].extend(screen.playing().map(|layer| layer.kind));
                }
            }
            (kinds, fell)
        };
        let edge = [EffectKind::Vignette, EffectKind::Desaturation];
        let ([ours, _], fell) = play(include_bytes!("../../../tests/replays/arena-fight-still.sreplay"));
        assert!(ours.contains(&EffectKind::Vignette), "{ours:?}");
        assert!(ours.iter().all(|kind| edge.contains(kind)), "{ours:?}");
        assert!(!fell[0] || ours.contains(&EffectKind::Desaturation), "{ours:?}");
        let ([ours, theirs], fell) = play(include_bytes!("../../../tests/replays/arena-fight-won.sreplay"));
        assert!(fell[1] && theirs.contains(&EffectKind::Duotone), "{fell:?} {theirs:?}");
        assert!(!theirs.contains(&EffectKind::Vignette), "{theirs:?}");
        assert!(ours.iter().all(|kind| edge.contains(kind)), "{ours:?}");
    }

    /// A quality tier's change in the middle of a foe's wind-up, by the player or by heat, leaves its mark on the
    /// ground: through a recorded fight, a show whose tier changes during every telegraph draws them on each step as
    /// one left alone does, to the strike and out, and out the same where the attack is cut short.
    #[test]
    fn a_tier_change_in_mid_telegraph_keeps_its_mark_on_the_ground() {
        use sapphire_gameplay::replay::{Player, Replay, SCENARIOS};
        use sapphire_render::{VfxDecal, VfxDecalBlend, VfxDecalShape};

        let presets = ScreenLibrary::default_effects();
        let mut screens =
            [(); 2].map(|()| EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock()));
        let tiers = [VfxBudget::MOBILE_LOW, VfxBudget::DESKTOP_HIGH, VfxBudget::MOBILE_HIGH];
        let mut tiers = tiers.into_iter().cycle();
        let mut shows = [(); 2].map(|()| CueShow::new(VfxBudget::DESKTOP_HIGH, &presets).expect("resolves"));
        let replay =
            Replay::decode(include_bytes!("../../../tests/replays/arena-skirmish.sreplay")).expect("reads");
        let mut player = Player::new(replay, &SCENARIOS).expect("recorded on these");
        // Who winds up, by its move's serial, and whether the tier has changed since; and what became of those.
        let mut winding: Vec<(ActorId, u32, bool)> = Vec::new();
        let (mut struck, mut cut) = (0, 0);
        let mut marks: Vec<VfxDecal> = Vec::new();
        while player.step() {
            let sim = player.simulation();
            let [kept, alone] = std::array::from_fn(|index| {
                let stage = CueStage::Actors {
                    director: None,
                    fighters: &[],
                    player_blade: false,
                    elements: Elements::default(),
                    props: None,
                };
                shows[index].step(sim, &mut screens[index], &presets, Mat4::IDENTITY, stage);
                let _ = shows[index].end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
                let mut frame = VfxFrame::default();
                shows[index].write(&mut frame, 1.0);
                frame.decals.retain(|decal| {
                    decal.blend == VfxDecalBlend::Light && matches!(decal.shape, VfxDecalShape::Sector { .. })
                });
                frame.decals
            });
            assert_eq!(kept, alone, "at {}", sim.tick());
            marks = kept;
            winding.retain(|&(actor, serial, changed)| {
                let current = sim.actor(actor).and_then(|view| view.moves.current);
                let current = current.filter(|current| current.serial == serial);
                let strike = current.and_then(|current| {
                    let starts =
                        sim.move_library().get(current.at)?.hitboxes.iter().map(|hitbox| hitbox.span.start());
                    Some(starts.min()? <= current.elapsed)
                });
                match strike {
                    Some(false) => return true,
                    Some(true) => struck += usize::from(changed),
                    None => cut += usize::from(changed),
                }
                false
            });
            for cue in sim.cues().filter(|cue| cue.cue == Name::new("telegraph")) {
                let by = cue.from.actor().expect("an actor's");
                if let Some(current) = sim.actor(by).and_then(|view| view.moves.current) {
                    winding.push((by, current.serial, false));
                }
            }
            if marks.iter().any(|mark| (0.3..0.5).contains(&mark.fill)) && winding.iter().any(|wind| !wind.2)
            {
                shows[0].set_budget(tiers.next().expect("they go round"));
                winding.iter_mut().for_each(|wind| wind.2 = true);
            }
        }
        assert!(struck > 0 && cut > 0, "{struck} struck and {cut} cut short");
        assert!(marks.is_empty(), "none is left of a fight that's over");
    }

    /// A new fight, in the frame's second step, say: the sounds the last one's first step asked for go
    /// with it, the audio system hears once that it started over, and the new fight's sounds still play.
    #[test]
    fn a_new_fight_tells_the_audio_system_once() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
        let (mut sim, _) = scenario.start(scenario.config).expect("sets up");
        assert!(!show.sounds().started_over);
        let until_a_sound = |sim: &mut Simulation, show: &mut CueShow, screen: &mut EffectStack| {
            for _ in 0..600 {
                sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
                let stage = CueStage::Actors {
                    director: None,
                    fighters: &[],
                    player_blade: false,
                    elements: Elements::default(),
                    props: None,
                };
                show.step(sim, screen, &presets, Mat4::IDENTITY, stage);
                if !show.sounds().requests.is_empty() {
                    return;
                }
                let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
            }
            panic!("a whole fight's start with no sound");
        };
        until_a_sound(&mut sim, &mut show, &mut screen);

        show.start_over(&mut screen);
        assert!(show.sounds().started_over);
        assert!(show.sounds().requests.is_empty(), "the last fight's, not yet started");

        let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
        assert!(!show.sounds().started_over, "once");
        until_a_sound(&mut sim, &mut show, &mut screen);
        assert!(!show.sounds().started_over);
    }

    /// The shipped table resolves against the libraries a scene starts with.
    #[test]
    fn a_show_starts_on_the_shipped_libraries() {
        let presets = ScreenLibrary::default_effects();
        let show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("every name's there");
        assert_ne!(show.post_variants(&presets), PostVariants::NONE);
        assert!(!show.table().sound_cues().is_empty());
    }

    /// The newest line captioned, if any.
    fn newest(show: &CueShow) -> Option<Captioned<'_>> {
        show.captions().last()
    }

    #[test]
    fn a_placed_voice_is_captioned_even_without_a_simulation_step() {
        let presets = ScreenLibrary::default_effects();
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let cue = FiredCue { cue: Name::new("swap_in"), place: Vec3::ZERO };
        show.fire_placed(std::iter::once(cue), &mut screen, &presets, None);
        assert_eq!(show.sounds().lines.len(), 1);
        assert_eq!(newest(&show), Some(Captioned { key: "subtitle-swap-in", by_player: false }));
        show.hear_lines(&[HeardLine { line: LineKey::of("swap-in"), seconds: 9.0 }]);
        show.end_frame(1.0, UNHEARD_CAPTION_SECONDS, 1.0, &mut ());
        assert_eq!(show.captions().count(), 1);
        show.start_over(&mut screen);
        assert!(show.sounds().lines.is_empty());
        assert_eq!(show.captions().count(), 0);
    }

    #[test]
    fn a_phase_and_its_derived_mark_are_captioned_once_in_speech_order() {
        use sapphire_gameplay::replay::{Player, Replay, SCENARIOS};

        let table = CueTable::from_ron(
            r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: [
                (cue: "enraged", line: Some("perfect-dodge")),
                (cue: "named_phase", line: Some("swap-in")),
            ]))"#,
        )
        .unwrap();
        let presets = ScreenLibrary::default_effects();
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let mut show =
            CueShow::with_table(table, VfxLibrary::default_effects(), VfxBudget::DESKTOP_LOW, &presets)
                .unwrap();
        let bytes = include_bytes!("../../../tests/replays/arena-boss.sreplay");
        let mut player = Player::new(Replay::decode(bytes).unwrap(), &SCENARIOS).unwrap();
        show.prepare(player.simulation());
        let mut crossed = false;
        while player.step() {
            let sim = player.simulation();
            let stage = CueStage::Actors {
                director: None,
                fighters: &[],
                player_blade: false,
                elements: Elements::default(),
                props: None,
            };
            show.step(sim, &mut screen, &presets, Mat4::IDENTITY, stage);
            if crossed || sim.cues().any(|cue| cue.cue == Name::new("enraged")) {
                let captions: Vec<_> = show.captions().map(|caption| caption.key).collect();
                assert_eq!(captions, ["subtitle-perfect-dodge", "subtitle-swap-in"]);
                if crossed {
                    assert_eq!(show.dispatcher.said().len(), 0);
                    return;
                }
                let lines: Vec<_> = show.dispatcher.said().map(|line| line.key).collect();
                assert_eq!(lines, ["perfect-dodge", "swap-in"]);
                crossed = true;
            }
            let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
        }
        panic!("the boss must cross its phase before the final step");
    }

    /// M4 A8: two lines said in one step are both captioned, the earlier above, each for its own time; the same
    /// line again starts its time over at the bottom, and a third takes the oldest's place. Before A8 only the
    /// step's last showed.
    #[test]
    fn lines_said_in_one_step_are_all_captioned() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
        let (mut sim, _) = scenario.start(scenario.config).expect("sets up");
        // A step that publishes two of the shipped table's cues.
        let shipped: Vec<String> =
            sapphire_cues::default_table().rows().iter().map(|row| row.cue.clone()).collect();
        let published = |sim: &Simulation| {
            let mut names: Vec<&String> =
                shipped.iter().filter(|name| sim.cues().any(|cue| cue.cue == Name::new(name))).collect();
            names.sort_unstable();
            names.dedup();
            names.into_iter().cloned().collect::<Vec<_>>()
        };
        let mut both = Vec::new();
        for _ in 0..1200 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            both = published(&sim);
            if both.len() >= 2 {
                break;
            }
        }
        assert!(both.len() >= 2, "the fixture reaches a step with two cues");
        let speaking = CueTable::from_ron(&format!(
            r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: [
                (cue: "{}", line: Some("perfect-dodge")),
                (cue: "{}", line: Some("swap-in")),
            ]))"#,
            both[0], both[1]
        ))
        .expect("valid on its own");
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let mut show =
            CueShow::with_table(speaking, VfxLibrary::default_effects(), VfxBudget::DESKTOP_LOW, &presets)
                .expect("resolves");
        show.prepare(&sim);
        let stage = || CueStage::OneCharacter { stand: Vec3::ZERO };
        show.step(&sim, &mut screen, &presets, Mat4::IDENTITY, stage());
        let mut keys: Vec<&str> = show.captions().map(|caption| caption.key).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["subtitle-perfect-dodge", "subtitle-swap-in"], "both of the step's lines");
        show.end_frame(1.0, UNHEARD_CAPTION_SECONDS - 0.5, 1.0, &mut ());
        assert_eq!(show.captions().count(), 2, "each for its own time");
        show.end_frame(1.0, 0.5, 1.0, &mut ());
        assert_eq!(show.captions().count(), 0);

        // The order lines go up in, and what a third does, on the captions alone.
        let mut captions = Captions::default();
        captions.say("perfect-dodge", true);
        captions.say("swap-in", false);
        let shown =
            |captions: &Captions| captions.shown().map(|caption| caption.key.to_owned()).collect::<Vec<_>>();
        assert_eq!(shown(&captions), ["subtitle-perfect-dodge", "subtitle-swap-in"]);
        captions.advance(1.0);
        captions.say("perfect-dodge", true);
        assert_eq!(
            shown(&captions),
            ["subtitle-swap-in", "subtitle-perfect-dodge"],
            "said again, it's newest"
        );
        captions.advance(UNHEARD_CAPTION_SECONDS - 1.0);
        assert_eq!(shown(&captions), ["subtitle-perfect-dodge"], "the older one's time is up first");
        captions.say("swap-in", false);
        captions.say("court-gate-answer", true);
        assert_eq!(
            shown(&captions),
            ["subtitle-swap-in", "subtitle-court-gate-answer"],
            "a third takes the oldest's place"
        );
    }

    /// A fight's voice line is captioned (M4 A2) under its key, with no audio for [`UNHEARD_CAPTION_SECONDS`] of
    /// the view's time, which a pause holds, and not past a start over. On the one character, every line is the
    /// player's.
    #[test]
    fn a_said_line_is_captioned_while_its_time_lasts() {
        use sapphire_gameplay::replay::{SCENARIOS, find_scenario};

        let presets = ScreenLibrary::default_effects();
        let scenario = find_scenario(&SCENARIOS, "arena-fight").expect("listed");
        let (mut sim, _) = scenario.start(scenario.config).expect("sets up");
        let landed = || Name::new("hit_landed");
        for _ in 0..600 {
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            if sim.cues().any(|cue| cue.cue == landed()) {
                break;
            }
        }
        assert!(sim.cues().any(|cue| cue.cue == landed()), "the fixture reaches a hit");
        let speaking = CueTable::from_ron(
            r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: [
                (cue: "hit_landed", line: Some("perfect-dodge")),
            ]))"#,
        )
        .expect("valid on its own");
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let mut show =
            CueShow::with_table(speaking, VfxLibrary::default_effects(), VfxBudget::DESKTOP_LOW, &presets)
                .expect("resolves");
        show.prepare(&sim);
        assert_eq!(newest(&show), None);
        let stage = || CueStage::OneCharacter { stand: Vec3::ZERO };
        show.step(&sim, &mut screen, &presets, Mat4::IDENTITY, stage());
        let said = Captioned { key: "subtitle-perfect-dodge", by_player: true };
        assert_eq!(newest(&show), Some(said));
        // Paused, it stays; played, it goes once its time's up.
        show.end_frame(10.0, 0.0, 1.0, &mut ());
        assert_eq!(newest(&show), Some(said));
        show.end_frame(1.0, UNHEARD_CAPTION_SECONDS - 0.5, 1.0, &mut ());
        assert_eq!(newest(&show), Some(said));
        show.end_frame(1.0, 0.5, 1.0, &mut ());
        assert_eq!(newest(&show), None);
        show.start_over(&mut screen);
        assert_eq!(newest(&show), None, "a fight started over says nothing yet");
    }

    /// A new table naming what the libraries lack is refused, and the one firing stays.
    #[test]
    fn a_reload_naming_what_is_not_there_is_refused() {
        let presets = ScreenLibrary::default_effects();
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let rows = show.table().rows().len();
        let naming = CueTable::from_ron(
            r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: [
                (cue: "hit_landed", screen: Some((preset: "no_such_preset"))),
            ]))"#,
        )
        .expect("valid on its own");
        let error = show.take_table(naming, &presets).expect_err("no such preset");
        assert!(matches!(error, CueTableError::UnknownPreset { .. }), "{error}");
        assert_eq!(show.table().rows().len(), rows);
        show.take_table(sapphire_cues::default_table(), &presets).expect("the shipped one again");
    }

    /// Sounds load once, as the app starts, so a new table playing another would be silent while its
    /// reply said it had been taken. One the app did load is fine, even after a table that dropped it.
    #[test]
    fn a_reload_playing_a_sound_nobody_loaded_is_refused() {
        let presets = ScreenLibrary::default_effects();
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let rows = show.table().rows().len();
        let loaded = show.table().sound_cues()[0];
        let playing = |sound: sapphire_assets::AssetId| {
            CueTable::from_ron(&format!(
                r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: [
                    (cue: "hit_landed", sounds: ["{sound}"]),
                ]))"#
            ))
            .expect("valid on its own")
        };
        let unloaded = sapphire_assets::AssetId::from_text("99999999-2222-4333-8444-555555555555");
        let error = show.take_table(playing(unloaded), &presets).expect_err("nothing loaded it");
        assert!(matches!(error, CueTableError::UnloadedSound { .. }), "{error}");
        assert_eq!(show.table().rows().len(), rows);

        let silent = CueTable::from_ron(
            r#"(type: "sapphire::cues::CueTable", version: 1, data: (rows: [(cue: "hit_landed")]))"#,
        )
        .expect("valid on its own");
        show.take_table(silent, &presets).expect("it plays nothing");
        show.take_table(playing(loaded), &presets).expect("the app still holds this one");
    }

    /// What a fired row asks of a camera.
    #[derive(Default)]
    struct FiredShakes(Vec<ShakeId>);

    impl ShakeSink for FiredShakes {
        fn fire_shake(&mut self, id: ShakeId, _strength: f32) {
            self.0.push(id);
        }
    }

    /// Fires the table's first row with a shake, read on `tick`, and returns what it asked for.
    fn shakes_fired(show: &mut CueShow, presets: &ScreenLibrary, tick: u64) -> Vec<ShakeId> {
        let row = show.table.rows().iter().find(|row| row.shake.is_some()).expect("a row with a shake");
        let actor = ActorId::from_raw(1).expect("not zero");
        let hit = |weight| HitCue {
            target: actor,
            hurtbox: 0,
            point: Vec3::ZERO,
            normal: Vec3::Z,
            weight,
            damage: 1,
            poise: 1,
            hitstop: 1,
            outcome: HitOutcome::Flinched,
        };
        let event = CueEvent {
            from: CueFrom::Actor(actor),
            cue: Name::intern(&row.cue),
            tick,
            local_time: SimTime::ZERO,
            move_time: SimDuration::ZERO,
            about: row.weight.map_or(About::Nothing, |weight| About::Hit(hit(weight))),
        };
        let mut clock = sapphire_time::ScaledClock::new();
        let mut screen = EffectStack::new(clock.new_local_clock());
        let mut fired = FiredShakes::default();
        let stand_of = |_| Some(Stand::standing(Vec3::ZERO, 1.0, 0.0));
        let mut step = CueStep {
            vfx: &mut show.world,
            screen: &mut screen,
            presets,
            shakes: &mut fired,
            view_projection: Mat4::IDENTITY,
            stand_of: &stand_of,
            prop_of: &|_| None,
        };
        show.dispatcher.read_step(tick, [event], &mut step);
        fired.0
    }

    /// A move's `step` plays for a fighter the poses don't mark this frame (a fixed body, as the stock fight's
    /// pair are, one whose graph sends no feet, or one showing a clip with no markers) and is dropped for one they
    /// mark, whose pose judged its feet and whose plants its graph's events play: a plant is heard once either way
    /// (M6 A6's second and third reviews). The row keeps its sound.
    #[test]
    fn a_moves_step_plays_unless_the_fighters_pose_judged_its_feet() {
        let mut show =
            CueShow::new(VfxBudget::DESKTOP_LOW, &ScreenLibrary::default_effects()).expect("it resolves");
        let step = show.table.rows().iter().find(|row| row.cue == STEP).expect("the step row");
        assert!(!step.sounds.is_empty(), "the step row keeps its sound, for a fixed body");
        let (footed, fixed) =
            (ActorId::from_raw(1).expect("not zero"), ActorId::from_raw(2).expect("not zero"));
        let cue = |actor, name: &str| CueEvent {
            from: CueFrom::Actor(actor),
            cue: Name::intern(name),
            tick: 1,
            local_time: SimTime::ZERO,
            move_time: SimDuration::ZERO,
            about: About::Nothing,
        };
        show.foot(footed);
        show.foot(footed);
        assert_eq!(show.footed(), [footed], "marked once");
        assert!(!plays(&cue(footed, STEP), &show.footed), "heard from her graph's footsteps instead");
        assert!(plays(&cue(fixed, STEP), &show.footed), "a fixed body's step");
        assert!(plays(&cue(footed, "swing"), &show.footed), "her other cues");
        show.forget_footed();
        assert!(plays(&cue(footed, STEP), &show.footed), "forgotten until the poses mark her again");
    }

    /// New camera tuning moves shake IDs, which the table's are resolved against again, so a row still
    /// fires the shake it names. Tuning that loses one the table names is refused, and what fires stays.
    #[test]
    fn new_camera_tuning_resolves_the_tables_shakes_again() {
        let presets = ScreenLibrary::default_effects();
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let shipped = CameraTuning::default_tuning();
        let row = show.table.rows().iter().find_map(|row| row.shake.as_ref()).expect("a row with a shake");
        let named = row.preset.clone();
        let was = shipped.shake_id(&named).expect("in the shipped tuning");
        assert_eq!(shakes_fired(&mut show, &presets, 1), [was]);

        let mut moved = shipped.clone();
        moved.shakes.presets.rotate_left(1);
        let now = moved.shake_id(&named).expect("still there");
        assert_ne!(now, was, "the edit has to move its ID");
        show.take_camera_tuning(moved.clone(), &presets).expect("every name is there");
        assert_eq!(show.shakes.tuning, moved);
        assert_eq!(shakes_fired(&mut show, &presets, 2), [now]);

        let mut losing = moved.clone();
        losing.shakes.presets.retain(|preset| preset.name != named);
        let error = show.take_camera_tuning(losing, &presets).expect_err("the table fires it");
        assert!(matches!(error, CueTableError::UnknownShake { .. }), "{error}");
        assert_eq!(show.shakes.tuning, moved, "it keeps what it has");
        assert_eq!(shakes_fired(&mut show, &presets, 3), [now], "and it still fires");
    }

    /// Presets that lose one the table pushes are refused, so what's firing keeps working.
    #[test]
    fn a_reload_that_loses_a_preset_is_refused() {
        let presets = ScreenLibrary::default_effects();
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let losing = ScreenLibrary::from_ron(
            r#"(type: "sapphire::world::EffectLibrary", version: 1, data: (presets: [
                (name: "only", layers: [(inversion: (amount: 1.0), envelope: Keys([(0.0, 1.0), (0.05, 1.0)]))]),
            ]))"#,
        )
        .expect("valid");
        let error = show.take_presets(&losing).expect_err("the table pushes others");
        assert!(matches!(error, CueTableError::UnknownPreset { .. }), "{error}");
        show.take_presets(&presets).expect("the same again");
    }

    /// The committed boss fight (M3 Z5a): its boss's named phase is what the show asks the score for in place
    /// of `running`, from the step its health crosses it, said as the cue of its name, and not before. The
    /// name is its kind's document's alone.
    #[test]
    fn a_bosss_named_phase_is_asked_for_from_the_step_it_crosses() {
        use sapphire_gameplay::replay::{Player, Replay, SCENARIOS};

        let presets = ScreenLibrary::default_effects();
        let mut screen = EffectStack::new(sapphire_time::ScaledClock::new().new_local_clock());
        let mut show = CueShow::new(VfxBudget::DESKTOP_LOW, &presets).expect("resolves");
        let bytes = include_bytes!("../../../tests/replays/arena-boss.sreplay");
        let mut player =
            Player::new(Replay::decode(bytes).expect("reads"), &SCENARIOS).expect("recorded on these");
        let boss = player.cast()[1];
        let enraged = Name::new("enraged");
        let (mut crossed, mut asked) = (None, None);
        while player.step() {
            let sim = player.simulation();
            let stage = CueStage::Actors {
                director: None,
                fighters: &[],
                player_blade: false,
                elements: Elements::default(),
                props: None,
            };
            show.step(sim, &mut screen, &presets, Mat4::IDENTITY, stage);
            if sim.cues().any(|cue| cue.from == CueFrom::Actor(boss) && cue.cue == enraged) {
                crossed.get_or_insert(sim.tick());
            }
            let sounds = show.sounds();
            assert_eq!(sounds.music_phase, Some(RUNNING), "a duel always runs");
            if sounds.started_over && asked.is_some() {
                assert_eq!(sounds.boss_phase, Some(enraged), "the first new step selects its score");
            }
            if sounds.boss_phase.is_some() {
                assert_eq!(sounds.boss_phase, Some(enraged));
                asked.get_or_insert(sim.tick());
            }
            let _ = show.end_frame(1.0 / 60.0, 1.0 / 60.0, 1.0, &mut ());
            if asked == Some(sim.tick()) {
                // An arrival can reset the show a frame before the first step at the destination.
                show.start_over(&mut screen);
                let reset = show.sounds();
                assert!(reset.started_over);
                assert_eq!((reset.music_phase, reset.boss_phase), (None, None));
            }
        }
        assert!(crossed.is_some(), "the recording takes it past half health");
        assert_eq!(asked, crossed, "asked for from the step it crossed");
    }

    /// The shipped score's phases (M3 Z5a): past the three a fight's encounters choose, each is a phase a
    /// shipped boss names, so none is out of reach, and there's one, so a shipped boss's phase is heard. Which
    /// boss is content's to say: no code names one.
    #[test]
    fn every_phase_the_shipped_score_has_past_a_fights_is_a_bosss() {
        fn kinds_under(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(folder).expect("a folder") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    kinds_under(&path, found);
                } else if path.to_string_lossy().ends_with(".enemy.ron") {
                    found.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |path: &std::path::Path| std::fs::read_to_string(path).expect("reads");
        let music = root.join("content/audio/generated/music");
        let score = sapphire_assets::score::Score::from_document(&read(&music.join("lantern.score.ron")))
            .expect("reads");
        let shipped = sapphire_cues::default_table().music().expect("the table names a score");
        let sidecar = read(&music.join("lantern.score.ron.meta"));
        assert!(sidecar.contains(&shipped.to_string()), "that's the score the table plays");

        let mut kinds = Vec::new();
        kinds_under(&root.join("content/combat"), &mut kinds);
        let mut bosses_phases = Vec::new();
        for kind in &kinds {
            let document = sapphire_moves::EnemyDocument::parse(&read(kind)).expect("a kind reads");
            if document.boss {
                bosses_phases.extend(document.phases.into_iter().filter_map(|phase| phase.name));
            }
        }
        let past: Vec<&str> = score
            .phases
            .iter()
            .map(|phase| phase.name.as_str())
            .filter(|name| ![RUNNING, "waiting", "cleared"].contains(name))
            .collect();
        assert!(!past.is_empty(), "the score plays some boss's phase");
        for name in past {
            assert!(bosses_phases.iter().any(|named| named == name), "no shipped boss names `{name}`");
        }
    }

    /// The committed `perfect-dodge` and `swap-in` lines in English and Japanese, each a cue as `vo` writes it,
    /// on a system that speaks `language` with English as the base, as a game's: what each line's sound is long,
    /// by key.
    fn speaking_in(
        language: &str,
    ) -> (sapphire_audio::AudioSystem<sapphire_audio::MockBackend>, Vec<(&'static str, f32)>) {
        speaking_without(language, None)
    }

    /// As [`speaking_in`], with `lacking`'s take, a language's and a key, left out of its table: its line's
    /// length is the base's take's.
    fn speaking_without(
        language: &str,
        lacking: Option<(&str, &str)>,
    ) -> (sapphire_audio::AudioSystem<sapphire_audio::MockBackend>, Vec<(&'static str, f32)>) {
        use sapphire_assets::cue::{Bus, Cue, CueNode, HitstopResponse};
        use sapphire_assets::sound::Sound;
        use sapphire_assets::voice::{VoiceLine, VoiceLines};

        let voices = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/vo");
        let mut system = sapphire_audio::AudioSystem::new(sapphire_audio::MockBackend::new());
        let mut lengths = Vec::new();
        for (n, locale) in ["en", "ja"].into_iter().enumerate() {
            let mut lines = Vec::new();
            for (m, key) in ["perfect-dodge", "swap-in"].into_iter().enumerate() {
                let ogg = std::fs::read(voices.join(locale).join(format!("{key}.ogg"))).unwrap();
                let decoded = Sound::from_vorbis(ogg).unwrap().decode().unwrap();
                let [sound, cue] = [0, 1].map(|o| {
                    sapphire_assets::AssetId::from_text(&format!(
                        "5c0e0000-0000-4000-8000-000000001{n}{m}{o}"
                    ))
                });
                // As the committed cues: the voice bus, at the master's own pitch.
                let played = Cue {
                    play: CueNode::one_of(vec![sound]),
                    volume_db: [-4.0, -4.0],
                    pitch: [1.0, 1.0],
                    attenuation: None,
                    bus: Bus::Voice,
                    hitstop: HitstopResponse::Ignore,
                    ..Cue::default()
                };
                system.add_cue(cue, played);
                system.add_sound(sound, &decoded);
                let left_out = lacking == Some((language, key));
                if lacking != Some((locale, key)) {
                    lines.push(VoiceLine { key: key.to_owned(), cue });
                }
                if (locale == language && !left_out) || (locale == "en" && left_out) {
                    lengths.push((key, decoded.frames() as f32 / decoded.sample_rate as f32));
                }
            }
            system.add_voice_lines(&VoiceLines { locale: locale.to_owned(), lines }).unwrap();
        }
        assert!(system.set_voice_base_language("en"));
        assert!(system.set_voice_language(language));
        (system, lengths)
    }

    /// M6 U14: each fight line's caption is up for as long as its line plays in the voice language, and
    /// [`CAPTION_TAIL`] more, or as long as the base's take that stands in for one `lacking` (M6 U13a); a line
    /// neither language has is captioned for [`UNHEARD_CAPTION_SECONDS`]. Frames as a game's: the steps say the
    /// lines, the audio's update starts them, the captions hear it, the frame ends.
    fn captions_last_their_lines(language: &str, lacking: Option<(&str, &str)>) {
        use sapphire_audio::{AudioFrame, CueRng, CueTarget, LineRequest, Listener};

        const DT: f32 = 1.0 / 60.0;
        let (mut system, lengths) = speaking_without(language, lacking);
        for (key, seconds) in lengths.iter().copied().chain([("court-gate-answer", f32::NAN)]) {
            let mut captions = Captions::default();
            let mut shown = 0;
            for frame in 0..600 {
                let asked = [LineRequest { line: LineKey::of(key), target: CueTarget::Flat }];
                if frame == 0 {
                    captions.say(key, true);
                }
                let update = AudioFrame {
                    lines: if frame == 0 { &asked } else { &[] },
                    ..AudioFrame::new(DT, Listener::default())
                };
                system.update(&update, &mut CueRng::new(1));
                captions.hear(system.heard_lines());
                captions.advance(DT);
                if captions.shown().count() == 0 {
                    break;
                }
                shown += 1;
            }
            let expected = if seconds.is_nan() { UNHEARD_CAPTION_SECONDS } else { seconds + CAPTION_TAIL };
            let up = shown as f32 * DT;
            assert!(
                (up - expected).abs() <= DT,
                "{language} `{key}`: up {up} s, for a line {seconds} s long"
            );
        }
        assert!(
            lengths
                .iter()
                .all(|&(_, seconds)| seconds > 0.5 && seconds + CAPTION_TAIL < UNHEARD_CAPTION_SECONDS)
        );
    }

    #[test]
    fn captions_last_their_lines_in_english() {
        captions_last_their_lines("en", None);
    }

    #[test]
    fn captions_last_their_lines_in_japanese() {
        captions_last_their_lines("ja", None);
        // The languages' takes aren't the same length, so neither is what their captions last.
        let lengths = |language| speaking_in(language).1;
        assert_ne!(lengths("en"), lengths("ja"));
    }

    /// M6 U13a: a line Japanese hasn't recorded is said in English, and its caption, still in the text language,
    /// lasts the English take.
    #[test]
    fn a_line_the_voice_language_lacks_is_captioned_for_the_base_take() {
        captions_last_their_lines("ja", Some(("ja", "swap-in")));
        let (_, lengths) = speaking_without("ja", Some(("ja", "swap-in")));
        let english = speaking_in("en").1;
        let swap_in = |lengths: &[(&str, f32)]| lengths.iter().find(|(key, _)| *key == "swap-in").unwrap().1;
        assert_eq!(swap_in(&lengths), swap_in(&english));
        assert_ne!(swap_in(&lengths), swap_in(&speaking_in("ja").1), "and not the Japanese take's");
    }

    /// M6 U14: a caption takes the length of the line heard in the frame it was said, and only then: a line heard
    /// later, or a caption from an earlier frame, keeps its time.
    #[test]
    fn a_caption_hears_only_its_own_frames_line() {
        let heard = |key: &str, seconds| HeardLine { line: LineKey::of(key), seconds };
        let mut captions = Captions::default();
        captions.say("perfect-dodge", true);
        captions.advance(0.1);
        captions.say("swap-in", false);
        captions.hear(&[heard("perfect-dodge", 9.0), heard("swap-in", 0.5)]);
        let left: Vec<f32> = captions.lines[..captions.up].iter().map(|line| line.left).collect();
        assert_eq!(left, [UNHEARD_CAPTION_SECONDS - 0.1, 0.5 + CAPTION_TAIL]);
        captions.advance(0.1);
        captions.hear(&[heard("swap-in", 9.0)]);
        assert_eq!(captions.lines[1].left, 0.5 + CAPTION_TAIL - 0.1, "heard once, in its frame");
    }
}
