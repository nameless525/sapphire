//! The audio pane's audition (M6 U12a): the editor's own mixer beside the list, playing the cook's cues through the
//! cook's mix as the game plays them.
//!
//! **The mixer** is an [`AudioSystem`] over kira, the game's own: [`Audition::on_device`] opens the default output
//! device, which only the windowed editor puts in its pane, on the first draw that needs it; [`Audition::offline`]
//! renders into no device, for tests, so what they hear is what the game's mixer renders. Nothing plays until asked.
//!
//! **What it plays** is the cook's: the mix the list names (by its sidecar's ID), and each cue picked with its sounds,
//! read from the cook's packs by ID ([`Cook`]), never from the documents, so what's heard is what a device would
//! play. A cue edited plays as edited once it's saved and cooked. Each sound is held as the game holds it, by the
//! stage's one rule ([`sapphire_stage::audio::sound_uses_of`]) and [`Holding::of`]: a cue a cooked zone's sounds name
//! is a zone's, and its long loops stream (M6 U7); one a cooked voice lines table names is a line's, and its long
//! takes stream; any other is an effect's, held whole. The pane says which. A cue with two roles can be held otherwise
//! than in the game: a zone's cue a show's table or a voice table names too is a zone's here, an effect's or a line's
//! in the game (the show loads first). The cook's zones are read whole, and checked, once each cook that lands.
//!
//! **Audition** is commands, so a script plays what a person does: [`Command::AuditionPlay`] starts the cue picked
//! once, [`Command::AuditionStop`] ends everything, [`Command::AuditionFire`] ends every other voice (another cue's,
//! a stinger, a line; the music plays on) and starts the cue [`FIRE_COUNT`] times in one frame from its tree as
//! loaded, on [`FIRE_SEED`], and lists what each start picked (its limits refuse as the game's would), [`Command::AuditionParameter`] sets a frame parameter the cue's curves and blends follow live, and
//! [`Command::AuditionMusic`] plays a score of the cook's at a phase. A cue plays on an emitter a meter in front of
//! the listener, so a looped one plays and an attenuated one is at full volume.
//!
//! **What it shows:** each sound's waveform from its decoded samples, drawn by egui, with its mouth curve's opening
//! under it if it has one; the attenuation curve; and each parameter the cue's curves, blends and switches name,
//! flagged when nothing in the game sets it ([`GAME_PARAMETERS`], the stage's list; a misspelled name hears its
//! default silently).
//!
//! **Hot reload:** a cook of the editor's landing, or the cook's packs changing on disk (a cook run elsewhere, a sound
//! recooked), checked at most once a second as the pane draws and before each command, reads every cue, sound, the
//! mix and the score playing again. A cue whose tree and curves are unchanged goes on following its parameters; one
//! with either changed leaves its playing voices holding what they sound like (M6 U4b), and the pane says which. A
//! mix that doesn't build keeps the last, and the pane says why. A score playing is swapped in place where its stems
//! allow, or restarted (M6 U9's [`ScoreAdded`]); the pane says which. The row's "presets" are the mix's named
//! reverbs and output profiles, which reload with the mix: there's no preset document.
//!
//! **The mix desk** (M6 U12b, [`desk`]) is under it all: each bus's level as its meter reads it, the mix's snapshots
//! as toggles ([`Command::AuditionSnapshot`], asked by name as the game asks for `pause`), the voices by category,
//! real and virtual, and what's playing, voice by voice; with [`Command::WatchDeviceAudio`], a device's beside them,
//! over live link. [`Command::AuditionStorm`] starts the cue picked many times at once under a tier's voice caps, so
//! what's playing lists what the game's mixer keeps of a storm.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Color32, RichText, Ui, pos2, vec2};
use sapphire_assets::cue::{Attenuation, Cue, CueNode};
use sapphire_assets::mix::{Mix, SnapshotDriver};
use sapphire_assets::score::Score;
use sapphire_assets::sound::Sound;
use sapphire_assets::{AssetId, AssetKind};
use sapphire_audio::{
    AudioFrame, AudioSystem, CpalOutput, CueRequest, CueRng, CueTarget, Emitter, EmitterId, FrameParameters,
    Holding, KiraBackend, Listener, MAX_FRAME_PARAMETERS, MusicRequest, OfflineOutput, Output,
    ParameterValue, ScoreAdded, SoundUse, SoundUses, VoiceCaps, WholeBecause,
};
use sapphire_core::Name;
use sapphire_math::Vec3;
use sapphire_render::quality::TierId;
pub use sapphire_stage::audio::GAME_PARAMETERS;
use sapphire_stage::audio::{CueRole, sound_uses_of};

use crate::audio::{AudioSlot, AudioSlotContext, Picked};

pub mod desk;
use crate::commands::Command;
use crate::cooked::{Cook, sidecar_id};

/// How many starts [`Command::AuditionFire`] makes.
pub const FIRE_COUNT: usize = 20;

/// The seed [`Command::AuditionFire`]'s starts draw from: the same cue lists the same picks each time.
pub const FIRE_SEED: u64 = 20;

/// The seed the audition's other starts draw from, when it opens.
const PLAY_SEED: u64 = 1;

/// The emitter every audition plays on: a meter in front of the listener.
const EMITTER: EmitterId = EmitterId(1);

/// How often the pane looks at the cook's packs for a change made elsewhere, in seconds.
const LOOK_EVERY: f64 = 1.0;

/// Columns of a waveform's drawing.
const WAVEFORM_COLUMNS: usize = 400;

/// The longest frame the mixer is moved by at once, in seconds: a pane not drawn for a while doesn't jump.
const LONGEST_FRAME: f32 = 0.25;

/// How long an output that didn't open waits before the pane tries it again, in seconds.
const RETRY_EVERY: f64 = 3.0;

/// The most starts an [`Command::AuditionStorm`] asks for in one frame: more than a tier keeps, real and virtual.
pub const MAX_STORM: u16 = 1_024;

/// What one of [`Command::AuditionFire`]'s starts did: the sounds it picked, or none if it was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fired {
    pub sounds: Vec<AssetId>,
}

/// What reading a cue again did to its voices playing (M6 U4b's rule).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reloaded {
    /// The same tree and curves: its voices go on following.
    Following,
    /// A changed tree or curves: its voices playing keep what they sound like, and stop following.
    Holding,
    /// None of its voices followed a parameter as it was read: only the next start hears it.
    Quiet,
}

/// A sound read from the cook: how it's held, and what the pane draws of it.
#[derive(Clone, Debug)]
pub struct HeldSound {
    /// A hash of its cooked bytes: a new one is a recook.
    revision: [u8; 32],
    pub holding: Holding,
    pub seconds: f32,
    /// Each column's lowest and highest sample, the channels together: only a cue's sounds', which the pane draws
    /// (a score's streamed stems are never decoded for it), so empty for a sound read only as a stem.
    pub waveform: Vec<[f32; 2]>,
    /// Its mouth's opening at each sixtieth of a second, 0 to 1, if it's a voice's.
    pub mouth: Option<Vec<f32>>,
}

/// A score playing: by its ID, at a phase.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Music {
    id: AssetId,
    phase: String,
}

/// What a cue's curves, blends and switches name, and whether the game sets it.
#[derive(Clone, Debug, PartialEq)]
pub struct CueParameter {
    pub name: String,
    /// What reads it: a curve's or a blend's number, which a slider can move, or a switch's case at the start.
    pub number: bool,
    /// The range its curves' and blends' points span.
    pub range: [f32; 2],
    /// What it reads while nothing sets it: its first curve's default, or else its first blend's first point.
    pub default: f32,
    /// Whether the game sets it ([`GAME_PARAMETERS`]).
    pub set_by_game: bool,
}

/// Every parameter `cue` names, in the order first named: its tree's switches and blends, then its curves.
#[must_use]
pub fn parameters_of(cue: &Cue) -> Vec<CueParameter> {
    let mut found: Vec<CueParameter> = Vec::new();
    let mut add = |name: &str, number: bool, default: Option<f32>, at: &mut dyn Iterator<Item = f32>| {
        let (low, high) =
            at.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), at| (low.min(at), high.max(at)));
        let index = found.iter().position(|known| known.name == name).unwrap_or_else(|| {
            found.push(CueParameter {
                name: name.to_owned(),
                number: false,
                range: [f32::INFINITY, f32::NEG_INFINITY],
                default: f32::NAN,
                set_by_game: GAME_PARAMETERS.contains(&name),
            });
            found.len() - 1
        });
        let known = &mut found[index];
        if let Some(default) = default
            && known.default.is_nan()
        {
            known.default = default;
        }
        known.number |= number;
        known.range = [known.range[0].min(low), known.range[1].max(high)];
    };
    let mut nodes = vec![&cue.play];
    while let Some(node) = nodes.pop() {
        match node {
            CueNode::Switch(switch) => add(&switch.on, false, None, &mut std::iter::empty()),
            CueNode::Blend(blend) => {
                add(&blend.on, true, None, &mut blend.points.iter().map(|point| point.at))
            }
            _ => {}
        }
        let at = nodes.len();
        nodes.extend(node.children());
        nodes[at..].reverse();
    }
    for curve in &cue.curves {
        let at = &mut curve.points.iter().map(|point| point.at).chain([curve.default]);
        add(&curve.on, true, Some(curve.default), at);
    }
    for parameter in &mut found {
        if !parameter.range[0].is_finite() || parameter.range[1] <= parameter.range[0] {
            parameter.range = [0.0, 1.0];
        }
        if parameter.default.is_nan() {
            // A blend with no curve on its name plays its first point.
            parameter.default = parameter.range[0];
        }
    }
    found
}

/// The editor's audition. See the [module docs](self).
pub struct Audition<O: Output> {
    open: fn() -> Result<KiraBackend<O>, String>,
    /// The mixer, once opened, or why it couldn't be.
    mixer: Option<Result<AudioSystem<KiraBackend<O>>, String>>,
    cook: Option<Cook>,
    /// The cook's folder and the editor's count of cooks landed, as last read.
    cook_dir: Option<PathBuf>,
    landed: u64,
    /// When the packs were last looked at, by the pane's clock.
    looked: f64,
    /// When the output was last tried, by the pane's clock.
    tried: f64,
    /// The pane's clock as the mixer was last moved on, and how far it has been moved in all, in seconds.
    last_now: Option<f64>,
    moved: f64,
    mix: Option<(AssetId, Mix)>,
    /// Why the mix playing isn't the cook's, if it isn't.
    mix_problem: Option<String>,
    cues: BTreeMap<AssetId, Cue>,
    /// Removed from the cook, but voices already playing still need their sounds.
    retiring: HashSet<AssetId>,
    sounds: HashMap<AssetId, HeldSound>,
    /// The sounds whose bytes changed in this reading of the cook.
    recooked: HashSet<AssetId>,
    music: Option<Music>,
    /// The score as last given the mixer.
    score: Option<(AssetId, Score)>,
    /// Why a recooked score could not replace the one playing.
    score_problem: Option<String>,
    /// What the last read of the score playing did, and whether it restarted for a stem's sound recooked.
    score_added: Option<ScoreAdded>,
    stem_recooked: bool,
    /// The cook's scores and their phases, read once a cook.
    scores: Vec<(AssetId, Vec<String>)>,
    /// The cues the cook's zones' sounds name, sorted, read once a cook: each a zone's (M6 U7) as the audition holds
    /// its sounds.
    zone_cues: Vec<AssetId>,
    parameters: BTreeMap<String, f32>,
    random: CueRng,
    fired: Vec<Fired>,
    /// What the last reading again of each cue did to its voices.
    reloaded: BTreeMap<AssetId, Reloaded>,
    /// Why the last read of the cook, or a cue, failed.
    problem: Option<String>,
    /// The cue the last follow found picked, and whether its read failed: not tried again until the cook or the
    /// pick changes.
    picked: Option<AssetId>,
    picked_failed: bool,
    /// The snapshots the desk asks for by name (M6 U12b), and their names hashed, as each frame asks.
    snapshots: BTreeMap<String, Name>,
    asked_snapshots: Vec<Name>,
    /// The world clock's scale each frame sends: a snapshot the world's clock drives (`slow_motion`), toggled on,
    /// is in by the clock slowing to its floor, so the desk slows it there; 1 otherwise.
    world_time_scale: f32,
}

impl<O: Output> fmt::Debug for Audition<O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Audition")
            .field("open", &self.mixer.as_ref().map(Result::is_ok))
            .field("cook_dir", &self.cook_dir)
            .field("cues", &self.cues.len())
            .field("sounds", &self.sounds.len())
            .field("picked", &self.picked)
            .finish_non_exhaustive()
    }
}

impl Audition<CpalOutput> {
    /// An audition on the default output device, opened the first time the pane draws: the windowed editor's.
    #[must_use]
    pub fn on_device() -> Self {
        Self::new(|| KiraBackend::<CpalOutput>::new(()).map_err(|error| error.to_string()))
    }
}

impl Audition<OfflineOutput> {
    /// An audition rendering into no device, at 48 kHz: a test's, which pulls its samples with [`Self::render`].
    #[must_use]
    pub fn offline() -> Self {
        Self::new(|| KiraBackend::<OfflineOutput>::new(48_000).map_err(|error| error.to_string()))
    }

    /// Renders `frames` frames of interleaved stereo, as a device would pull them, the streams kept up between
    /// blocks. Silence if the mixer isn't open.
    pub fn render(&mut self, frames: usize) -> Vec<f32> {
        /// Shorter than a stream's ring, so streamed voices never starve.
        const BLOCK: usize = 2_048;
        let Some(Ok(mixer)) = &mut self.mixer else { return vec![0.0; frames * 2] };
        let mut samples = Vec::with_capacity(frames * 2);
        let mut left = frames;
        while left > 0 {
            let block = left.min(BLOCK);
            mixer.backend_mut().settle_streams();
            samples.extend(mixer.backend_mut().output_mut().render(block));
            left -= block;
        }
        samples
    }
}

impl<O: Output> Audition<O> {
    fn new(open: fn() -> Result<KiraBackend<O>, String>) -> Self {
        Self {
            open,
            mixer: None,
            cook: None,
            cook_dir: None,
            landed: 0,
            looked: f64::NEG_INFINITY,
            tried: f64::NEG_INFINITY,
            last_now: None,
            moved: 0.0,
            mix: None,
            mix_problem: None,
            cues: BTreeMap::new(),
            retiring: HashSet::new(),
            sounds: HashMap::new(),
            recooked: HashSet::new(),
            music: None,
            score: None,
            score_problem: None,
            score_added: None,
            stem_recooked: false,
            scores: Vec::new(),
            zone_cues: Vec::new(),
            parameters: BTreeMap::new(),
            random: CueRng::new(PLAY_SEED),
            fired: Vec::new(),
            reloaded: BTreeMap::new(),
            problem: None,
            picked: None,
            picked_failed: false,
            snapshots: BTreeMap::new(),
            asked_snapshots: Vec::new(),
            world_time_scale: 1.0,
        }
    }

    /// The snapshots the mix desk asks for, by name (M6 U12b).
    pub fn snapshots(&self) -> impl Iterator<Item = &str> {
        self.snapshots.keys().map(String::as_str)
    }

    /// The mixer, once the pane has opened it.
    #[must_use]
    pub fn mixer(&self) -> Option<&AudioSystem<KiraBackend<O>>> {
        self.mixer.as_ref()?.as_ref().ok()
    }

    /// What the last [`Command::AuditionFire`] started, one a start.
    #[must_use]
    pub fn fired(&self) -> &[Fired] {
        &self.fired
    }

    /// What reading `cue` again last did to its voices playing.
    #[must_use]
    pub fn reloaded(&self, cue: AssetId) -> Option<Reloaded> {
        self.reloaded.get(&cue).copied()
    }

    /// Why the mix playing isn't the cook's, if it isn't: the last that built plays on.
    #[must_use]
    pub fn mix_problem(&self) -> Option<&str> {
        self.mix_problem.as_deref()
    }

    /// The mix playing, as read from the cook.
    #[must_use]
    pub fn mix(&self) -> Option<&Mix> {
        self.mix.as_ref().map(|(_, mix)| mix)
    }

    /// What the last read of the score playing did, if it was read again as it played.
    #[must_use]
    pub const fn score_added(&self) -> Option<ScoreAdded> {
        self.score_added
    }

    /// The cue as the audition last read it from the cook.
    #[must_use]
    pub fn cue(&self, id: AssetId) -> Option<&Cue> {
        self.cues.get(&id)
    }

    /// A sound the audition holds, as it holds it.
    #[must_use]
    pub fn sound(&self, id: AssetId) -> Option<&HeldSound> {
        self.sounds.get(&id)
    }

    /// How far the mixer has been moved on by the pane's clock in all, in seconds.
    #[must_use]
    pub const fn moved(&self) -> f64 {
        self.moved
    }

    /// Whether the last read of the score playing restarted it for a stem's sound recooked.
    #[must_use]
    pub const fn stem_recooked(&self) -> bool {
        self.stem_recooked
    }

    /// The value a slider set for `name`, if one did.
    #[must_use]
    pub fn parameter(&self, name: &str) -> Option<f32> {
        self.parameters.get(name).copied()
    }

    /// Opens the mixer if it isn't, and says why not if it can't be.
    fn open(&mut self) -> Result<&mut AudioSystem<KiraBackend<O>>, String> {
        let open = self.open;
        let mixer = self.mixer.get_or_insert_with(|| open().map(AudioSystem::new));
        mixer.as_mut().map_err(|error| format!("the audition has no output: {error}"))
    }

    /// Opens the mixer if it hasn't been tried, or tries a failed output again: [`RETRY_EVERY`] after the last try
    /// by the pane's clock `now`, or at once with `now` none (a command).
    fn open_at(&mut self, now: Option<f64>) {
        let retry =
            matches!(self.mixer, Some(Err(_))) && now.is_none_or(|now| now - self.tried >= RETRY_EVERY);
        if self.mixer.is_none() || retry {
            self.mixer = None;
            if let Some(now) = now {
                self.tried = now;
            }
            let _ = self.open();
        }
    }

    /// Whether the mixer has anything to move on: voices, or music asked for.
    fn playing(&self) -> bool {
        self.music.is_some()
            || self.mixer().is_some_and(|mixer| {
                // A virtual voice (a line waiting for a ring) is brought back real only by an update.
                let stats = mixer.stats();
                stats.voices + stats.virtual_voices > 0
            })
    }

    /// Moves the mixer on to the pane's clock `now`, by the time since it was last moved (at most
    /// a quarter second, never back), while anything plays: every frame, the pane drawn or not.
    pub fn tick(&mut self, now: f64) {
        let dt = self.last_now.map_or(0.0, |last| (now - last).clamp(0.0, f64::from(LONGEST_FRAME)));
        self.last_now = Some(self.last_now.map_or(now, |last| last.max(now)));
        if dt > 0.0 && self.playing() {
            self.moved += dt;
            self.update(dt as f32, &[], None);
        }
    }

    /// Follows the cook and the pick: reads everything again after a new cook or the packs' change on disk (looked
    /// for at most every [`LOOK_EVERY`] by `now`, or at once with `now` none), and reads the cue picked if it's new.
    fn follow(&mut self, cx: &AudioSlotContext<'_>, now: Option<f64>) {
        let dir = cx.content.map(Path::to_owned);
        let look = now.is_none_or(|now| now - self.looked >= LOOK_EVERY);
        if look {
            self.looked = now.unwrap_or(self.looked);
        }
        let changed = dir != self.cook_dir
            || cx.cooks_landed != self.landed
            || (look && self.cook.as_ref().is_none_or(Cook::is_stale));
        if changed {
            (self.cook_dir, self.landed) = (dir, cx.cooks_landed);
            self.cook = None;
            self.problem = None;
            self.picked_failed = false;
            match &self.cook_dir {
                None => self.problem = Some("no cook: run `cargo xtask content --cook editor`".to_owned()),
                Some(dir) => match Cook::open(dir) {
                    Ok(cook) => self.cook = Some(cook),
                    Err(error) => self.problem = Some(format!("the cook can't be read: {error}")),
                },
            }
            self.scores = self.cook.as_ref().map_or_else(Vec::new, scores_in);
            self.zone_cues = self.cook.as_ref().map_or_else(Vec::new, zone_cues_in);
            if self.cook.is_some() && self.mixer().is_some() {
                self.read_again(cx);
            }
        }
        let picked = match cx.picked {
            Some(Picked::Cue(cue)) => sidecar_id(&cue.path),
            _ => None,
        };
        if picked != self.picked {
            (self.picked, self.picked_failed) = (picked, false);
            self.fired.clear();
        }
        if let Some(id) = picked
            && !self.cues.contains_key(&id)
            && !self.picked_failed
            && self.cook.is_some()
            && self.mixer().is_some()
        {
            self.read_mix(cx);
            if let Err(problem) = self.read_cue(id) {
                self.problem = Some(problem);
                self.picked_failed = true;
            }
        }
    }

    /// Reads the mix, every cue and sound held, and the score playing again from the cook.
    fn read_again(&mut self, cx: &AudioSlotContext<'_>) {
        self.recooked.clear();
        self.read_mix(cx);
        // Only absence in a successfully mounted cook means a cue is gone. A decode error still
        // reports a refusal and leaves the last good cue available for the next reload.
        if let Some(cook) = &self.cook {
            let current: HashSet<_> = cook.of_kind(AssetKind::Cue).into_iter().collect();
            self.cues.retain(|id, _| {
                if current.contains(id) {
                    return true;
                }
                self.reloaded.remove(id);
                self.retiring.insert(*id);
                false
            });
            self.retire_finished();
        }
        let ids: Vec<AssetId> = self.cues.keys().copied().collect();
        for id in ids {
            if let Err(problem) = self.read_cue(id) {
                self.problem = Some(problem);
            }
        }
        if let Some(music) = self.music.clone() {
            self.score_problem = self
                .score_for(music.id, &music.phase)
                .and_then(|score| self.install_score(music.id, score))
                .err();
        }
    }

    fn retire_finished(&mut self) {
        if self.retiring.is_empty() {
            return;
        }
        let Some(Ok(mixer)) = &mut self.mixer else { return };
        let before = self.retiring.len();
        self.retiring.retain(|id| {
            if mixer.cue_voices(*id).0 > 0 {
                return true;
            }
            mixer.remove_cue(*id);
            false
        });
        if before != self.retiring.len() {
            self.sounds.retain(|id, _| mixer.streams_sound(*id).is_some());
        }
    }

    /// Plays through the cook's copy of the mix the list names, if it's another than the one playing; one that
    /// doesn't build leaves the last playing, and says why.
    fn read_mix(&mut self, cx: &AudioSlotContext<'_>) {
        let Some(path) = &cx.list.listed_mix().path else {
            self.mix_problem = Some("no mix under the roots: the five categories play".to_owned());
            return;
        };
        let Some(id) = sidecar_id(path) else {
            self.mix_problem = Some(format!("{} has no sidecar", path.display()));
            return;
        };
        let read = self
            .read_asset(id, "the mix")
            .and_then(|bytes| Mix::from_cooked(&bytes).map_err(|error| format!("the mix {id}: {error}")));
        let mix = match read {
            Ok(mix) => mix,
            Err(problem) => {
                self.mix_problem = Some(format!("{problem}: the last mix plays on"));
                return;
            }
        };
        if self.mix.as_ref().is_some_and(|(was, playing)| *was == id && *playing == mix) {
            self.mix_problem = None;
            return;
        }
        let Ok(mixer) = self.open() else { return };
        match mixer.set_mix(&mix) {
            Ok(()) => {
                self.mix = Some((id, mix));
                self.refresh_snapshots();
                self.mix_problem = None;
                // The mix ends what played, and the music starts again at its next request.
                (self.score_added, self.stem_recooked) = (None, false);
            }
            Err(error) => {
                self.mix_problem = Some(format!("the mix doesn't build: {error}; the last plays on"))
            }
        }
    }

    /// Keep the desk's toggles that still exist. A clock-driven snapshot follows the new mix's floor.
    fn refresh_snapshots(&mut self) {
        let Some((_, mix)) = &self.mix else { return };
        self.snapshots.retain(|name, _| mix.snapshots.iter().any(|snapshot| snapshot.name == *name));
        self.asked_snapshots = self.snapshots.values().copied().collect();
        self.world_time_scale = mix
            .snapshots
            .iter()
            .filter(|snapshot| self.snapshots.contains_key(&snapshot.name))
            .filter_map(|snapshot| match snapshot.driver {
                SnapshotDriver::WorldTimeScale { floor } => Some(floor),
                _ => None,
            })
            .fold(1.0, f32::min);
    }

    /// One use over every cue the audition holds, `reading` in place of its old version, and the score (`score` in
    /// place of the one held), by the stage's one rule (M6 U12b, carried from a review; one rule since line 29's
    /// review): a stinger is an effect's, a cue a cooked zone's sounds name a zone's, one a cooked voice lines table
    /// names a line's, any other an effect's, and an effect wins wherever its sound is a line's, a stem's or a loop's
    /// too.
    fn sound_uses(&self, reading: Option<(AssetId, &Cue)>, score: Option<&Score>) -> SoundUses {
        let score = score.or(self.score.as_ref().map(|(_, score)| score));
        let stingers: Vec<AssetId> = score.iter().flat_map(|score| score.stingers()).collect();
        let role = |id: AssetId| {
            if stingers.contains(&id) {
                CueRole::Effect
            } else if self.zone_cues.binary_search(&id).is_ok() {
                CueRole::Ambience
            } else if self.cook.as_ref().is_some_and(|cook| cook.named_by(id, AssetKind::VoiceLines)) {
                CueRole::Line
            } else {
                CueRole::Effect
            }
        };
        let held = self.cues.iter().filter(|&(&id, _)| reading.is_none_or(|(read, _)| read != id));
        let cues = held.map(|(&id, cue)| (id, cue)).chain(reading).map(|(id, cue)| (role(id), cue));
        sound_uses_of(cues, score)
    }

    /// The bytes of asset `id` in the cook.
    fn read_asset(&self, id: AssetId, what: &str) -> Result<sapphire_serialize::cooked::AlignedVec, String> {
        let cook = self.cook.as_ref().ok_or_else(|| "no cook".to_owned())?;
        cook.read(id)?.ok_or_else(|| format!("{what} {id} isn't in the cook: save it, and let its cook land"))
    }

    /// Reads cue `id` and its sounds from the cook, and gives the mixer what changed.
    fn read_cue(&mut self, id: AssetId) -> Result<(), String> {
        let bytes = self.read_asset(id, "the cue")?;
        let cue = Cue::from_cooked(&bytes).map_err(|error| format!("the cue {id}: {error}"))?;
        let uses = self.sound_uses(Some((id, &cue)), None);
        for sound in cue.sounds() {
            self.read_sound(sound, uses.of_sound(sound), true)?;
        }
        if self.cues.get(&id) == Some(&cue) {
            return Ok(());
        }
        // This cue's own voices as they are now: not another cue's, nor ones a stop or a new mix ended.
        let following = self.open()?.cue_voices(id).1;
        let reloaded = match self.cues.get(&id) {
            None => None,
            Some(old) if old.play != cue.play || old.curves != cue.curves => {
                Some(if following > 0 { Reloaded::Holding } else { Reloaded::Quiet })
            }
            Some(_) => Some(if following > 0 { Reloaded::Following } else { Reloaded::Quiet }),
        };
        self.open()?.add_cue(id, cue.clone());
        if let Some(reloaded) = reloaded {
            self.reloaded.insert(id, reloaded);
        }
        self.retiring.remove(&id);
        self.cues.insert(id, cue);
        Ok(())
    }

    /// Reads sound `id` from the cook, used as `used`, and gives it to the mixer if it's new, recooked or held
    /// another way, noting it in `recooked` if it was held before and its bytes changed. Decoded only when the mixer holds it whole or the pane draws its waveform (`drawn`, a cue's sound): a
    /// streamed stem never is.
    fn read_sound(&mut self, id: AssetId, used: SoundUse, drawn: bool) -> Result<(), String> {
        let bytes = self.read_asset(id, "the sound")?;
        let revision = *blake3::hash(&bytes).as_bytes();
        let mut sound = Sound::read(&bytes).map_err(|error| format!("the sound {id}: {error}"))?.to_sound();
        let holding = Holding::of(&sound, used);
        let decode = |sound: &Sound| sound.decode().map_err(|error| format!("the sound {id}: {error}"));
        if let Some(held) = self.sounds.get_mut(&id)
            && held.revision == revision
            && held.holding == holding
        {
            if drawn && held.waveform.is_empty() {
                let decoded = decode(&sound)?;
                held.waveform = waveform(&decoded.samples, decoded.channels.max(1) as usize);
            }
            return Ok(());
        }
        if self.sounds.get(&id).is_some_and(|held| held.revision != revision) {
            self.recooked.insert(id);
        }
        let mouth = sound.mouth.take();
        let decoded = if drawn || !holding.streams() { Some(decode(&sound)?) } else { None };
        let held = HeldSound {
            revision,
            holding,
            seconds: sound.frames as f32 / sound.sample_rate.max(1) as f32,
            waveform: decoded.as_ref().filter(|_| drawn).map_or_else(Vec::new, |decoded| {
                waveform(&decoded.samples, decoded.channels.max(1) as usize)
            }),
            mouth: mouth.as_ref().map(|mouth| {
                mouth.frames.iter().map(|frame| f32::from(frame.open) / f32::from(u8::MAX)).collect()
            }),
        };
        let mixer = self.open()?;
        match &decoded {
            Some(decoded) if !holding.streams() => mixer.add_sound(id, decoded),
            _ => mixer.add_streamed_sound(id, Arc::new(sound)),
        }
        if let Some(mouth) = mouth {
            mixer.add_mouth(id, mouth);
        } else {
            mixer.clear_mouth(id);
        }
        self.sounds.insert(id, held);
        Ok(())
    }

    /// Validate the phase against this cook before replacing the playing score or its request.
    fn score_for(&self, id: AssetId, phase: &str) -> Result<Score, String> {
        let bytes = self.read_asset(id, "the score")?;
        let score: Score = Score::from_cooked(&bytes).map_err(|error| format!("the score {id}: {error}"))?;
        if score.phase(phase).is_none() {
            let names: Vec<_> = score.phases.iter().map(|phase| phase.name.as_str()).collect();
            return Err(format!("the score {id} has no phase `{phase}`: choose from {}", names.join(", ")));
        }
        Ok(score)
    }

    /// Reads the stems and gives the mixer what changed, swapping or restarting a playing score.
    fn install_score(&mut self, id: AssetId, score: Score) -> Result<(), String> {
        let uses = self.sound_uses(None, Some(&score));
        for stem in score.sounds() {
            self.read_sound(stem, uses.of_sound(stem), false)?;
        }
        // Recooked in this reading, by a cue that shares it or by the score itself; and only a stem the mixer plays
        // holds its old sound: any other is heard new when it's started.
        let recooked = score.sounds().any(|stem| {
            self.recooked.contains(&stem) && self.mixer().is_some_and(|mixer| mixer.music_holds(stem))
        });
        let mut stingers: Vec<AssetId> = score.stingers().collect();
        stingers.sort_unstable();
        stingers.dedup();
        for stinger in stingers {
            self.read_cue(stinger)?;
        }
        let known = self.score.as_ref().is_some_and(|(was, _)| *was == id);
        if known && !recooked && self.score.as_ref().is_some_and(|(_, was)| *was == score) {
            // Unchanged: the mixer keeps it as it plays, a readied transition and all.
            return Ok(());
        }
        let playing = known && self.music.as_ref().is_some_and(|music| music.id == id);
        if playing && recooked {
            // A stem's voices hold the sound they started with: the score ends as a stop ends it, and the next
            // request starts it again on the new sounds.
            let music = self.music.take();
            self.update(0.0, &[], None);
            self.music = music;
        }
        let added = self
            .open()?
            .try_add_score(id, score.clone())
            .map_err(|error| format!("the score {id}: {error}"))?;
        self.score = Some((id, score));
        self.stem_recooked = playing && recooked;
        self.score_added = if self.stem_recooked {
            Some(ScoreAdded::Restarted)
        } else {
            (playing && added != ScoreAdded::New).then_some(added)
        };
        Ok(())
    }

    /// One frame of the mixer, `dt` seconds on, starting `cues`, with `random`.
    fn update(&mut self, dt: f32, cues: &[CueRequest], random: Option<&mut CueRng>) {
        let mut parameters = FrameParameters::NONE;
        for (name, value) in self.parameters.iter().take(MAX_FRAME_PARAMETERS) {
            parameters.set(Name::new(name), ParameterValue::Number(*value));
        }
        let emitters = [Emitter::new(EMITTER, Vec3::new(0.0, 0.0, -1.0), false)];
        let music = self.music.as_ref().map(|music| MusicRequest {
            score: music.id,
            phase: &music.phase,
            instead: None,
        });
        let frame = AudioFrame {
            emitters: &emitters,
            cues,
            music,
            parameters,
            snapshots: &self.asked_snapshots,
            world_time_scale: self.world_time_scale,
            ..AudioFrame::new(dt, Listener::default())
        };
        let Some(Ok(mixer)) = &mut self.mixer else { return };
        match random {
            Some(random) => mixer.update(&frame, random),
            None => mixer.update(&frame, &mut self.random),
        }
        self.retire_finished();
    }

    /// The cue picked, read, for a command: or why there's none.
    fn picked_cue(&mut self, cx: &AudioSlotContext<'_>) -> Result<AssetId, String> {
        self.open()?;
        let id = match cx.picked {
            Some(Picked::Cue(cue)) => {
                sidecar_id(&cue.path).ok_or_else(|| format!("{} has no sidecar", cue.path.display()))?
            }
            _ => return Err("pick a cue to audition".to_owned()),
        };
        if !self.cues.contains_key(&id) {
            self.read_mix(cx);
            self.read_cue(id)?;
        }
        Ok(id)
    }

    /// Runs one of the audition's commands, the cook and the pick followed first, the packs looked at at once.
    fn run(&mut self, command: &Command, cx: &AudioSlotContext<'_>) -> Result<(), String> {
        self.open_at(None);
        self.follow(cx, None);
        match command {
            Command::AuditionPlay => {
                let id = self.picked_cue(cx)?;
                self.update(0.0, &[CueRequest::new(id, CueTarget::On(EMITTER))], None);
                let started = self.mixer().map_or(0, |mixer| mixer.started_cues().len());
                if started == 0 {
                    return Err("the cue didn't start: its limit, or its group's, refused it".to_owned());
                }
                // What a reload did stays said while a voice it saw still plays (one holding, say): once every voice
                // of the cue follows it as it is, it's no longer what plays.
                if self.mixer().is_some_and(|mixer| {
                    let (voices, following) = mixer.cue_voices(id);
                    voices == following
                }) {
                    self.reloaded.remove(&id);
                }
            }
            Command::AuditionStop => {
                self.music = None;
                self.score_problem = None;
                (self.score_added, self.stem_recooked) = (None, false);
                self.parameters.clear();
                self.reloaded.clear();
                self.update(0.0, &[], None);
                if let Some(Ok(mixer)) = &mut self.mixer {
                    mixer.stop_voices();
                    // A storm's tier's caps go with what it started.
                    mixer.set_voice_caps(VoiceCaps::MAX);
                }
                self.retire_finished();
            }
            Command::AuditionFire => {
                let id = self.picked_cue(cx)?;
                let cue = self.cues[&id].clone();
                self.reloaded.remove(&id);
                // From its tree as loaded, remembering nothing and with nothing playing to count toward a limit or
                // the mixer's room, so the same cue lists the same picks each time.
                let mixer = self.open()?;
                mixer.stop_voices();
                mixer.add_cue(id, cue);
                let asked = [CueRequest::new(id, CueTarget::On(EMITTER)); FIRE_COUNT];
                self.update(0.0, &asked, Some(&mut CueRng::new(FIRE_SEED)));
                let mut fired = vec![Fired { sounds: Vec::new() }; FIRE_COUNT];
                for start in self.mixer().map_or(&[][..], AudioSystem::started_cues) {
                    fired[start.request].sounds = start.sounds().to_vec();
                }
                self.fired = fired;
            }
            Command::AuditionParameter { name, value } => {
                if !value.is_finite() {
                    return Err(format!("`{name}` can't be {value}"));
                }
                if !self.parameters.contains_key(name) && self.parameters.len() >= MAX_FRAME_PARAMETERS {
                    return Err(format!("the audition sets {MAX_FRAME_PARAMETERS} parameters at most"));
                }
                self.open()?;
                self.parameters.insert(name.clone(), *value);
                self.update(0.0, &[], None);
            }
            Command::AuditionMusic { score, phase } => {
                self.open()?;
                let absolute = if score.is_absolute() {
                    score.clone()
                } else {
                    std::env::current_dir().map_or_else(|_| score.clone(), |dir| dir.join(score))
                };
                let id =
                    sidecar_id(&absolute).ok_or_else(|| format!("{} has no sidecar", score.display()))?;
                let score = self.score_for(id, phase)?;
                self.read_mix(cx);
                let same = self.music.as_ref().is_some_and(|music| music.id == id)
                    && self.score.as_ref().is_some_and(|(_, playing)| *playing == score);
                if !same {
                    self.install_score(id, score)?;
                }
                self.score_problem = None;
                self.music = Some(Music { id, phase: phase.clone() });
                (self.score_added, self.stem_recooked) = (None, false);
                self.update(0.0, &[], None);
            }
            Command::AuditionSnapshot { name, on } => {
                self.open()?;
                self.read_mix(cx);
                let known =
                    self.mix().is_some_and(|mix| mix.snapshots.iter().any(|snapshot| snapshot.name == *name));
                if *on && !known {
                    return Err(format!("the mix has no snapshot `{name}`"));
                }
                if *on {
                    self.snapshots.insert(name.clone(), Name::new(name));
                } else {
                    self.snapshots.remove(name);
                }
                self.refresh_snapshots();
                self.update(0.0, &[], None);
            }
            Command::AuditionStorm { count, tier } => {
                let Some(tier) = TierId::from_key(tier) else {
                    let keys: Vec<&str> = TierId::ALL.iter().map(|tier| tier.key()).collect();
                    return Err(format!("no tier `{tier}`: one of {}", keys.join(", ")));
                };
                if *count == 0 || *count > MAX_STORM {
                    return Err(format!("a storm is 1 to {MAX_STORM} starts, not {count}"));
                }
                let id = self.picked_cue(cx)?;
                self.open()?.set_voice_caps(sapphire_stage::audio::voice_caps(tier));
                let asked = vec![CueRequest::new(id, CueTarget::On(EMITTER)); usize::from(*count)];
                self.update(0.0, &asked, None);
            }
            _ => return Err(format!("{} isn't the audition's", command.name())),
        }
        Ok(())
    }

    /// The pane's own frame: follows the cook and the pick, moves the mixer on by the pane's clock, and draws.
    fn draw(&mut self, ui: &mut Ui, cx: &mut AudioSlotContext<'_>) {
        let now = ui.input(|input| input.time);
        // Opened on the first draw (the device's open runs on its own thread), and tried again while it fails.
        self.open_at(Some(now));
        self.follow(cx, Some(now));
        // Already moved on this frame if the editor polled the slot, so this moves it by nothing.
        self.tick(now);
        let quiet = |text: String| RichText::new(text).small().color(Color32::from_gray(150));
        let warn = Color32::from_rgb(255, 170, 90);
        if let Some(Err(error)) = &self.mixer {
            ui.colored_label(warn, format!("No audition: the output didn't open ({error})"));
        }
        if let Some(problem) = &self.problem {
            ui.colored_label(warn, problem);
        }
        if let Some(problem) = &self.score_problem {
            ui.colored_label(warn, problem);
        }
        if let Some(problem) = &self.mix_problem {
            ui.colored_label(warn, format!("Mix: {problem}"));
        }
        match cx.picked {
            Some(Picked::Cue(listed)) => {
                ui.label(RichText::new(&listed.label).strong());
                ui.label(quiet(listed.path.display().to_string()));
                if let Some(problem) = &listed.problem {
                    ui.colored_label(warn, problem);
                }
                let id = sidecar_id(&listed.path);
                match id.and_then(|id| self.cues.get(&id).map(|cue| (id, cue))) {
                    Some((id, cue)) => self.draw_cue(ui, cx, id, cue),
                    None => {
                        ui.label("Not in the cook: save it, and let its cook land.");
                    }
                }
            }
            Some(Picked::Bus(bus)) => {
                ui.label(RichText::new(&bus.name).strong());
                let volume = cx.list.mix().buses.get(bus.index).map_or(0.0, |of| of.volume_db);
                ui.label(format!("{volume:+.1} dB, {} cues", bus.cues.len()));
                if bus.name == "music" {
                    self.draw_scores(ui, cx);
                }
            }
            None => {
                ui.label("Pick a cue or a bus.");
            }
        }
        if let Some(mixer) = self.mixer() {
            let stats = mixer.stats();
            ui.label(quiet(format!(
                "{} voices, {} following, {} streams open",
                stats.voices, stats.voices_following, stats.streams.open
            )));
        }
        self.draw_desk(ui, cx);
        repaint(ui.ctx(), self.playing() || cx.device_watched);
    }

    fn draw_cue(&self, ui: &mut Ui, cx: &mut AudioSlotContext<'_>, id: AssetId, cue: &Cue) {
        let quiet = |text: String| RichText::new(text).small().color(Color32::from_gray(150));
        let warn = Color32::from_rgb(255, 170, 90);
        ui.horizontal(|ui| {
            if ui.button("Play").clicked() {
                cx.ask(Command::AuditionPlay);
            }
            if ui.button("Stop").clicked() {
                cx.ask(Command::AuditionStop);
            }
            if ui.button(format!("Fire {FIRE_COUNT} times")).clicked() {
                cx.ask(Command::AuditionFire);
            }
        });
        // Said while the cue has voices playing: once they've gone, nothing follows or holds.
        let sounding = self.mixer().is_some_and(|mixer| mixer.cue_voices(id).0 > 0);
        match self.reloaded.get(&id).filter(|_| sounding) {
            Some(Reloaded::Following) => {
                ui.label("Reloaded: its voices playing go on following");
            }
            Some(Reloaded::Holding) => {
                ui.label("Reloaded with a changed tree or curves: its voices playing are holding");
            }
            Some(Reloaded::Quiet) | None => {}
        }
        // Parameters, each flagged where nothing in the game sets it.
        let parameters = parameters_of(cue);
        if !parameters.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new("Parameters").strong());
        }
        for parameter in &parameters {
            ui.horizontal(|ui| {
                let reads = if parameter.number { "a number" } else { "a case, at the start" };
                ui.label(format!("{} ({reads})", parameter.name));
                if !parameter.set_by_game {
                    ui.colored_label(warn, "nothing in the game sets it");
                }
                if parameter.number {
                    let [low, high] = parameter.range;
                    let mut value =
                        self.parameters.get(&parameter.name).copied().unwrap_or(parameter.default);
                    let slider = egui::Slider::new(&mut value, low..=high);
                    if ui.add(slider).changed() {
                        cx.ask(Command::AuditionParameter { name: parameter.name.clone(), value });
                    }
                }
            });
        }

        // Each sound: how it's held, its waveform, and its mouth under it.
        ui.add_space(4.0);
        ui.label(RichText::new("Sounds").strong());
        for sound in cue.sounds().into_iter().take(8) {
            let Some(held) = self.sounds.get(&sound) else { continue };
            let holding = match held.holding {
                Holding::Streamed if self.zone_cues.binary_search(&id).is_ok() => {
                    "streamed, a zone's loop".to_owned()
                }
                Holding::Streamed => "streamed, a voice line's".to_owned(),
                Holding::Whole(WholeBecause::Effect) => "held whole, an effect's".to_owned(),
                Holding::Whole(WholeBecause::Short) => "held whole, too short to stream".to_owned(),
                Holding::Whole(WholeBecause::LeadIn) => "held whole, its loop's lead-in too long".to_owned(),
            };
            ui.label(format!("{}: {:.2} s, {holding}", name_of(cx, sound), held.seconds));
            draw_waveform(ui, held);
        }

        // The attenuation curve.
        ui.add_space(4.0);
        match &cue.attenuation {
            Some(attenuation) => {
                ui.label(format!(
                    "Attenuation: full to {:.1} m, silent from {:.1} m ({:?})",
                    attenuation.near, attenuation.far, attenuation.curve
                ));
                draw_attenuation(ui, attenuation);
            }
            None => {
                ui.label(quiet("No attenuation: it plays flat".to_owned()));
            }
        }

        if !self.fired.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Fired {FIRE_COUNT} times on seed {FIRE_SEED}")).strong());
            for (at, fired) in self.fired.iter().enumerate() {
                let picked = if fired.sounds.is_empty() {
                    "refused".to_owned()
                } else {
                    fired.sounds.iter().map(|sound| name_of(cx, *sound)).collect::<Vec<_>>().join(" + ")
                };
                ui.label(format!("{}: {picked}", at + 1));
            }
        }
    }

    fn draw_scores(&self, ui: &mut Ui, cx: &mut AudioSlotContext<'_>) {
        if self.cook.is_none() {
            return;
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Scores in the cook").strong());
        for (id, phases) in &self.scores {
            let Some(path) = cx.source_of(*id) else { continue };
            ui.horizontal_wrapped(|ui| {
                let name = stem_of(&path).unwrap_or("a score").to_owned();
                ui.label(name);
                for phase in phases {
                    let playing =
                        self.music.as_ref().is_some_and(|music| music.id == *id && music.phase == *phase);
                    if ui.selectable_label(playing, phase).clicked() {
                        cx.ask(Command::AuditionMusic { score: path.clone(), phase: phase.clone() });
                    }
                }
            });
        }
        if self.stem_recooked {
            ui.label("Reloaded, restarted: a stem's sound was recooked");
            return;
        }
        match self.score_added {
            Some(ScoreAdded::InPlace) => {
                ui.label("Reloaded in place: the music plays on");
            }
            Some(ScoreAdded::Restarted) => {
                ui.label("Reloaded, restarted: its tempo or its playing segment's stems changed");
            }
            Some(ScoreAdded::New | ScoreAdded::Rejected) | None => {}
        }
    }
}

/// Asks for the next frame at once while the mixer plays, so it moves on as often as the game's, and in 100 ms
/// when it's quiet.
fn repaint(ctx: &egui::Context, playing: bool) {
    if playing {
        ctx.request_repaint();
    } else {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

/// The cook's scores, each with its phases' names: read once a cook, for the music bus's buttons.
fn scores_in(cook: &Cook) -> Vec<(AssetId, Vec<String>)> {
    cook.of_kind(AssetKind::Score)
        .into_iter()
        .filter_map(|id| {
            let bytes = cook.read(id).ok()??;
            let score = Score::from_cooked(&bytes).ok()?;
            Some((id, score.phases.into_iter().map(|phase| phase.name).collect()))
        })
        .collect()
}

/// The cues the cook's zones' sounds name (M6 U7), sorted: read once a cook, so the audition holds a zone's loop
/// as the game does. A zone that won't read names none.
fn zone_cues_in(cook: &Cook) -> Vec<AssetId> {
    let mut cues: Vec<AssetId> = cook
        .of_kind(AssetKind::Zone)
        .into_iter()
        .filter_map(|id| {
            // A zone that won't read names no cues, and its loops are held as effects': said, so the pane's
            // "an effect's" has a reason in the log.
            let read = cook.read_zone(id).and_then(|bytes| {
                let bytes = bytes.ok_or_else(|| "not in the cook".to_owned())?;
                let zone = sapphire_zone::Zone::read(&bytes).map_err(|error| error.to_string())?;
                Ok(zone.presentation.sounds.to_native().cues())
            });
            read.map_err(|error| tracing::warn!(zone = %id, %error, "a cooked zone didn't read: its cues held as effects'"))
                .ok()
        })
        .flatten()
        .collect();
    cues.sort_unstable();
    cues.dedup();
    cues
}

/// A file's name up to its first dot: a sound's or a score's name.
fn stem_of(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    Some(name.split('.').next().unwrap_or(name))
}

/// What the pane calls a sound: its source's name, or its ID if the set hasn't found its source.
fn name_of(cx: &AudioSlotContext<'_>, sound: AssetId) -> String {
    cx.source_of(sound).and_then(|path| Some(stem_of(&path)?.to_owned())).unwrap_or_else(|| sound.to_string())
}

impl<O: Output + 'static> AudioSlot for Audition<O> {
    fn slot_ui(&mut self, ui: &mut Ui, cx: &mut AudioSlotContext<'_>) {
        self.draw(ui, cx);
    }

    fn command(&mut self, command: &Command, cx: &mut AudioSlotContext<'_>) -> Result<(), String> {
        self.run(command, cx)
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.tick(ctx.input(|input| input.time));
        repaint(ctx, self.playing());
    }
}

/// Each of [`WAVEFORM_COLUMNS`] columns' lowest and highest sample of `samples`, `channels` interleaved, together.
fn waveform(samples: &[f32], channels: usize) -> Vec<[f32; 2]> {
    let frames = samples.len() / channels;
    if frames == 0 {
        return Vec::new();
    }
    let columns = WAVEFORM_COLUMNS.min(frames);
    (0..columns)
        .map(|column| {
            let (from, to) = (
                column * frames / columns,
                ((column + 1) * frames / columns).max(column * frames / columns + 1),
            );
            samples[from * channels..to * channels]
                .iter()
                .fold([f32::INFINITY, f32::NEG_INFINITY], |[low, high], &sample| {
                    [low.min(sample), high.max(sample)]
                })
        })
        .collect()
}

/// A sound's waveform, and its mouth's opening under it if it has one.
fn draw_waveform(ui: &mut Ui, held: &HeldSound) {
    let width = ui.available_width().clamp(120.0, 600.0);
    let height = if held.mouth.is_some() { 64.0 } else { 40.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, Color32::from_gray(24));
    let wave = egui::Rect::from_min_size(rect.min, vec2(width, 40.0));
    let columns = held.waveform.len().max(1) as f32;
    for (at, [low, high]) in held.waveform.iter().enumerate() {
        let x = wave.left() + width * (at as f32 + 0.5) / columns;
        let y = |sample: f32| wave.center().y - sample.clamp(-1.0, 1.0) * wave.height() * 0.5;
        painter.line_segment([pos2(x, y(*high)), pos2(x, y(*low))], (1.0, Color32::from_rgb(120, 180, 240)));
    }
    if let Some(mouth) = &held.mouth {
        let strip = egui::Rect::from_min_max(pos2(rect.left(), wave.bottom() + 2.0), rect.max);
        let seconds = held.seconds.max(f32::MIN_POSITIVE);
        let points: Vec<egui::Pos2> = mouth
            .iter()
            .enumerate()
            .map(|(at, open)| {
                let x = strip.left() + width * ((at as f32 / 60.0) / seconds).min(1.0);
                pos2(x, strip.bottom() - open.clamp(0.0, 1.0) * strip.height())
            })
            .collect();
        painter.add(egui::Shape::line(points, (1.0, Color32::from_rgb(240, 160, 200))));
    }
}

/// The attenuation's gain from the listener out past its far distance.
fn draw_attenuation(ui: &mut Ui, attenuation: &Attenuation) {
    let width = ui.available_width().clamp(120.0, 600.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 48.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, Color32::from_gray(24));
    let out = (attenuation.far * 1.1).max(1.0);
    let floor = sapphire_assets::cue::SILENCE_DB;
    let points: Vec<egui::Pos2> = (0..=100)
        .map(|step| {
            let distance = out * step as f32 / 100.0;
            let share = (attenuation.gain_db(distance) / floor).clamp(0.0, 1.0);
            pos2(rect.left() + width * step as f32 / 100.0, rect.top() + share * rect.height())
        })
        .collect();
    painter.add(egui::Shape::line(points, (1.5, Color32::from_rgb(160, 220, 140))));
}

#[cfg(test)]
mod tests {
    use sapphire_assets::cue::{
        BlendNode, BlendPoint, CueCurve, CurvePoint, CurveTarget, SwitchCase, SwitchNode,
    };

    use super::*;

    const A: AssetId = AssetId::from_text("0a0a0a0a-0000-4000-8000-0000000000a1");
    const B: AssetId = AssetId::from_text("0a0a0a0a-0000-4000-8000-0000000000a2");

    #[test]
    fn external_cooks_retire_missing_cues_and_clear_absent_mouth_curves() {
        use sapphire_assets::pack::{Codec, PackAsset, write_pack};
        use std::fs;

        let dir = std::env::temp_dir().join(format!("editor_cue_reload_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("cook");
        let list = crate::audio::AudioList::default();
        let documents = sapphire_document::DocumentSet::new(vec![]);
        let mut asked = Vec::new();
        let mut audition = Audition::offline();
        audition.open().expect("mixer");
        for generation in 0..3 {
            let mut assets = Vec::new();
            let mut sound =
                Sound::from_vorbis(include_bytes!("../../../content/vo/en/guide_greet.ogg").to_vec())
                    .expect("take");
            if generation == 0 {
                sound = sound.with_mouth().expect("curve");
            }
            for id in [A, B] {
                if generation != 0 && id == A {
                    continue;
                }
                let take = id.sub_asset("take");
                let cue = Cue { play: CueNode::Sound(take), ..Cue::default() };
                assets.push(
                    PackAsset::encode(
                        take,
                        AssetKind::Sound,
                        Codec::None,
                        &sound.to_cooked().expect("sound"),
                        Vec::new(),
                        1,
                    )
                    .expect("asset"),
                );
                assets.push(
                    PackAsset::encode(
                        id,
                        AssetKind::Cue,
                        Codec::None,
                        &cue.to_cooked().expect("cue"),
                        cue.sounds(),
                        1,
                    )
                    .expect("asset"),
                );
            }
            let staged = dir.join("new");
            fs::write(&staged, write_pack(assets).expect("pack")).expect("write");
            fs::rename(staged, dir.join("audio.spack")).expect("publish");
            let cx = AudioSlotContext::new(&list, None, &documents, Some(&dir), generation, &mut asked);
            audition.follow(&cx, None);
            if generation == 0 {
                audition.read_cue(A).expect("removed later");
                audition.read_cue(B).expect("stays");
                audition.update(0.0, &[CueRequest::new(A, CueTarget::On(EMITTER))], None);
            } else {
                assert!(audition.problem.is_none(), "{:?}", audition.problem);
                assert!(audition.cue(A).is_none() && audition.cue(B).is_some());
                if generation == 1 {
                    assert!(audition.sound(A.sub_asset("take")).is_some(), "still playing");
                    audition.run(&Command::AuditionStop, &cx).expect("stop");
                }
                assert!(audition.sound(A.sub_asset("take")).is_none());
            }
            let take = B.sub_asset("take");
            assert_eq!(audition.mixer().expect("mixer").mouth(take).is_some(), generation == 0);
            assert_eq!(audition.sound(take).expect("take").mouth.is_some(), generation == 0);
        }
        drop(audition);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    /// A cue's parameters: its switch's, its blend's and its curves', once each, the curves' and blends' ranges
    /// together, and each flagged by whether the game sets it.
    #[test]
    fn a_cues_parameters_are_named_once_and_flagged() {
        let blend = CueNode::Blend(BlendNode {
            on: "rain".to_owned(),
            points: vec![
                BlendPoint { at: 0.0, play: CueNode::Sound(A) },
                BlendPoint { at: 2.0, play: CueNode::Sound(B) },
            ],
        });
        let switch = CueNode::Switch(SwitchNode {
            on: "surface".to_owned(),
            default: "stone".to_owned(),
            cases: vec![SwitchCase { when: "stone".to_owned(), play: blend }],
        });
        let curve = |on: &str, at: [f32; 2]| CueCurve {
            on: on.to_owned(),
            target: CurveTarget::Volume,
            points: at.iter().map(|&at| CurvePoint { at, value: 0.0 }).collect(),
            default: at[0],
        };
        let cue = Cue {
            play: switch,
            curves: vec![curve("rain", [-1.0, 1.0]), curve("wnd", [0.0, 10.0])],
            ..Cue::default()
        };
        let names: Vec<(String, bool, [f32; 2], bool)> = parameters_of(&cue)
            .into_iter()
            .map(|parameter| (parameter.name, parameter.number, parameter.range, parameter.set_by_game))
            .collect();
        assert_eq!(
            names,
            [
                ("surface".to_owned(), false, [0.0, 1.0], true),
                ("rain".to_owned(), true, [-1.0, 2.0], false),
                ("wnd".to_owned(), true, [0.0, 10.0], false),
            ]
        );
        for name in GAME_PARAMETERS {
            let cue = Cue { curves: vec![curve(name, [0.0, 1.0])], ..Cue::default() };
            assert!(parameters_of(&cue)[0].set_by_game, "{name}");
        }
        // What a slider shows while nothing sets it: what the voice reads, the curve's default, not its range's low.
        let swell =
            Cue { curves: vec![CueCurve { default: 1.0, ..curve("swell", [0.0, 1.0]) }], ..Cue::default() };
        assert_eq!(parameters_of(&swell)[0].default, 1.0);
        assert_eq!(parameters_of(&cue)[0].default, 0.0, "a switch, which no slider moves");
    }

    #[test]
    fn a_waveform_holds_each_columns_extremes() {
        let samples: Vec<f32> = (0..1_000).map(|at| if at % 2 == 0 { 0.5 } else { -0.25 }).collect();
        let columns = waveform(&samples, 2);
        assert_eq!(columns.len(), 400);
        assert!(columns.iter().all(|column| *column == [-0.25, 0.5]), "both channels together");
        assert!(waveform(&[], 1).is_empty());
    }

    /// The mixer moves on by the pane's clock between frames, at most [`LONGEST_FRAME`] and never back, while
    /// anything plays; not by egui's predicted frame, which is a sixtieth of a second however long the editor slept.
    #[test]
    fn the_mixer_moves_on_by_the_time_between_frames() {
        let mut audition = Audition::offline();
        audition.open_at(None);
        audition.tick(10.0);
        audition.tick(10.1);
        assert_eq!(audition.moved(), 0.0, "nothing plays, so nothing moves");
        audition.music = Some(Music { id: A, phase: "running".to_owned() });
        audition.tick(10.2);
        assert!((audition.moved() - 0.1).abs() < 1e-9, "{}", audition.moved());
        audition.tick(11.0);
        assert!((audition.moved() - 0.35).abs() < 1e-9, "at most a quarter second: {}", audition.moved());
        audition.tick(10.5);
        audition.tick(11.0);
        assert!((audition.moved() - 0.35).abs() < 1e-9, "never back: {}", audition.moved());
    }

    /// An output that didn't open is tried again: a few seconds on by the pane's clock, or at once for a command.
    #[test]
    fn an_output_that_failed_is_tried_again() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static TRIES: AtomicU32 = AtomicU32::new(0);
        fn flaky() -> Result<KiraBackend<OfflineOutput>, String> {
            match TRIES.fetch_add(1, Ordering::Relaxed) {
                0 | 1 => Err("no device yet".to_owned()),
                _ => KiraBackend::<OfflineOutput>::new(48_000).map_err(|error| error.to_string()),
            }
        }
        let mut audition = Audition::new(flaky);
        audition.open_at(Some(0.0));
        audition.open_at(Some(1.0));
        assert_eq!(TRIES.load(Ordering::Relaxed), 1, "not again within a few seconds");
        audition.open_at(Some(RETRY_EVERY));
        assert_eq!(TRIES.load(Ordering::Relaxed), 2);
        assert!(audition.mixer().is_none());
        audition.open_at(None);
        assert!(audition.mixer().is_some(), "a command tries at once");
    }
}
