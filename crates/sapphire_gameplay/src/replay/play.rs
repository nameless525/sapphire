//! Running a replay ([`Player`]) and making one ([`Recording`]), a step at a time, so an app can step
//! either beside its renderer: a headless runner and an app go through this same code.

use sapphire_core::Name;
use sapphire_ecs::prelude::{Component, Resource};
use sapphire_math::float_state::DefaultFloats;
use sapphire_moves::MoveSet;

use super::checksums::Trail;
use super::file::{Cursor, Identity, MAX_TICKS, Recorder, Replay, ReplayCommand, ReplayError};
use super::inputs::Script;
use super::scenario::{Scenario, ScenarioError, find_scenario};
use super::script::ActionSource;
use super::tuning::LiveMoves;
use crate::assist::TimingAssist;
use crate::checkpoint::{CheckpointId, TeleportError, ZoneStart};
use crate::script::HookFrame;
use crate::targeting::{AutoTarget, TargetingTuning};
use crate::zone::{ZoneEntry, ZoneEntryError};
use crate::{
    ActorId, DialogueEffect, DialogueEffectError, LendsFrame, MoveSetId, SimConfig, SimStats, Simulation,
    StartFlagsError, StateHasher, TickActions, TimelineId, TimelinePlayError, Tuned,
};

/// A replay that can't start, or a recording that can't.
#[derive(Debug, thiserror::Error)]
pub enum PlayError {
    #[error("this replay starts from scenario `{name}`, and this build's are: {known}")]
    UnknownScenario { name: String, known: String },
    #[error("scenario `{name}` can't set up its world: {source}")]
    Setup { name: String, source: ScenarioError },
    #[error("scenario `{name}` can't bind its runtime profiles: {reason}")]
    Configure { name: String, reason: String },
    /// The move data, controller setup or collision world isn't what the replay was recorded against,
    /// so its actions mean something else.
    #[error(
        "the move data, controller setup or collision world changed since this replay was recorded (hash \
         {recorded:016x}, now {current:016x}), \
         so it may run a different fight: `cargo xtask replay --update` re-records it if it doesn't, and \
         says where they part if it does"
    )]
    MovesChanged { recorded: u64, current: u64 },
    /// The digest covers who starts, where each stands and faces, and what's cleared.
    #[error(
        "the replay's starting cast, where it stands or its cleared encounters changed since an earlier \
         build recorded it, record it again"
    )]
    CastChanged,
    #[error("the tuning selected by {command:?} at tick {tick} changed, record it again")]
    TuningChanged { tick: u32, command: ReplayCommand },
    #[error(transparent)]
    File(#[from] ReplayError),
    #[error(transparent)]
    Timeline(#[from] TimelinePlayError),
    #[error(
        "the recording ended at tick {tick}, at a live edit or its length's limit; it cannot record more ticks"
    )]
    RecordingEnded { tick: u32 },
    #[error(
        "script `{name}` drives too many of the {members} actors for one tick (capacity {})",
        TickActions::CAPACITY
    )]
    ScriptCapacity { name: String, members: usize },
    /// A move's cinematic is the move's own steps, and the move has no way out (M3 Q3b).
    #[error("the timeline playing at tick {tick} is a move's cinematic, which can't be skipped")]
    Unskippable { tick: u32 },
    #[error(transparent)]
    Zone(#[from] ZoneEntryError),
    #[error(transparent)]
    Teleport(#[from] TeleportError),
    #[error(transparent)]
    Dialogue(#[from] DialogueEffectError),
    #[error("the run's starting flags: {0}")]
    Flags(#[from] StartFlagsError),
}

/// Rule R6, broken: the fixed step allocated during a run (spec §9, gate 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("rule R6: the fixed step allocated {allocations} times during this run, first at tick {first_tick}")]
pub struct StepAllocated {
    /// The first tick that allocated, counting steps from 1.
    pub first_tick: u64,
    pub allocations: u64,
}

/// What a finished run did.
#[derive(Clone, Debug)]
pub struct Played {
    /// Its checksum at every tick.
    pub trail: Trail,
    /// The simulation's counters at its end.
    pub stats: SimStats,
    first_allocating_tick: Option<u64>,
}

impl Played {
    /// Spec §9's gate 4: an error if any step allocated. It sees nothing unless a counting allocator
    /// is installed, so a runner checks `sapphire_core::alloc::is_installed` first.
    pub fn allocation_gate(&self) -> Result<(), StepAllocated> {
        match self.first_allocating_tick {
            Some(first_tick) => Err(StepAllocated { first_tick, allocations: self.stats.allocations }),
            None => Ok(()),
        }
    }
}

/// A simulation with its checksums and its allocation gate, a tick at a time.
struct Tracked {
    sim: Simulation,
    trail: Trail,
    first_allocating_tick: Option<u64>,
}

impl Tracked {
    fn new(sim: Simulation, expected_ticks: u32) -> Self {
        let trail = Trail::new(sim.checksum(), expected_ticks);
        Self { sim, trail, first_allocating_tick: None }
    }

    fn step(&mut self, actions: &TickActions) {
        let before = self.sim.stats().allocations;
        self.sim.step(actions);
        if self.sim.stats().allocations > before && self.first_allocating_tick.is_none() {
            self.first_allocating_tick = Some(self.sim.tick());
        }
        self.trail.push(self.sim.checksum());
    }

    /// A step past what's kept: rule R6 still holds, and no checksum goes in the trail.
    fn step_unkept(&mut self, actions: &TickActions) {
        let before = self.sim.stats().allocations;
        self.sim.step(actions);
        if self.sim.stats().allocations > before && self.first_allocating_tick.is_none() {
            self.first_allocating_tick = Some(self.sim.tick());
        }
    }

    fn finish(self) -> Played {
        Played {
            trail: self.trail,
            stats: self.sim.stats(),
            first_allocating_tick: self.first_allocating_tick,
        }
    }
}

/// What a run starts from besides its scenario: a save's story so far (M3 Q2's flags) and its place in the
/// scenario's zone (M3 G1), its latest checkpoint and the encounters it cleared. A replay's file holds it, so a run continued from a save
/// replays from there. `RunStart::default()` starts where the scenario does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunStart {
    pub zone: Option<ZoneStart>,
    /// The story so far (M3 Q2): flags by name, as [`Simulation::start_with_flags`] takes them.
    pub flags: Vec<(Name, i32)>,
}

// Only portable setup data belongs here. A simulation checksum can differ by architecture.
fn cast_digest(scenario: &Scenario, cast: &[ActorId], sim: &Simulation) -> u64 {
    let mut hash = StateHasher::new();
    hash.u32(cast.len() as u32);
    for actor in cast {
        hash.u32(actor.raw());
    }
    if let Some(document) = scenario.document() {
        hash.u32(document.cast.len() as u32);
        for member in &document.cast {
            for name in [&member.moves, &member.at] {
                hash.u64(name.len() as u64);
                hash.bytes(name.as_bytes());
            }
            hash.u8(member.faction);
            hash.u8(u8::from(member.soft_lock));
            hash.u8(u8::from(member.brain));
            hash.u8(u8::from(member.standing_jump));
        }
        hash.u8(u8::from(document.warps_round));
        if let Some(party) = &document.party {
            hash.u32(party.members.len() as u32);
            for &member in &party.members {
                hash.u32(member as u32);
            }
        }
    }
    // A zone's tables hold its spawners and checkpoints. No table holds an arena's spawn points, or where a
    // setup in code puts its actors.
    if sim.zone().is_none() {
        for actor in sim.actors() {
            hash.u32(actor.id.raw());
            hash.vec3(actor.position);
            hash.f32(actor.yaw);
        }
    }
    // A saved start overrides the document's cleared list. Hash the IDs actually
    // applied, in save order, so reordering that list does not change the setup.
    if let Some(start) = sim.zone_start()
        && !start.cleared.is_empty()
    {
        hash.bytes(b"cleared");
        hash.u64(start.cleared.len() as u64);
        for id in start.cleared {
            hash.bytes(&id.to_bytes());
        }
    }
    hash.finish()
}

impl Identity {
    fn check_tuning(&self, sim: &Simulation, replay: &Replay) -> Result<(), PlayError> {
        let mut recorded = self.tuning.iter();
        for &(tick, command) in replay.commands() {
            if let Some(current) = command.tuning(Some(sim))
                && recorded.next() != Some(&current)
            {
                return Err(PlayError::TuningChanged { tick, command });
            }
        }
        Ok(())
    }
}

/// Runs a [`Replay`] from its scenario, one tick at a time.
pub struct Player {
    tracked: Tracked,
    replay: Replay,
    cursor: Cursor,
    /// The next of the replay's commands.
    next_command: usize,
    command_failure: Option<String>,
    /// Ticks it has played.
    played: u32,
    cast: Vec<ActorId>,
}

impl Player {
    /// Sets up the replay's scenario, found among `scenarios`, and refuses to start if the setup
    /// isn't what it was recorded against. It never plays on regardless: see
    /// [`PlayError::MovesChanged`].
    pub fn new(replay: Replay, scenarios: &[Scenario]) -> Result<Self, PlayError> {
        Self::new_with_setup(replay, scenarios, |_, _, _| Ok(()))
    }

    /// Tries a tick-zero setup for recordings with a configured table hash.
    /// An exact plain match, including the tuning selected by commands, skips `setup`.
    /// A configured run must match its tables before applying any commands.
    pub fn new_with_setup(
        replay: Replay,
        scenarios: &[Scenario],
        setup: impl FnOnce(&Scenario, &mut Simulation, &[ActorId]) -> Result<(), String>,
    ) -> Result<Self, PlayError> {
        Self::tuned_with_setup(replay, scenarios, &LiveMoves::default(), setup)
    }

    /// [`Self::new`], from what `live` starts a fight from: what plays back a fight of a game with its own
    /// numbers, on those numbers.
    pub fn tuned(replay: Replay, scenarios: &[Scenario], live: &LiveMoves) -> Result<Self, PlayError> {
        Self::tuned_with_setup(replay, scenarios, live, |_, _, _| Ok(()))
    }

    /// [`Self::new_with_setup`] from what `live` starts a fight from.
    pub fn tuned_with_setup(
        replay: Replay,
        scenarios: &[Scenario],
        live: &LiveMoves,
        setup: impl FnOnce(&Scenario, &mut Simulation, &[ActorId]) -> Result<(), String>,
    ) -> Result<Self, PlayError> {
        let _floats = DefaultFloats::hold();
        let (scenario, mut sim, cast) = Self::setup(&replay, scenarios, live)?;
        let recorded = replay.tables_hash();
        if let Some(identity) = &replay.identity
            && identity.cast != cast_digest(scenario, &cast, &sim)
        {
            return Err(PlayError::CastChanged);
        }
        if sim.tables_hash() != recorded
            || replay
                .identity
                .as_ref()
                .is_some_and(|identity| identity.configured || identity.check_tuning(&sim, &replay).is_err())
        {
            setup(scenario, &mut sim, &cast)
                .map_err(|reason| PlayError::Configure { name: scenario.name.to_owned(), reason })?;
            sim.start_with_flags(replay.starting_flags())?;
            let current = sim.tables_hash();
            if current != recorded {
                return Err(PlayError::MovesChanged { recorded, current });
            }
            if let Some(identity) = &replay.identity {
                identity.check_tuning(&sim, &replay)?;
            }
        }
        Ok(Self::started(sim, cast, replay))
    }

    /// [`Self::new`], going ahead whatever the tables now are: a recording's actions as a test's "what if",
    /// with a script on them, say. No suite checks a replay this way, since its checksums mean nothing here.
    pub fn on_current_tables(mut replay: Replay, scenarios: &[Scenario]) -> Result<Self, PlayError> {
        let (_, sim, cast) = Self::setup(&replay, scenarios, &LiveMoves::default())?;
        replay.set_tables_hash(sim.tables_hash());
        Ok(Self::started(sim, cast, replay))
    }

    fn setup<'a>(
        replay: &Replay,
        scenarios: &'a [Scenario],
        live: &LiveMoves,
    ) -> Result<(&'a Scenario, Simulation, Vec<ActorId>), PlayError> {
        let name = replay.scenario();
        let Some(scenario) = find_scenario(scenarios, name) else {
            let names: Vec<&str> = scenarios.iter().map(|scenario| scenario.name).collect();
            return Err(PlayError::UnknownScenario { name: name.to_owned(), known: names.join(", ") });
        };
        let start = RunStart { zone: replay.zone_start().cloned(), flags: replay.starting_flags().to_vec() };
        let (mut sim, cast) = live
            .start_from(scenario, replay.config(), &start)
            .map_err(|source| PlayError::Setup { name: name.to_owned(), source })?;
        sim.start_with_flags(&start.flags)?;
        Ok((scenario, sim, cast))
    }

    fn started(mut sim: Simulation, cast: Vec<ActorId>, replay: Replay) -> Self {
        if !replay.exact_timing() {
            sim.use_legacy_timing();
        }
        let mut player = Self {
            tracked: Tracked::new(sim, replay.ticks()),
            replay,
            cursor: Cursor::START,
            next_command: 0,
            command_failure: None,
            played: 0,
            cast,
        };
        player.reach_boundary();
        player
    }

    /// The actors the scenario's input drives, the player first: who presentation stands where.
    #[must_use]
    pub fn cast(&self) -> &[ActorId] {
        &self.cast
    }

    /// Plays one tick, then carries out the commands that come before the next, so that between two calls
    /// the simulation stands as the recording's did between those two steps: a cutscene started there is
    /// playing, and presentation beside it can hold the next step for it, as it did for whoever watched.
    /// A zone entry is the exception: it stays due until the next call, which enters it first if nobody has,
    /// so that a show beside this can cover the load ([`Self::due_zone_entry`]). Returns `false`, and does
    /// nothing, once the replay has ended.
    pub fn step(&mut self) -> bool {
        let Some(actions) = self.cursor.next(&self.replay) else { return false };
        self.apply_commands();
        self.played += 1;
        self.tracked.step(&actions);
        self.reach_boundary();
        true
    }

    /// Carries out the commands at the boundary the run has just reached, as it starts and after each step:
    /// up to a zone entry, which stays due, except at the boundary after the last tick, which the format
    /// allows commands at and which no step comes past.
    fn reach_boundary(&mut self) {
        if self.played == self.replay.ticks() {
            let before = self.next_command;
            self.apply_commands();
            if self.next_command != before {
                self.tracked.trail.after_commands(self.tracked.sim.checksum());
            }
        } else {
            let _ = self.due_zone_entry();
        }
    }

    /// The first command the simulation refused. Checked playback must reject this
    /// run even when the replay has no checksum baseline or is being migrated.
    pub fn check_commands(&self) -> Result<(), &str> {
        match &self.command_failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn rejected(&mut self, command: ReplayCommand, reason: &dyn std::fmt::Display) {
        self.command_failure.get_or_insert_with(|| {
            format!("command {} ({command:?}) at tick {} failed: {reason}", self.next_command, self.played)
        });
    }

    /// Carries out every command at the boundary the run stands on, zone entries included.
    fn apply_commands(&mut self) {
        while self.due_zone_entry().is_some() {
            // The entry consumes the command and retains any error for checked playback.
            let _ = self.enter_due_zone();
        }
    }

    /// Applies what's due before the next tick, up to any zone it enters, and says which that is: what a show
    /// beside this asks ahead of each step, to cover the load before [`Self::enter_due_zone`]. [`Self::step`]
    /// enters it at once, if nobody has.
    pub fn due_zone_entry(&mut self) -> Option<ZoneEntry> {
        while let Some(&(tick, command)) = self.replay.commands().get(self.next_command)
            && tick == self.played
        {
            match command {
                ReplayCommand::EnterZone(entry) => return Some(entry),
                ReplayCommand::PlayTimeline(id) => {
                    if let Err(error) = self.tracked.sim.play_timeline(id) {
                        self.rejected(command, &error);
                    }
                }
                // Presentation's: see the `timeline` module.
                ReplayCommand::SkipTimeline { .. } => {}
                ReplayCommand::ReturnTo(checkpoint) => {
                    if let Err(error) = self.tracked.sim.return_to_checkpoint(checkpoint) {
                        self.rejected(command, &error);
                    }
                }
                ReplayCommand::Dialogue(effect) => {
                    if let Err(error) = self.tracked.sim.apply_dialogue_effect(effect) {
                        self.rejected(command, &error);
                    }
                }
                ReplayCommand::AutoTarget(strength) => {
                    self.tracked.sim.set_auto_target(strength);
                }
                ReplayCommand::TimingAssist(step) => {
                    self.tracked.sim.set_timing_assist(step);
                }
            }
            self.next_command += 1;
        }
        None
    }

    /// Enters the zone [`Self::due_zone_entry`] said, if there is one, with the cast's first travelling.
    pub fn enter_due_zone(&mut self) -> Result<(), ZoneEntryError> {
        let Some(entry) = self.due_zone_entry() else { return Ok(()) };
        let traveller = *self.cast.first().expect("a scenario's cast names the player first");
        let result = self.tracked.sim.enter_zone(entry, traveller);
        if let Err(error) = &result {
            self.rejected(ReplayCommand::EnterZone(entry), error);
        }
        self.next_command += 1;
        result
    }

    /// Plays every tick left.
    pub fn run_to_end(&mut self) {
        while self.step() {}
    }

    /// The replay it plays.
    #[must_use]
    pub fn replay(&self) -> &Replay {
        &self.replay
    }

    /// The simulation as it stands, for presentation to read.
    #[must_use]
    pub fn simulation(&self) -> &Simulation {
        &self.tracked.sim
    }

    /// The simulation, to change between ticks: a script's reload, say. What that moves shows in the
    /// checksums as it would in any recording made without it.
    pub fn simulation_mut(&mut self) -> &mut Simulation {
        &mut self.tracked.sim
    }

    /// Its checksums so far.
    #[must_use]
    pub fn trail(&self) -> &Trail {
        &self.tracked.trail
    }

    /// Ends the run wherever it has got to.
    #[must_use]
    pub fn finish(self) -> Played {
        self.tracked.finish()
    }
}

/// Makes a [`Replay`] by running a scenario on actions from an [`ActionSource`].
///
/// **A live edit ends the file, not the fight.** A replay is one [`Replay::tables_hash`] and every tick's
/// actions, so it can only say what a run on one set of tables did. When a live edit replaces a set
/// ([`Self::tune_move_set`]), the file stops at the last tick played on what it recorded, and the run goes
/// on, unrecorded: what's written still plays back to what happened, up to there, and it never claims
/// more. An edit of what's simulated rather than of a table ([`Self::edit`]) ends it the same way. Writing
/// each revision into the file would hold the rest too, but at the cost of a new format, its bytes in every
/// file and a player that replaces sets, for sessions nobody can reproduce once the documents move on, so
/// that waits for someone who needs them.
///
/// **A game's run outlives its file** ([`Self::go_on_past_limit`], M3 G1). A file holds at most
/// [`MAX_TICKS`]. A recording made to be a file refuses a step there, but a game records every run in
/// case it's kept, and a player four hours in must play on: so the file ends at the limit, as at a live
/// edit, and the run goes on unrecorded, its timelines' commands still applying.
pub struct Recording {
    tracked: Tracked,
    recorder: Recorder,
    cast: Vec<ActorId>,
    /// Where a live edit ended the file.
    edited_at: Option<u32>,
    /// Where the limit on a run's length ended the file, for a run that goes on past it.
    filled_at: Option<u32>,
    /// Whether the run goes on past that limit, rather than refusing a step there.
    past_limit: bool,
    /// Commands already consumed at this exact boundary, including successful ones
    /// before a refusal. The next scripted call resumes here.
    script_boundary: usize,
    script_neutral: u32,
}

impl Recording {
    /// Sets up `scenario`'s world with `config`.
    pub fn new(scenario: &Scenario, config: SimConfig) -> Result<Self, PlayError> {
        Self::tuned(scenario, config, &LiveMoves::default())
    }

    /// Sets up `scenario`'s world with `config`, from `live`'s edits of its documents, as
    /// [`LiveMoves::start`] does. The file's hash is theirs, so it plays back only on a build that has
    /// those edits in its documents: until then a [`Player`] says the move data changed, which it did.
    pub fn tuned(scenario: &Scenario, config: SimConfig, live: &LiveMoves) -> Result<Self, PlayError> {
        Self::tuned_with_setup(scenario, config, live, |_, _, _| Ok(()))
    }

    /// Configures the tick-zero world before recording its exact tables.
    ///
    /// **`setup` is for tables.** State that it changes as well, by a teleport or a grab, isn't refused, as
    /// [`Self::edit`] would end a file for it: binding a body changes state too. The file doesn't say that it was
    /// changed, so a [`Player`] without the same setup starts, and differs from the first tick on.
    pub fn tuned_with_setup(
        scenario: &Scenario,
        config: SimConfig,
        live: &LiveMoves,
        setup: impl FnOnce(&Scenario, &mut Simulation, &[ActorId]) -> Result<(), String>,
    ) -> Result<Self, PlayError> {
        Self::starting_from(scenario, config, live, &RunStart::default(), setup)
    }

    /// [`Self::tuned_with_setup`], from `start` (M3 G1): a save's place in the scenario's zone, which the
    /// file holds so its replay starts there too.
    pub fn starting_from(
        scenario: &Scenario,
        config: SimConfig,
        live: &LiveMoves,
        start: &RunStart,
        setup: impl FnOnce(&Scenario, &mut Simulation, &[ActorId]) -> Result<(), String>,
    ) -> Result<Self, PlayError> {
        let _floats = DefaultFloats::hold();
        // Before the world, so a pool too big for a file is refused before it's built.
        let mut recorder = Recorder::new(scenario.name, config, 0)?;
        if let Some(zone) = &start.zone {
            recorder.start_at(zone.clone())?;
        }
        let (mut sim, cast) = live
            .start_from(scenario, config, start)
            .map_err(|source| PlayError::Setup { name: scenario.name.to_owned(), source })?;
        // Both setup callbacks observe the same starting flags. A callback configures
        // tables only, so restore the saved flags before the first checksum on either path.
        sim.start_with_flags(&start.flags)?;
        let plain = sim.tables_hash();
        setup(scenario, &mut sim, &cast)
            .map_err(|reason| PlayError::Configure { name: scenario.name.to_owned(), reason })?;
        sim.start_with_flags(&start.flags)?;
        let tables = sim.tables_hash();
        recorder.set_identity(tables, cast_digest(scenario, &cast, &sim), plain != tables);
        recorder.record_exact_timing();
        recorder.start_with_flags(sim.flags());
        Ok(Self {
            tracked: Tracked::new(sim, MAX_TICKS),
            recorder,
            cast,
            edited_at: None,
            filled_at: None,
            past_limit: false,
            script_boundary: 0,
            script_neutral: 0,
        })
    }

    /// Live bindings have already resolved the player's Hold or Toggle preference.
    /// Preserve that interpretation for the replay camera. Authored scripts retain pulses.
    #[must_use]
    pub fn with_live_bindings(mut self) -> Self {
        self.recorder.record_lock_on_level();
        self
    }

    /// The same recording, going on past the limit on a run's length: see the [type's docs](Self).
    #[must_use]
    pub fn go_on_past_limit(self) -> Self {
        Self { past_limit: true, ..self }
    }

    /// The tick the limit on a run's length ended the file at, for a run that went on past it.
    #[must_use]
    pub const fn filled_at(&self) -> Option<u32> {
        self.filled_at
    }

    /// Whether the file still takes what the run does: no live edit or limit has ended it.
    const fn keeps(&self) -> bool {
        self.edited_at.is_none() && self.filled_at.is_none()
    }

    /// Replaces a set live, between steps, and ends the file if that changed anything: see the
    /// [type's docs](Self). `None` for an ID the simulation never gave.
    pub fn tune_move_set(&mut self, id: MoveSetId, set: MoveSet) -> Option<Tuned> {
        let tuned = self.tracked.sim.tune_move_set(id, set)?;
        if matches!(tuned, Tuned::Replaced { .. }) && self.edited_at.is_none() {
            self.edited_at = Some(self.recorder.ticks());
        }
        Some(tuned)
    }

    /// Changes the weights a soft lock is chosen by, between steps, and ends the file if that changed
    /// anything, as [`Self::tune_move_set`] does. Says whether it did.
    pub fn tune_targeting(&mut self, tuning: TargetingTuning) -> bool {
        let changed = self.tracked.sim.tune_targeting(tuning);
        if changed && self.edited_at.is_none() {
            self.edited_at = Some(self.recorder.ticks());
        }
        changed
    }

    /// Changes the simulation between steps by `edit`, and ends the file if that moved its `tables_hash` or its
    /// `checksum`, as [`Self::tune_move_set`] does: what a reloaded script goes through, from a crate gameplay
    /// can't see, and what somebody's teleport or grab does. A file holds neither kind, so past one it wouldn't
    /// play back. What it can hold has a method of its own, such as [`Self::return_to_checkpoint`].
    pub fn edit<R>(&mut self, edit: impl FnOnce(&mut Simulation) -> R) -> R {
        let _floats = DefaultFloats::hold();
        let identity = |sim: &Simulation| (sim.tables_hash(), sim.checksum());
        let before = identity(&self.tracked.sim);
        let result = edit(&mut self.tracked.sim);
        if identity(&self.tracked.sim) != before && self.edited_at.is_none() {
            self.edited_at = Some(self.recorder.ticks());
        }
        result
    }

    /// The tick a live edit ended the file at, if one did: it holds this many ticks.
    #[must_use]
    pub const fn edited_at(&self) -> Option<u32> {
        self.edited_at
    }

    /// The scenario it runs, as its file will name it.
    #[must_use]
    pub fn scenario(&self) -> &str {
        self.recorder.scenario()
    }

    /// How many ticks the file holds so far.
    #[must_use]
    pub fn recorded_ticks(&self) -> u32 {
        self.recorder.ticks()
    }

    /// The actors the scenario's input drives, the player first: who presentation stands where.
    #[must_use]
    pub fn cast(&self) -> &[ActorId] {
        &self.cast
    }

    fn keep_command(&mut self, command: ReplayCommand) {
        if self.keeps() {
            self.recorder.command_from(command, Some(&self.tracked.sim));
            self.tracked.trail.after_commands(self.tracked.sim.checksum());
        }
    }

    /// Starts a timeline before the next step, and records that.
    pub fn play_timeline(&mut self, id: TimelineId) -> Result<(), TimelinePlayError> {
        self.tracked.sim.play_timeline(id)?;
        self.keep_command(ReplayCommand::PlayTimeline(id));
        Ok(())
    }

    /// Applies a dialogue's effect before the next step, and records that.
    pub fn apply_dialogue_effect(&mut self, effect: DialogueEffect) -> Result<(), DialogueEffectError> {
        self.tracked.sim.apply_dialogue_effect(effect)?;
        self.keep_command(ReplayCommand::Dialogue(effect));
        Ok(())
    }

    /// Makes `strength` how hard auto-target pulls before the next step, as the player's setting does, and
    /// records that if it changed anything: a run starts on the normal strength, so a game sets the player's
    /// before the first step, and again whenever they change it. Past a live edit or the limit the file has
    /// ended, so it only changes the run. Says whether it changed anything.
    pub fn set_auto_target(&mut self, strength: AutoTarget) -> bool {
        let changed = self.tracked.sim.set_auto_target(strength);
        if changed {
            self.keep_command(ReplayCommand::AutoTarget(strength));
        }
        changed
    }

    /// Makes `step` how far the timing assist widens before the next step, as the player's setting does, and
    /// records that if it changed anything: a run starts with it off, so a game sets the player's before the
    /// first step, and again whenever they change it. Past a live edit or the limit the file has ended, so it
    /// only changes the run. Says whether it changed anything.
    pub fn set_timing_assist(&mut self, step: TimingAssist) -> bool {
        let changed = self.tracked.sim.set_timing_assist(step);
        if changed {
            self.keep_command(ReplayCommand::TimingAssist(step));
        }
        changed
    }

    /// Records that someone skipped the timeline playing, `at_ms` into it, and runs the steps it holds
    /// input for, on neutral input: exactly the steps watching it would have run. See the `timeline`
    /// module, which is why this is all a skip is. A move's cinematic is refused, recording nothing.
    pub fn skip_timeline(&mut self, at_ms: u32) -> Result<(), PlayError> {
        let mut neutral = |_: u64, _: &[ActorId]| TickActions::NEUTRAL;
        for _ in 0..self.begin_skip(at_ms)? {
            self.step(&mut neutral)?;
        }
        Ok(())
    }

    fn begin_skip(&mut self, at_ms: u32) -> Result<u32, PlayError> {
        if self.tracked.sim.timeline().is_some_and(|run| run.owner.is_some()) {
            return Err(PlayError::Unskippable { tick: self.recorded_ticks() });
        }
        let held = self.tracked.sim.timeline_steps_held();
        if self.keeps() && !self.past_limit && held > MAX_TICKS - self.recorded_ticks() {
            return Err(ReplayError::TooManyTicks {
                count: u64::from(self.recorded_ticks()) + u64::from(held),
            }
            .into());
        }
        self.keep_command(ReplayCommand::SkipTimeline { at_ms });
        Ok(held)
    }

    /// Enters a zone on the shelf before the next step, with the cast's first travelling, and records that.
    pub fn enter_zone(&mut self, entry: ZoneEntry) -> Result<(), ZoneEntryError> {
        let traveller = *self.cast.first().expect("a scenario's cast names the player first");
        self.tracked.sim.enter_zone(entry, traveller)?;
        self.keep_command(ReplayCommand::EnterZone(entry));
        Ok(())
    }

    /// Puts the zone's player back at a checkpoint before the next step, and records that. See
    /// [`crate::Simulation::return_to_checkpoint`].
    pub fn return_to_checkpoint(&mut self, checkpoint: CheckpointId) -> Result<ActorId, TeleportError> {
        let player = self.tracked.sim.return_to_checkpoint(checkpoint)?;
        self.keep_command(ReplayCommand::ReturnTo(checkpoint));
        Ok(player)
    }

    /// Checks the resolved driven cast before taking any scripted steps or commands.
    pub fn check_script(&self, script: &Script) -> Result<(), PlayError> {
        let members = self.cast.len();
        if !script.fits(members) {
            return Err(PlayError::ScriptCapacity { name: script.name.clone(), members });
        }
        Ok(())
    }

    /// Runs `script` through the commands at `ticks`, in order. A subsequent call
    /// with that script resumes at the first command not yet applied.
    /// Refuses to extend a file ended by a live edit, without consuming any actions or commands.
    pub fn run_script(&mut self, script: &Script, ticks: u32) -> Result<(), PlayError> {
        if ticks < self.recorded_ticks() {
            return Ok(());
        }
        if let Some(tick) = self.edited_at.or(self.filled_at) {
            return if ticks == tick { Ok(()) } else { Err(PlayError::RecordingEnded { tick }) };
        }
        self.check_script(script)?;
        let mut source = script;
        let start = script.commands.partition_point(|&(at, _)| at < self.recorded_ticks());
        let mut commands = script.commands[start..].iter().skip(self.script_boundary).peekable();
        let mut neutral = |_: u64, _: &[ActorId]| TickActions::NEUTRAL;
        loop {
            if let Some(tick) = self.filled_at {
                return Err(PlayError::RecordingEnded { tick });
            }
            while let Some(&(_, command)) = commands.next_if(|&&(at, _)| at == self.recorded_ticks()) {
                match command {
                    ReplayCommand::PlayTimeline(id) => self.play_timeline(id)?,
                    ReplayCommand::SkipTimeline { at_ms } => self.script_neutral = self.begin_skip(at_ms)?,
                    ReplayCommand::EnterZone(entry) => self.enter_zone(entry)?,
                    ReplayCommand::ReturnTo(checkpoint) => {
                        self.return_to_checkpoint(checkpoint)?;
                    }
                    ReplayCommand::Dialogue(effect) => self.apply_dialogue_effect(effect)?,
                    ReplayCommand::AutoTarget(strength) => {
                        self.set_auto_target(strength);
                    }
                    ReplayCommand::TimingAssist(step) => {
                        self.set_timing_assist(step);
                    }
                }
                self.script_boundary += 1;
            }
            if self.recorded_ticks() == ticks {
                return Ok(());
            }
            // A skip neutralizes just the steps the timeline holds. Commands still
            // run in document order before their specified step, including during a skip.
            if self.script_neutral > 0 {
                self.step(&mut neutral)?;
            } else {
                self.step(&mut source)?;
            }
        }
    }

    /// Asks `source` for the next tick's actions, records them and steps. Refuses at the file's limit
    /// on a run's length, with the recording still good up to there, and no step taken, unless it
    /// [goes on past it](Self::go_on_past_limit). Past a live edit, or past the limit, it steps and records
    /// nothing: see the [type's docs](Self).
    pub fn step(&mut self, source: &mut dyn ActionSource) -> Result<(), ReplayError> {
        let actions = source.actions(self.tracked.sim.tick(), &self.cast);
        if !self.keeps() {
            self.tracked.step_unkept(&actions);
            return Ok(());
        }
        match self.recorder.push(&actions) {
            Ok(()) => {
                self.script_boundary = 0;
                self.script_neutral = self.script_neutral.saturating_sub(1);
                self.tracked.step(&actions);
            }
            Err(ReplayError::TooManyTicks { .. }) if self.past_limit => {
                self.filled_at = Some(self.recorder.ticks());
                self.tracked.step_unkept(&actions);
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// The simulation as it stands, for presentation to read.
    #[must_use]
    pub fn simulation(&self) -> &Simulation {
        &self.tracked.sim
    }

    /// The replay as far as it's got: what [`Self::finish`] would give now, with the run going on, for a
    /// file that outlives a process or a save that may fail.
    #[must_use]
    pub fn so_far(&self) -> Replay {
        self.recorder.clone().finish()
    }

    /// The run's checksums as far as its file goes: past a live edit or the limit on a run's length, the
    /// steps it goes on with add none, as they add nothing to the file. What [`Self::so_far`] must reach,
    /// for a file kept with them (a playtest's session, M4 F1).
    #[must_use]
    pub fn trail(&self) -> &Trail {
        &self.tracked.trail
    }

    /// The finished replay, and what the run did.
    #[must_use]
    pub fn finish(self) -> (Replay, Played) {
        (self.recorder.finish(), self.tracked.finish())
    }
}

impl LendsFrame for Player {
    fn read_only_frame<R, T>(&mut self, ask: impl FnOnce(&mut R, &mut HookFrame) -> T) -> Option<T>
    where
        R: Resource + Component<Mutability = bevy_ecs::component::Mutable>,
    {
        self.tracked.sim.read_only_frame(ask)
    }
}

/// A recording lends its frame only read-only, so what it records stays all that happened.
impl LendsFrame for Recording {
    fn read_only_frame<R, T>(&mut self, ask: impl FnOnce(&mut R, &mut HookFrame) -> T) -> Option<T>
    where
        R: Resource + Component<Mutability = bevy_ecs::component::Mutable>,
    {
        self.tracked.sim.read_only_frame(ask)
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;

    use super::super::{MAX_ACTORS, SCENARIOS, SCRIPTS, ScenarioSetup, find_script};
    use super::*;
    use crate::{ActorActions, Buttons};

    fn melee() -> &'static Scenario {
        &SCENARIOS[0]
    }

    fn sweep() -> &'static Script {
        find_script("melee-sweep").expect("listed")
    }

    fn idle() -> &'static Script {
        find_script("idle").expect("listed")
    }

    fn record(ticks: u32, mut source: impl ActionSource) -> (Replay, Played) {
        let mut recording = Recording::new(melee(), melee().config).unwrap();
        for _ in 0..ticks {
            recording.step(&mut source).unwrap();
        }
        recording.finish()
    }

    /// What a recording holds so far is what it would have finished with at that tick, and asking changes
    /// nothing about the rest.
    #[test]
    fn a_recording_so_far_is_a_whole_replay_of_those_ticks() {
        let mut recording = Recording::new(melee(), melee().config).unwrap();
        let mut source = sweep();
        for _ in 0..100 {
            recording.step(&mut source).unwrap();
        }
        let so_far = recording.so_far();
        assert_eq!(so_far.ticks(), 100);
        assert_eq!(recording.scenario(), melee().name);
        let (replay, _) = record(100, sweep());
        assert_eq!(so_far.encode(), replay.encode());

        for _ in 0..100 {
            recording.step(&mut source).unwrap();
        }
        let (whole, _) = recording.finish();
        let (replay, _) = record(200, sweep());
        assert_eq!(whole.encode(), replay.encode());
    }

    /// A game's run plays on past the file's limit, unrecorded, and a timeline it starts there still plays;
    /// one made to be a file refuses the step, as it always has.
    #[test]
    fn a_run_that_goes_on_past_the_limit_plays_on_and_its_file_stops_there() {
        let ward = find_scenario(&SCENARIOS, "ward-court").expect("listed");
        let mut source = idle();

        let mut file = Recording::new(ward, ward.config).unwrap();
        file.step(&mut source).unwrap();
        file.recorder.fill();
        assert!(matches!(file.step(&mut source), Err(ReplayError::TooManyTicks { .. })));
        assert_eq!(file.simulation().tick(), 1, "no step taken");

        let mut run = Recording::new(ward, ward.config).unwrap().go_on_past_limit();
        run.step(&mut source).unwrap();
        run.recorder.fill();
        run.step(&mut source).expect("plays on");
        assert_eq!(run.filled_at(), Some(MAX_TICKS));
        assert_eq!((run.simulation().tick(), run.recorded_ticks()), (2, MAX_TICKS));
        run.play_timeline(super::super::COURT_GATE_ID).expect("plays");
        assert!(run.simulation().timeline().is_some(), "the command applies");
        run.step(&mut source).expect("plays on");
        assert_eq!(run.simulation().tick(), 3);
        assert!(run.so_far().commands().is_empty(), "and the file holds nothing past its end");
        let script = find_script("idle").expect("listed");
        assert!(matches!(run.run_script(script, MAX_TICKS + 5), Err(PlayError::RecordingEnded { .. })));
    }

    #[test]
    fn a_recording_plays_back_to_the_same_trail() {
        let (replay, recorded) = record(300, sweep());
        assert_eq!(replay.ticks(), 300);
        assert_eq!(recorded.trail.ticks(), 300);

        let mut player = Player::new(replay.clone(), &SCENARIOS).unwrap();
        player.run_to_end();
        assert!(!player.step(), "past the end, it does nothing");
        assert_eq!(player.simulation().tick(), 300);
        assert_eq!(player.replay().ticks(), 300);
        let played = player.finish();
        assert_eq!(played.trail, recorded.trail);
        assert_eq!(played.stats.steps, 300);

        // And through the file.
        let decoded = Replay::decode(&replay.encode()).unwrap();
        assert_eq!(decoded, replay);
    }

    #[test]
    fn the_source_sees_each_tick_and_the_cast_in_order() {
        let mut seen = Vec::new();
        let (replay, _) = record(5, |tick: u64, cast: &[ActorId]| {
            seen.push((tick, cast.len()));
            TickActions::NEUTRAL
        });
        assert_eq!(seen, [(0, 3), (1, 3), (2, 3), (3, 3), (4, 3)]);
        assert_eq!(replay.actions().count(), 5);
    }

    #[test]
    fn a_scenario_this_build_lacks_is_named() {
        let scenario = Scenario { name: "gone", ..*melee() };
        let mut recording = Recording::new(&scenario, melee().config).unwrap();
        recording.step(&mut idle()).unwrap();
        let (replay, _) = recording.finish();
        let error = Player::new(replay, &SCENARIOS).err().expect("refused");
        assert!(matches!(&error, PlayError::UnknownScenario { name, .. } if name == "gone"));
        assert!(error.to_string().contains("melee"), "it lists what there is: {error}");
    }

    #[test]
    fn too_big_a_pool_is_refused_before_anything_is_built() {
        let config = SimConfig { max_actors: MAX_ACTORS + 1, ..melee().config };
        assert!(matches!(
            Recording::new(melee(), config),
            Err(PlayError::File(ReplayError::TooManyActors { .. }))
        ));
    }

    #[test]
    fn a_standing_preparation_setup_change_refuses_old_replay() {
        use crate::replay::scenario::{PreparedFight, duel};

        fn prepared_duel(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
            let cast = duel(sim)?;
            sim.prepare_standing_jump(cast[0]);
            Ok(cast)
        }

        let before = *find_scenario(&SCENARIOS, "duel").unwrap();
        let after = Scenario { setup: ScenarioSetup::Code(prepared_duel), ..before };
        let record_jump = |scenario: &Scenario| {
            let mut recording = Recording::new(scenario, scenario.config).unwrap();
            let mut source = |tick, cast: &[ActorId]| {
                let mut actions = TickActions::NEUTRAL;
                if tick == 52 {
                    actions
                        .set(cast[0], ActorActions { buttons: Buttons::JUMP, ..Default::default() })
                        .unwrap();
                }
                actions
            };
            for _ in 0..55 {
                recording.step(&mut source).unwrap();
            }
            let (replay, played) = recording.finish();
            (Replay::decode(&replay.encode()).unwrap(), played)
        };
        let (old, _) = record_jump(&before);
        let (fresh, expected) = record_jump(&after);
        assert!(Player::new(old.clone(), &[before]).is_ok());
        let result = Player::new(old.clone(), &[after]);
        assert!(matches!(
            result,
            Err(PlayError::MovesChanged { recorded, current })
                if recorded == old.tables_hash() && current == fresh.tables_hash()
        ));
        assert!(old.actions().eq(fresh.actions()), "only the setup changes the replay header");
        let mut player = Player::new(fresh, &[after]).unwrap();
        player.run_to_end();
        assert_eq!(player.finish().trail, expected.trail);

        let scenario = find_scenario(&SCENARIOS, "arena-fight").unwrap();
        let mut fight = PreparedFight::new(false)
            .unwrap()
            .start_resettable(scenario.config, &Default::default())
            .unwrap();
        let hash = fight.tables_hash();
        fight.step(&TickActions::NEUTRAL);
        fight.restart().unwrap();
        assert_eq!(fight.tables_hash(), hash);
        assert_eq!(fight.tables_hash(), scenario.start(scenario.config).unwrap().0.tables_hash());
    }

    fn configure_tables(_: &Scenario, sim: &mut Simulation, cast: &[ActorId]) -> Result<(), String> {
        assert_eq!(sim.tick(), 0);
        assert!(!cast.is_empty());
        let profile = crate::ControllerProfile { run_speed: 7.0, ..Default::default() };
        sim.add_controller_profile(&profile).map_err(|error| error.to_string())?;
        Ok(())
    }

    #[test]
    fn legacy_replay_keeps_the_exact_unconfigured_path() {
        // Long enough for characters to run into each other, first at tick 45. Over open floor the two sweeps come
        // to the same bits on Jolt, and it's only in how they stop beside something that they part.
        let (current, recorded) = record(120, sweep());
        assert!(current.exact_timing());
        let mut now = Player::new(current.clone(), &SCENARIOS).unwrap();
        now.run_to_end();
        assert_eq!(now.finish().trail, recorded.trail);

        let (mut sim, _) = melee().start(current.config()).unwrap();
        sim.use_legacy_timing();
        let mut historical = Tracked::new(sim, current.ticks());
        let mut recorder =
            Recorder::new(current.scenario(), current.config(), current.tables_hash()).unwrap();
        for actions in current.actions() {
            historical.step(&actions);
            recorder.push(&actions).unwrap();
        }
        let replay = recorder.finish();
        assert!(!replay.exact_timing());
        let mut player = Player::new_with_setup(replay, &SCENARIOS, |_, _, _| {
            panic!("legacy replay tried to load the optional profiles");
        })
        .unwrap();
        assert!(player.simulation().uses_legacy_timing());
        player.run_to_end();
        assert_eq!(player.finish().trail, historical.trail);
        assert_ne!(historical.trail, recorded.trail, "clearance changes this run");
    }

    #[test]
    fn configured_recording_requires_the_matching_setup_before_playback() {
        let mut recording =
            Recording::tuned_with_setup(melee(), melee().config, &LiveMoves::default(), configure_tables)
                .unwrap();
        for _ in 0..30 {
            recording.step(&mut sweep()).unwrap();
        }
        let (replay, recorded) = recording.finish();
        let replay = Replay::decode(&replay.encode()).unwrap();
        assert!(!replay.recorded_plain());
        assert!(matches!(Player::new(replay.clone(), &SCENARIOS), Err(PlayError::MovesChanged { .. })));
        let unavailable = Player::new_with_setup(replay.clone(), &SCENARIOS, |_, _, _| {
            Err("the required mesh is missing".to_owned())
        });
        assert!(matches!(unavailable, Err(PlayError::Configure { .. })));
        let mut wrong = replay.clone();
        wrong.set_tables_hash(replay.tables_hash() ^ 1);
        assert!(matches!(
            Player::new_with_setup(wrong, &SCENARIOS, configure_tables),
            Err(PlayError::MovesChanged { .. })
        ));
        let mut player = Player::new_with_setup(replay, &SCENARIOS, configure_tables).unwrap();
        player.run_to_end();
        assert_eq!(player.finish().trail, recorded.trail);
    }

    #[test]
    fn selected_tuning_is_checked_before_any_command_even_after_switching_back() {
        use crate::assist::TimingAssistTuning;
        let mut other = TimingAssistTuning::shipped();
        other.wide.counter = 1;
        let setup = |_: &Scenario, sim: &mut Simulation, _: &[ActorId]| {
            sim.insert_resource(other);
            Ok(())
        };
        let mut recording =
            Recording::tuned_with_setup(melee(), melee().config, &LiveMoves::default(), setup).unwrap();
        recording.step(&mut idle()).unwrap();
        let plain = recording.so_far();
        assert!(Player::new(plain.clone(), &SCENARIOS).is_ok(), "unused row");
        recording.set_timing_assist(TimingAssist::Wide);
        recording.step(&mut idle()).unwrap();
        recording.set_timing_assist(TimingAssist::Off);
        recording.step(&mut idle()).unwrap();
        let (replay, played) = recording.finish();
        let part = replay.encode_since(plain.reached()).unwrap();
        let mut resumed = Recorder::resume(plain.clone());
        assert!(resumed.extend(&part[..part.len() - 1]).is_err());
        assert_eq!(resumed.clone().finish(), plain);
        resumed.extend(&part).unwrap();
        assert_eq!(resumed.finish().encode(), replay.encode());
        let replay = Replay::decode(&replay.encode()).unwrap();
        assert!(matches!(
            Player::new(replay.clone(), &SCENARIOS),
            Err(PlayError::TuningChanged { tick: 1, .. })
        ));
        let mut player = Player::new_with_setup(replay, &SCENARIOS, setup).unwrap();
        player.run_to_end();
        assert_eq!(player.finish().trail, played.trail);
    }

    #[test]
    fn a_tick_zero_strength_binds_its_touch_row() {
        let mut live = LiveMoves::default();
        let mut other = TargetingTuning::shipped();
        other.touch_strong.range = 1.0;
        live.set_targeting(other);
        let mut recording = Recording::tuned(melee(), melee().config, &live).unwrap();
        recording.set_auto_target(AutoTarget::Strong);
        recording
            .step(&mut |_: u64, cast: &[ActorId]| {
                let mut actions = TickActions::NEUTRAL;
                actions.set(cast[0], ActorActions { buttons: Buttons::TOUCH, ..Default::default() }).unwrap();
                actions
            })
            .unwrap();
        let (replay, played) = recording.finish();
        let replay = Replay::decode(&replay.encode()).unwrap();
        assert!(matches!(
            Player::new(replay.clone(), &SCENARIOS),
            Err(PlayError::TuningChanged { tick: 0, .. })
        ));
        let mut player = Player::tuned(replay, &SCENARIOS, &live).unwrap();
        player.run_to_end();
        assert_eq!(player.finish().trail, played.trail);
    }

    #[test]
    fn the_document_cast_binds_brains_but_ignores_descriptions() {
        let scenario = find_scenario(&SCENARIOS, "arena-fight").unwrap();
        let replay = Recording::new(scenario, scenario.config).unwrap().so_far();
        let mut doc = scenario.document().unwrap().clone();
        doc.about.push_str(" revised");
        let revised =
            Scenario { setup: ScenarioSetup::Document(Box::leak(Box::new(doc.clone()))), ..*scenario };
        assert!(Player::new(replay.clone(), &[revised]).is_ok());
        doc.cast[1].brain = false;
        let changed = Scenario { setup: ScenarioSetup::Document(Box::leak(Box::new(doc))), ..*scenario };
        assert!(matches!(Player::new(replay, &[changed]), Err(PlayError::CastChanged)));
    }

    /// The arena's spawn points are in no table: a replay from before one moved would fight from another place.
    #[test]
    fn a_moved_start_refuses_the_replay() {
        fn set_back(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
            let cast = crate::replay::scenario::duel(sim)?;
            let start = crate::Place { position: Vec3::NEG_Z, yaw: 0.0 };
            sim.teleport(cast[0], start).expect("a live actor, before the first step");
            Ok(cast)
        }
        fn turned(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
            let cast = crate::replay::scenario::duel(sim)?;
            let start = crate::Place { position: Vec3::ZERO, yaw: 1.0 };
            sim.teleport(cast[0], start).expect("a live actor, before the first step");
            Ok(cast)
        }

        let duel = *find_scenario(&SCENARIOS, "duel").unwrap();
        let recording = Recording::new(&duel, duel.config).unwrap();
        let replay = Replay::decode(&recording.so_far().encode()).unwrap();
        assert!(Player::new(replay.clone(), &[duel]).is_ok());
        for setup in [set_back, turned] {
            let moved = Scenario { setup: ScenarioSetup::Code(setup), ..duel };
            let (sim, _) = moved.start(moved.config).unwrap();
            assert_eq!(sim.tables_hash(), replay.tables_hash(), "no table holds where an actor starts");
            let refused = Player::new(replay.clone(), &[moved]).err().expect("another start is refused");
            assert!(matches!(refused, PlayError::CastChanged));
            assert!(refused.to_string().contains("where it stands"), "{refused}");
        }
    }

    #[test]
    fn cleared_encounters_bind_the_replay_unless_a_saved_start_overrides_them() {
        let scenario = find_scenario(&SCENARIOS, "ward-run").unwrap();
        let mut doc = scenario.document().unwrap().clone();
        doc.cleared = doc.encounters[..2].to_vec();
        let changed =
            Scenario { setup: ScenarioSetup::Document(Box::leak(Box::new(doc.clone()))), ..*scenario };
        let recording = Recording::new(&changed, changed.config).unwrap();
        let replay = Replay::decode(&recording.so_far().encode()).unwrap();
        assert!(matches!(Player::new(replay.clone(), &SCENARIOS), Err(PlayError::CastChanged)));

        doc.cleared.reverse();
        let reordered = Scenario { setup: ScenarioSetup::Document(Box::leak(Box::new(doc))), ..*scenario };
        let player = Player::new(replay, &[reordered]).unwrap();
        assert_eq!(player.trail(), recording.trail());

        let start = RunStart { zone: Some(ZoneStart::default()), flags: Vec::new() };
        let saved =
            Recording::starting_from(&changed, changed.config, &LiveMoves::default(), &start, |_, _, _| {
                Ok(())
            })
            .unwrap();
        let replay = Replay::decode(&saved.so_far().encode()).unwrap();
        let player = Player::new(replay, &SCENARIOS).unwrap();
        assert_eq!(player.simulation().zone_start(), start.zone);
        assert_eq!(player.trail(), saved.trail());
    }

    #[test]
    fn zero_tick_commands_run_after_configured_hash_validation() {
        let scenario = Scenario {
            name: "setup-test",
            setup: ScenarioSetup::Code(crate::replay::scenario::timelines),
            ..*melee()
        };
        let mut recording =
            Recording::tuned_with_setup(&scenario, scenario.config, &LiveMoves::default(), configure_tables)
                .unwrap();
        recording.play_timeline(TimelineId::from_raw(0)).unwrap();
        let (replay, _) = recording.finish();
        assert_eq!(replay.ticks(), 0);
        assert_eq!(replay.commands().len(), 1);
        let player = Player::new_with_setup(replay, &[scenario], |scenario, sim, cast| {
            assert!(sim.timeline().is_none(), "a command ran before the setup");
            configure_tables(scenario, sim, cast)
        })
        .unwrap();
        assert!(player.simulation().timeline().is_some());
        assert_eq!(player.simulation().tick(), 0);
    }

    /// A move that changed on purpose: the replay still decodes, and refuses to run until it's
    /// stamped again. It never steps.
    #[test]
    fn a_mismatched_move_hash_refuses_and_says_re_record() {
        fn moved(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
            let cast = crate::replay::scenario::melee(sim)?;
            sim.add_move_set(crate::replay::scenario::test_moves()?);
            Ok(cast)
        }
        let (mut replay, played) = record(30, sweep());
        let scenarios = [Scenario { setup: ScenarioSetup::Code(moved), ..*melee() }];

        let error = Player::new(replay.clone(), &scenarios).err().expect("refused");
        let PlayError::MovesChanged { recorded, current } = error else { panic!("{error}") };
        assert_eq!(recorded, replay.tables_hash());
        assert_ne!(recorded, current);
        let message = error.to_string();
        assert!(message.contains("re-record") && message.contains("--update"), "{message}");

        // The file decodes and carries the hash; only a run looks at it.
        let decoded = Replay::decode(&replay.encode()).unwrap();
        assert_eq!(decoded.tables_hash(), recorded);

        // Stamped with the new hash, it runs the same actions in the new world.
        replay.set_tables_hash(current);
        let mut player = Player::new(replay, &scenarios).unwrap();
        player.run_to_end();
        assert_eq!(player.finish().trail.ticks(), played.trail.ticks());
    }

    /// A changed controller profile refuses a replay as changed moves do: the same stick would carry
    /// it somewhere else.
    #[test]
    fn a_changed_profile_refuses_and_says_re_record() {
        fn retuned(sim: &mut Simulation) -> Result<Vec<ActorId>, ScenarioError> {
            let cast = crate::replay::scenario::melee(sim)?;
            let run_speed = crate::ControllerProfile { run_speed: 7.0, ..Default::default() };
            sim.add_controller_profile(&run_speed)?;
            Ok(cast)
        }
        let (replay, _) = record(30, sweep());
        let scenarios = [Scenario { setup: ScenarioSetup::Code(retuned), ..*melee() }];
        let error = Player::new(replay, &scenarios).err().expect("refused");
        assert!(matches!(error, PlayError::MovesChanged { .. }), "{error}");
        assert!(error.to_string().contains("--update"), "{error}");
    }

    /// A press that nothing but the checksum sees yet still names its tick.
    #[test]
    fn a_tick_changed_in_the_actions_is_named_by_the_recorded_trail() {
        use super::super::checksums::RecordedTrail;
        let (_, played) = record(200, sweep());
        let recorded = RecordedTrail::from_trail(&played.trail);
        let actor = ActorId::from_raw(2).unwrap();
        for changed in [0_u64, 1, 59, 60, 61, 120, 199] {
            let (other, _) = record(200, move |tick: u64, cast: &[ActorId]| {
                let mut actions = sweep().actions(tick, cast);
                if tick == changed {
                    let was = actions.get(actor);
                    let pressed = ActorActions { buttons: was.buttons | Buttons::JUMP, ..was };
                    actions.set(actor, pressed).unwrap();
                }
                actions
            });
            let mut player = Player::new(other, &SCENARIOS).unwrap();
            player.run_to_end();
            let difference = recorded.first_difference(&player.finish().trail).expect("it differs");
            assert_eq!(u64::from(difference.tick), changed + 1, "actions of tick {changed} went in");
        }
        assert_eq!(recorded.first_difference(&played.trail), None);
    }

    #[test]
    fn a_terminal_command_runs_once_and_a_skip_refuses_before_the_first_overflowing_step() {
        let scenario = find_scenario(&SCENARIOS, "timelines").unwrap();
        let mut script = idle().clone();
        script.commands.push((10, ReplayCommand::PlayTimeline(super::super::CINEMATIC)));
        let mut recording = Recording::new(scenario, scenario.config).unwrap();
        recording.run_script(&script, 10).unwrap();
        assert_eq!(recording.so_far().commands(), script.commands);
        recording.run_script(&script, 11).unwrap();
        assert_eq!(recording.so_far().commands(), script.commands);
        recording.recorder.fill();
        let before = recording.simulation().tick();
        assert!(matches!(recording.skip_timeline(0), Err(PlayError::File(ReplayError::TooManyTicks { .. }))));
        assert_eq!(recording.simulation().tick(), before);
        assert_eq!(recording.so_far().commands(), script.commands);
    }

    #[test]
    fn both_setup_callbacks_see_the_same_saved_flags() {
        let flag = Name::new("saved");
        let start = RunStart { flags: vec![(flag, 7)], ..Default::default() };
        let setup = |scenario: &Scenario, sim: &mut Simulation, cast: &[ActorId]| {
            assert_eq!(sim.flags().get(flag), 7);
            sim.start_with_flags(&[]).unwrap();
            configure_tables(scenario, sim, cast)
        };
        let recording =
            Recording::starting_from(melee(), melee().config, &LiveMoves::default(), &start, setup).unwrap();
        let (replay, played) = recording.finish();
        assert_eq!(replay.starting_flags(), start.flags);
        let player = Player::new_with_setup(replay, &SCENARIOS, setup).unwrap();
        assert_eq!(player.finish().trail, played.trail);
    }

    #[test]
    fn a_split_script_never_repeats_a_command_or_delays_it_during_a_skip() {
        let scenario = find_scenario(&SCENARIOS, "timelines").unwrap();
        let mut script = find_script("cinematic-skipped").unwrap().clone();
        for (tick, step) in [(170, TimingAssist::Wide), (190, TimingAssist::Off), (270, TimingAssist::Wider)]
        {
            script.commands.push((tick, ReplayCommand::TimingAssist(step)));
        }
        let run = |split| {
            let mut recording = Recording::new(scenario, scenario.config).unwrap();
            recording.run_script(&script, split).unwrap();
            recording.run_script(&script, 300).unwrap();
            let (replay, played) = recording.finish();
            assert_eq!(replay.commands(), script.commands);
            (replay.encode(), played.trail)
        };
        let once = run(0);
        for split in [119, 120, 130, 170, 190, 270] {
            assert_eq!(once, run(split));
        }
    }

    #[test]
    fn every_script_records_and_plays_back_on_every_scenario() {
        // A worker takes a whole scenario at a time. Each has a different cast
        // and cost. Leave parallelism to the harness under an explicit thread count.
        let next = std::sync::atomic::AtomicUsize::new(0);
        if std::env::args_os().any(|arg| arg.as_encoded_bytes().starts_with(b"--test-threads")) {
            return check_scenarios(&next);
        }
        let limit = std::thread::available_parallelism().map_or(1, usize::from).min(4);
        let workers = std::env::var("RUST_TEST_THREADS")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(limit)
            .min(limit);
        std::thread::scope(|scope| {
            for _ in 1..workers {
                scope.spawn(|| check_scenarios(&next));
            }
            check_scenarios(&next);
        });
    }

    fn check_scenarios(next: &std::sync::atomic::AtomicUsize) {
        use std::sync::atomic::Ordering;

        use crate::replay::scenario::WITH_ZONES;
        while let Some(scenario) = WITH_ZONES.get(next.fetch_add(1, Ordering::Relaxed)) {
            for script in SCRIPTS.iter() {
                let mut recording = Recording::new(scenario, scenario.config).unwrap();
                // A script for everyone on a party's fight against twelve would press for more than a tick holds.
                if !script.fits(recording.cast().len()) {
                    assert!(matches!(recording.run_script(script, 2), Err(PlayError::ScriptCapacity { .. })));
                    assert_eq!(recording.recorded_ticks(), 0);
                    assert!(recording.so_far().commands().is_empty());
                    continue;
                }
                let mut source = script;
                for _ in 0..200 {
                    recording.step(&mut source).unwrap();
                }
                let (replay, recorded) = recording.finish();
                let replay = Replay::decode(&replay.encode()).unwrap();
                assert!(replay.exact_timing());
                let mut player = Player::new(replay, &WITH_ZONES).unwrap();
                assert!(!player.simulation().uses_legacy_timing());
                player.run_to_end();
                assert_eq!(player.finish().trail, recorded.trail, "{} {}", scenario.name, script.name);
            }
        }
    }
}
