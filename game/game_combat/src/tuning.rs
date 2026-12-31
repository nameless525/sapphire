//! Live tuning in `dev` builds (M2 T2, exit test 2): a saved change to a fight plays on the next attempt,
//! with no restart. Hot reload and live link both bring documents here ([`Document`]):
//!
//! - **Moves and fighters** (`.moves.ron`): the document compiles on the device, its issues naming the
//!   move and the track, and replaces its set in whichever simulation plays it, by file name. A running
//!   move keeps the revision it started with, the next start reads the new one, and a fighter takes its
//!   numbers at once, the next step moving by its `movement`. There are no clips to bake from here, so a
//!   move that names one reads the tables its last cook gave it, and a move's windows change with no cook.
//!   Its length is its clip's, and an edit of
//!   its clip is a cook's to bring, through a pack ([`LiveTuning::follow_packs`]), by asset ID, with
//!   `cargo xtask content` and hot reload's remount or `cargo xtask link push`. The reply says so. A cook
//!   older than the newest save leaves the save playing, over the cook's tables.
//! - **The camera** (`default_camera.ron`): the director's tuning, whose goals ease to the new numbers.
//! - **The animation graphs** (`character.animgraph.ron`, on the graph show's character or a fight's player,
//!   and `warrior.animgraph.ron`, on a fight's enemy): bound against what's loaded, each takes effect at the
//!   next state's start ([`sapphire_anim::GraphPlayer::replace`]). A clip it names must be cooked for that
//!   character, and a new one comes through a cook. Their pack's route was N3's, and still works. A cook
//!   older than the newest save leaves the save playing, as with moves.
//! - **The cue table** (`default_cues.ron`, M2 E3): what fires a fight's cues takes it if every name it holds
//!   is there and every sound it plays was loaded as the app started. Camera tuning can move a shake's ID, so
//!   a new tuning resolves the table's shakes again (`FightShow::set_camera_tuning`) and is refused if one has
//!   gone. **Colliders aren't tuned**, and a running fight never changes under its feet.
//! - **The effects** (`default_effects.ron`): what a fight's cues and sword trails play takes them if the cue
//!   table still finds its names. What's playing ends, and a trail starts again at the next cut.
//!
//! - **A graph's parameters by hand** (M6 A9): live link's graph trace ([`graph_trace`]) reads what the first
//!   character playing a graph of one of those names is doing, and its overrides ([`override_graph`]) pin a
//!   parameter on every one, until a clear. They're presentation: they set the graph player a character's
//!   pose is drawn from, never what the simulation steps, so no checksum moves, and a fighter the fixed step
//!   poses (a `FixedBody`, whose graph reads every parameter in the step) is refused.
//! - **A retained screen** (`.ui.ron`, M3 U4): a document that parses, checks and resolves against the
//!   model replaces the screen on show, with `--ui-game`, and one that doesn't keeps it. Only the shown screen's document is taken.
//!
//! A document that doesn't parse or check keeps what's playing, and says why in the log, in the overlay's
//! stats panel and, pushed, in `link push`'s non-zero exit. The next good one works.
//!
//! **Determinism.** All of this lands between frames, so between steps, and allocates there and nowhere
//! else. A recording ends its file at the first edit that changes something, and the fight goes on
//! (`sapphire_gameplay::replay::Recording`); a replay refuses edits; and a fight started later starts from
//! the newest edits, as a build with them in its documents would ([`LiveMoves`]), with a file that says
//! so through its hash. `--arena --fight` has no file to end, and starts over from its edits.
//!
//! **Knowing it worked.** The first frame a new revision's move plays logs `the next attempt plays the new
//! moves`, and live link's status lists what each fighter is playing, with its revision and windows. A
//! `movement` that changed logs `the next step moves by the new numbers` after that step, and the reply says
//! so too, since no press has to come.
//!
//! **For the timeline editor (M2 T3):** save the document, then `sapphire_livelink::Client::push_document`
//! with its file name and text: `Ok` says what it replaced, and `LinkError::Refused` carries the issues.
//! `Client::status()` then shows the attempts that read it. Nothing here needs to change for that.

use std::path::{Path, PathBuf};

use sapphire_anim::{BodyTuning, CharacterMotion, OverrideError};
use sapphire_assets::graph::clip_id;
use sapphire_assets::graph::v2::{AnimGraph, Target};
use sapphire_assets::ui::UiDocument;
use sapphire_assets::{AssetChange, AssetId, AssetKind, Handle};
use sapphire_camera::CameraTuning;
use sapphire_core::Name;
use sapphire_cues::CueTable;
use sapphire_ecs::prelude::Entity;
use sapphire_gameplay::replay::{LiveMoves, compile_document, document_file_name};
use sapphire_gameplay::targeting::TargetingTuning;
use sapphire_gameplay::{ActorId, MoveSetId, RunKey, Simulation, Tuned};
use sapphire_hot_reload::sources;
use sapphire_input::InputBindings;
use sapphire_livelink::protocol::{GraphTrace, LiveDocument, MoveAttempt, TickWindow};
use sapphire_moves::{ControllerProfile, MoveSet, MoveSetDocument, Span};
use sapphire_reflect::stable_name;
use sapphire_render::{PipelineInventory, Renderer};
use sapphire_rhi::GpuContext;
pub use sapphire_script::Reloaded;
use sapphire_script::scenarios::ALL as SCENARIOS;
use sapphire_time::Stopwatch;
use sapphire_ui::HudDesign;
use sapphire_world::light_rig::LightRigLibrary;
use sapphire_world::screen_effects::EffectLibrary;
use sapphire_world::tod::TodTimeline;

use crate::LOG_TARGET;
use crate::combat::Combat;
use crate::documents::FightDocuments;
pub use crate::documents::error_chain;
use crate::fight::{ENEMY_GRAPH, Fight, FightShow};
use sapphire_stage::SceneShow;
use sapphire_stage::anim_graph::SHOW_MOVES_PATH;
use sapphire_stage::bodies::GraphDriver;
use sapphire_stage::content::{Content, GraphKey};
use sapphire_stage::scene::Scene;
use sapphire_stage::scene::joined::HoldBook;

/// A document the sandbox swaps in while it runs, from hot reload or live link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    /// The day's timeline (`default_day.ron`, or the look-dev day with `--look-dev`): it replaces
    /// time of day's base timeline, if it comes from the file of the day the scene runs on
    /// ([`Scene::replace_day`]), parses and is complete.
    Day,
    /// The character light rig presets (`default_light_rigs.ron`, or the look-dev stage's with
    /// `--look-dev`): they replace the scene's library, if they come from the file of the presets
    /// the scene runs on ([`Scene::replace_light_rigs`]), parse and are valid; characters keep
    /// their preset IDs.
    LightRigs,
    /// The screen effect presets (`default_screen_effects.ron`, M1 P3): they replace the scene's
    /// library, if they parse and are valid.
    ScreenEffects,
    /// The cue table (`default_cues.ron`, M2 E3): it replaces the one a fight's cues fire through, if
    /// there's a fight, it parses and the names it holds are all there.
    Cues,
    /// The effects a fight's cues and sword trails play (`default_effects.ron`): they replace what's
    /// playing's, if there's a fight, they parse and the cue table's names are all there.
    Effects,
    /// A fight's moves and fighter (`.moves.ron`, M2 T2): they replace the set of that file's name, for
    /// the next attempt, if they compile.
    Moves,
    /// The camera's tuning (`default_camera.ron`, M2 T2): it replaces the director's, if there is one and
    /// it's in range.
    Camera,
    /// A fighter's animation graph (`.animgraph.ron`, M2 T2): it replaces the one playing from the next
    /// state's start, if it checks and binds.
    Graph,
    /// A retained screen (`.ui.ron`, M3 U4): it replaces the one on show, if there is one, and if it
    /// parses, checks and resolves against its model ([`DocumentHost::take_screen`]).
    Ui,
    /// Combat's bindings (`combat_bindings.ron`, M3 S3): they replace what the app reads, from its next update,
    /// if they compile and hold everything combat reads.
    Bindings,
    /// Who a soft lock picks (`default_targeting.ron`, M3 S3): the fight's simulation takes them, which ends
    /// a recording's file, and a new fight starts on them. A replay refuses.
    Targeting,
    /// How bodies place their feet and turn their heads (`default_body.ron`, M3 S3b): what stands takes it,
    /// wherever it's got to, and so does what's built later, and a new fight's simulation starts on it. A
    /// fight under way keeps the table its bodies were bound on.
    Body,
    /// Hair, cloth and how much of the IK shows (`default_character_motion.ron`, M3 S3): what stands takes
    /// them, wherever it's got to, and so does what's built later. It reaches only the kinds that name no
    /// motion of their own: the enemies' IK, and no shipped playable since M6 Y3. The heroine, Aster and Wren
    /// are tuned in their own motion documents (`heroine.motion.ron`, ...), which hot reload takes up.
    CharacterMotion,
    /// Where the HUD's pieces go (`default_hud.ron`, M3 S3): it lays out again, if there's one.
    Hud,
    /// How people hold each other (`default_holds.ron`, M7 I6): whoever takes hold from then on does as it says, and whoever
    /// holds somebody already goes on as they began.
    Holds,
    /// A fight's script (`.luau`, M3 L3): the fight running a script of that file's name binds it from the
    /// next step, if it cooks and loads, keeping its board, and a new fight starts on it. Not RON, so no
    /// envelope names it: live link brings it as a script of its own.
    Script,
}

/// What a document reaches that isn't the fight's: an app's controls and its HUD. Each answers at once, since
/// a live link's push waits to hear why it was refused.
pub trait DocumentHost {
    /// Takes an edited document of bindings, or says why what's there stays.
    fn take_bindings(&mut self, bindings: InputBindings) -> Result<(), String>;
    /// Lays the HUD out by `design`, or says there's none here.
    fn take_hud_design(&mut self, design: HudDesign) -> Result<(), String>;
    /// Replaces the retained screen on show from a document's text, keeping what's on screen if the text has
    /// anything wrong with it, or says there's none here.
    fn take_screen(&mut self, text: &str) -> Result<(), String>;
}

/// What applying a document can reach, once a document.
pub struct DocumentFrame<'a> {
    pub content: &'a mut Content,
    pub renderer: &'a mut Renderer,
    pub gpu: &'a GpuContext,
    pub scene: &'a mut Scene,
    pub fight: &'a mut Fight,
    pub tuning: &'a mut LiveTuning,
    pub host: &'a mut dyn DocumentHost,
}

impl Document {
    const ALL: [Self; 15] = [
        Self::Day,
        Self::LightRigs,
        Self::ScreenEffects,
        Self::Cues,
        Self::Effects,
        Self::Moves,
        Self::Camera,
        Self::Graph,
        Self::Ui,
        Self::Bindings,
        Self::Targeting,
        Self::Body,
        Self::CharacterMotion,
        Self::Hud,
        Self::Holds,
    ];

    /// The document whose envelope names `type_name`, if the sandbox has one.
    pub fn of_type(type_name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|document| document.type_name() == Some(type_name))
    }

    /// The type its envelope names, for a RON document.
    fn type_name(self) -> Option<&'static str> {
        Some(match self {
            Self::Day => stable_name::<TodTimeline>(),
            Self::LightRigs => stable_name::<LightRigLibrary>(),
            Self::ScreenEffects => stable_name::<EffectLibrary>(),
            Self::Cues => stable_name::<CueTable>(),
            Self::Effects => stable_name::<sapphire_vfx::EffectLibrary>(),
            Self::Moves => stable_name::<MoveSetDocument>(),
            Self::Camera => stable_name::<CameraTuning>(),
            Self::Graph => stable_name::<AnimGraph>(),
            Self::Ui => stable_name::<UiDocument>(),
            Self::Bindings => stable_name::<InputBindings>(),
            Self::Targeting => stable_name::<TargetingTuning>(),
            Self::Body => stable_name::<BodyTuning>(),
            Self::CharacterMotion => stable_name::<CharacterMotion>(),
            Self::Hud => stable_name::<HudDesign>(),
            Self::Holds => stable_name::<HoldBook>(),
            Self::Script => return None,
        })
    }

    /// What it is, in messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::LightRigs => "light rigs",
            Self::ScreenEffects => "screen effects",
            Self::Cues => "cue table",
            Self::Effects => "effects",
            Self::Moves => "moves",
            Self::Camera => "camera's tuning",
            Self::Graph => "animation graph",
            Self::Ui => "screen",
            Self::Bindings => "bindings",
            Self::Targeting => "targeting's weights",
            Self::Body => "body's feet and look",
            Self::CharacterMotion => "character's motion",
            Self::Hud => "HUD's design",
            Self::Holds => "holds",
            Self::Script => "script",
        }
    }

    /// Parses `text`, read from `origin` (a path or a file name), and swaps it into its owner,
    /// returning what it replaced, or says why it keeps what it has. A timeline replaces the day
    /// only from the file of the day the scene runs on, so the default day can't replace the
    /// look-dev stage's ([`Scene::replace_day`]). New screen effect presets have the renderer
    /// prewarm their post variants, which the overlay may fire. A fight's documents go through
    /// [`LiveTuning`].
    pub fn apply(self, origin: &str, text: &str, frame: DocumentFrame<'_>) -> Result<String, String> {
        let DocumentFrame { content, renderer, gpu, scene, fight, tuning, host } = frame;
        match self {
            Self::Day => {
                let timeline = TodTimeline::from_ron(text).map_err(|error| error_chain(&error))?;
                Ok(scene.replace_day(origin, timeline)?.name().to_owned())
            }
            Self::LightRigs => {
                let rigs = LightRigLibrary::from_ron(text).map_err(|error| error_chain(&error))?;
                scene.replace_light_rigs(origin, rigs)?;
                Ok(self.name().to_owned())
            }
            Self::ScreenEffects => {
                let effects = EffectLibrary::from_ron(text).map_err(|error| error_chain(&error))?;
                fight.show.set_effect_library(scene, effects)?;
                renderer.prewarm_post(scene.effect_variants());
                Ok(self.name().to_owned())
            }
            Self::Cues => tuning.cue_document(text, &mut fight.show, scene, renderer),
            Self::Effects => tuning.effects_document(text, &mut fight.show, scene, renderer),
            Self::Moves => {
                let cooked = tuning.cooked_set(origin, content);
                let combat = fight.combat.as_mut();
                tuning.moves_document(origin, text, cooked.as_ref(), LiveFight { combat, scene })
            }
            Self::Camera => tuning.camera_document(text, &mut fight.show, scene),
            // Checked and compiled as a cook compiles it (`Target::COOKED`), its clips loaded if they aren't,
            // and bound against this character. Everything before the swap can fail, and leaves what's
            // playing.
            Self::Graph => {
                let (owner, path) = graph_of(origin)?;
                let mut graph = AnimGraph::from_document(text).map_err(|error| error_chain(&error))?;
                graph.resolve(clip_id);
                let program = graph.compile_for(Target::COOKED).map_err(|error| error_chain(&error))?;
                fight.show.replace_graph_program(scene, owner, program, content, renderer, gpu)?;
                tuning.count_edit(document_file_name(path));
                Ok(format!("{owner}'s animation graph, from the next state's start"))
            }
            Self::Ui => {
                let shown = tuning.screen_source().ok_or("no screen is showing: it takes --ui-game")?;
                let document = document_file_name(origin);
                if document != document_file_name(&shown) {
                    return Err(format!("`{document}` isn't on show: `{}` is", document_file_name(&shown)));
                }
                host.take_screen(text)?;
                tuning.count_edit(document);
                Ok(self.name().to_owned())
            }
            Self::Bindings => {
                let bindings = sapphire_serialize::from_ron(text).map_err(|error| error_chain(&error))?;
                host.take_bindings(bindings)?;
                tuning.count_edit(document_file_name(BINDINGS_PATH));
                Ok(self.name().to_owned())
            }
            Self::Targeting => {
                let weights = TargetingTuning::from_ron(text).map_err(|error| error_chain(&error))?;
                if let Some(combat) = &mut fight.combat {
                    combat.tune_targeting(weights)?;
                }
                tuning.moves.set_targeting(weights);
                tuning.count_edit(document_file_name(TARGETING_PATH));
                Ok(self.name().to_owned())
            }
            Self::Body => {
                let body = BodyTuning::from_ron(text).map_err(|error| error_chain(&error))?;
                content.set_body_tuning(body);
                scene.set_body_tuning(&body);
                tuning.moves.set_bodies(body);
                tuning.count_edit(document_file_name(BODY_PATH));
                Ok(format!("{}, and the next fight's bodies", self.name()))
            }
            Self::CharacterMotion => {
                let motion = CharacterMotion::from_ron(text).map_err(|error| error_chain(&error))?;
                content.set_character_motion(motion);
                scene.set_character_motion(content);
                tuning.count_edit(document_file_name(MOTION_PATH));
                Ok(self.name().to_owned())
            }
            Self::Hud => {
                let design = HudDesign::from_ron(text).map_err(|error| error_chain(&error))?;
                host.take_hud_design(design)?;
                tuning.count_edit(document_file_name(HUD_PATH));
                Ok(self.name().to_owned())
            }
            Self::Holds => tuning.holds_document(text, &mut fight.documents, scene),
            Self::Script => Ok(match tuning.script(origin, text, fight.combat.as_mut())? {
                Reloaded::Replaced => "script, from the next step".to_owned(),
                Reloaded::Unchanged => "script, with no change".to_owned(),
            }),
        }
    }
}

/// What a run has that live tuning follows: what decides the documents it can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TunedRun<'a> {
    /// The camera's director frames it.
    pub camera_director: bool,
    /// A fight's cues fire.
    pub cues: bool,
    /// The animation graph plays from a script.
    pub graph_show: bool,
    /// A fight runs in the arena, each fighter on a graph.
    pub arena_fight: bool,
    /// The source of the retained screen on show (`--ui-game`), from the repository's root.
    pub screen: Option<&'a str>,
    /// The combat HUD is over it.
    pub hud: bool,
    /// Whether anything reads saved files: off, only what's pushed comes.
    pub reads_files: bool,
    /// Documents to read outside the repository, each by its file's name.
    pub extra_documents: &'a [PathBuf],
}

/// The heroine's animation graph's document (`playable::heroine`'s graph).
const GRAPH_PATH: &str = "content/lookdev/character/character.animgraph.ron";
/// The enemy's animation graph's document (`enemy::Look::graph`).
const ENEMY_GRAPH_PATH: &str = "content/combat/enemy/warrior.animgraph.ron";
/// The camera's tuning document.
const CAMERA_PATH: &str = "crates/sapphire_camera/default_camera.ron";
/// The cue table's document.
const CUES_PATH: &str = "crates/sapphire_cues/default_cues.ron";
/// The effects' document.
const EFFECTS_PATH: &str = "crates/sapphire_vfx/default_effects.ron";
/// Combat's bindings' document.
const BINDINGS_PATH: &str = "crates/sapphire_controls/combat_bindings.ron";
/// Targeting's weights' document.
const TARGETING_PATH: &str = "crates/sapphire_simulation/default_targeting.ron";
/// The body document.
const BODY_PATH: &str = "crates/sapphire_body_pose/default_body.ron";
/// The character motion document.
const MOTION_PATH: &str = "crates/sapphire_anim/default_character_motion.ron";
/// The HUD's design's document.
const HUD_PATH: &str = "crates/sapphire_ui/default_hud.ron";
/// The holds' document.
const HOLDS_PATH: &str = "crates/sapphire_stage/default_holds.ron";

/// What a live edit of a move set reaches: the fight in the app, and the graph show on the scene.
pub struct LiveFight<'a> {
    pub combat: Option<&'a mut Combat>,
    pub scene: &'a mut Scene,
}

/// A document the app takes as it runs.
struct Source {
    /// From the repository's root.
    path: String,
    document: Document,
    edits: u32,
}

/// A set's newest moves, which no attempt has played yet.
struct Waiting {
    show: bool,
    document: String,
    set: MoveSetId,
    stopwatch: Stopwatch,
}

/// A set's newest `movement`, which no step has moved by yet.
struct Moving {
    show: bool,
    run: RunKey,
    document: String,
    set: MoveSetId,
    /// The simulation's tick as the edit landed: a step after this reads it.
    tick: u64,
    stopwatch: Stopwatch,
}

/// A cooked set held so a new version of it is told of.
struct CookedSet {
    document: String,
    handle: Handle<MoveSet>,
}

/// Live tuning's state in the app. See the [module docs](self).
pub struct LiveTuning {
    moves: LiveMoves,
    sources: Vec<Source>,
    waiting: Vec<Waiting>,
    moving: Vec<Moving>,
    cooked: Vec<CookedSet>,
    /// The files hot reload reads this app's documents from, on a machine that has them.
    files: Vec<PathBuf>,
}

impl LiveTuning {
    /// The documents `run` can take: every scenario's, which the overlay's recorder can start,
    /// and the camera's, the cue table's, the graph's and the graph show's where those run. The cooked sets
    /// among them are loaded and kept (a few kilobytes each), so a pack's new version of one is told of.
    pub fn new(run: &TunedRun<'_>, content: &mut Content) -> Self {
        let sources = Self::sources_of(run);
        let mut cooked = Vec::new();
        for source in sources.iter().filter(|source| source.document == Document::Moves) {
            let document = document_file_name(&source.path);
            let name = document.split('.').next().unwrap_or(document);
            let found =
                content.named_assets(AssetKind::MoveSet).find(|set| set.name == name).map(|set| set.id);
            // A document no cook takes, as a scenario's in a crate: its edits come as documents only.
            let Some(id) = found else {
                tracing::debug!(target: LOG_TARGET, document, "no cooked moves to follow");
                continue;
            };
            match content.hold_move_set(id) {
                Ok(handle) => cooked.push(CookedSet { document: document.to_owned(), handle }),
                Err(error) => {
                    tracing::info!(target: LOG_TARGET, document, %error, "no cooked moves to follow")
                }
            }
        }
        let mut files: Vec<PathBuf> = Vec::new();
        if run.reads_files {
            files.extend(sources.iter().map(|source| sources::repository_file(&source.path)));
            files.extend(run.extra_documents.iter().cloned());
        }
        let graph_owner = |file: &PathBuf| Some(graph_of(file.to_str()?).ok()?.0);
        content.read_graphs_from(
            files.iter().filter_map(|file| Some((graph_owner(file)?, file.clone()))).collect(),
        );
        Self { moves: LiveMoves::default(), sources, waiting: Vec::new(), moving: Vec::new(), cooked, files }
    }

    /// The documents `run` can take.
    fn sources_of(run: &TunedRun<'_>) -> Vec<Source> {
        let mut sources: Vec<Source> = Vec::new();
        let mut add = |path: &str, document| {
            if !sources.iter().any(|source| source.path == path) {
                sources.push(Source { path: path.to_owned(), document, edits: 0 });
            }
        };
        for scenario in SCENARIOS.iter() {
            for path in scenario.documents {
                add(path, Document::Moves);
            }
        }
        for &path in sapphire_script::scenarios::SOURCES.iter() {
            add(path, Document::Script);
        }
        if let Some(path) = run.screen {
            add(path, Document::Ui);
        }
        // A fight's cues fire the camera's shakes, by their places in its tuning.
        if run.camera_director || run.cues {
            add(CAMERA_PATH, Document::Camera);
        }
        if run.cues {
            add(CUES_PATH, Document::Cues);
            if sapphire_cues::default_table().effect_library().is_none() {
                add(EFFECTS_PATH, Document::Effects);
            }
        }
        if run.graph_show {
            add(SHOW_MOVES_PATH, Document::Moves);
        }
        // A fight's player plays the character's graph too, and its enemy its own (`Scene::play_fighters`).
        if run.graph_show || run.arena_fight {
            add(GRAPH_PATH, Document::Graph);
        }
        if run.arena_fight {
            add(ENEMY_GRAPH_PATH, Document::Graph);
            add(TARGETING_PATH, Document::Targeting);
        }
        add(BINDINGS_PATH, Document::Bindings);
        add(BODY_PATH, Document::Body);
        add(MOTION_PATH, Document::CharacterMotion);
        add(HOLDS_PATH, Document::Holds);
        if run.hud {
            add(HUD_PATH, Document::Hud);
        }
        sources
    }

    /// Following only this cooked set of this document, for tests of a pack's route.
    #[cfg(test)]
    pub(crate) fn following(document: &'static str, handle: Handle<MoveSet>) -> Self {
        let path = format!("content/{document}");
        let source = Source { path, document: Document::Moves, edits: 0 };
        let cooked = vec![CookedSet { document: document.to_owned(), handle }];
        Self {
            moves: LiveMoves::default(),
            sources: vec![source],
            waiting: Vec::new(),
            moving: Vec::new(),
            cooked,
            files: Vec::new(),
        }
    }

    /// Reading its document from `file`, for tests of a save meeting a cook.
    #[cfg(test)]
    pub(crate) fn reading(mut self, file: PathBuf) -> Self {
        self.files.push(file);
        self
    }

    /// What hot reload watches for it: each document, and each of `extra`, by its file's name.
    pub fn watched(&self, extra: &[PathBuf]) -> Vec<(Document, PathBuf)> {
        let own = self.sources.iter().map(|source| (source.document, sources::repository_file(&source.path)));
        let extra = extra.iter().filter_map(|path| match kind_of_file(path) {
            Some(document) => Some((document, path.clone())),
            None => {
                tracing::warn!(
                    target: LOG_TARGET,
                    path = %path.display(),
                    "--watch-document takes `.moves.ron`, `.animgraph.ron`, `default_camera.ron`, \
                     `default_cues.ron`, `default_effects.ron`, `.effects.ron`, `.ui.ron`, `combat_bindings.ron`, \
                     `default_targeting.ron`, `default_body.ron`, `default_character_motion.ron`, `default_hud.ron`, \
                     `default_holds.ron` or a `.luau` script"
                );
                None
            }
        });
        own.chain(extra).collect()
    }

    /// What a new fight starts from: see [`LiveMoves`].
    pub fn moves(&self) -> &LiveMoves {
        &self.moves
    }

    /// What a cook made of this document, if it's one that a cook makes.
    pub(crate) fn cooked_set(&self, origin: &str, content: &Content) -> Option<MoveSet> {
        let document = document_file_name(origin);
        let cooked = self.cooked.iter().find(|cooked| cooked.document == document)?;
        content.move_set(&cooked.handle)?.to_owned_set().ok()
    }

    /// Takes an edited document of moves, with what its moves that name clips read their tables from:
    /// `cooked`, or else the newest edit. An edit's tables came from a cook's, less those of a move it took
    /// out and under any keys it laid, so taking one back needs the cook. Says what became of it, or why
    /// what's playing stays.
    pub(crate) fn moves_document(
        &mut self,
        origin: &str,
        text: &str,
        cooked: Option<&MoveSet>,
        fight: LiveFight<'_>,
    ) -> Result<String, String> {
        let document = document_file_name(origin);
        self.check_takes(document)?;
        let running = cooked.or(self.moves.latest(document));
        let live = compile_document(text, running).map_err(|error| error_chain(&error))?;
        let taken = self.take_moves(document, live.set, fight)?;
        Ok(if live.motion_as_cooked {
            format!("{taken}; its clips' motion stays as last cooked, which only a cook changes")
        } else {
            taken
        })
    }

    /// Gives every simulation that plays `document` its new set. Nothing unknown gets as far as a set, so a
    /// misnamed file can't replace another's. A replay refuses before anything changes.
    fn take_moves(&mut self, document: &str, set: MoveSet, fight: LiveFight<'_>) -> Result<String, String> {
        self.check_takes(document)?;
        let LiveFight { combat, scene } = fight;
        let mut played = None;
        let mut moves_differently = false;
        let mut observe = |sim: &Simulation, show, before, (id, tuned)| {
            if let Tuned::Replaced { .. } = tuned {
                self.waiting.retain(|w| w.show != show || w.document != document);
                self.waiting.push(Waiting {
                    document: document.to_owned(),
                    show,
                    set: id,
                    stopwatch: Stopwatch::start(),
                });
                if before != set.movement().copied() {
                    moves_differently = true;
                    self.moving.retain(|m| m.show != show || m.document != document);
                    self.moving.push(Moving {
                        document: document.to_owned(),
                        show,
                        set: id,
                        run: sim.run(),
                        tick: sim.tick(),
                        stopwatch: Stopwatch::start(),
                    });
                }
            }
            if played.is_none() || matches!(tuned, Tuned::Replaced { .. }) {
                played = Some(tuned);
            }
        };
        if let Some(combat) = combat.filter(|combat| combat.plays(document).is_some()) {
            let before = current_movement(combat.simulation(), combat.plays(document));
            if let Some(tuned) = combat.tune(document, set.clone())? {
                observe(combat.simulation(), false, before, tuned);
            }
        }
        let before =
            scene.graph_show().and_then(|show| current_movement(show.simulation(), show.plays(document)));
        if let Some(tuned) = scene.tune_show(document, set.clone()) {
            observe(scene.graph_show().expect("the tuned show").simulation(), true, before, tuned);
        }
        if !matches!(played, Some(Tuned::Unchanged { .. })) {
            self.moves.remember(document, set);
            self.count_edit(document);
        }
        Ok(match played {
            Some(Tuned::Replaced { revision }) => {
                let mut reply = format!("moves of {document}, as revision {revision}");
                if moves_differently {
                    reply.push_str("; the next step moves by its new numbers");
                }
                reply
            }
            Some(Tuned::Unchanged { revision }) => {
                format!("moves of {document} with the same moves, still revision {revision}")
            }
            None => format!("moves of {document}, for the next fight: none plays it now"),
        })
    }

    /// A fight starts on the simulation's own cooked copy of its moves. A pack's set that differs from
    /// that is what a cook made of an edited document, as `cargo xtask run` makes one before it launches,
    /// so a fight starts from it, and a saved edit lasts past a relaunch. A fresh pack and a fresh copy
    /// are the same bytes, so this changes nothing (`tools/sapphire_pipeline/tests/player_moves.rs`).
    pub fn start_fight_from_cooks(&self, combat: &mut Combat, content: &Content) {
        for cooked in &self.cooked {
            let Some(set) = content.move_set(&cooked.handle).and_then(|set| set.to_owned_set().ok()) else {
                continue;
            };
            if combat.start_fight_from(&cooked.document, set) {
                tracing::info!(
                    target: LOG_TARGET,
                    document = %cooked.document,
                    "the fight starts from what a cook made of this document, not the build's copy",
                );
            }
        }
    }

    /// Says why a document of moves reaches nothing here, if it doesn't.
    fn check_takes(&self, document: &str) -> Result<(), String> {
        if self.takes(document) {
            return Ok(());
        }
        let known: Vec<&str> = self.documents_of(Document::Moves).collect();
        Err(format!("no fight here plays `{document}`: it takes {known:?}"))
    }

    /// Takes an edited cue table, for what fires a fight's cues, and has the renderer prewarm what its screen effects
    /// draw through and warm what its effects do. Says why not if a name it holds isn't there, keeping what fires.
    pub(crate) fn cue_document(
        &mut self,
        text: &str,
        show: &mut FightShow,
        scene: &mut Scene,
        renderer: &mut Renderer,
    ) -> Result<String, String> {
        let table = CueTable::from_ron(text).map_err(|error| error_chain(&error))?;
        show.set_cue_table(scene, table)?;
        renderer.prewarm_post(scene.effect_variants());
        warm_effects(show, renderer);
        self.count_edit(document_file_name(CUES_PATH));
        Ok(Document::Cues.name().to_owned())
    }

    /// Takes edited effects, for what a fight's cues and sword trails play, and has the renderer warm what they now
    /// draw through. Says why not if the cue table names one that's gone, keeping what plays.
    pub(crate) fn effects_document(
        &mut self,
        text: &str,
        show: &mut FightShow,
        scene: &mut Scene,
        renderer: &mut Renderer,
    ) -> Result<String, String> {
        let effects = sapphire_vfx::EffectLibrary::from_ron(text).map_err(|error| error_chain(&error))?;
        show.set_vfx_effects(scene, effects)?;
        warm_effects(show, renderer);
        self.count_edit(document_file_name(EFFECTS_PATH));
        Ok(Document::Effects.name().to_owned())
    }

    /// Takes an edited camera tuning, for the director and for what fires a fight's cues.
    pub(crate) fn camera_document(
        &mut self,
        text: &str,
        show: &mut FightShow,
        scene: &mut Scene,
    ) -> Result<String, String> {
        let tuning = CameraTuning::from_ron(text).map_err(|error| error_chain(&error))?;
        show.set_camera_tuning(scene, tuning)?;
        self.count_edit(document_file_name(CAMERA_PATH));
        Ok("camera's tuning".to_owned())
    }

    /// Takes an edited book of holds, for whoever takes hold next, and for the fights that are stood later.
    fn holds_document(
        &mut self,
        text: &str,
        documents: &mut FightDocuments,
        scene: &mut Scene,
    ) -> Result<String, String> {
        let book = HoldBook::from_ron(text).map_err(|error| error_chain(&error))?;
        documents.holds = book.clone();
        scene.set_holds(book);
        self.count_edit(document_file_name(HOLDS_PATH));
        Ok(format!("{}, for whoever takes hold next", Document::Holds.name()))
    }

    /// Takes the new versions of cooked sets among the asset server's `changes`, and returns what went
    /// wrong. Allocates nothing while none came.
    pub fn follow_packs(
        &mut self,
        changes: &[AssetChange],
        content: &Content,
        mut fight: LiveFight<'_>,
    ) -> Vec<String> {
        let mut errors = Vec::new();
        for change in changes {
            let AssetChange::Reloaded { id, kind: AssetKind::MoveSet, .. } = change else { continue };
            let Some(cooked) = self.cooked.iter().find(|cooked| cooked.handle.id() == *id) else { continue };
            let document = cooked.document.clone();
            let Some(set) = content.move_set(&cooked.handle) else { continue };
            let fight = LiveFight { combat: fight.combat.as_deref_mut(), scene: &mut *fight.scene };
            let taken = set.to_owned_set().map_err(|error| error_chain(&error)).and_then(|set| {
                let newest = self.newest_of(&document, set, &mut errors);
                self.take_moves(&document, newest, fight)
            });
            match taken {
                Ok(what) => tracing::info!(target: LOG_TARGET, what, "a pack replaced the moves"),
                Err(error) => errors.push(format!("{document}, from its pack: {error}")),
            }
        }
        errors
    }

    /// What to take of a pack's `cooked` set. A cook reads a document when it starts, so one that started
    /// before the newest save brings what the file said then, and taking that would undo the save with
    /// nothing to say so, while the file went on saying otherwise. So where there's a file it's the word,
    /// over the tables the cook made. What a cook read is the same bytes, and so no edit past its own. With
    /// no file, on a phone, or one that doesn't read yet, the cook is all there is.
    fn newest_of(&self, document: &str, cooked: MoveSet, errors: &mut Vec<String>) -> MoveSet {
        let named = self.files.iter().filter(|path| path.file_name().is_some_and(|name| name == document));
        let Some(path) = named.max_by_key(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok())
        else {
            return cooked;
        };
        let error = match std::fs::read_to_string(path) {
            Ok(text) => match compile_document(&text, Some(&cooked)) {
                Ok(live) => return live.set,
                Err(error) => error_chain(&error),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return cooked,
            Err(error) => error.to_string(),
        };
        errors.push(format!("{}: {error}. Falling back to the cooked moves", path.display()));
        cooked
    }

    /// Once a frame, after its fixed steps and before it draws: says when a step first moves by what an edit
    /// made, and when an attempt first plays it. Allocates nothing while no edit waits.
    pub fn after_steps(&mut self, combat: Option<&Combat>, scene: &Scene) {
        if self.waiting.is_empty() && self.moving.is_empty() {
            return;
        }
        // Set IDs and revisions are local to one simulation. Re-resolve a document
        // after a restart, and only observe a run still using the edit we installed.
        let observed = |document: &str, set: MoveSetId, show: bool| {
            let (sim, cast, id) = if show {
                let show = scene.graph_show()?;
                (show.simulation(), show.cast(), show.plays(document)?)
            } else {
                let combat = combat?;
                (combat.simulation(), combat.cast(), combat.plays(document)?)
            };
            (id == set && sim.move_library().current(id)? == self.moves.latest(document)?)
                .then_some((sim, cast))
        };
        self.moving.retain(|moving| {
            let Some((sim, cast)) = observed(&moving.document, moving.set, moving.show) else { return false };
            let same_run = moving.run == sim.run();
            let edited_at = if same_run { moving.tick } else { 0 };
            if sim.tick() <= edited_at {
                return true;
            }
            let actor = cast
                .iter()
                .map(|actor| sim.party().on_field(*actor))
                .find(|actor| sim.actor(*actor).is_some_and(|view| view.moves.set == Some(moving.set)));
            let Some(actor) = actor else { return true };
            let movement = sim.movement_of(actor).map(|movement| *movement.authored());
            let velocity =
                sim.actor(actor).map_or(sapphire_math::Vec3::ZERO, |view| view.controller.state.velocity);
            tracing::info!(
                target: LOG_TARGET,
                document = moving.document,
                actor = actor.raw(),
                tick = sim.tick(),
                run_speed = movement.map_or(0.0, |movement| movement.run_speed),
                speed = format_args!("{:.3}", (velocity.x * velocity.x + velocity.z * velocity.z).sqrt()),
                since_ms = format_args!("{:.1}", moving.stopwatch.elapsed().as_secs_f64() * 1e3),
                "the next step moves by the new numbers"
            );
            false
        });
        self.waiting.retain(|waiting| {
            let Some((sim, cast)) = observed(&waiting.document, waiting.set, waiting.show) else {
                return false;
            };
            let playing = cast.iter().find_map(|actor| {
                let actor = sim.party().on_field(*actor);
                let current = sim.actor(actor)?.moves.current?;
                let newest = sim.move_library().current_revision(waiting.set);
                let new = current.at.set == waiting.set && Some(current.at.revision) == newest;
                new.then_some((actor, current.at))
            });
            let Some((actor, at)) = playing else { return true };
            tracing::info!(
                target: LOG_TARGET,
                document = waiting.document,
                mv = sim.move_library().get(at).map_or("", |mv| mv.label()),
                revision = at.revision,
                actor = actor.raw(),
                tick = sim.tick(),
                since_ms = format_args!("{:.1}", waiting.stopwatch.elapsed().as_secs_f64() * 1e3),
                "the next attempt plays the new moves"
            );
            false
        });
    }

    /// Takes a script's new source, by its path or unique file name, for the fight running it: what it did, or why the
    /// fight keeps what it runs. Every fight after this one starts from it.
    pub fn script(
        &mut self,
        origin: &str,
        source: &str,
        combat: Option<&mut Combat>,
    ) -> Result<Reloaded, String> {
        let paths = || {
            self.sources
                .iter()
                .filter(|source| source.document == Document::Script)
                .map(|source| source.path.as_str())
        };
        let origin = origin.replace('\\', "/");
        let canonical = paths()
            .find(|path| Path::new(&origin).ends_with(path))
            .unwrap_or_else(|| document_file_name(&origin));
        let script = sapphire_script::host::source_path(canonical, paths())
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("{origin} isn't a script any fight here runs"))?
            .to_owned();
        let Some(combat) = combat else { return Err(format!("{script}: no fight is running")) };
        let reloaded = combat.reload_script(&script, source)?;
        if reloaded == Reloaded::Replaced {
            self.moves.remember_script(&script, source);
            self.count_edit(&script);
            tracing::info!(
                target: LOG_TARGET,
                script,
                tick = combat.simulation().tick(),
                "the fight's script is the new one from the next step"
            );
        }
        Ok(reloaded)
    }

    /// Every registered source, including ones a configured fight currently holds fixed.
    pub fn documents(&self) -> Vec<LiveDocument> {
        self.documents_for(None, false)
    }

    /// The documents to advertise for automatic pushes. An arena locks its bound graphs and
    /// the moves in its overhead simulation, but a save for another fight can still land.
    pub fn documents_for(&self, combat: Option<&Combat>, stock_inputs_locked: bool) -> Vec<LiveDocument> {
        let fixed = combat.filter(|combat| combat.simulation().overhead_presentation_pair().is_some());
        self.available_documents(fixed, stock_inputs_locked)
    }

    fn available_documents(&self, fixed: Option<&Combat>, locked_graphs: bool) -> Vec<LiveDocument> {
        let owner = |source: &Source| source.document.name().to_owned();
        self.sources
            .iter()
            .filter(|source| match source.document {
                Document::Graph => !locked_graphs,
                Document::Moves => {
                    !fixed.is_some_and(|fight| fight.plays(document_file_name(&source.path)).is_some())
                }
                _ => true,
            })
            .map(|source| LiveDocument {
                source: source.path.clone(),
                owner: owner(source),
                edits: source.edits,
            })
            .collect()
    }

    /// Whether `document`, a file name, is one of a fight's moves here.
    fn takes(&self, document: &str) -> bool {
        self.documents_of(Document::Moves).any(|known| known == document)
    }

    fn documents_of(&self, kind: Document) -> impl Iterator<Item = &str> {
        self.sources
            .iter()
            .filter(move |source| source.document == kind)
            .map(|source| document_file_name(&source.path))
    }

    /// The screen's document it watches, if one's on show.
    fn screen_source(&self) -> Option<String> {
        self.sources.iter().find(|source| source.document == Document::Ui).map(|source| source.path.clone())
    }

    fn count_edit(&mut self, document: &str) {
        if let Some(source) = self
            .sources
            .iter_mut()
            .find(|source| source.path == document || document_file_name(&source.path) == document)
        {
            source.edits += 1;
        }
    }
}

/// What a set's document says its actors move by, where that's a set this simulation plays.
fn current_movement(sim: &Simulation, set: Option<MoveSetId>) -> Option<ControllerProfile> {
    sim.move_library().current(set?)?.movement().copied()
}

/// What `cast` is playing, for live link's status.
pub fn attempts(sim: &Simulation, cast: &[ActorId]) -> Vec<MoveAttempt> {
    let library = sim.move_library();
    let window = |span: &Span| TickWindow { from: span.from, to: span.to };
    cast.iter()
        .filter_map(|actor| {
            let actor = sim.party().on_field(*actor);
            let view = sim.actor(actor)?;
            let current = view.moves.current?;
            let mv = library.get(current.at)?;
            Some(MoveAttempt {
                actor: actor.raw(),
                name: mv.label().to_owned(),
                revision: current.at.revision,
                newest_revision: library.current_revision(current.at.set)?,
                serial: current.serial,
                startup: mv.startup,
                active: mv.active,
                recovery: mv.recovery,
                hit_windows: mv.hitboxes.iter().map(|hitbox| window(&hitbox.span)).collect(),
                cancel_windows: mv.cancels.iter().map(|cancel| window(&cancel.span)).collect(),
            })
        })
        .collect()
}

/// What the first character playing the graph of file name `origin` is doing as of the last frame (M6 A9), for
/// live link's graph trace. A fighter the fixed step poses has none: its graph player plays nothing.
/// `character_kind` is the playable kind the character draws as (`Content::character_kind`).
pub fn graph_trace(
    origin: &str,
    show: &FightShow,
    scene: &Scene,
    character_kind: Option<AssetId>,
) -> Result<GraphTrace, String> {
    let (owner, _) = graph_of(origin)?;
    let characters = show.graph_characters(scene, character_kind, owner)?;
    trace_among(origin, owner, &characters, scene)
}

/// The trace of the first of `characters` the fixed step doesn't pose.
pub(crate) fn trace_among(
    origin: &str,
    owner: GraphKey,
    characters: &[(Entity, bool)],
    scene: &Scene,
) -> Result<GraphTrace, String> {
    let (shown, _) = characters.iter().find(|(_, fixed)| !fixed).ok_or_else(|| fixed_step(owner))?;
    let player = scene.graph_drawn(*shown).ok_or("its graph has gone, or no frame has played it yet")?;
    Ok(GraphTrace::of(player, document_file_name(origin), &owner.to_string(), characters.len()))
}

/// Pins `parameter` of the graph of file name `origin` to `value` (`Some`) on every character playing it, or
/// lets every one of its parameters go (`None`), from the next frame (M6 A9), and says how many took it. A
/// fighter the fixed step poses is left alone, and if that's all of them, refused. It's all or nothing: if any
/// of them would refuse the parameter (one mid-replacement onto a graph without it), none takes it. A
/// character that comes later (a new wave, a warrior made again) starts with none.
pub fn override_graph(
    origin: &str,
    set: Option<(&str, f32)>,
    show: &FightShow,
    scene: &mut Scene,
    character_kind: Option<AssetId>,
) -> Result<u32, String> {
    let (owner, _) = graph_of(origin)?;
    let characters = show.graph_characters(scene, character_kind, owner)?;
    override_among(origin, owner, set, &characters, scene)
}

/// [`override_graph`] on `characters`.
pub(crate) fn override_among(
    origin: &str,
    owner: GraphKey,
    set: Option<(&str, f32)>,
    characters: &[(Entity, bool)],
    scene: &mut Scene,
) -> Result<u32, String> {
    let playing: Vec<Entity> = characters
        .iter()
        .filter(|(entity, fixed)| !fixed && scene.world().get::<GraphDriver>(*entity).is_some())
        .map(|&(entity, _)| entity)
        .collect();
    if playing.is_empty() {
        return Err(fixed_step(owner));
    }
    let graph = document_file_name(origin);
    if let Some((parameter, value)) = set {
        // Named from the text sent: a release build prints a `Name` as its hash.
        let name = Name::intern(parameter);
        for &entity in &playing {
            let driver = scene.world().get::<GraphDriver>(entity).ok_or("its graph has gone")?;
            driver.check_override(name, value).map_err(|error| match error {
                OverrideError::NoSuchParameter(_) => {
                    format!("the graph `{graph}` has no parameter `{parameter}`, and the controller no input of that name")
                }
                OverrideError::NotANumber => format!("`{parameter}` takes a number, not {value}"),
                OverrideError::Full => format!("`{parameter}`: {error}"),
            })?;
        }
    }
    for &entity in &playing {
        let mut driver = scene.world_mut().get_mut::<GraphDriver>(entity).ok_or("its graph has gone")?;
        match set {
            Some((parameter, value)) => {
                driver
                    .override_parameter(Name::intern(parameter), value)
                    .map_err(|error| error.to_string())?;
            }
            None => driver.clear_overrides(),
        }
    }
    Ok(u32::try_from(playing.len()).unwrap_or(u32::MAX))
}

fn fixed_step(owner: GraphKey) -> String {
    format!(
        "the fixed step poses {owner} here, and reads every parameter of its graph: an override is presentation's"
    )
}

/// Whose graph a document with this name is, and its path, or why it reaches nothing here: an edit can
/// replace a fighter's graph, and any other would bind to the wrong character or fail for its clips.
fn graph_of(origin: &str) -> Result<(GraphKey, &'static str), String> {
    let document = document_file_name(origin);
    let graphs = [(GraphKey::playable(crate::playable::KIND), GRAPH_PATH), (ENEMY_GRAPH, ENEMY_GRAPH_PATH)];
    graphs.into_iter().find(|(_, path)| document == document_file_name(path)).ok_or_else(|| {
        let (character, enemy) = (document_file_name(GRAPH_PATH), document_file_name(ENEMY_GRAPH_PATH));
        format!("only `{character}` and `{enemy}` take edits, and a cook brings any other graph")
    })
}

pub(crate) fn kind_of_file(path: &Path) -> Option<Document> {
    let name = path.file_name()?.to_str()?;
    if name.ends_with(".moves.ron") {
        Some(Document::Moves)
    } else if name.ends_with(".animgraph.ron") {
        Some(Document::Graph)
    } else if name.ends_with(".ui.ron") {
        Some(Document::Ui)
    } else if name == document_file_name(CAMERA_PATH) {
        Some(Document::Camera)
    } else if name == document_file_name(CUES_PATH) {
        Some(Document::Cues)
    } else if sapphire_vfx::is_library_file(name) {
        // The compiled-in library, or a game's that cooks (M6 N1): either is what a fight's cues play, by the
        // rule the cook and the editor read.
        Some(Document::Effects)
    } else if name == document_file_name(BINDINGS_PATH) {
        Some(Document::Bindings)
    } else if name == document_file_name(TARGETING_PATH) {
        Some(Document::Targeting)
    } else if name == document_file_name(BODY_PATH) {
        Some(Document::Body)
    } else if name == document_file_name(MOTION_PATH) {
        Some(Document::CharacterMotion)
    } else if name == document_file_name(HUD_PATH) {
        Some(Document::Hud)
    } else if name == document_file_name(HOLDS_PATH) {
        Some(Document::Holds)
    } else if name.ends_with(".luau") {
        Some(Document::Script)
    } else {
        None
    }
}

/// Has the renderer warm, off the frame, what `show`'s effects now draw through (M6 N11): a fight declares only what
/// its cues can play, so a row edited to play another effect, or effects edited to take another family, would
/// otherwise build its pipelines at its first draw. Warming only adds what isn't built.
fn warm_effects(show: &FightShow, renderer: &mut Renderer) {
    let mut inventory = PipelineInventory::default();
    show.declare_pipelines(&mut inventory);
    let _request = renderer.warm(&inventory);
}

/// They need no GPU, but compile only in `dev` builds, which CI tests in its GPU job: run them with
/// `cargo test -p game_combat --features dev --lib tuning::`.
#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use sapphire_render::MeshHandle;
    use sapphire_stage::scene::joined::{self, HANDSHAKE, Never};

    use super::*;
    use crate::combat::CombatOption;
    use crate::combat::no_bindings;

    const SLICE: &str = include_str!("../../../crates/sapphire_moves/test_content/slice.moves.ron");
    const SLICE_FILE: &str = "slice.moves.ron";

    /// A file name of this process's own in the temp directory, deleted again when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let file = format!("sapphire-tuning-{}-{name}.sreplay", std::process::id());
            let path = std::env::temp_dir().join(file);
            let _ = std::fs::remove_file(&path);
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn tuning() -> LiveTuning {
        LiveTuning {
            moves: LiveMoves::default(),
            sources: vec![Source {
                path: "crates/sapphire_moves/test_content/slice.moves.ron".to_owned(),
                document: Document::Moves,
                edits: 0,
            }],
            waiting: Vec::new(),
            moving: Vec::new(),
            cooked: Vec::new(),
            files: Vec::new(),
        }
    }

    fn scene() -> Scene {
        Scene::with_character(MeshHandle::from_raw(0), [[0.0; 3]; 2], false)
    }

    fn recording(path: &Path) -> Combat {
        Combat::new(&CombatOption::Record {
            path: path.to_owned(),
            scenario: "duel".to_owned(),
            script: Some("attempts".to_owned()),
        })
        .expect("sets up")
    }

    fn slower_text() -> String {
        let mut document = MoveSetDocument::parse(SLICE).expect("parses");
        let light = document.moves.iter_mut().find(|mv| mv.name == "light_1").expect("there");
        light.startup += 2;
        light.recovery -= 2;
        for hitbox in &mut light.hitboxes {
            hitbox.from += 2;
            hitbox.to += 2;
        }
        document.to_text().expect("writes")
    }

    #[test]
    fn a_malformed_override_reports_its_path_and_fallback_and_recovers_on_the_next_save() {
        let scratch = Scratch::new("override");
        let name = scratch.0.file_name().unwrap().to_str().unwrap();
        let tuning = tuning().reading(scratch.0.clone());
        let cooked = MoveSetDocument::parse(SLICE).unwrap().compile().unwrap();
        let mut errors = Vec::new();
        assert_eq!(tuning.newest_of(name, cooked.clone(), &mut errors), cooked);
        assert!(errors.is_empty());
        std::fs::write(&scratch.0, "(broken").unwrap();
        assert_eq!(tuning.newest_of(name, cooked.clone(), &mut errors), cooked);
        let issue = errors.pop().unwrap();
        assert!(issue.contains(name) && issue.contains("cooked moves"), "{issue}");
        std::fs::write(&scratch.0, slower_text()).unwrap();
        assert_ne!(tuning.newest_of(name, cooked.clone(), &mut errors), cooked);
        assert!(errors.is_empty());
    }

    /// The rule the whole package is for, through the app's own path: pushed text, the next attempt.
    #[test]
    fn a_document_reaches_the_fight_by_its_file_name_and_refuses_what_it_cant_take() {
        let scratch = Scratch::new("reach");
        let mut combat = recording(&scratch.0);
        let mut scene = scene();
        let mut tuning = tuning();
        let mut take = |tuning: &mut LiveTuning, combat: &mut Combat, name: &str, text: &str| {
            tuning.moves_document(name, text, None, LiveFight { combat: Some(combat), scene: &mut scene })
        };

        let reply = take(&mut tuning, &mut combat, SLICE_FILE, &slower_text()).expect("a good document");
        assert!(reply.contains("revision 1"), "{reply}");
        assert_eq!(tuning.documents()[0].edits, 1);
        let again = take(&mut tuning, &mut combat, SLICE_FILE, &slower_text()).expect("the same document");
        assert!(again.contains("still revision 1"), "{again}");
        assert_eq!(tuning.documents()[0].edits, 1, "saving it again edits nothing");

        // A bad one names the move and the track, and keeps what's playing.
        let mut bad = MoveSetDocument::parse(SLICE).expect("parses");
        bad.moves[0].hitboxes[0].to = 400;
        let error = take(&mut tuning, &mut combat, SLICE_FILE, &bad.to_text().expect("writes"))
            .expect_err("a window past its move's end");
        assert!(error.contains("move `light_1`, track `hitboxes`"), "{error}");
        let error = take(&mut tuning, &mut combat, SLICE_FILE, "(not a document").expect_err("no document");
        assert!(!error.is_empty());

        // Another file's name, whatever its moves, reaches nothing.
        let error = take(&mut tuning, &mut combat, "other.moves.ron", SLICE).expect_err("nobody plays it");
        assert!(error.contains("other.moves.ron") && error.contains(SLICE_FILE), "{error}");

        // The next good one works.
        let mut good = MoveSetDocument::parse(&slower_text()).expect("parses");
        good.moves[0].recovery += 1;
        let reply =
            take(&mut tuning, &mut combat, SLICE_FILE, &good.to_text().expect("writes")).expect("good");
        assert!(reply.contains("revision 2"), "{reply}");

        // And an attempt plays it, which the first frame on it says.
        assert_eq!(tuning.waiting.len(), 1);
        let cast = combat.cast().to_vec();
        combat.step(&mut no_bindings);
        tuning.after_steps(Some(&combat), &scene);
        assert!(tuning.waiting.is_empty(), "an attempt reads it");
        let playing = attempts(combat.simulation(), &cast);
        let light = playing.iter().find(|attempt| attempt.name == "light_1").expect("the player's");
        assert_eq!((light.revision, light.newest_revision, light.startup), (2, 2, 7));
        assert!(!light.hit_windows.is_empty());
    }

    /// How a character moves, through the app's own path: the reply says the next step reads it, and the
    /// first frame past that step says it did. A number past its limit keeps what's playing, naming both the
    /// section and the number, and saving what's there again says nothing of new numbers.
    #[test]
    fn a_saved_movement_reaches_the_next_step_and_a_bad_one_is_refused_by_name() {
        let scratch = Scratch::new("movement");
        let mut combat = recording(&scratch.0);
        let mut scene = scene();
        let mut tuning = tuning();
        let mut take = |tuning: &mut LiveTuning, combat: &mut Combat, text: &str| {
            tuning.moves_document(
                SLICE_FILE,
                text,
                None,
                LiveFight { combat: Some(combat), scene: &mut scene },
            )
        };
        let with =
            |numbers: &str| SLICE.replacen("fighter: (", &format!("fighter: (\nmovement: ({numbers}),"), 1);

        let reply = take(&mut tuning, &mut combat, &with("run_speed: 8.0")).expect("a good document");
        assert!(reply.contains("the next step moves by its new numbers"), "{reply}");
        assert_eq!(tuning.moving.len(), 1);
        tuning.after_steps(Some(&combat), &self::scene());
        assert_eq!(tuning.moving.len(), 1, "no step has read it yet");
        combat.step(&mut no_bindings);
        tuning.after_steps(Some(&combat), &self::scene());
        assert!(tuning.moving.is_empty(), "a step has");
        let player = combat.cast()[0];
        let movement = combat.simulation().movement_of(player).expect("it has one");
        assert_eq!(movement.authored().run_speed, 8.0);

        let reply = take(&mut tuning, &mut combat, &with("run_speed: 8.0")).expect("the same document");
        assert!(reply.contains("still revision 1") && !reply.contains("new numbers"), "{reply}");

        let error = take(&mut tuning, &mut combat, &with("run_speed: 600.0")).expect_err("past its limit");
        assert!(error.contains("`movement`") && error.contains("`run_speed` is 600"), "{error}");
        let movement = combat.simulation().movement_of(player).expect("it has one");
        assert_eq!(movement.authored().run_speed, 8.0, "and what's playing stays");

        // An edit that doesn't touch how anyone moves doesn't claim to.
        let text = with("run_speed: 8.0");
        assert!(text.contains("health: 300,"), "the edit below is one");
        let reply = take(&mut tuning, &mut combat, &text.replacen("health: 300,", "health: 280,", 1));
        let reply = reply.expect("a good document");
        assert!(reply.contains("as revision 2") && !reply.contains("new numbers"), "{reply}");
    }

    /// A replay plays what it recorded, so an edit is refused, and says why.
    #[test]
    fn a_replay_refuses_a_live_edit() {
        let scratch = Scratch::new("replay");
        let mut recorded = recording(&scratch.0);
        recorded.step(&mut no_bindings);
        recorded.finish().expect("writes");
        let option = CombatOption::Replay { path: scratch.0.clone(), to_end: true };
        let mut replay = Combat::new(&option).expect("reads");
        let mut scene = scene();
        let error = tuning()
            .moves_document(
                SLICE_FILE,
                &slower_text(),
                None,
                LiveFight { combat: Some(&mut replay), scene: &mut scene },
            )
            .expect_err("it plays what it recorded");
        assert!(error.contains("replay"), "{error}");
    }

    /// `text`'s document, with `light_1`'s root coming from a clip instead of its keys.
    fn with_a_clip(text: &str) -> MoveSetDocument {
        let mut document = MoveSetDocument::parse(text).expect("parses");
        let light = document.moves.iter_mut().find(|mv| mv.name == "light_1").expect("there");
        light.motion.root.clear();
        light.motion.clip = Some(sapphire_moves::ClipMotionDocument {
            source: "6d321a52-1aed-4279-bc32-a177b8fd81d4".to_owned(),
            name: None,
            rig: None,
            root: sapphire_moves::RootSource::Clip,
            paths: Vec::new(),
        });
        document
    }

    /// What a cook makes of `document`, every clip standing still.
    fn cook(document: &MoveSetDocument) -> MoveSet {
        let tables = |mv: &sapphire_moves::MoveDocument| {
            let root = vec![sapphire_moves::RootSample::ZERO; mv.ticks() as usize + 1];
            let baked = sapphire_moves::BakedTables::new(root, Vec::new());
            mv.motion.clip.as_ref().map(|_| baked).transpose().map_err(|error| error.to_string())
        };
        document.compile_with(tables).expect("a cook")
    }

    /// Moves that name clips, as a real character's do: a saved window plays with no cook, on the tables
    /// the cook baked, and the reply says what it left alone. With no cook behind it, it's refused.
    #[test]
    fn an_edit_of_moves_with_clips_reads_the_tables_a_cook_baked() {
        let cooked =
            cook(&with_a_clip(include_str!("../../../crates/sapphire_moves/test_content/slice.moves.ron")));
        let edited = with_a_clip(&slower_text());
        let text = edited.to_text().expect("writes");

        let scratch = Scratch::new("clips");
        let mut combat = recording(&scratch.0);
        let mut scene = scene();
        let mut tuning = tuning();
        let error = tuning
            .moves_document(
                SLICE_FILE,
                &text,
                None,
                LiveFight { combat: Some(&mut combat), scene: &mut scene },
            )
            .expect_err("nothing to read its motion from");
        assert!(error.contains("only a cook"), "{error}");

        let reply = tuning
            .moves_document(
                SLICE_FILE,
                &text,
                Some(&cooked),
                LiveFight { combat: Some(&mut combat), scene: &mut scene },
            )
            .expect("no cook needed");
        assert!(reply.contains("as revision 1") && reply.contains("as last cooked"), "{reply}");
        let set = combat.plays(SLICE_FILE).expect("it plays this");
        assert!(combat.simulation().move_library().is_current(set, &cook(&edited)));

        // A later edit reads the last, with no cook handed over.
        let reply = tuning
            .moves_document(
                SLICE_FILE,
                &text,
                None,
                LiveFight { combat: Some(&mut combat), scene: &mut scene },
            )
            .expect("it has the tables now");
        assert!(reply.contains("still revision 1"), "{reply}");
    }

    /// Taking an edit back gives back the clip's motion, which the edit itself may no longer have: a move
    /// taken out and put back, and keys laid over a clip's root and taken off it.
    #[test]
    fn an_edit_taken_back_plays_what_the_cook_baked() {
        let scratch = Scratch::new("taken-back");
        let mut combat = recording(&scratch.0);
        let mut scene = scene();
        let mut tuning = tuning();
        let document = with_a_clip(SLICE);
        let cooked = cook(&document);
        let mut take = |combat: &mut Combat, document: &MoveSetDocument| {
            let text = document.to_text().expect("writes");
            let fight = LiveFight { combat: Some(combat), scene: &mut scene };
            tuning.moves_document(SLICE_FILE, &text, Some(&cooked), fight)
        };
        let plays = |combat: &Combat, set: &MoveSet| {
            let id = combat.plays(SLICE_FILE).expect("it plays this");
            combat.simulation().move_library().is_current(id, set)
        };

        let mut without = document.clone();
        without.moves.retain(|mv| mv.name != "light_1");
        without.neutral.retain(|neutral| neutral.target != "light_1");
        for mv in &mut without.moves {
            for cancel in &mut mv.cancels {
                cancel.allow.retain(|allow| allow.target != "light_1");
            }
            mv.cancels.retain(|cancel| !cancel.allow.is_empty());
        }
        take(&mut combat, &without).expect("nothing needs it");
        assert!(!plays(&combat, &cooked));
        take(&mut combat, &document).expect("the cook still has the move");
        assert!(plays(&combat, &cooked));

        let mut keyed = document.clone();
        let light = keyed.moves.iter_mut().find(|mv| mv.name == "light_1").expect("there");
        light.motion.root = vec![sapphire_moves::RootKey { at: 5, offset: [0.0, 0.0, 0.5], yaw: 0.0 }];
        take(&mut combat, &keyed).expect("keys need no cook");
        assert!(!plays(&combat, &cooked));
        take(&mut combat, &document).expect("a good document");
        assert!(plays(&combat, &cooked), "the clip's root again, not the keys");
    }

    /// A recording that crossed an edit says so when it's saved, and the file holds what came before.
    #[test]
    fn a_recording_ends_its_file_at_a_live_edit_and_says_so() {
        let scratch = Scratch::new("cut");
        let mut combat = recording(&scratch.0);
        let mut scene = scene();
        let mut tuning = tuning();
        for _ in 0..20 {
            combat.step(&mut no_bindings);
        }
        tuning
            .moves_document(
                SLICE_FILE,
                &slower_text(),
                None,
                LiveFight { combat: Some(&mut combat), scene: &mut scene },
            )
            .expect("a good document");
        for _ in 0..20 {
            combat.step(&mut no_bindings);
        }
        assert_eq!(combat.simulation().tick(), 40, "the fight goes on");
        assert_eq!(combat.edited_at(), Some(20));
        combat.finish().expect("writes");
        let replay = sapphire_gameplay::replay::Replay::decode(&std::fs::read(&scratch.0).expect("written"))
            .expect("reads");
        assert_eq!(replay.ticks(), 20);
    }

    #[test]
    fn targeting_warns_once_at_the_last_recorded_tick() {
        use std::sync::{Arc, Mutex};
        use tracing::span::{Attributes, Id, Record};

        #[derive(Clone, Default)]
        struct Warnings(Arc<Mutex<Vec<u64>>>);

        impl tracing::field::Visit for Warnings {
            fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
                if field.name() == "tick" {
                    self.0.lock().unwrap().push(value);
                }
            }
            fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
        }

        impl tracing::Subscriber for Warnings {
            fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
                *metadata.level() == tracing::Level::WARN && metadata.target() == LOG_TARGET
            }
            fn new_span(&self, _: &Attributes<'_>) -> Id {
                Id::from_u64(1)
            }
            fn record(&self, _: &Id, _: &Record<'_>) {}
            fn record_follows_from(&self, _: &Id, _: &Id) {}
            fn event(&self, event: &tracing::Event<'_>) {
                event.record(&mut self.clone());
            }
            fn enter(&self, _: &Id) {}
            fn exit(&self, _: &Id) {}
        }

        let scratch = Scratch::new("targeting");
        let mut combat = recording(&scratch.0);
        for _ in 0..20 {
            combat.step(&mut no_bindings);
        }
        let log = Warnings::default();
        tracing::subscriber::with_default(log.clone(), || {
            let mut weights = TargetingTuning::shipped();
            combat.tune_targeting(weights).unwrap();
            assert_eq!(combat.edited_at(), None);
            weights.soft_lock.direction *= 0.9;
            combat.tune_targeting(weights).unwrap();
            combat.tune_targeting(weights).unwrap();
            combat.step(&mut no_bindings);
            combat.tune_targeting(TargetingTuning::shipped()).unwrap();
        });
        assert_eq!(combat.edited_at(), Some(20));
        assert_eq!(*log.0.lock().unwrap(), [20]);
    }

    /// A saved book is the scene's at once and the next fight's too, and one with a fault changes neither.
    #[test]
    fn a_saved_book_of_holds_is_for_whoever_takes_hold_next() {
        const SHIPPED: &str = include_str!("../../../crates/sapphire_stage/default_holds.ron");
        let (mut scene, mut tuning, mut documents) = (scene(), tuning(), FightDocuments::shipped());
        let mut save = |text: &str| {
            let reply = tuning.holds_document(text, &mut documents, &mut scene);
            // Nobody has a body here: a hold that's in the book fails by that, and another by its name.
            let refused = scene
                .hold(HANDSHAKE, &[scene.character(); 2], joined::Source::Runtime)
                .expect_err("nobody's there");
            (reply, documents.holds.apart(HANDSHAKE).is_some(), refused != Never::NoSuchHold.into())
        };
        let (error, next_has_it, has_it) = save(&SHIPPED.replacen("palm_r", "paw_r", 1));
        assert!(error.expect_err("a fault").contains("paw_r"));
        assert!(next_has_it && has_it);
        let (reply, next_has_it, has_it) = save(&SHIPPED.replacen("handshake", "wave", 1));
        assert!(reply.expect("a good book").contains("holds"));
        assert!(!next_has_it && !has_it);
    }

    /// With no fight running, an edit waits for the next, whose file says what it ran on.
    #[test]
    fn an_edit_with_no_fight_running_is_what_the_next_one_starts_from() {
        let mut scene = scene();
        let mut tuning = tuning();
        let reply = tuning
            .moves_document(SLICE_FILE, &slower_text(), None, LiveFight { combat: None, scene: &mut scene })
            .expect("a good document");
        assert!(reply.contains("next fight"), "{reply}");
        let dir = std::env::temp_dir().join(format!("sapphire-tuning-{}-next", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut recorder = crate::combat::SessionRecorder::new(dir.clone());
        let mut combat = None;
        recorder.start_tuned(&mut combat, "duel", tuning.moves());
        let fight = combat.as_ref().expect("started");
        let set = sapphire_gameplay::replay::find_scenario(&SCENARIOS, "duel")
            .and_then(|scenario| scenario.set_of(SLICE_FILE))
            .expect("its set");
        let library = fight.simulation().move_library();
        let edited = compile_document(&slower_text(), None).expect("compiles");
        assert!(library.is_current(set, &edited.set));
        assert_eq!(library.current_revision(set), Some(0));
        recorder.discard(&mut combat);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A fight's script takes an edit from the next step, keeping its board; a recording ends its file at it;
    /// and the next fight starts on it. One for another file, or one that doesn't cook, changes nothing.
    #[test]
    fn a_script_reaches_the_fight_running_it_and_the_next_starts_on_it() {
        use sapphire_script::scenarios::{
            ARENA_SCRIPTED, ARENA_SCRIPTED_FILE, ARENA_SCRIPTED_PATH, SCRIPTED,
        };
        let scratch = Scratch::new("script");
        let mut combat = Combat::new(&CombatOption::Record {
            path: scratch.0.clone(),
            scenario: SCRIPTED[0].name.to_owned(),
            script: Some("fight-back".to_owned()),
        })
        .expect("sets up");
        let mut tuning = tuning();
        tuning.sources.push(Source {
            path: ARENA_SCRIPTED_PATH.to_owned(),
            document: Document::Script,
            edits: 0,
        });
        for _ in 0..30 {
            combat.step(&mut no_bindings);
        }
        let board = *combat.simulation().scripts().expect("it runs a script").board();
        let edited = format!("-- An edit: other lines, other bytes.\n{ARENA_SCRIPTED}");
        assert!(tuning.script("other.luau", &edited, Some(&mut combat)).is_err(), "no fight runs it");
        assert!(tuning.script(ARENA_SCRIPTED_FILE, "return {", Some(&mut combat)).is_err());
        assert!(tuning.script(ARENA_SCRIPTED_FILE, &edited, None).is_err(), "no fight");
        assert_eq!(combat.edited_at(), None, "nothing landed");

        let replaced = tuning.script(ARENA_SCRIPTED_FILE, &edited, Some(&mut combat));
        assert_eq!(replaced, Ok(Reloaded::Replaced));
        assert_eq!(combat.simulation().scripts().expect("it runs a script").board(), &board, "kept");
        assert_eq!(combat.edited_at(), Some(30));
        let again = tuning.script(ARENA_SCRIPTED_FILE, &edited, Some(&mut combat));
        assert_eq!(again, Ok(Reloaded::Unchanged));
        assert_eq!(tuning.documents().last().map(|document| document.edits), Some(1));

        let (next, _) = tuning.moves().start(&SCRIPTED[0], SCRIPTED[0].config).expect("starts");
        assert_eq!(next.tables_hash(), combat.simulation().tables_hash(), "on the edit");
        for _ in 0..10 {
            combat.step(&mut no_bindings);
        }
        combat.finish().expect("writes");
        let replay = sapphire_gameplay::replay::Replay::decode(&std::fs::read(&scratch.0).expect("written"))
            .expect("reads");
        assert_eq!(replay.ticks(), 30);
    }

    #[test]
    fn a_files_name_says_what_kind_of_document_it_is() {
        assert_eq!(kind_of_file(Path::new("x/fighter.moves.ron")), Some(Document::Moves));
        assert_eq!(kind_of_file(Path::new("x/character.animgraph.ron")), Some(Document::Graph));
        assert_eq!(kind_of_file(Path::new("x/menu.ui.ron")), Some(Document::Ui));
        assert_eq!(kind_of_file(Path::new("x/default_camera.ron")), Some(Document::Camera));
        assert_eq!(kind_of_file(Path::new("x/default_cues.ron")), Some(Document::Cues));
        assert_eq!(kind_of_file(Path::new("x/default_effects.ron")), Some(Document::Effects));
        assert_eq!(kind_of_file(Path::new("x/combat.effects.ron")), Some(Document::Effects));
        assert_eq!(kind_of_file(Path::new("x/default_holds.ron")), Some(Document::Holds));
        assert_eq!(kind_of_file(Path::new("x/boss.luau")), Some(Document::Script));
        assert_eq!(kind_of_file(Path::new("x/default_day.ron")), None);
    }

    /// `player.moves.ron` with `light_1` two ticks later, over `running`, as a save with no cook makes it.
    fn later_light(running: &MoveSet) -> MoveSet {
        let text = include_str!("../../../content/combat/player/player.moves.ron");
        let mut document = MoveSetDocument::parse(text).expect("parses");
        let light = document.moves.iter_mut().find(|mv| mv.name == "light_1").expect("there");
        light.startup += 2;
        light.recovery -= 2;
        for hitbox in &mut light.hitboxes {
            hitbox.from += 2;
            hitbox.to += 2;
        }
        compile_document(&document.to_text().expect("writes"), Some(running)).expect("compiles").set
    }

    fn a_fight() -> Combat {
        let option = CombatOption::Fight { script: Some("attempts".to_owned()), party: false };
        Combat::new(&option).expect("it starts")
    }

    /// A fight with no file takes a live edit, ends no file over it, and starts over from it: revision 0,
    /// as if the build had it.
    #[test]
    fn a_fight_takes_an_edit_and_starts_over_from_it() {
        const PLAYER: &str = "player.moves.ron";
        let mut combat = a_fight();
        let id = combat.plays(PLAYER).expect("it plays this document");
        let edited = later_light(combat.simulation().move_library().current(id).expect("it runs"));
        let tuned = combat.tune(PLAYER, edited.clone()).expect("no refusal");
        assert_eq!(tuned, Some((id, Tuned::Replaced { revision: 1 })));
        assert_eq!(combat.edited_at(), None, "it has no file to end");
        let same = combat.tune(PLAYER, edited.clone()).expect("no refusal");
        assert_eq!(same, Some((id, Tuned::Unchanged { revision: 1 })));

        combat.restart();
        let library = combat.simulation().move_library();
        assert_eq!(library.current_revision(id), Some(0));
        assert!(library.is_current(id, &edited));
        assert_eq!(combat.simulation().tick(), 0);
    }

    #[test]
    fn a_movement_edit_observes_the_first_step_after_a_restart() {
        const PLAYER: &str = "player.moves.ron";
        let mut live = tuning();
        live.sources.push(Source {
            path: "content/combat/player/player.moves.ron".into(),
            document: Document::Moves,
            edits: 0,
        });
        let mut combat = a_fight();
        let mut scene = scene();
        for _ in 0..45 {
            combat.step(&mut no_bindings);
        }
        let id = combat.plays(PLAYER).unwrap();
        let current = combat.simulation().move_library().current(id).unwrap();
        let mut doc =
            MoveSetDocument::parse(include_str!("../../../content/combat/player/player.moves.ron")).unwrap();
        let mut profile = current.movement().copied().unwrap_or_default();
        profile.run_speed = if profile.run_speed == 8.0 { 7.5 } else { 8.0 };
        doc.fighter.as_mut().unwrap().movement = Some(profile);
        let set = compile_document(&doc.to_text().unwrap(), Some(current)).unwrap().set;
        live.take_moves(PLAYER, set, LiveFight { combat: Some(&mut combat), scene: &mut scene }).unwrap();
        assert_eq!(live.moving[0].tick, 45);
        combat.restart();
        live.after_steps(Some(&combat), &scene);
        assert_eq!(live.moving.len(), 1);
        combat.step(&mut no_bindings);
        live.after_steps(Some(&combat), &scene);
        assert_eq!(combat.simulation().tick(), 1);
        assert_eq!(
            combat.simulation().movement_of(combat.cast()[0]).unwrap().authored().run_speed,
            profile.run_speed
        );
        assert!(live.moving.is_empty());
    }

    #[test]
    fn a_scenario_reusing_the_slot_discards_the_observation_before_any_attempt() {
        let scratch = Scratch::new("other-scenario");
        let mut duel = recording(&scratch.0);
        let mut scene = scene();
        let mut live = tuning();
        live.moves_document(
            SLICE_FILE,
            &slower_text(),
            None,
            LiveFight { combat: Some(&mut duel), scene: &mut scene },
        )
        .unwrap();
        let arena = a_fight();
        assert_eq!(arena.plays("player.moves.ron"), Some(live.waiting[0].set));
        assert!(arena.plays(SLICE_FILE).is_none());
        live.after_steps(Some(&arena), &scene);
        assert!(live.waiting.is_empty(), "remove before a move could read the unrelated revision");
    }

    /// In `arena-captain` the captain plays a copy of the warrior's moves (M3 B3b): a live edit of the
    /// document reaches both sets, and says what the first did.
    #[test]
    fn an_edit_of_moves_two_kinds_play_reaches_both() {
        const WARRIOR: &str = "warrior.moves.ron";
        let scratch = Scratch::new("two-kinds");
        let option = CombatOption::Record {
            path: scratch.0.clone(),
            scenario: "arena-captain".to_owned(),
            script: Some("fight-back".to_owned()),
        };
        let mut combat = Combat::new(&option).expect("sets up");
        // The warrior is the first kind, on the set its document loads, and the captain plays the copy.
        let kinds = combat.kinds_of_enemy().expect("its kinds");
        let (warrior, copy) = (kinds[0].set, kinds[1].set);
        assert_eq!(combat.plays(WARRIOR), Some(warrior));
        assert_ne!(warrior, copy);
        let running = combat.simulation().move_library().current(warrior).expect("it runs").clone();
        let mut document =
            MoveSetDocument::parse(include_str!("../../../content/combat/enemy/warrior.moves.ron"))
                .expect("parses");
        document.moves[0].recovery += 1;
        let edited =
            compile_document(&document.to_text().expect("writes"), Some(&running)).expect("compiles").set;

        let tuned = combat.tune(WARRIOR, edited.clone()).expect("no refusal");
        assert_eq!(tuned, Some((warrior, Tuned::Replaced { revision: 1 })));
        let library = combat.simulation().move_library();
        for set in [warrior, copy] {
            assert!(library.is_current(set, &edited), "{set:?}");
        }
        assert!(library.mind(copy).is_some(), "the copy is still the captain's");
    }

    /// All of a party plays one document, so an edit of it reaches a party's fight as it does anyone's, and
    /// the next fight starts from it as a party.
    #[test]
    fn a_partys_fight_takes_an_edit_and_starts_over_from_it() {
        const PLAYER: &str = "player.moves.ron";
        let option = CombatOption::Fight { script: Some("attempts".to_owned()), party: true };
        let mut combat = Combat::new(&option).expect("it starts");
        let id = combat.plays(PLAYER).expect("it plays this document");
        let edited = later_light(combat.simulation().move_library().current(id).expect("it runs"));
        let tuned = combat.tune(PLAYER, edited.clone()).expect("no refusal");
        assert_eq!(tuned, Some((id, Tuned::Replaced { revision: 1 })));

        combat.restart();
        let simulation = combat.simulation();
        assert!(simulation.move_library().is_current(id, &edited));
        assert_eq!(simulation.party().slots().count(), sapphire_gameplay::PARTY_SLOTS);
    }

    /// A fight that hasn't stepped starts from a cook that differs from the build's copy, and goes on
    /// starting from it. A cook that doesn't differ, a set it doesn't play and a fight under way change
    /// nothing.
    #[test]
    fn a_fight_starts_from_a_newer_cook_of_its_moves() {
        const PLAYER: &str = "player.moves.ron";
        let mut combat = a_fight();
        let id = combat.plays(PLAYER).expect("it plays this document");
        let baked = sapphire_gameplay::replay::player_moves().expect("reads");
        let edited = later_light(&baked);
        assert!(!combat.start_fight_from(PLAYER, baked.clone()), "the same bytes");
        assert!(!combat.start_fight_from(SLICE_FILE, edited.clone()), "not one of this fight's");
        let hash = combat.simulation().tables_hash();
        assert!(combat.start_fight_from(PLAYER, edited.clone()));
        assert_ne!(combat.simulation().tables_hash(), hash);
        assert_eq!(combat.simulation().move_library().current_revision(id), Some(0));
        assert!(combat.simulation().move_library().is_current(id, &edited));
        combat.restart();
        assert!(combat.simulation().move_library().is_current(id, &edited), "the next fight too");

        combat.step(&mut no_bindings);
        assert!(!combat.start_fight_from(PLAYER, baked), "under way");
    }

    /// The paths this module watches are the files the build compiled in.
    #[test]
    fn the_documents_it_watches_are_there() {
        for path in [
            GRAPH_PATH,
            CAMERA_PATH,
            CUES_PATH,
            SHOW_MOVES_PATH,
            BINDINGS_PATH,
            TARGETING_PATH,
            BODY_PATH,
            MOTION_PATH,
            HUD_PATH,
            HOLDS_PATH,
        ] {
            assert!(sources::repository_file(path).is_file(), "{path}");
        }
        let quiet = LiveTuning::sources_of(&QUIET);
        assert!(quiet.iter().any(|source| source.path == HOLDS_PATH && source.document == Document::Holds));
        let camera = std::fs::read_to_string(sources::default_camera()).expect("the camera's document");
        assert_eq!(CameraTuning::from_ron(&camera).expect("reads"), CameraTuning::default_tuning());
        assert!(sources::repository_file(CAMERA_PATH).ends_with("default_camera.ron"));
        let cues = std::fs::read_to_string(sources::default_cues()).expect("the cue table's document");
        assert_eq!(CueTable::from_ron(&cues).expect("reads"), sapphire_cues::default_table());
        assert!(sources::repository_file(CUES_PATH).ends_with("default_cues.ron"));
        let effects = std::fs::read_to_string(sources::repository_file(EFFECTS_PATH)).expect("the effects");
        let shipped = sapphire_vfx::EffectLibrary::default_effects();
        assert_eq!(sapphire_vfx::EffectLibrary::from_ron(&effects).expect("reads"), shipped);
    }

    /// A run with nothing live in it but the scenarios' moves.
    const QUIET: TunedRun<'static> = TunedRun {
        camera_director: false,
        cues: false,
        graph_show: false,
        arena_fight: false,
        screen: None,
        hud: false,
        reads_files: true,
        extra_documents: &[],
    };

    #[test]
    fn a_stock_arena_only_withholds_its_active_moves_and_graphs() {
        let mut tuning = tuning();
        tuning.sources =
            LiveTuning::sources_of(&TunedRun { arena_fight: true, camera_director: true, ..QUIET });
        let combat = Combat::new(&CombatOption::Fight { script: None, party: false }).expect("arena");
        let served = tuning.documents_for(Some(&combat), false);
        let stock = tuning.available_documents(Some(&combat), true);
        let lists = |docs: &[LiveDocument], file: &str| docs.iter().any(|doc| doc.source.ends_with(file));
        for path in ["player.moves.ron", "warrior.moves.ron", GRAPH_PATH, ENEMY_GRAPH_PATH] {
            assert!(lists(&served, path), "{path}");
            assert!(!lists(&stock, path), "{path}");
        }
        for path in [SLICE_FILE, CAMERA_PATH] {
            assert!(lists(&served, path) && lists(&stock, path), "{path}");
        }
    }

    /// A real fight's fighters each play a graph, so a run of one watches both and lists them for
    /// `link watch`. A graph show has no enemy, and a graph that's neither's never lands on either.
    #[test]
    fn a_fight_takes_both_its_fighters_graphs_and_no_other() {
        let graphs = |run: TunedRun<'_>| {
            let sources = LiveTuning::sources_of(&run);
            let found = sources.iter().filter(|source| source.document == Document::Graph);
            found.map(|source| source.path.clone()).collect::<Vec<_>>()
        };
        assert_eq!(graphs(TunedRun { arena_fight: true, ..QUIET }), [GRAPH_PATH, ENEMY_GRAPH_PATH]);
        assert_eq!(graphs(TunedRun { graph_show: true, ..QUIET }), [GRAPH_PATH]);
        assert_eq!(graphs(QUIET), Vec::<String>::new());
        let heroine = GraphKey::playable(crate::playable::KIND);
        assert_eq!(graph_of("x/character.animgraph.ron").map(|(owner, _)| owner), Ok(heroine));
        assert_eq!(graph_of("warrior.animgraph.ron").map(|(owner, _)| owner), Ok(ENEMY_GRAPH));
        let refused = graph_of("slime.animgraph.ron").expect_err("nobody plays it");
        assert!(refused.contains("warrior.animgraph.ron"), "{refused}");
    }

    /// The cue table has one route: a watched file and a pushed one both go through its `Document` row, and
    /// only a run that fires cues watches it, or lists it for `link watch`.
    #[test]
    fn the_cue_table_is_a_document_of_a_run_that_fires_cues() {
        let has = |sources: &[Source], document, path: &str| {
            sources.iter().any(|source| source.document == document && source.path == path)
        };
        let firing = LiveTuning::sources_of(&TunedRun { cues: true, ..QUIET });
        assert!(has(&firing, Document::Cues, CUES_PATH));
        assert!(has(&firing, Document::Effects, EFFECTS_PATH), "its sparks and trails read them");
        assert!(has(&firing, Document::Camera, CAMERA_PATH), "its shakes read the camera's tuning");
        let quiet = LiveTuning::sources_of(&QUIET);
        assert!(!has(&quiet, Document::Cues, CUES_PATH));
        assert!(!has(&quiet, Document::Effects, EFFECTS_PATH));
        assert!(!has(&quiet, Document::Camera, CAMERA_PATH));
    }
}
