//! [`Editor::run`]: what each [`Command`] does, and the recording a session can keep of them.
//!
//! The interface runs a command for every action, and runs nothing else that changes a document, so a script of
//! the commands a session ran does what the session did. A command a command runs on its own behalf isn't kept
//! (running the outer one again runs it again), but a value typed that lands in the text is: it lands as the
//! `SetValue` or `SetProperty` it amounts to, before whatever made it land. A command that's refused is kept out
//! too, since it changed nothing, unless it went to another document, which is kept as an `Open` of that one.
//!
//! What a command leaves to write (the recording, the journal) is written once its frame is over, not once a
//! command: a drag runs a command or two on each frame it moves, and a long session's file, or a large
//! document's entry, is written whole each time. A command run outside a frame (a script's, a test's) is a frame
//! of its own.

use std::path::{Path, PathBuf};

use sapphire_document::disk::Temporary;
use sapphire_document::{PropertyPath, Step};

use super::properties::Asked;
use super::{Conflict, Editor, Notice, Quit, ViewFit};
use crate::audio::AudioPick;
use crate::commands::{Command, CommandRegistry, Facing, Script};
use crate::preview::View;

/// Where a session's commands are written, and those written so far.
#[derive(Debug)]
pub(super) struct Recording {
    path: PathBuf,
    script: Script,
    /// Commands were kept since the file was last written whole.
    unwritten: bool,
    /// The last write failed and has been warned of: a frame's end leaves it to the poll, once a second.
    failing: bool,
    /// How many times the file has been tried.
    writes: u64,
}

impl Recording {
    /// Writes the file whole, through a temporary and a rename, if it's behind. It isn't flushed to the disk: the
    /// rename keeps it whole however the process ends, which is what a recording is kept against. A write that
    /// fails leaves it behind, warns once until one lands, and is tried again.
    pub(super) fn write(&mut self) {
        if !self.unwritten {
            return;
        }
        self.writes += 1;
        let text = self.script.relative_to(&self.path).to_text();
        let path = &self.path;
        match Temporary::beside_unflushed(path, &text).and_then(|temporary| temporary.replace(path)) {
            Ok(()) => {
                self.unwritten = false;
                if std::mem::take(&mut self.failing) {
                    tracing::info!(path = %path.display(), "the session's commands are written again");
                }
            }
            Err(error) => {
                if !std::mem::replace(&mut self.failing, true) {
                    tracing::warn!(
                        %error,
                        path = %path.display(),
                        "the session's commands weren't written, and are tried again once a second"
                    );
                }
            }
        }
    }

    /// Whether the last write failed.
    pub(super) fn failing(&self) -> bool {
        self.failing
    }
}

impl Drop for Recording {
    /// What the last frame kept, as an editor that goes writes it.
    fn drop(&mut self) {
        self.write();
    }
}

/// A script that stopped: the command that was refused, and why.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("command {index} of the script, `{command}`: {why}")]
pub struct ScriptError {
    /// Counted from 1, as a person reads the file.
    pub index: usize,
    pub command: String,
    pub why: String,
}

impl Editor {
    /// Asks for `command` as a pane's button does: it runs in the next frame drawn ([`Self::ui`]), after that frame's
    /// panes, and before what the frame's commands left is written at its end.
    pub fn ask(&mut self, command: Command) {
        self.asked.push(command);
    }

    /// Runs one command, as a button, a key or a script does. A refused command leaves things as they were, and
    /// says why here and in the top bar's notice.
    pub fn run(&mut self, command: Command) -> Result<(), String> {
        let pick = matches!(command, Command::PickInZone { .. } | Command::SelectInBox { .. })
            .then(sapphire_time::Stopwatch::start);
        debug_assert!(CommandRegistry.get(command.name()).is_some(), "{} is registered", command.name());
        // Pin even a path-only command to one copy before it runs, so a recording can't later
        // take or drop another session's edits in its place.
        let command = match &command {
            Command::Recover(path) | Command::DropRecovered(path) => {
                let offer = self
                    .journal
                    .as_ref()
                    .map_or(Ok(None), |journal| journal.unique_offer(path))
                    .map_err(|error| error.to_string())
                    .and_then(|offer| {
                        offer.ok_or_else(|| format!("the journal offers nothing of {}", path.display()))
                    });
                let key = match offer {
                    Ok(offer) => offer.key.clone(),
                    Err(why) => {
                        self.refuse(why.clone());
                        return Err(why);
                    }
                };
                if matches!(command, Command::Recover(_)) {
                    Command::RecoverOffer(key)
                } else {
                    Command::DropRecoveredOffer(key)
                }
            }
            _ => command,
        };
        let troubles = self.troubles;
        let was_current = self.current;
        // A drag frame is timed from its command, all of its work in it, to the pass that draws it, if it changed
        // anything (M6 T12): a move under the snap's step isn't a frame.
        let dragged =
            matches!(command, Command::DragTo { .. } | Command::BrushTo { .. }).then(|| self.editing());
        // What a drag's frame edits: the document its handle is in, the zone's or a layer's (M6 T8b).
        let edits = self.zone.drag_document().or(self.current);
        let revision = edits.and_then(|id| self.documents.any(id)).map(|document| document.revision());
        // A brush's frame edits tiles, not its zone: it's judged on whether it dabbed (M6 T13b).
        let dabs = self.brush_stats().dabs;
        // The pass after a command isn't at rest (M6 T12); a script's passes are what's measured at rest.
        if !matches!(command, Command::Idle { .. }) {
            self.ran_command();
        }
        if self.depth == 0 {
            self.drawn_id = None;
            self.drawn_ids.clear();
            // A merge from disk can put another entry where a selected one was: only an edit here re-keys. A
            // script's passes edit nothing of their own, and what a pass asks for stands as it runs (M6 T12).
            // Nor does a drag's frame, which only moves numbers (M6 T12).
            // Picking replaces or extends a selection without renaming any entries. Building an index
            // of the old selection here would cost a whole list scan on every pick.
            if pick.is_none()
                && !matches!(
                    command,
                    Command::MineOnTop
                        | Command::TakeFile
                        | Command::Idle { .. }
                        | Command::DragTo { .. }
                        | Command::BrushTo { .. }
                )
            {
                self.stand_selection();
            }
        }
        // Undo takes back a typed value that can't go in by itself, and that's all it does then.
        let command = match command {
            Command::Undo if self.depth == 0 && !self.take_typed() => Command::DropTyped,
            command => command,
        };
        self.depth += 1;
        self.perform(&command);
        self.depth -= 1;
        self.count_dabs(dabs);
        // A drag frame that moved nothing is judged on `perform`'s own edit (M6 T12); letting go of a zone family's
        // redo below moves no revision.
        let unmoved = if matches!(command, Command::BrushTo { .. }) {
            self.brush_stats().dabs == dabs
        } else {
            edits.and_then(|id| self.documents.any(id)).map(|document| document.revision()) == revision
        };
        if dragged == Some(true) && unmoved {
            self.unedited();
        }
        if self.depth == 0 {
            // A step a zone's document took lets go of its family's other redo now (M6 T8b).
            self.settle_history();
        }
        if self.depth == 0 && lists_anew(&command) {
            self.refresh_problems();
        }
        if self.depth == 0 {
            self.audio_follow_current();
        }
        if self.depth == 0 {
            self.standings.clear();
        }
        let refused = (self.troubles != troubles)
            .then(|| self.notice.as_ref().map_or_else(|| "refused".to_owned(), |notice| notice.text.clone()));
        let drawn_asset = if self.depth == 0 { self.drawn_asset.take() } else { None };
        if self.depth == 0 && refused.is_none() {
            // An entry added with an ID drawn at random is kept with that ID, so a replay makes the same one; and a
            // document made with one, its sidecar (M6 T21).
            let command = match (command, self.drawn_id.take(), drawn_asset) {
                (Command::New { kind, path }, _, Some(id)) => Command::NewAs { kind, path, id },
                (Command::AddEntry(path), Some(id), _) => Command::AddEntryAs { path, id },
                (Command::PlaceAt { prefab, from, toward }, Some(id), _) => {
                    Command::PlaceAtAs { prefab, from, toward, id }
                }
                (Command::Duplicate | Command::DuplicateAs(_), ..) if !self.drawn_ids.is_empty() => {
                    Command::DuplicateAs(std::mem::take(&mut self.drawn_ids))
                }
                (command, ..) => command,
            };
            self.record(command);
        } else if self.depth == 0
            && self.current != was_current
            && let Some(path) = self.current.and_then(|id| self.documents.path(id)).map(Path::to_owned)
        {
            // Refused, yet it went to a document (a problem's row whose field is gone): what's kept from here on is
            // of that one.
            self.record(Command::Open(path));
        }
        // Refused or not: a refused command can have landed a typed value first, or left a gesture's middle.
        if self.depth == 0 && !self.in_frame {
            self.end_frame();
        }
        if let Some(watch) = pick {
            self.timings.pick.take(&watch);
        }
        refused.map_or(Ok(()), Err)
    }

    /// Writes what the frame's commands left to write: the recording, and the journal's entry of each document
    /// whose text they changed, so a gesture's entry is written once a frame of it at most. A window's frame calls
    /// it once its commands have run and what was typed has landed; a command run outside a frame, when it's done.
    /// What's failing is left to the poll inside a window's frame, and tried again by a command run outside one.
    pub(super) fn end_frame(&mut self) {
        self.push_live_terrain();
        if let Some(recording) = &mut self.recording
            && !(self.in_frame && recording.failing())
        {
            recording.write();
        }
        if !(self.in_frame && self.journal_failing) {
            self.journal_step();
        }
    }

    /// Runs a script's commands in order, stopping at the first refused. While a game plays, each waits for it
    /// (`settle_game`), up to [`GAME_STARTUP`](crate::app::GAME_STARTUP) for a Play and
    /// [`GAME_ANSWER`](crate::app::GAME_ANSWER) otherwise: a script has no frames for its answers to come in
    /// between.
    pub fn run_script(&mut self, script: &Script) -> Result<(), ScriptError> {
        for (index, command) in script.commands.iter().enumerate() {
            let error = |why| ScriptError { index: index + 1, command: command.to_text(), why };
            self.run(command.clone()).map_err(error)?;
            self.settle_game().map_err(error)?;
        }
        Ok(())
    }

    /// Runs a command for the interface, whose notice says what a refusal does.
    pub(super) fn act(&mut self, command: Command) {
        let _ = self.run(command);
    }

    /// Keeps every command run from now on in a script at `path`, starting with the documents open now, the
    /// current one last. The file is written at the end of each frame that kept a command, and when the editor
    /// goes, so a session that ends any way keeps its own: a kill loses at most the frame it came in.
    pub fn record_to(&mut self, path: PathBuf) {
        // Tiles open through their owner. A recovered orphan has no Open command, so fall back to
        // the last text document the author opened.
        let current = self.current.and_then(|id| {
            if self.documents.binary(id).is_some() {
                self.tile_owner(id).or_else(|| self.by_hand.last().copied())
            } else {
                Some(id)
            }
        });
        // Reopen the followed zone just before its weather library.
        let zone = self.followed_weather_zone().filter(|id| Some(*id) != current);
        let mut opened: Vec<PathBuf> = self
            .documents
            .ids()
            .filter(|id| Some(*id) != current && Some(*id) != zone)
            .chain(zone)
            .chain(current)
            .filter(|id| self.documents.any(*id).is_some())
            .filter_map(|id| self.documents.path(id).map(Path::to_owned))
            // A graph's layout opens with its graph, and alone is no kind to open.
            .filter(|path| !sapphire_document::graph_layout::is_layout(path))
            .collect();
        // The timeline's document goes on the timeline before the current one is gone to.
        if let Some(moves) = self.moves.and_then(|id| self.documents.path(id))
            && let Some(at) = opened.iter().position(|path| path == moves)
        {
            let moves = opened.remove(at);
            opened.insert(0, moves);
        }
        let commands = opened.into_iter().map(Command::Open).collect();
        // From where it's started, so the documents are named from the script's folder however it was named.
        let path = std::path::absolute(&path).unwrap_or(path);
        let mut recording =
            Recording { path, script: Script::new(commands), unwritten: true, failing: false, writes: 0 };
        recording.write();
        self.recording = Some(recording);
    }

    /// The commands kept so far, if a session is being recorded.
    #[must_use]
    pub fn recorded(&self) -> Option<&Script> {
        self.recording.as_ref().map(|recording| &recording.script)
    }

    /// How many times the recording's file has been written, if a session is being recorded: once a frame that
    /// kept a command at most, however many it kept.
    #[must_use]
    pub fn recording_writes(&self) -> Option<u64> {
        self.recording.as_ref().map(|recording| recording.writes)
    }

    /// Keeps a command that ran at the top, or a typed value that landed, for the frame's end to write.
    pub(super) fn record(&mut self, command: Command) {
        let Some(recording) = &mut self.recording else { return };
        recording.script.commands.push(command);
        recording.unwritten = true;
    }

    /// Puts a notice up. One in trouble refuses the command running.
    pub(super) fn say(&mut self, notice: Notice) {
        if notice.trouble {
            self.troubles += 1;
        }
        self.notice = Some(notice);
    }

    /// Refuses the command running, with why.
    pub(super) fn refuse(&mut self, text: impl Into<String>) {
        self.say(Notice { text: text.into(), trouble: true });
    }

    fn perform(&mut self, command: &Command) {
        match command {
            Command::Open(path) => self.open(path),
            Command::New { kind, path } => self.new_document(*kind, path, None),
            Command::NewAs { kind, path, id } => self.new_document(*kind, path, Some(*id)),
            Command::Save => match self.save() {
                Ok(()) => {
                    if let Some(name) = self.current().map(|file| file.file_name()) {
                        self.say(Notice { text: format!("saved {name}"), trouble: false });
                    }
                }
                Err(text) => self.refuse(text),
            },
            Command::Push => match self.current() {
                Some(file) => {
                    let (name, text) = (file.file_name(), file.text().to_owned());
                    self.push_document(name, text);
                }
                None => self.refuse("nothing to push: no document is open"),
            },
            Command::SaveAndPush => self.save_and_push(),
            Command::SaveAll => {
                if let Err(text) = self.save_all() {
                    self.refuse(text);
                }
            }
            Command::Undo => self.undo(),
            Command::Redo => self.redo(),
            Command::Close => self.request_close(),
            Command::SaveAndClose | Command::CloseWithoutSaving | Command::CancelClose => {
                self.answer_close(command);
            }
            Command::Quit => self.request_quit(),
            Command::SaveAndQuit | Command::QuitWithoutSaving | Command::CancelQuit => {
                self.answer_quit(command)
            }
            Command::TakeTile(id) => self.settle_tile(*id, true),
            Command::KeepTile(id) => self.settle_tile(*id, false),
            Command::TakeFile | Command::MineOnTop | Command::KeepMine => self.settle_conflict(command),
            Command::Recover(_) | Command::DropRecovered(_) => unreachable!("resolved in run"),
            Command::RecoverOffer(key) => self.recover(key),
            Command::DropRecoveredOffer(key) => self.drop_recovered(key),
            Command::DropTyped => self.typed = None,
            Command::ShowTyped => self.show_typed(),
            Command::Begin(label) => match self.current {
                Some(id) => {
                    self.begin_gesture_on(id, label);
                }
                None => self.refuse("no document to begin a gesture on"),
            },
            Command::End => self.end_gestures(),
            Command::Cancel => self.cancel_gestures(),
            Command::SetProperty { path, value } => {
                let Some((id, path)) = self.property_of(path) else { return };
                let label = format!("edit {}", last_step(&path));
                self.set_property(id, &label, &path, value);
            }
            Command::SetOption { path, on } => self.ask_property(path, |path| Asked::Toggle(path, *on)),
            Command::PickVariant { path, variant } => {
                self.ask_property(path, |path| Asked::Pick(path, variant.clone()));
            }
            Command::AddEntry(path) => self.ask_property(path, Asked::Add),
            Command::AddEntryAs { path, id } => {
                self.entry_id = Some(id.clone());
                self.ask_property(path, Asked::Add);
                self.entry_id = None;
            }
            Command::RemoveEntry(path) => self.ask_property(path, Asked::Remove),
            Command::SelectMove(name) => {
                if !self.select_move(name) {
                    self.refuse(format!("no move `{name}` on the timeline"));
                }
            }
            Command::Select(entry) => self.selected_entry = *entry,
            Command::Tick(tick) => self.set_tick(*tick),
            Command::SetWindow { entry, from, to } => {
                let (entry, from, to) = (*entry, *from, *to);
                self.edit("edit a window", |text| crate::edits::set_window(text, entry, from, to));
            }
            Command::SetInstant { entry, at } => {
                let (entry, at) = (*entry, *at);
                self.edit("move an instant", |text| crate::edits::set_instant(text, entry, at));
            }
            Command::SetPhases { mv, startup, active, recovery } => {
                let mv = *mv;
                let phases = crate::edits::Phases { startup: *startup, active: *active, recovery: *recovery };
                self.edit("edit the phases", |text| crate::edits::set_phases(text, mv, phases));
            }
            Command::SetValue { entry, path, value } => {
                let entry = *entry;
                self.edit(&format!("edit {path}"), |text| {
                    crate::edits::set_entry_value(text, entry, path, value)
                });
            }
            Command::Add(track) => self.add_to_track(*track),
            Command::Delete => self.delete_selected(),
            Command::StartAtPlayhead => self.set_selected_end_at_playhead(true),
            Command::EndAtPlayhead => self.set_selected_end_at_playhead(false),
            Command::Nudge(by) => self.nudge_selected(*by),
            Command::Play => self.play(self.now),
            Command::Stop => self.stop(),
            Command::Speed(speed) => self.set_speed(*speed),
            Command::Loop(on) => self.looping = *on,
            Command::AllTracks(on) => self.show_all_tracks = *on,
            Command::DummyDistance(distance) => self.set_dummy_distance(*distance),
            Command::WarpToDummy(on) => self.set_warp_to_dummy(*on),
            Command::View(facing) => {
                let distance = self.setup.dummy_distance;
                self.view = match facing {
                    Facing::Side => View::side(distance),
                    Facing::Front => View::front(distance),
                    Facing::Top => View::top(distance),
                };
                self.view_fit = ViewFit::Pending;
            }
            Command::Bones(on) => self.overlays.bones = *on,
            Command::Hurtboxes(on) => self.overlays.hurtboxes = *on,
            Command::SelectPlacement(id) => self.select_placement(id.as_deref()),
            Command::MigrateZone => self.migrate_zone(),
            Command::SelectObjects(picked) => self.select_objects(picked),
            Command::PickInZone { from, toward, reach, adding } => {
                self.pick_in_zone(*from, *toward, *reach, *adding);
            }
            Command::SelectInBox { view, from, to, adding } => {
                self.select_in_box(view, *from, *to, *adding);
            }
            Command::GizmoMode(mode) => self.set_gizmo_mode(*mode),
            Command::GizmoAxes(axes) => self.set_gizmo_axes(*axes),
            Command::Snap { grid, yaw } => self.set_steps(*grid, *yaw),
            Command::Grab { handle, from, toward } => self.grab(*handle, *from, *toward),
            Command::DragTo { from, toward } => self.drag_to(*from, *toward),
            Command::SnapToGround => self.snap_to_ground(),
            Command::Duplicate => self.duplicate(&[]),
            Command::DuplicateAs(ids) => self.duplicate(ids),
            Command::DeleteObjects => self.delete_objects(),
            Command::ShowNavigation(on) => self.show_navigation(*on),
            Command::ShowColliders(on) => self.show_colliders(*on),
            Command::ShowRefusals(on) => self.show_refusals(*on),
            Command::ShowLayer { layer, shown } => self.show_layer(layer, *shown),
            Command::MoveToLayer(layer) => self.move_to_layer(layer.as_deref()),
            Command::PlaceAt { prefab, from, toward } => self.place_at(*prefab, *from, *toward, None),
            Command::PlaceAtAs { prefab, from, toward, id } => {
                self.place_at(*prefab, *from, *toward, Some(id))
            }
            Command::WhereUsed(id) => self.show_where_used(*id),
            Command::SelectField(picked) => self.select_field(picked),
            Command::SelectAudio(pick) => self.select_audio(pick),
            Command::AuditionPlay
            | Command::AuditionStop
            | Command::AuditionFire
            | Command::AuditionParameter { .. }
            | Command::AuditionMusic { .. }
            | Command::AuditionSnapshot { .. }
            | Command::AuditionStorm { .. } => self.audition(command),
            Command::GraphScope(_)
            | Command::GraphConnect { .. }
            | Command::GraphDisconnect { .. }
            | Command::GraphRewire { .. }
            | Command::GraphReorder { .. }
            | Command::GraphMove(_)
            | Command::GraphDropStale => self.graph_command(command),
            Command::PickEffect(name) => self.pick_effect(name),
            Command::EffectTime(ticks) => self.effect_time(*ticks),
            Command::PlayEffect(on) => self.play_effect(*on),
            Command::EffectLoop(ticks) => self.effect_loop(*ticks),
            Command::EffectsShot(shot) => self.effects.view.shot = *shot,
            Command::EffectsTier(tier) => self.effects.view.tier = *tier,
            Command::EffectsPlace(place) => self.effects.view.place = *place,
            Command::MoveCurveKey { curve, key, at, value } => self.move_curve_key(curve, *key, *at, value),
            Command::AddCurveKey { curve, at } => self.add_curve_key(curve, *at),
            Command::RemoveCurveKey { curve, key } => self.remove_curve_key(curve, *key),
            Command::FireInFight(script) => self.fire_in_fight(script),
            Command::SetShared { path, value } => match path.parse::<PropertyPath>() {
                Ok(path) => {
                    if self.take_typed() {
                        let result = self.set_shared(&path, value);
                        self.after_property_edit(self.current, result.map_err(|error| error.0));
                    }
                }
                Err(error) => self.refuse(format!("`{path}` isn't a path: {error}")),
            },
            Command::Scrub(frame) => self.scrub_to(*frame),
            Command::PlayTimeline => self.play_timeline(),
            Command::PauseTimeline => self.pause_timeline(),
            Command::MoveKey { key, to } => self.move_key(key, *to),
            Command::AddKey { lane, name, at } => self.add_key(lane, name.as_deref(), *at),
            Command::RemoveKey(key) => self.remove_key(key),
            Command::TimelineFight(scenario) => self.timeline_fight(scenario),
            Command::PilotCamera(on) => self.pilot_camera(*on),
            Command::KeyFromView { view, at } => self.key_from_view(view, *at),
            Command::SafeFrames(on) => self.sequencer.safe_frames = *on,
            Command::Aspect(aspect) => self.preview_at(*aspect),
            Command::Language(language) => {
                if !self.preview_in(language) {
                    self.refuse(format!("no language `{language}`: en or ja"));
                }
            }
            Command::StandIn { path, value } => {
                if let Err(why) = self.try_stand_in(path, value.clone()) {
                    self.refuse(why);
                }
            }
            Command::LookShot(shot) => self.look.view.shot = *shot,
            Command::LookTier(tier) => self.look.view.tier = *tier,
            Command::LookHour(hours) => match crate::look::hour(*hours) {
                Ok(hours) => self.look.view.hour = hours,
                Err(why) => self.refuse(why),
            },
            Command::Compare(side) => self.look.view.side = *side,
            Command::WeatherScrub(hours) => match crate::look::hour(*hours) {
                Ok(hours) => self.weather.view.hour = hours,
                Err(why) => self.refuse(why),
            },
            Command::WeatherShot(shot) => self.weather.view.shot = *shot,
            Command::WeatherTier(tier) => self.weather.view.tier = *tier,
            Command::WeatherAdaptation(on) => self.weather.view.adaptation = *on,
            Command::WeatherStand(name) => self.weather_stand(name.as_deref(), None),
            Command::WeatherStandAt { kind, name } => self.weather_stand(Some(name), Some(*kind)),
            Command::WeatherDay(seconds) => match crate::weather::day_seconds(*seconds) {
                Ok(seconds) => self.weather.view.day_seconds = seconds,
                Err(why) => self.refuse(why),
            },
            Command::WeatherState(name) => self.weather_state(name),
            Command::AddWeatherRegion { name, state, at } => self.add_weather_region(name, state, *at),
            Command::WaterView(name) => self.water_view(name),
            Command::ShowRivers(on) => self.show_rivers(*on),
            Command::PlaceWaterProbe { body, at } => self.place_water_probe(body, *at),
            Command::FoliageCell(cell) => self.foliage_cell(*cell),
            Command::FoliageView { level, proxies } => self.foliage_view_to(*level, *proxies),
            Command::FoliageStroke { kind, from, to, radius, density } => {
                let stroke = sapphire_zone::foliage::edit::Stroke {
                    from: *from,
                    to: *to,
                    radius: *radius,
                    density: *density,
                };
                self.foliage_stroke(kind, &stroke);
            }
            Command::AddFoliageRule { name, kind } => self.add_foliage_rule(name, kind),
            Command::FoliageWall { name, kind, from, to, toward, spacing } => {
                let brush = sapphire_zone::foliage::wall::WallBrush {
                    from: *from,
                    to: *to,
                    toward: *toward,
                    spacing: *spacing,
                };
                self.foliage_wall(name, kind, &brush);
            }
            Command::TerrainEdit { edit, centre, radius, strength, falloff } => {
                let brush = sapphire_zone::terrain::edit::Brush {
                    centre: *centre,
                    radius: *radius,
                    strength: *strength,
                    falloff: *falloff,
                };
                self.terrain_edit(*edit, &brush);
            }
            Command::TerrainTiles { height, layer } => self.terrain_tiles(*height, *layer),
            Command::Brush(settings) => self.take_brush(settings.as_ref()),
            Command::BrushDown { from, toward, pressure } => self.brush_down(*from, *toward, *pressure),
            Command::BrushTo { from, toward, pressure } => self.brush_to(*from, *toward, *pressure),
            Command::BrushUp => self.brush_up(),
            Command::BrushCancel => self.brush_cancel(),
            Command::PlayInViewport(script) => self.play_in_viewport(script.clone()),
            Command::StopViewport => self.viewport.stop_playing(),
            Command::PlayInGame(target) => self.play_in_game(target),
            Command::StopGame => self.stop_game(),
            Command::OpenPane(pane) => self.shell.open(*pane),
            Command::ClosePane(pane) => self.shell.close(*pane),
            Command::Split { pane, of, direction } => match self.shell.find(*of) {
                Some(target) => self.shell.split(target, *pane, *direction),
                None => self.refuse(format!("no {} pane to split", of.title())),
            },
            Command::Link(_) if self.game_target().is_some() => {
                self.refuse("the link is the game's while it plays: StopGame first");
            }
            Command::Link(address) => match address.parse() {
                Ok(address) => self.set_link_address(address),
                Err(_) => self.refuse(format!("`{address}` isn't an address and port")),
            },
            Command::Cvar { name, value } => self.link.set_cvar(name, value.clone()),
            Command::WatchGraph(graph) => self.link.watch_graph(graph.as_deref()),
            Command::OverrideGraph { graph, parameter, value } => {
                self.link.override_graph(graph, Some((parameter, *value)));
            }
            Command::ClearOverrides(graph) => self.link.override_graph(graph, None),
            Command::WatchDeviceAudio(watched) => self.link.watch_audio(*watched),
            Command::Idle { passes, width, height } => self.idle(*passes, *width, *height),
        }
    }

    /// The current document and a path in it, or a refusal.
    fn property_of(&mut self, path: &str) -> Option<(sapphire_assets::AssetId, PropertyPath)> {
        let Some(id) = self.current else {
            self.refuse("no document to edit");
            return None;
        };
        match path.parse::<PropertyPath>() {
            Ok(path) => Some((id, path)),
            Err(error) => {
                self.refuse(format!("`{path}` isn't a path: {error}"));
                None
            }
        }
    }

    fn ask_property(&mut self, path: &str, asked: impl FnOnce(PropertyPath) -> Asked) {
        if let Some((id, path)) = self.property_of(path) {
            self.do_asked(id, asked(path));
        }
    }

    fn answer_close(&mut self, command: &Command) {
        let Some(id) = self.closing else {
            self.refuse("nothing's being closed");
            return;
        };
        match command {
            // Saved as Save saves it (a zone's open layers and what they moved too, M6 T8b), then closed; a save
            // that fails closes nothing.
            Command::SaveAndClose => match self.save_document(id) {
                Ok(()) => self.close(id),
                Err(why) => {
                    self.closing = None;
                    self.refuse(why);
                }
            },
            Command::CloseWithoutSaving => self.discard_and_close(id),
            _ => self.closing = None,
        }
    }

    fn answer_quit(&mut self, command: &Command) {
        if self.quit != Quit::Asking {
            self.refuse("nothing's asking to quit");
            return;
        }
        match command {
            Command::SaveAndQuit => match self.save_all() {
                Ok(()) => self.quit_now(),
                Err(text) => {
                    self.quit = Quit::No;
                    self.refuse(text);
                }
            },
            Command::QuitWithoutSaving => self.quit_now(),
            _ => self.quit = Quit::No,
        }
    }

    fn settle_tile(&mut self, id: sapphire_assets::AssetId, take: bool) {
        if !self.take_typed() {
            return self.refuse("fix or drop the typed value before resolving a tile conflict");
        }
        let (Some(tile), Some(incoming)) = (self.documents.binary(id), self.documents.conflict(id)) else {
            return self.refuse(format!("no open tile in conflict with ID {id}"));
        };
        let check = if take { tile.kind().layout.check(incoming) } else { tile.check() };
        if let Err(why) = check {
            return self.refuse(format!("{} {id}: {why}", tile.kind().name));
        }
        self.documents.end_gesture();
        let settled = if take { self.documents.take_disk(id) } else { self.documents.keep_mine(id) };
        if !settled {
            return self.refuse(format!("could not settle the conflict for tile {id}"));
        }
        // Undo and Save must still reach a recovered tile with no owner open.
        self.go_to(self.tile_owner(id).unwrap_or(id));
        if take {
            self.after_history();
        }
        let text = if take { "took the tile from disk" } else { "kept local tile bytes for the next save" };
        self.say(Notice { text: text.to_owned(), trouble: false });
    }

    fn settle_conflict(&mut self, command: &Command) {
        let not_text = match self.current().and_then(|file| file.conflict()) {
            Some(conflict) => conflict == Conflict::NotText,
            None => {
                self.refuse("the file hasn't changed under edits");
                return;
            }
        };
        let Some(id) = self.current else { return };
        match command {
            Command::KeepMine => {
                self.documents.keep_mine(id);
            }
            _ if not_text => {
                self.refuse("the file isn't text, so there's nothing to take: keep yours");
            }
            Command::TakeFile => {
                self.end_gestures();
                if !self.documents.take_disk(id) {
                    return self.refuse(
                        "cannot take one side of a layer move. Undo the move first or close without saving.",
                    );
                }
                self.typed = None;
                self.after_take();
            }
            _ => {
                // What's being typed is one of the edits this keeps.
                if !self.take_typed() {
                    return self.refuse("fix or drop the typed value before putting your edits on top");
                }
                // Ending the gesture may put an older step past the history limit.
                self.end_gestures();
                if let Some(preview) = self.documents.preview_protected_rebase(id) {
                    if preview.beneath {
                        return self.refuse("history can't replay all edits, so the conflict remains");
                    }
                    if let Some(first) = preview.refused.first() {
                        return self.refuse(format!("couldn't replay edit `{}`: {}", first.label, first.why));
                    }
                }
                if let Some(rebased) = self.documents.rebase(id) {
                    let notice = super::top_bar::rebase_notice(&rebased);
                    self.notice = Some(notice);
                }
                self.after_take();
            }
        }
    }

    fn show_typed(&mut self) {
        let entry = match self.typed.as_ref().map(|typed| &typed.at) {
            Some(super::TypedAt::Entry { entry, .. }) => *entry,
            _ => {
                self.refuse("nothing typed belongs on the timeline");
                return;
            }
        };
        self.choose_move(entry.mv);
        self.selected_entry = Some(entry);
        self.shell.open(crate::shell::Pane::Inspector);
    }

    /// Ends every gesture under way: a drag let go, or a number's typing done. A gesture that edited several
    /// documents is one step of each, which undo takes back whole.
    pub(super) fn end_gestures(&mut self) {
        self.drag_label = None;
        self.typing_number = None;
        self.zone.let_go();
        self.documents.end_gesture();
    }

    /// Whether a drag holds a gesture Escape takes back: the gizmo's handle, a timeline's entry, a day's key on the
    /// look or weather pane or the look pane's key light dial, an effects curve's key, or the sequencer's key or a
    /// camera key's target.
    pub(super) fn holds_a_drag(&self) -> bool {
        self.zone.drag_document().is_some()
            || self.drag.is_some()
            || self.look_holds_a_key()
            || self.weather_holds_a_key()
            || self.effects_holds_a_key()
            || self.sequencer.holds()
    }

    /// Takes back every gesture under way, to where each began, and lets go of what each pane's drag holds, so the
    /// rest of the press neither writes nor begins it again (Z3b's restart is for a gesture an undo or a save ended).
    pub(super) fn cancel_gestures(&mut self) {
        self.drag_label = None;
        self.typing_number = None;
        self.drag = None;
        self.zone.take_back();
        self.let_go_of_keys();
        self.effects_let_go();
        self.materials.cancel();
        self.sequencer.let_go();
        if self.documents.cancel_gesture() {
            self.after_history();
        }
    }
}

/// What a path's last step is called, for its step of undo.
pub(super) fn last_step(path: &PropertyPath) -> String {
    match path.steps().iter().rev().find(|step| !matches!(step, Step::Some)) {
        Some(Step::Field(name) | Step::Key(name)) => name.clone(),
        Some(Step::Index(at)) => at.to_string(),
        Some(Step::Some) | None => path.to_string(),
    }
}

/// Whether the problems pane lists again after `command` (M6 T6): it opened, closed, saved or took back a document.
/// A cook's end lists again by itself.
fn lists_anew(command: &Command) -> bool {
    matches!(
        command,
        Command::Open(_)
            | Command::New { .. }
            | Command::NewAs { .. }
            | Command::Save
            | Command::SaveAndPush
            | Command::SaveAll
            | Command::Close
            | Command::SaveAndClose
            | Command::CloseWithoutSaving
            | Command::SaveAndQuit
            | Command::TakeFile
            | Command::MineOnTop
            | Command::KeepMine
            | Command::TakeTile(_)
            | Command::KeepTile(_)
            | Command::Recover(_)
            | Command::RecoverOffer(_)
            | Command::SelectField(_)
            | Command::SelectAudio(AudioPick::Cue(_))
    )
}
