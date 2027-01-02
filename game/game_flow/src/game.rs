//! The flow over a game's runs (M3 G1): which run stands, what a step's beats ask of it, and when it's saved.
//!
//! [`Game`] holds the [`Flow`], the save as the game goes on ([`Progress`]) and the writer that keeps it
//! ([`Kept`]). It makes each run a [`CombatOption::Run`], from the scenario's start for a new game or from the
//! save's place for a continue, and it acts on a run only between steps and only through what a recording
//! records: a timeline played, a return to a checkpoint. So a run's file replays with no flow.
//!
//! **Calls:** [`Game::next_run`] for the run to stand, [`Game::after_step`] after each step that ran,
//! [`Game::command`] for what the player chose, [`Game::update`] once a frame, and [`Game::wipe`] with where
//! the wipe stands, which says when to stand the next run. [`Game::after_step`] allocates nothing on a step
//! that saves nothing.
//!
//! **One zone:** a save holds the flow's zone and a place in it (`Progress` version 1). A run that's gone
//! through an exit into another zone writes nothing until it's back, and a restart stands the run where the
//! save says, in the flow's zone. What stands it on the stage is the caller's.

use std::path::PathBuf;

use game_combat::combat::{Combat, CombatOption, SCENARIOS};
use game_combat::documents::DocumentReader;
use sapphire_assets::documents::{GameDocuments, shipped_path};
use sapphire_core::Name;
use sapphire_dialogue::FlagRegistry;
use sapphire_gameplay::replay::{RunStart, find_scenario};
use sapphire_gameplay::{ActorId, CheckpointId, DialogueId, EncounterPhase, Simulation, TimelineId};
use sapphire_save::{LoadError, ProgressStore};
use sapphire_serialize::AssetId;

use crate::LOG_TARGET;
use crate::document::{FlowDocument, Then, When};
use crate::flow::{Flow, FlowAction, FlowCommand, FlowState, FlowView, Run};
use crate::kept::{Kept, KeptStats, READ_PAUSE, tried};
use crate::progress::Progress;

/// What a game's content says of its flow, as its manifest names it: the flow, and the flags its registry
/// names.
#[derive(Clone, Debug)]
pub struct FlowContent {
    pub document: FlowDocument,
    /// Every flag the registry names: a save's others are kept, and start nothing.
    pub registered: Vec<Name>,
}

impl FlowContent {
    /// The flow and the flags the manifest a cook writes names, with `read` giving a file's bytes from the
    /// content's root. `None` for a game that names no flow.
    pub fn read(read: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<Option<Self>, String> {
        let (manifest, mut files) = DocumentReader::open(read)?;
        Self::from_manifest(&manifest, &mut files)
    }

    pub(crate) fn from_manifest(
        manifest: &GameDocuments,
        files: &mut DocumentReader<'_>,
    ) -> Result<Option<Self>, String> {
        let Some(flow) = &manifest.flow else { return Ok(None) };
        let path = shipped_path(flow);
        let document = FlowDocument::from_ron(files.text(&path)?)
            .map_err(|error| format!("the game's flow, {path}: {error}"))?;
        let registered = match &manifest.flags {
            Some(flags) => {
                let path = shipped_path(flags);
                let registry = FlagRegistry::from_ron(files.text(&path)?)
                    .map_err(|error| format!("the game's flags, {path}: {error}"))?;
                registry.flags.iter().map(|flag| Name::new(flag)).collect()
            }
            None => Vec::new(),
        };
        Ok(Some(Self { document, registered }))
    }
}

/// How a game runs.
#[derive(Clone, Default)]
pub struct GameSetup {
    /// Where its save is kept, and what it holds: no store keeps nothing, as a capture's doesn't.
    pub store: Option<ProgressStore<Progress>>,
    /// The script each run plays, for a run nobody's playing.
    pub script: Option<String>,
    /// The directory each run's replay is kept in, `<scenario>-<n>.sreplay`; with none, they're kept nowhere.
    pub record: Option<PathBuf>,
    /// A run's replay that each run plays in place of a new one, from its start (M3 G1c): a lane's whole
    /// walk. The file applies a boundary's commands right after the step before it, so the beats look at the
    /// run after what the recording's beats asked for there: a beat's timeline is already playing when it
    /// fires, and nothing is asked of the run again; a conversation's answers have landed, so a beat whose
    /// `unless` they set passes it by.
    pub replay: Option<PathBuf>,
    /// What the last game had that its store doesn't, for a game that goes on in its place. Boxed, as a show
    /// moves by value.
    pub unsaved: Option<Box<Unsaved>>,
}

/// Progress that's only in memory, and why ([`SaveStatus::temporary`]): what a lost device's next game goes on
/// from, since the disk hasn't got it.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsaved {
    progress: Progress,
    status: SaveStatus,
}

impl std::fmt::Debug for GameSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameSetup")
            .field("saves", &self.store.is_some())
            .field("script", &self.script)
            .field("record", &self.record)
            .field("replay", &self.replay)
            .field("unsaved", &self.unsaved.is_some())
            .finish()
    }
}

/// What [`Game`] has done, for the overlay and the logs (R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GameStats {
    /// Runs stood, the first among them.
    pub runs: u32,
    /// Saves asked for, and what became of them.
    pub saves: KeptStats,
    /// Beats' commands that didn't take: a timeline or a checkpoint the run doesn't have.
    pub refused: u32,
}

/// What a run has done that the flow asks about and the simulation doesn't keep: the checkpoints that have
/// been the latest, and the timelines a beat played that have ended. Fixed in size. Its checkpoints and
/// encounters are the flow's zone's, by their places there, so they're marked only while the run is in it.
#[derive(Debug, Default)]
struct RunSeen {
    /// By checkpoint, one bit each: past 64, a checkpoint counts as reached only while it's the latest.
    reached: u64,
    /// As [`Self::reached`], but not the one the run started at until it's reached again.
    reached_this_run: u64,
    /// An encounter's awarded retry point, until the next physical checkpoint activation.
    retry: Option<(u64, CheckpointId)>,
    /// A retry point won while another encounter still ran, awarded once none does.
    owed: Option<(u64, CheckpointId)>,
    /// By place in [`Game::timelines`], allocated before the first step.
    ended: Box<[bool]>,
    /// The timeline a beat played, by place in [`Game::timelines`], until it ends.
    playing: Option<usize>,
    /// By encounter, those cleared before the run's first step, as a save's are: they didn't
    /// begin or end in this run, so a beat waiting on one beginning or being cleared doesn't fire for them. A
    /// save written as the last fight's cleared would otherwise win again on every continue.
    cleared_before: Box<[bool]>,
    /// Whether a step has been looked at, which [`Self::cleared_before`] is taken at.
    looked: bool,
}

impl RunSeen {
    fn new(timelines: usize, encounters: usize) -> Self {
        Self {
            ended: vec![false; timelines].into_boxed_slice(),
            cleared_before: vec![false; encounters].into_boxed_slice(),
            ..Self::default()
        }
    }

    fn reset(&mut self) {
        self.reached = 0;
        self.reached_this_run = 0;
        self.retry = None;
        self.owed = None;
        self.ended.fill(false);
        self.playing = None;
        self.cleared_before.fill(false);
        self.looked = false;
    }
}

/// A run's simulation, as the flow reads it.
struct RunView<'a> {
    sim: &'a Simulation,
    /// Whether the run is in the flow's zone. Elsewhere no checkpoint is reached and no encounter starts or
    /// clears, as far as the beats go: they name the flow's zone's, and another zone's places aren't theirs.
    home: bool,
    player: Option<ActorId>,
    seen: &'a RunSeen,
    timelines: &'a [(AssetId, TimelineId)],
}

impl FlowView for RunView<'_> {
    fn encounter_started(&self, encounter: AssetId) -> bool {
        self.phase_this_run(encounter).is_some_and(|phase| phase != EncounterPhase::Waiting)
    }

    fn encounter_cleared(&self, encounter: AssetId) -> bool {
        self.phase_this_run(encounter) == Some(EncounterPhase::Cleared)
    }

    fn timeline_ended(&self, timeline: AssetId) -> bool {
        let place = self.timelines.iter().position(|&(asset, _)| asset == timeline);
        place.is_some_and(|place| self.seen.ended[place])
    }

    /// A replay's run has started a beat's own timeline by now, which isn't another.
    fn plays_another(&self, timeline: AssetId) -> bool {
        let own = self.timelines.iter().find(|&&(asset, _)| asset == timeline).map(|&(_, id)| id);
        self.sim.timeline().is_some_and(|playing| Some(playing.id) != own)
    }

    fn checkpoint_reached(&self, name: &str) -> bool {
        let Some(zone) = self.sim.zone().filter(|_| self.home) else { return false };
        let Some(id) = zone.checkpoint(name) else { return false };
        zone.latest_checkpoint() == Some(id) || self.seen.reached & checkpoint_bit(id) != 0
    }

    fn checkpoint_reached_this_run(&self, name: &str) -> bool {
        let Some(zone) = self.sim.zone().filter(|_| self.home) else { return false };
        let Some(id) = zone.checkpoint(name) else { return false };
        zone.checkpoint_this_visit() == Some(id) || self.seen.reached_this_run & checkpoint_bit(id) != 0
    }

    /// Wherever the run is: a banner shows for another zone's checkpoint too, but not for one a trip only came
    /// back to.
    fn latest_checkpoint(&self) -> Option<&str> {
        let zone = self.sim.zone()?;
        zone.checkpoint_this_visit().and_then(|id| zone.checkpoint_name(id))
    }

    fn flag(&self, name: &str) -> i32 {
        self.sim.flags().get(Name::new(name))
    }

    fn player_fallen(&self) -> bool {
        let Some(player) = self.player else { return false };
        let fallen = |id| self.sim.actor(id).is_some_and(|actor| actor.fighter.is_defeated());
        // A party falls with its last member: until then, a fall only brings in the next.
        let party = self.sim.party();
        if party.input_actor() == Some(player) {
            party.slots().all(|slot| fallen(slot.actor))
        } else {
            fallen(player)
        }
    }
}

impl RunView<'_> {
    /// The encounter's phase, if the run's zone has it and it wasn't cleared before the run began.
    fn phase_this_run(&self, encounter: AssetId) -> Option<EncounterPhase> {
        let zone = self.sim.zone().filter(|_| self.home)?;
        let place = zone.encounters().iter().position(|held| held.id() == encounter)?;
        let before = self.seen.cleared_before.get(place).copied().unwrap_or(false);
        (!before).then(|| zone.encounters()[place].phase())
    }
}

/// What the player needs to know about saving before choosing a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveStatus {
    Ready,
    Recovered,
    Incompatible,
    Damaged,
    Newer,
    Unreadable,
    Failed,
}

impl SaveStatus {
    /// Progress exists only for this session. An unreadable or newer profile stays untouched.
    pub fn temporary(self) -> bool {
        matches!(self, Self::Newer | Self::Unreadable | Self::Failed)
    }
}

/// The game's flow over its runs. See the [module docs](self).
pub struct Game {
    flow: Flow,
    /// The registry's flags.
    registered: Vec<Name>,
    /// The save as the game goes on: what a restart stands. `None` until a new game, with no save.
    progress: Option<Progress>,
    save_status: SaveStatus,
    retries: u8,
    retry_in: f32,
    kept: Option<Kept<ProgressStore<Progress>>>,
    setup: GameSetup,
    /// The timelines a beat can play, by their documents' IDs, and where the run's scenario loads each: its
    /// document's `timelines`.
    timelines: Vec<(AssetId, TimelineId)>,
    /// The dialogues a beat can open, by their documents' IDs, and where the run loads each: its document's
    /// `dialogues`, which the show opens on the fight's runner.
    dialogues: Vec<(AssetId, DialogueId)>,
    seen: RunSeen,
    stats: GameStats,
}

impl std::fmt::Debug for Game {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Game").field("state", &self.flow.state()).field("stats", &self.stats).finish()
    }
}

impl Game {
    /// The game at its title, over the setup's unsaved progress if it has any, else the save its store holds,
    /// if it's one of the flow's zone, else over a new game's run.
    ///
    /// # Errors
    ///
    /// What the flow names that the game hasn't got, which only the game can check: a scenario it doesn't
    /// hold, a timeline or dialogue the scenario doesn't load, a flag the registry doesn't name.
    pub fn new(content: FlowContent, mut setup: GameSetup) -> Result<Self, String> {
        let Loads { timelines, dialogues, checkpoints, encounters } = check(&content)?;
        // Even an embedded caller supplying both gets a disposable run. New Game writes before tick one.
        if setup.replay.is_some() {
            setup.store = None;
        }
        let seen = RunSeen::new(timelines.len(), encounters.len());
        let zone = content.document.zone;
        let fits = move |save: &Progress| {
            save.zone == zone
                && save.start.checkpoint.as_ref().is_none_or(|name| checkpoints.contains(name))
                && save.start.cleared.iter().all(|id| encounters.contains(id))
        };
        let unsaved = setup.unsaved.take().filter(|unsaved| fits(&unsaved.progress));
        let store = setup.store.take().map(|store| store.matching(fits));
        let (saved, save_status) = match &store {
            Some(store) => load_progress(store),
            None => (None, SaveStatus::Ready),
        };
        let mut kept = store.filter(|_| !save_status.temporary()).map(Kept::new);
        let (saved, save_status) = match unsaved {
            Some(unsaved) => {
                let Unsaved { progress, status } = *unsaved;
                if status == SaveStatus::Failed {
                    // The disk may have room by now.
                    if let Some(kept) = &mut kept {
                        kept.keep(&progress);
                    }
                } else {
                    // It was played beside a save it left alone, which it still does.
                    kept = None;
                }
                (Some(progress), status)
            }
            None => (saved, save_status),
        };
        Ok(Self {
            flow: Flow::new(content.document, saved.is_some()),
            registered: content.registered,
            progress: saved,
            save_status,
            // What a write asked for above gets, as any does.
            retries: 2,
            retry_in: 1.0,
            kept,
            setup,
            seen,
            timelines,
            dialogues,
            stats: GameStats::default(),
        })
    }

    #[must_use]
    pub fn flow(&self) -> &Flow {
        &self.flow
    }

    #[must_use]
    pub fn save_status(&self) -> SaveStatus {
        self.save_status
    }

    pub(crate) fn is_playback(&self) -> bool {
        self.setup.replay.is_some()
    }

    #[must_use]
    pub fn progress(&self) -> Option<&Progress> {
        self.progress.as_ref()
    }

    /// The progress no save on disk has, for the next game's [`GameSetup::unsaved`]: ask after
    /// [`Self::finish`], whose writes may still keep it.
    pub(crate) fn unsaved(&self) -> Option<Unsaved> {
        let progress = self.progress.as_ref().filter(|_| self.save_status.temporary())?;
        Some(Unsaved { progress: progress.clone(), status: self.save_status })
    }

    #[must_use]
    pub fn stats(&self) -> GameStats {
        GameStats { saves: self.kept.as_ref().map(Kept::stats).unwrap_or_default(), ..self.stats }
    }

    /// The run the title stands behind it, to stand first.
    #[must_use]
    pub fn first_run(&mut self) -> CombatOption {
        let run = match self.flow.state() {
            FlowState::Title { stood } => stood,
            _ => Run::New,
        };
        self.next_run(run)
    }

    /// `run`, as a fight to stand: the flow's scenario from its start, or from the save's place in its zone,
    /// kept in the record directory if there's one. A run every restart takes anew, so a kept one has the
    /// next number.
    pub fn next_run(&mut self, run: Run) -> CombatOption {
        let document = self.flow.document();
        let start = match (run, &self.progress) {
            (Run::Saved, Some(saved)) => saved.run_start(document.zone, &self.registered).unwrap_or_default(),
            _ => RunStart::default(),
        };
        self.stats.runs += 1;
        self.seen.reset();
        if let Some(path) = &self.setup.replay {
            return CombatOption::Replay { path: path.clone(), to_end: false };
        }
        let scenario = document.scenario.clone();
        let keep =
            self.setup.record.as_ref().map(|dir| dir.join(format!("{scenario}-{}.sreplay", self.stats.runs)));
        CombatOption::Run { scenario, start, script: self.setup.script.clone(), keep }
    }

    /// Where the run loads the dialogue a beat names by `asset`, if it does.
    #[must_use]
    pub fn dialogue_of(&self, asset: AssetId) -> Option<DialogueId> {
        self.dialogues.iter().find(|&&(held, _)| held == asset).map(|&(_, id)| id)
    }

    /// What the player chose. A new game writes a fresh save at once. What's left for the caller: a skip,
    /// and a quit.
    pub fn command(&mut self, command: FlowCommand) -> Option<FlowAction<'static>> {
        let action = self.flow.command(command)?;
        self.act(action)
    }

    /// What the flow asked of the game, done: a new game's fresh save. The rest is the caller's.
    fn act(&mut self, action: FlowAction<'static>) -> Option<FlowAction<'static>> {
        match action {
            FlowAction::NewProgress => {
                // The looks the player chose stay theirs (M6 W19): a new game starts where the run does.
                let mut fresh = Progress::new_game(self.flow.document().zone);
                if let Some(progress) = &self.progress {
                    fresh.looks.clone_from(&progress.looks);
                }
                self.keep(&fresh);
                self.progress = Some(fresh);
                None
            }
            action => Some(action),
        }
    }

    /// After a step of `combat`'s run that ran: the beats, whose timelines and checkpoints it asks of the run
    /// as recorded commands, and the save, written if the run has moved on in the flow's zone. Returns a
    /// dialogue a beat opened, for the caller to show.
    pub fn after_step(&mut self, combat: &mut Combat) -> Option<AssetId> {
        let sim = combat.simulation();
        let home = in_zone(sim, self.flow.document().zone);
        if !self.seen.looked && home {
            self.seen.looked = true;
            let encounters = sim.zone().map_or(&[][..], |zone| zone.encounters());
            for (cleared, encounter) in self.seen.cleared_before.iter_mut().zip(encounters) {
                // Cleared on its first step is cleared before it: a fight takes longer than a step.
                *cleared = encounter.phase() == EncounterPhase::Cleared;
            }
        }
        if let Some(zone) = sim.zone().filter(|_| home) {
            self.seen.reached |= zone.latest_checkpoint().map_or(0, checkpoint_bit);
            self.seen.reached_this_run |= zone.checkpoint_this_visit().map_or(0, checkpoint_bit);
        }
        if let Some(place) = self.seen.playing {
            let id = self.timelines[place].1;
            if sim.timeline().is_none_or(|playing| playing.id != id) {
                self.seen.playing = None;
                self.seen.ended[place] = true;
            }
        }
        let view = RunView {
            sim,
            home,
            player: combat.cast().first().copied(),
            seen: &self.seen,
            timelines: &self.timelines,
        };
        let action = self.flow.observe(&view);
        let opened = match action {
            Some(FlowAction::PlayTimeline { timeline, align }) => {
                // `align` is the flow's document's, so the run's marks go by field, not through `self`.
                play_beat(combat, &self.timelines, &mut self.seen, &mut self.stats, timeline, align);
                None
            }
            Some(FlowAction::OpenDialogue(dialogue)) => Some(dialogue),
            _ => None,
        };
        self.save(combat.simulation());
        opened
    }

    /// Writes the save if the run has moved on in the flow's zone: not while it's somewhere else, nor after a
    /// fall, which doesn't change the save.
    pub(crate) fn save(&mut self, sim: &Simulation) {
        if matches!(self.flow.state(), FlowState::Defeat { .. }) {
            return;
        }
        let Some(progress) = &self.progress else { return };
        let Some(zone) = sim.zone().filter(|_| in_zone(sim, progress.zone)) else { return };
        // An alignment teleports the player during combat. A retry can only be awarded after
        // that encounter clears and no other runs, without moving the player again or changing the
        // simulation.
        let running = zone.encounters().iter().any(|encounter| encounter.phase() == EncounterPhase::Running);
        let reached = zone.stats().checkpoints_reached;
        for point in [&mut self.seen.retry, &mut self.seen.owed] {
            if point.is_some_and(|(at, _)| at != reached) {
                *point = None;
            }
        }
        if !running && let Some(owed) = self.seen.owed.take() {
            self.seen.retry = Some(owed);
        }
        let checkpoint = self.seen.retry.map(|(_, id)| id).or_else(|| zone.latest_checkpoint());
        if !progress.moved_on_at(zone, sim.flags(), checkpoint.and_then(|id| zone.checkpoint_name(id))) {
            return;
        }
        let mut start = zone.zone_start();
        for beat in &self.flow.document().beats {
            if beat.retry_after_clear
                && let When::Started(id) = beat.when
                && start.cleared.contains(&id)
                && !progress.start.cleared.contains(&id)
                && let Some(point) = beat.align.as_deref().and_then(|name| zone.checkpoint(name))
            {
                // The save says it's cleared from here on, so one that has to wait is kept for later.
                let award = if running { &mut self.seen.owed } else { &mut self.seen.retry };
                *award = Some((reached, point));
                break;
            }
        }
        if let Some((_, point)) = self.seen.retry {
            start.checkpoint = zone.checkpoint_name(point).map(str::to_owned);
        }
        let Some(next) = progress.after(&start, sim.flags()) else { return };
        tracing::info!(
            target: LOG_TARGET,
            checkpoint = next.start.checkpoint.as_deref(),
            cleared = next.start.cleared.len(),
            flags = next.flags.flags.len(),
            "progress changed"
        );
        self.keep(&next);
        self.progress = Some(next);
    }

    /// Keeps in the save that the playable kind `kind` wears `look` (M6 W19), `None` its own, once there's a
    /// save: what a continue, a restart or the next launch puts on it again. The stage wears it.
    pub fn wear(&mut self, kind: AssetId, look: Option<AssetId>) {
        let Some(next) = self.progress.as_ref().and_then(|progress| progress.wearing(kind, look)) else {
            return;
        };
        tracing::info!(target: LOG_TARGET, %kind, look = ?look, "a look was chosen");
        self.keep(&next);
        self.progress = Some(next);
    }

    fn keep(&mut self, progress: &Progress) {
        if let Some(kept) = &mut self.kept {
            kept.keep(progress);
            self.retries = 2;
            self.retry_in = 1.0;
            self.flow.set_saved(false);
        } else if self.save_status.temporary() {
            self.flow.set_saved(false);
        }
    }

    /// Check the latest request only. A newer snapshot replaces any failed one. Allow two retries,
    /// one second apart while playing. A flush always tries once more: the process may end after it.
    fn follow_save(&mut self, seconds: f32, flush: bool) {
        let Some(kept) = &mut self.kept else { return };
        if flush {
            kept.finish();
        } else {
            kept.poll();
        }
        if kept.busy() || kept.stats().asked == 0 {
            return;
        }
        if kept.dirty() {
            self.save_status = SaveStatus::Failed;
            self.retry_in -= seconds;
            if (flush || self.retries > 0 && self.retry_in <= 0.0)
                && let Some(progress) = &self.progress
            {
                self.retries = self.retries.saturating_sub(1);
                self.retry_in = 1.0;
                kept.keep(progress);
                if flush {
                    kept.finish();
                }
            }
        }
        if !kept.dirty() {
            self.save_status = SaveStatus::Ready;
            self.flow.set_saved(true);
        }
    }

    /// Once a frame, with the real seconds that passed: the flow's holds, and how the save's writes went.
    pub fn update(&mut self, seconds: f32) {
        self.flow.update(seconds);
        self.follow_save(seconds, false);
    }

    /// Where the wipe stands, as of its last frame: once it covers a restart, the run to stand there.
    pub fn wipe(&mut self, covered: bool, clear: bool) -> Option<CombatOption> {
        match self.flow.wipe(covered, clear)? {
            FlowAction::StandRun(run) => Some(self.next_run(run)),
            // A new game chosen on the title under the wipe, now it's cleared.
            action => {
                self.act(action);
                None
            }
        }
    }

    /// The run requested by [`Self::wipe`] failed to stand. Return to the title to retry it.
    pub fn stand_failed(&mut self) {
        self.flow.stand_failed();
    }

    /// Waits for the save's writes: the game's on its way out, or may be (a trip to the background). It keeps
    /// what's asked after, as before.
    pub fn finish(&mut self) {
        self.follow_save(0.0, true);
    }
}

/// A beat's timeline: the player brought to `align` first, then it plays, each a recorded command. The flow
/// waits for a move's cinematic to end before it asks ([`FlowView::plays_another`]). One the run can't play
/// all the same, as when its recording has stopped, has ended, so the flow goes on. What takes allocates
/// nothing.
///
/// A replay's run is asked nothing: it applies what it recorded by itself, a boundary's commands right after
/// the step before it, so a timeline the recording's beat played is already playing when the same beat fires
/// here (M3 G1c). That one is followed to its end as a played one is; any other has ended.
fn play_beat(
    combat: &mut Combat,
    timelines: &[(AssetId, TimelineId)],
    seen: &mut RunSeen,
    stats: &mut GameStats,
    timeline: AssetId,
    align: Option<&str>,
) {
    let replay = combat.is_replay();
    if !replay
        && let Some(checkpoint) = align
        && let Err(error) = combat.return_to_checkpoint(checkpoint)
    {
        stats.refused += 1;
        tracing::warn!(target: LOG_TARGET, checkpoint, %error, "a beat's checkpoint didn't take");
    }
    // `check` held every beat's timeline to what the scenario loads.
    let Some(place) = timelines.iter().position(|&(asset, _)| asset == timeline) else {
        stats.refused += 1;
        tracing::error!(target: LOG_TARGET, %timeline, "the run's scenario loads no such timeline");
        return;
    };
    let played = if replay {
        let playing = combat.simulation().timeline().map(|playing| playing.id);
        if playing == Some(timelines[place].1) {
            Ok(())
        } else {
            Err("the replay didn't play it here".to_owned())
        }
    } else {
        combat.play_timeline(timelines[place].1)
    };
    match played {
        Ok(()) => {
            seen.playing = Some(place);
            // An earlier beat's play of it may have ended this run: this one hasn't yet.
            seen.ended[place] = false;
        }
        Err(error) => {
            stats.refused += 1;
            tracing::warn!(target: LOG_TARGET, %timeline, %error, "a beat's timeline didn't play");
            // It ends now, where the flow and a beat waiting on its end look for it.
            seen.ended[place] = true;
        }
    }
}

/// A checkpoint's bit in [`RunSeen::reached`]: none past 64.
fn checkpoint_bit(id: CheckpointId) -> u64 {
    1_u64.checked_shl(id.raw()).unwrap_or(0)
}

/// Whether `sim`'s run is in `zone`: a run that's taken no trip is in the zone it started in, which no shelf row
/// holds, and one back from a trip is in its zone's row.
fn in_zone(sim: &Simulation, zone: AssetId) -> bool {
    sim.current_zone().and_then(|id| sim.zone_ground(id)).is_none_or(|row| row.asset() == zone)
}

/// The scenario's timelines and dialogues, and the places in its starting zone a save can name.
struct Loads {
    timelines: Vec<(AssetId, TimelineId)>,
    dialogues: Vec<(AssetId, DialogueId)>,
    checkpoints: Vec<String>,
    encounters: Vec<AssetId>,
}

/// The save to continue from, and what to tell the player of it. A slot that the disk won't give is tried for a
/// tenth of a second: a run started without it is never saved, since it may hold the newer save.
fn load_progress(store: &ProgressStore<Progress>) -> (Option<Progress>, SaveStatus) {
    load_progress_with(store, || std::thread::sleep(READ_PAUSE))
}

/// [`load_progress`], calling `pause` between tries.
fn load_progress_with(
    store: &ProgressStore<Progress>,
    pause: impl FnMut(),
) -> (Option<Progress>, SaveStatus) {
    let unread = |loaded: &Result<_, LoadError>| matches!(loaded, Err(LoadError::Unreadable(_)));
    match tried(|| store.load(), unread, pause) {
        Ok(Some(save)) if save.fell_back() => {
            tracing::warn!(target: LOG_TARGET, slot = %save.slot, "using the previous save");
            (Some(save.value), SaveStatus::Recovered)
        }
        Ok(save) => (save.map(|held| held.value), SaveStatus::Ready),
        Err(error) => {
            tracing::warn!(target: LOG_TARGET, %error, "no compatible save to continue");
            let status = match error {
                LoadError::Incompatible => SaveStatus::Incompatible,
                LoadError::AllSlotsDamaged { .. } => SaveStatus::Damaged,
                LoadError::Newer(_) => SaveStatus::Newer,
                LoadError::Unreadable(_) => SaveStatus::Unreadable,
            };
            (None, status)
        }
    }
}

/// What a flow names that only the game can say it has: its scenario, and in it each beat's timeline and
/// dialogue; and in the registry, each beat's `unless`. Returns what the scenario loads.
fn check(content: &FlowContent) -> Result<Loads, String> {
    let document = &content.document;
    let scenario = find_scenario(&SCENARIOS, &document.scenario)
        .ok_or_else(|| format!("the flow's scenario `{}` isn't one this build holds", document.scenario))?;
    // A game's run walks the whole zone, so its pool holds everyone it'll meet: one that runs out refuses the
    // last to come, and their encounter clears with nobody in it (M3 G1c).
    let room = scenario.room_for_everyone().map_err(|error| format!("`{}`: {error}", document.scenario))?;
    if let Some(room) = room.filter(|&room| room > scenario.config.max_actors as usize) {
        return Err(format!(
            "`{}` holds {} actors, and its cast and every fighter its encounters bring need {room}: the last \
             would never come",
            document.scenario, scenario.config.max_actors
        ));
    }
    let Some((zone_id, zone)) = scenario.starting_zone().map_err(|error| format!("zone: {error}"))? else {
        return Err(format!("zone: `{}` has no authored starting zone", document.scenario));
    };
    if document.zone != zone_id {
        return Err(format!("zone: `{}` starts in {zone_id}, not {}", document.scenario, document.zone));
    }
    let checkpoint = |name: &str| zone.checkpoints.iter().any(|held| held.name == name);
    let timelines = scenario.timelines().map_err(|error| format!("`{}`: {error}", document.scenario))?;
    let dialogues = scenario.dialogues().map_err(|error| format!("`{}`: {error}", document.scenario))?;
    for (index, beat) in document.beats.iter().enumerate() {
        match &beat.when {
            When::Started(id) | When::Cleared(id) if !zone.encounters.contains(id) => {
                return Err(format!("beats[{index}].when: the zone has no encounter {id}"));
            }
            When::Reached(name) if !checkpoint(name) => {
                return Err(format!("beats[{index}].when: the zone has no checkpoint `{name}`"));
            }
            _ => {}
        }
        if let Some(name) = &beat.align
            && !checkpoint(name)
        {
            return Err(format!("beats[{index}].align: the zone has no checkpoint `{name}`"));
        }
        let missing = match beat.then {
            Then::Timeline(id) => {
                (!timelines.iter().any(|&(held, _)| held == id)).then_some(("timeline", id))
            }
            Then::Dialogue(id) => {
                (!dialogues.iter().any(|&(held, _)| held == id)).then_some(("dialogue", id))
            }
            Then::Victory => None,
        };
        if let Some((kind, id)) = missing {
            return Err(format!("beats[{index}]: `{}` loads no {kind} {id}", document.scenario));
        }
        if let When::Ended(id) = beat.when
            && !timelines.iter().any(|&(held, _)| held == id)
        {
            return Err(format!("beats[{index}]: `{}` loads no timeline {id}", document.scenario));
        }
        if let Some(flag) = &beat.unless
            && !content.registered.contains(&Name::new(flag))
        {
            return Err(format!("beats[{index}]: the registry names no flag `{flag}`"));
        }
    }
    Ok(Loads {
        timelines,
        dialogues,
        checkpoints: zone.checkpoints.into_iter().map(|held| held.name).collect(),
        encounters: zone.encounters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress;

    /// content/zones/lantern_ward/court_gate.timeline.ron
    const COURT_GATE: AssetId = AssetId::from_text("7c42b73f-d94d-4eb2-b064-2637819640a8");

    /// content/zones/proving_ground/proving_ground.zone.ron
    const GROUND: AssetId = AssetId::from_text("e8c21831-7d98-4a79-b592-912b806cf3e2");

    /// The ward's flow over `ward-ground-trip`, with a beat on a Ward checkpoint.
    const TRIP_FLOW: &str = r#"(type: "sapphire::game::FlowDocument", version: 1, data: (
        scenario: "ward-ground-trip",
        zone: "f15b7d04-631d-59b5-8c42-338147fc4e86",
        beats: [(when: Reached("court"), then: Victory)],
        music: (title: "waiting", victory: "cleared", defeat: "waiting"),
        holds: (banner: 2.0, defeat: 3.0, victory: 5.0),
    ))"#;

    fn ward_content() -> FlowContent {
        let document =
            FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).expect("the flow reads");
        let registry =
            FlagRegistry::from_ron(include_str!("../../../content/flags.ron")).expect("the flags read");
        let registered = registry.flags.iter().map(|flag| Name::new(flag)).collect();
        FlowContent { document, registered }
    }

    fn ward() -> Game {
        Game::new(ward_content(), GameSetup::default()).expect("the ward's flow stands")
    }

    #[test]
    fn playback_leaves_both_slots_alone_even_when_given_a_store() {
        use sapphire_save::Slot;
        use std::fs;

        let dir = std::env::temp_dir().join(format!("game_flow-replay-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let store = progress::progress_store(&dir, |path, bytes| fs::write(path, bytes));
        for saved in [
            include_str!("../../../tests/saves/ward-gate.progress.ron"),
            include_str!("../../../tests/saves/ward-court.progress.ron"),
        ] {
            let progress = sapphire_serialize::from_ron(saved).unwrap();
            store.write(&store.snapshot(&progress).unwrap()).unwrap();
        }
        let slots = || [Slot::A, Slot::B].map(|slot| fs::read(store.slot_path(slot)).unwrap());
        let before = slots();
        let replay =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/ward-whole-walk.sreplay");
        let setup = GameSetup { replay: Some(replay), store: Some(store.clone()), ..GameSetup::default() };
        let mut game = Game::new(ward_content(), setup).unwrap();
        assert!(game.progress().is_none());
        let mut combat = Combat::new(&game.first_run()).unwrap();
        game.command(FlowCommand::NewGame);
        game.finish();
        assert_eq!(slots(), before);
        step(&mut game, &mut combat);
        assert!(game.progress().unwrap().start.checkpoint.is_some());
        game.finish();
        assert_eq!(game.stats().saves.asked, 0);
        assert_eq!(slots(), before);
        fs::remove_dir_all(dir).unwrap();
    }

    /// A slot that something else has open for a moment doesn't cost the player their save, nor the session its
    /// saves. One that can't be read at all still does both, after a few tries.
    #[test]
    fn a_save_held_for_a_moment_is_read() {
        use crate::kept::READ_TRIES;
        use sapphire_save::Slot;
        use std::fs;

        let dir = std::env::temp_dir().join(format!("game_flow-held-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let store = progress::progress_store(&dir, |path, bytes| fs::write(path, bytes));
        let saved = Progress::new_game(GROUND);
        store.write(&store.snapshot(&saved).unwrap()).unwrap();
        for slot in [Slot::A, Slot::B] {
            // No system reads a folder as a file.
            let (path, aside) = (store.slot_path(slot), dir.join("aside"));
            let there = fs::rename(&path, &aside).is_ok();
            fs::create_dir(&path).unwrap();

            let mut pauses = 0;
            let loaded = load_progress_with(&store, || pauses += 1);
            assert_eq!((loaded, pauses), ((None, SaveStatus::Unreadable), READ_TRIES - 1), "{slot}");

            let mut pauses = 0;
            let loaded = load_progress_with(&store, || {
                pauses += 1;
                fs::remove_dir(&path).unwrap();
                if there {
                    fs::rename(&aside, &path).unwrap();
                }
            });
            assert_eq!((loaded, pauses), ((Some(saved.clone()), SaveStatus::Ready), 1), "{slot}");
        }
        // Trying again is for what the disk won't give, not for what it gives and is no good.
        for slot in [Slot::A, Slot::B] {
            fs::write(store.slot_path(slot), "ruined").unwrap();
        }
        let loaded = load_progress_with(&store, || panic!("nothing to wait for"));
        assert_eq!(loaded, (None, SaveStatus::Damaged));
        fs::remove_dir_all(dir).unwrap();
    }

    /// The game's flow starts from no zone code builds (M5 B5): the benchmark district is a development build's,
    /// whose builder a game's build doesn't link, and the flow's one scenario is all a player's run starts from.
    #[test]
    fn the_games_flow_stands_on_no_built_zone() {
        let document =
            FlowDocument::from_ron(include_str!("../../../content/game.flow.ron")).expect("the flow reads");
        let scenario = sapphire_script::scenarios::document_of(&document.scenario).expect("a document's");
        assert_eq!(scenario.built, None, "`{}` stands on a zone code builds", document.scenario);
    }

    #[test]
    fn the_zone_and_every_beat_must_name_places_in_the_scenarios_starting_zone() {
        let refuses = |field: &str, edit: fn(&mut FlowDocument)| {
            let mut content = ward_content();
            edit(&mut content.document);
            content.document.check().unwrap();
            let error = Game::new(content, GameSetup::default()).unwrap_err();
            assert!(error.contains(field), "{error}");
        };
        refuses("zone", |flow| flow.zone = GROUND);
        refuses("beats[0].when", |flow| flow.beats[0].when = When::Started(GROUND));
        refuses("beats[2].when", |flow| flow.beats[2].when = When::Cleared(GROUND));
        refuses("beats[2].when", |flow| flow.beats[2].when = When::Reached("platform".into()));
        refuses("beats[0].align", |flow| flow.beats[0].align = Some("platform".into()));
    }

    /// A beat's timeline the run refuses (a fight with no file plays none) has ended where the flow looks for
    /// it, so its cutscene doesn't wait for ever, and nothing grows.
    #[test]
    fn a_timeline_the_run_refuses_has_ended() {
        let mut game = ward();
        let mut fight = Combat::new(&CombatOption::Fight { script: None, party: false }).expect("stands");
        // A beat can refer to a timeline beyond the first machine word of a scenario's list.
        let gate = game.timelines[0];
        game.timelines = vec![(GROUND, TimelineId::from_raw(0)); 64];
        game.timelines.push(gate);
        game.seen = RunSeen::new(game.timelines.len(), 65);
        let loaded = game.timelines.len();
        play_beat(&mut fight, &game.timelines, &mut game.seen, &mut game.stats, COURT_GATE, None);
        assert_eq!(game.stats().refused, 1);
        let view = RunView {
            sim: fight.simulation(),
            home: true,
            player: None,
            seen: &game.seen,
            timelines: &game.timelines,
        };
        assert!(view.timeline_ended(COURT_GATE), "the flow goes on from it");
        assert_eq!(game.timelines.len(), loaded, "nothing grows");
        game.seen.cleared_before[64] = true;
        game.seen.reset();
        assert!(!game.seen.ended[64] && !game.seen.cleared_before[64]);
    }

    /// Two beats may play one timeline, as two fights sharing an opening. On the steps' clock the run goes on
    /// beneath it, and the second cutscene lasts as long as the first did, though its timeline has ended once.
    #[test]
    fn a_timeline_a_second_beat_plays_holds_its_cutscene_again() {
        let mut content = ward_content();
        let beats = &mut content.document.beats;
        (beats[0].when, beats[0].retry_after_clear) = (When::Reached("court".into()), false);
        beats[1].then = Then::Timeline(COURT_GATE);
        let mut game = Game::new(content, GameSetup::default()).expect("stands");
        let mut combat = Combat::new(&game.first_run()).expect("the run stands");
        // The gate holds the steps, so the run's other timeline, on their clock, stands in for it.
        let mut loaded = combat.simulation().timeline_presentations();
        let over_steps = loaded.position(|(asset, _)| asset != Some(COURT_GATE)).expect("a move's cinematic");
        drop(loaded);
        game.timelines = vec![(COURT_GATE, TimelineId::from_raw(over_steps as u32))];
        game.command(FlowCommand::NewGame);
        combat.return_to_checkpoint("court").expect("the ward has one");
        for beat in [0, 1] {
            let mut steps = 0;
            while game.flow().state() != (FlowState::Cutscene { beat }) {
                step(&mut game, &mut combat);
                steps += 1;
                assert!(steps < 600, "beat {beat} never played: {:?}", game.stats());
            }
            for _ in 0..3 {
                step(&mut game, &mut combat);
                assert!(combat.simulation().timeline().is_some());
                assert_eq!(game.flow().state(), FlowState::Cutscene { beat }, "its timeline still plays");
            }
        }
    }

    /// A step of `combat` with nobody pressing anything, and the game after it.
    fn step(game: &mut Game, combat: &mut Combat) {
        let mut neutral = |_: u64, _: &[ActorId]| sapphire_gameplay::TickActions::NEUTRAL;
        combat.step(&mut neutral);
        game.after_step(combat);
    }

    /// A party's member falling only brings in the next: the run is lost with the last of them, as a fight is.
    #[test]
    fn a_party_falls_with_its_last_member() {
        let fight = CombatOption::Fight { script: None, party: true };
        let mut combat = Combat::new(&fight).unwrap();
        let seen = RunSeen::default();
        let fallen = |combat: &Combat| {
            let player = combat.cast().first().copied();
            RunView { sim: combat.simulation(), home: true, player, seen: &seen, timelines: &[] }
                .player_fallen()
        };
        let standing = |combat: &Combat| {
            let sim = combat.simulation();
            let standing = |id| sim.actor(id).is_some_and(|actor| !actor.fighter.is_defeated());
            sim.party().slots().filter(|slot| standing(slot.actor)).count()
        };
        let mut left = standing(&combat);
        assert_eq!(left, 3);
        while left > 0 {
            assert!(!fallen(&combat), "{left} still stand at tick {}", combat.simulation().tick());
            combat.step(&mut |_: u64, _: &[ActorId]| sapphire_gameplay::TickActions::NEUTRAL);
            assert!(combat.simulation().tick() < 60_000, "nobody hits them");
            left = standing(&combat);
        }
        assert!(fallen(&combat));
    }

    /// The flow's checkpoints and encounters are its zone's, by their places there. On a trip into the
    /// proving ground, reaching its `platform` marks nothing of the ward's, not the checkpoint at the same
    /// place in the ward's list, and a beat naming `platform` doesn't fire: it isn't the flow's zone's.
    #[test]
    fn a_trip_out_of_the_flows_zone_reaches_nothing_of_the_flows() {
        let document = FlowDocument::from_ron(TRIP_FLOW).expect("reads");
        let content = FlowContent { document, registered: Vec::new() };
        let mut game = Game::new(content, GameSetup::default()).expect("stands");
        let mut combat = Combat::new(&game.first_run()).expect("the run stands");
        game.command(FlowCommand::NewGame);
        step(&mut game, &mut combat);
        let ward = combat.simulation().zone().expect("the ward");
        assert_eq!(ward.checkpoint("platform"), None, "the ward has no platform");
        let ward_names: Vec<String> = (0..ward.checkpoint_count() as u32)
            .map(|raw| ward.checkpoint_name(CheckpointId::from_raw(raw)).expect("listed").to_owned())
            .collect();
        combat.enter_zone(GROUND, "", Name::new("player_start").as_u64(), |_| None).expect("on the shelf");
        step(&mut game, &mut combat);
        combat.return_to_checkpoint("platform").expect("the ground has one");
        for _ in 0..5 {
            step(&mut game, &mut combat);
        }
        let ground = combat.simulation().zone().expect("the ground");
        let latest = ground.latest_checkpoint().expect("one reached");
        assert_eq!(ground.checkpoint_name(latest), Some("platform"));
        let shared = &ward_names[latest.raw() as usize];
        assert_eq!(
            game.seen.reached & (1 << latest.raw()),
            0,
            "the ward's {shared}, at the same place, isn't marked"
        );
        let view = RunView {
            sim: combat.simulation(),
            home: in_zone(combat.simulation(), game.flow.document().zone),
            player: None,
            seen: &game.seen,
            timelines: &game.timelines,
        };
        assert!(!view.checkpoint_reached("platform"));
        assert_eq!(game.flow().state(), FlowState::Playing, "nothing of the ward's was reached");
    }

    /// A new game chosen on the title while the wipe that brought it clears writes its fresh save once it
    /// has, as one chosen after would.
    #[test]
    fn a_new_game_chosen_under_the_titles_wipe_writes_a_fresh_save() {
        let document = FlowDocument::from_ron(TRIP_FLOW).expect("reads");
        let zone = document.zone;
        let content = FlowContent { document, registered: Vec::new() };
        let mut game = Game::new(content, GameSetup::default()).expect("stands");
        let mut combat = Combat::new(&game.first_run()).expect("the run stands");
        game.command(FlowCommand::NewGame);
        step(&mut game, &mut combat);
        let fresh = Progress::new_game(zone);
        assert_ne!(game.progress(), Some(&fresh), "the ward's fights, fought, are saved");
        game.command(FlowCommand::Pause);
        game.command(FlowCommand::ToTitle);
        assert!(game.wipe(true, false).is_some(), "covered: the saved run stands");
        assert_eq!(game.command(FlowCommand::NewGame), None);
        assert_ne!(game.progress(), Some(&fresh), "not yet");
        assert_eq!(game.wipe(true, true), None);
        assert_eq!(game.progress(), Some(&fresh), "a new game's save");
        let restarting =
            FlowState::Restarting { run: Run::New, then: crate::flow::After::Playing, covered: false };
        assert_eq!(game.flow().state(), restarting);
    }

    /// A fight that owes a retry point can end while another still runs, as when the player ran on into it. The
    /// point waits for that one to end too, as a save is never of a fight in progress, and isn't lost.
    #[test]
    fn a_retry_point_won_during_another_fight_is_awarded_when_that_one_ends() {
        let phase = |sim: &Simulation, id: AssetId| {
            let encounters = sim.zone().expect("the ward").encounters();
            encounters.iter().find(|encounter| encounter.id() == id).expect("the ward's").phase()
        };
        let mut game = ward();
        let When::Started(court) = game.flow.document().beats[0].when else { panic!("the court's beat") };
        game.command(FlowCommand::NewGame);
        let scenario = find_scenario(&SCENARIOS, &game.flow.document().scenario).expect("listed");
        let (mut sim, cast) = scenario.start(scenario.config).expect("it starts");
        let go = |sim: &mut Simulation, game: &mut Game, x: f32, z: f32| {
            let place = sapphire_gameplay::Place { position: [x, 0.0, z].into(), yaw: 0.0 };
            sim.teleport(cast[0], place).expect("the player is alive");
            sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
            game.save(sim);
        };
        // Into the market's fight, on into the court's, then where no checkpoint is.
        go(&mut sim, &mut game, 43.0, 0.0);
        let mut encounters = sim.zone().expect("the ward").encounters().iter();
        let market = encounters.find(|encounter| encounter.phase() == EncounterPhase::Running);
        let market = market.expect("the market's fight").id();
        go(&mut sim, &mut game, 0.0, -61.0);
        go(&mut sim, &mut game, 0.0, -75.0);
        assert_eq!([market, court].map(|id| phase(&sim, id)), [EncounterPhase::Running; 2]);

        let win = |sim: &mut Simulation, game: &mut Game, id: AssetId| {
            for _ in 0..600 {
                let encounters = sim.zone().expect("the ward").encounters();
                let fight = encounters.iter().find(|encounter| encounter.id() == id).expect("the ward's");
                for fighter in fight.fighters().collect::<Vec<_>>() {
                    sim.despawn(fighter);
                }
                sim.step(&sapphire_gameplay::TickActions::NEUTRAL);
                game.save(sim);
                if phase(sim, id) == EncounterPhase::Cleared {
                    return;
                }
            }
            panic!("its waves never ended");
        };
        let saved = |game: &Game| game.progress().expect("a save").start.clone();
        win(&mut sim, &mut game, court);
        assert_eq!(phase(&sim, market), EncounterPhase::Running);
        assert_eq!(saved(&game).cleared, [court]);
        assert_eq!(saved(&game).checkpoint, None, "the market's fight still runs");
        win(&mut sim, &mut game, market);
        assert_eq!(saved(&game).cleared.len(), 2);
        assert_eq!(saved(&game).checkpoint.as_deref(), Some("court"), "the court's retry point");
    }

    /// M6 W19: a look worn is kept in the save once there's one, and a new game keeps the looks chosen.
    #[test]
    fn a_look_worn_is_saved_and_a_new_game_keeps_it() {
        let document = FlowDocument::from_ron(TRIP_FLOW).expect("reads");
        let zone = document.zone;
        let content = FlowContent { document, registered: Vec::new() };
        let mut game = Game::new(content, GameSetup::default()).expect("stands");
        let (kind, look) = (AssetId::from_bytes([1; 16]), AssetId::from_bytes([2; 16]));
        game.wear(kind, Some(look));
        assert_eq!(game.progress(), None, "no save to keep it in");
        game.command(FlowCommand::NewGame);
        let worn = |game: &Game| game.progress().and_then(|progress| progress.look(kind));
        assert_eq!(worn(&game), None, "a new game's kinds wear their own");
        game.wear(kind, Some(look));
        assert_eq!(worn(&game), Some(look));
        game.command(FlowCommand::Pause);
        game.command(FlowCommand::ToTitle);
        game.wipe(true, false);
        game.command(FlowCommand::NewGame);
        game.wipe(true, true);
        let fresh = Progress::new_game(zone).wearing(kind, Some(look));
        assert_eq!(game.progress(), fresh.as_ref(), "a new game's save, in the look chosen");
        game.wear(kind, None);
        assert_eq!(worn(&game), None, "and back to its own");
    }
}
