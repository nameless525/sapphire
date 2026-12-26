//! The sequencer pane (M3 E5, M6 T16a): the current timeline document's lanes on one ruler, a playhead to scrub,
//! Play, and its keys dragged in time, added at the playhead and removed.
//!
//! The playhead is on whole frames of [`RATE`], as a game's frames come, and the viewport shows the frame a
//! capture at that time does ([`crate::viewport`]): the timeline cooked from the document as the cooker cooks
//! it, played from its start on a fresh stage, a frame at a time, by the game's own `play_timeline`. Scrubbing
//! forward plays on from where it was; back, or after an edit, it starts over.
//!
//! A press on a key selects it and its lane, and a drag moves it to whole frames: one gesture, a `Begin`, a
//! [`Command::MoveKey`] each frame it moves and an `End`, so one undo. A press on a lane's name picks the lane;
//! Add key adds to the lane picked at the playhead, and Remove key takes the selected key away. A selected key that
//! says how it's arrived at has its ease picked beside them, a [`Command::SetProperty`] of its `ease` (M6 A23's face
//! curves, and the camera's, post's, places' and looks' keys). What's worked out, and refused, is
//! [`crate::sequence`]'s. Everything else about a key's values is the Properties pane's.

use std::path::Path;
use std::sync::Arc;

use egui::{Color32, RichText, Sense, Ui};
use sapphire_assets::AssetId;
use sapphire_document::{Document, DocumentSet, Refused};
use sapphire_math::Vec3;
use sapphire_timeline::{CameraKey, Ease, FocusOn, Timeline, TimelineDocument};

use super::{Editor, Notice};
use crate::commands::Command;
use crate::gizmo::{Gizmo, ViewCamera, along_line};
use crate::sequence::{self, KeyRef, Lane, Planned, Target, View, When, Write};
use crate::viewport::TimelineShown;

/// The playhead's frames a second: a game's.
pub const RATE: f32 = 60.0;

/// How tall a track's row is, in points.
const ROW: f32 = 18.0;

/// How wide the tracks' names are, in points.
const NAMES: f32 = 120.0;

/// How near a key a press takes hold of it, in points.
const GRAB: f32 = 4.0;

/// The pane's state: the playhead, the timeline it's on, cooked, and what's picked and held.
#[derive(Debug, Default)]
pub(super) struct SequencerPanel {
    /// The playhead, in frames, on the timeline it's for.
    playhead: Option<(AssetId, u32)>,
    /// Playing from the time of the pass that last moved it, in seconds.
    playing: Option<f64>,
    /// The timeline as its document last cooked, and the text it cooked from.
    cooked: Option<Cooked>,
    /// The lane Add key adds to.
    lane: Option<Lane>,
    /// The key selected, which Remove key takes away.
    selected: Option<KeyRef>,
    /// The timeline the lane and the key are on, and the key's time when it was selected: another timeline, or
    /// the key gone from that time (an undo, an edit in Properties), and they're let go.
    picked_on: Option<(AssetId, Option<When>)>,
    /// What a key added to a lane of named things is named.
    name: String,
    /// What a press on the tracks has hold of until it's let go.
    held: Option<Held>,
    /// The scenarios that stand in a zone and list the timeline, and the one it plays in (M6 T16b).
    fights: Option<Fights>,
    /// The view over the timeline is the pilot's (M6 T16b).
    pilot: bool,
    /// Safe frames are drawn over the viewport (M6 T16b).
    pub(super) safe_frames: bool,
    /// What a press on the viewport has hold of while piloting, until it's let go (M6 T16b).
    target: Option<Grip>,
}

/// The scenarios a timeline can play in, which stand in a zone and list it, in the build's order, and which it plays
/// in: the first, until another is picked.
#[derive(Debug)]
struct Fights {
    id: AssetId,
    listing: Vec<&'static str>,
    picked: usize,
}

/// A target of a camera key the gizmo has hold of: on timeline `on`, camera key `index`'s, by a handle that moves
/// it along `along` from `origin`, the press `grab` metres along that from where the target was.
#[derive(Debug)]
struct TargetHeld {
    on: AssetId,
    index: usize,
    target: Target,
    origin: Vec3,
    along: Vec3,
    grab: f32,
    begun: bool,
}

#[derive(Debug)]
struct Cooked {
    id: AssetId,
    text: String,
    timeline: Result<Arc<Timeline>, String>,
}

/// What a press on the tracks took hold of.
#[derive(Debug)]
enum Held {
    /// The playhead.
    Playhead,
    /// A key of the timeline `on`, by how many frames past its start the press was, and whether its gesture has
    /// begun. A second click cycles coincident cues on release, so a drag still moves the picked cue.
    Key { on: AssetId, key: KeyRef, grab: i64, begun: bool, cycle: Option<usize> },
    /// A lane's name, or nothing.
    Nothing,
}

/// Where `key` is in `document`, if it's there.
fn when_of(document: &TimelineDocument, key: &KeyRef) -> Option<When> {
    key.lane.keys(document).into_iter().find(|(index, _)| *index == key.index).map(|(_, when)| when)
}

/// A row the pane draws: a lane of keys, or a list it shows and doesn't edit.
struct Row {
    name: String,
    lane: Option<Lane>,
    keys: Vec<(usize, When)>,
}

/// At a shared marker hold the picked cue for dragging. On a click take the next one there.
fn cue_pick(
    keys: &[(usize, When)],
    first: usize,
    at: When,
    selected: Option<&KeyRef>,
) -> (usize, Option<usize>) {
    let Some(KeyRef { lane: Lane::Cues, index }) = selected else { return (first, None) };
    let mut matches = keys.iter().filter_map(|(index, when)| (*when == at).then_some(*index));
    if matches.any(|matched| matched == *index) {
        (*index, Some(matches.next().unwrap_or(first)))
    } else {
        (first, None)
    }
}

#[test]
fn a_shared_cue_marker_cycles_on_click_and_drags_the_picked_cue() {
    let keys = [(0, When::At(1.0)), (1, When::At(1.0)), (2, When::At(3.0))];
    let pick = |index| KeyRef { lane: Lane::Cues, index };
    assert_eq!(cue_pick(&keys, 0, keys[0].1, None), (0, None));
    assert_eq!(cue_pick(&keys, 0, keys[0].1, Some(&pick(0))), (0, Some(1)));
    assert_eq!(cue_pick(&keys, 0, keys[0].1, Some(&pick(1))), (1, Some(0)));
    assert_eq!(cue_pick(&keys, 2, keys[2].1, Some(&pick(1))), (2, None));
}

/// The rows of `document`: its lanes, then its time scale and events, which are the simulation's.
fn rows(document: &TimelineDocument) -> Vec<Row> {
    let mut rows: Vec<Row> = Lane::of(document)
        .into_iter()
        .map(|lane| Row { name: lane.label(), keys: lane.keys(document), lane: Some(lane) })
        .collect();
    let at =
        |times: Vec<f32>| -> Vec<(usize, When)> { times.into_iter().map(When::At).enumerate().collect() };
    if !document.time_scale.is_empty() {
        let keys = at(document.time_scale.iter().map(|key| key.at).collect());
        rows.push(Row { name: "Time scale".to_owned(), lane: None, keys });
    }
    if !document.events.is_empty() {
        let keys = at(document.events.iter().map(|key| key.at).collect());
        rows.push(Row { name: "Events".to_owned(), lane: None, keys });
    }
    rows
}

/// How many frames of [`RATE`] `length` seconds is, the last one included.
fn frames_of(length: f32) -> u32 {
    (length * RATE).round().max(0.0) as u32
}

impl SequencerPanel {
    /// Whether a press holds a key on the tracks or a camera key's target on the viewport.
    pub(super) fn holds(&self) -> bool {
        matches!(self.held, Some(Held::Key { .. })) || matches!(self.target, Some(Grip::Target(_)))
    }

    /// Lets go of a key or a target held, its drag taken back: the rest of the press holds nothing, as when its
    /// timeline goes.
    pub(super) fn let_go(&mut self) {
        if matches!(self.held, Some(Held::Key { .. })) {
            self.held = Some(Held::Nothing);
        }
        if matches!(self.target, Some(Grip::Target(_))) {
            self.target = Some(Grip::LetGo);
        }
    }

    /// The playhead on `timeline`, in frames.
    fn frame_on(&self, timeline: AssetId) -> u32 {
        self.playhead.filter(|(id, _)| *id == timeline).map_or(0, |(_, frame)| frame)
    }

    /// The timeline in `document`, cooked again if its text has changed since.
    fn cooked(
        &mut self,
        id: AssetId,
        document: &Document<TimelineDocument>,
    ) -> Result<Arc<Timeline>, String> {
        let fresh =
            self.cooked.as_ref().is_some_and(|cooked| cooked.id == id && cooked.text == document.text());
        if !fresh {
            let timeline = match document.value() {
                Some(value) => value.cook().map(Arc::new).map_err(|error| error.to_string()),
                None => Err("the document doesn't read".to_owned()),
            };
            self.cooked = Some(Cooked { id, text: document.text().to_owned(), timeline });
        }
        let timeline = &self.cooked.as_ref().expect("cooked above").timeline;
        if timeline.is_err() {
            self.playing = None;
        }
        timeline.clone()
    }
}

impl SequencerPanel {
    /// The scenarios timeline `id`, at `path`, can play in, found again only for another timeline.
    fn fights(&mut self, id: AssetId, path: Option<&Path>) -> &Fights {
        if self.fights.as_ref().is_none_or(|fights| fights.id != id) {
            let listing = path.map(game_combat::combat::zone_scenarios_listing).unwrap_or_default();
            self.fights = Some(Fights { id, listing, picked: 0 });
        }
        self.fights.as_ref().expect("found above")
    }

    /// The camera key selected, by its place, if the key selected is one of the camera's or its focus's.
    fn camera_key(&self, document: &TimelineDocument) -> Option<(usize, CameraKey)> {
        let key = self.selected.as_ref().filter(|key| matches!(key.lane, Lane::Camera | Lane::Focus))?;
        let keys = &document.camera.as_ref()?.keys;
        keys.get(key.index).map(|found| (key.index, found.clone()))
    }
}

/// What the viewport plays of `current`, if it's a timeline that cooks, at the playhead `panel` has: in the fight of
/// the zone's scenario it plays in, if one lists it, and with the view the pilot's while piloting.
pub(super) fn timeline_shown(
    documents: &DocumentSet,
    panel: &mut SequencerPanel,
    current: Option<AssetId>,
) -> Option<TimelineShown> {
    let id = current?;
    let document = documents.get::<TimelineDocument>(id)?;
    let timeline = panel.cooked(id, document).ok()?;
    let frame = panel.frame_on(id);
    let fights = panel.fights(id, documents.path(id));
    let fight = fights.listing.get(fights.picked).copied();
    let value = document.value()?;
    let (pilot, key) = if panel.pilot {
        (sequence::pilot_start(value, frame), panel.camera_key(value))
    } else {
        (None, None)
    };
    Some(TimelineShown { id, timeline, frame, fight, pilot, key })
}

/// The viewport's pointer on the selected camera key's targets while piloting (M6 T16b): a press on a look-at's or a
/// focus point's arrow, or on a focus distance's ball along the key's view, takes hold of it, and a drag moves it
/// along that, one gesture of a `Begin`, the `SetProperty`s of each frame it moves and an `End`, writing only that
/// field. A focus on a role's head isn't dragged: it follows the role. Says whether it has hold of one.
#[allow(clippy::too_many_arguments)]
pub(super) fn target_pointer(
    panel: &mut SequencerPanel,
    documents: &DocumentSet,
    current: Option<AssetId>,
    response: &egui::Response,
    camera: Option<&ViewCamera>,
    rect: egui::Rect,
    asked: &mut Vec<Command>,
) -> bool {
    let value = current.and_then(|id| Some((id, documents.get::<TimelineDocument>(id)?.value()?)));
    let pointer = response.interact_pointer_pos().filter(|_| response.is_pointer_button_down_on());
    let (Some((id, value)), Some(camera), Some(at), true) = (value, camera, pointer, panel.pilot) else {
        // Let go, or the pane's gone from under it: the drag's gesture ends.
        if let Some(Grip::Target(held)) = panel.target.take()
            && held.begun
        {
            asked.push(Command::End);
        }
        return false;
    };
    // The pane went to another timeline under the drag: its gesture ends, as a key's drag lets go
    // (`Editor::let_go_unless_on`), and what's left of the press neither writes nor turns this one's view.
    if let Some(Grip::Target(held)) = &panel.target
        && held.on != id
    {
        if let Some(Grip::Target(held)) = panel.target.replace(Grip::LetGo)
            && held.begun
        {
            asked.push(Command::End);
        }
        return true;
    }
    let ray = camera.ray(at, rect);
    if panel.target.is_none() {
        // Where it was pressed: egui says a drag has started only once the pointer has gone some way.
        let from = response.ctx.input(|input| input.pointer.press_origin()).unwrap_or(at);
        let grip =
            panel.camera_key(value).and_then(|(index, key)| take_target(id, index, &key, camera, rect, from));
        panel.target = Some(grip.map_or(Grip::Nothing, Grip::Target));
    }
    let held = match &mut panel.target {
        Some(Grip::Target(held)) => held,
        Some(Grip::LetGo) => return true,
        _ => return false,
    };
    let key = value.camera.as_ref().and_then(|camera| camera.keys.get(held.index));
    let (Some(key), Some(along)) = (key, along_line(held.origin, held.along, ray)) else { return true };
    let moved = along - held.grab;
    let to = match held.target {
        // Held to what the timeline takes by `writes`: never at the eye or behind it.
        Target::FocusDistance => [moved, 0.0, 0.0],
        Target::LookAt | Target::FocusPoint => (held.origin + held.along * moved).to_array(),
    };
    let writes = held.target.writes(key, held.index, to);
    if writes.is_empty() {
        return true;
    }
    // An undo or a save mid-drag ends the gesture: the rest of the drag is a step of its own.
    let in_gesture = documents.any(held.on).is_some_and(|document| document.in_gesture());
    if !held.begun || !in_gesture {
        asked.push(Command::Begin("move a camera key's target".to_owned()));
        held.begun = true;
    }
    asked.extend(writes.into_iter().map(|(path, value)| Command::SetProperty { path, value }));
    true
}

/// What a press on the viewport took hold of, while piloting.
#[derive(Debug)]
enum Grip {
    /// None of the targets: the view turns.
    Nothing,
    Target(TargetHeld),
    /// A target let go as its timeline went: the rest of the press holds nothing and turns nothing.
    LetGo,
}

/// The target of camera key `index`, `key`, whose handle the press at `at` is on, if one is.
fn take_target(
    on: AssetId,
    index: usize,
    key: &CameraKey,
    camera: &ViewCamera,
    rect: egui::Rect,
    at: egui::Pos2,
) -> Option<TargetHeld> {
    let ray = camera.ray(at, rect);
    let eye = Vec3::from(key.eye);
    let forward = (Vec3::from(key.look_at) - eye).normalize_or(Vec3::NEG_Z);
    Target::of(key).into_iter().find_map(|target| {
        let point = match (target, key.focus.as_ref().map(|focus| &focus.on)) {
            (Target::LookAt, _) => Vec3::from(key.look_at),
            (Target::FocusPoint, Some(FocusOn::Point(point))) => Vec3::from(*point),
            (Target::FocusDistance, Some(FocusOn::Distance(distance))) => {
                let ball = eye + forward * *distance;
                let near = camera.to_screen(ball, rect).is_some_and(|on| on.distance(at) <= Gizmo::REACH);
                let grab = along_line(eye, forward, ray)? - *distance;
                return near.then_some(TargetHeld {
                    on,
                    index,
                    target,
                    origin: eye,
                    along: forward,
                    grab,
                    begun: false,
                });
            }
            _ => return None,
        };
        let crate::handles::Handle::Move(axis) = Gizmo::at(point, camera).pick(camera, rect, at)? else {
            return None;
        };
        let along = axis.direction();
        let grab = along_line(point, along, ray)?;
        Some(TargetHeld { on, index, target, origin: point, along, grab, begun: false })
    })
}

/// Lands one of a planned edit's writes.
fn land(document: &mut Document<TimelineDocument>, label: &str, write: &Write) -> Result<(), Refused> {
    let path = |path: &str| path.parse().expect("the sequence module writes paths that parse");
    match write {
        Write::Literal { path: at, literal } => document.set_literal(label, &path(at), literal),
        Write::Insert { list, at, value } => document.insert(label, &path(list), *at, value.as_ref()),
        Write::Set { path: at, value } => document.set(label, &path(at), value.as_ref()),
        Write::Remove { path: at } => document.remove(label, &path(at)),
    }
    .map(|_| ())
}

impl Editor {
    /// The current document, if it's a timeline.
    fn current_timeline(&self) -> Option<AssetId> {
        let id = self.current?;
        self.documents.get::<TimelineDocument>(id).map(|_| id)
    }

    /// Puts the playhead of the current timeline at `frame`, of [`RATE`], and stops playing.
    pub fn scrub_to(&mut self, frame: u32) {
        let Some(id) = self.current_timeline() else { return };
        let last =
            self.documents.get::<TimelineDocument>(id).and_then(Document::value).map(|value| value.length);
        self.sequencer.playhead = Some((id, frame.min(last.map_or(0, frames_of))));
        self.sequencer.playing = None;
    }

    /// Plays the current timeline from its playhead, or from its start if that's at the end. One that doesn't cook
    /// plays nothing, and says why.
    pub fn play_timeline(&mut self) {
        let Some(id) = self.current_timeline() else {
            self.say(Notice { text: "no timeline to play".to_owned(), trouble: true });
            return;
        };
        let Some(document) = self.documents.get::<TimelineDocument>(id) else { return };
        let length = document.value().map(|value| value.length);
        if let Err(why) = self.sequencer.cooked(id, document) {
            self.say(Notice { text: format!("the timeline doesn't cook: {why}"), trouble: true });
            return;
        }
        let last = length.map_or(0, frames_of);
        if self.sequencer.frame_on(id) >= last {
            self.sequencer.playhead = Some((id, 0));
        }
        self.sequencer.playing = Some(self.now);
    }

    /// Stops the current timeline where it is.
    pub fn pause_timeline(&mut self) {
        self.sequencer.playing = None;
    }

    /// The playhead of the current timeline, in frames of [`RATE`].
    #[must_use]
    pub fn playhead(&self) -> Option<u32> {
        self.current_timeline().map(|id| self.sequencer.frame_on(id))
    }

    /// The key the sequencer has selected.
    #[must_use]
    pub fn selected_key(&self) -> Option<&KeyRef> {
        self.sequencer.selected.as_ref()
    }

    /// The current timeline's value, once what's being typed has gone in, or a refusal saying why there's none to
    /// edit.
    fn timeline_to_edit(&mut self) -> Option<(AssetId, TimelineDocument)> {
        if !self.take_typed() {
            self.refuse("what's being typed can't go in, so no key moves until it's fixed or dropped");
            return None;
        }
        let found = self.current_timeline().and_then(|id| {
            let value = self.documents.get::<TimelineDocument>(id)?.value()?.clone();
            Some((id, value))
        });
        if found.is_none() {
            self.refuse("no timeline that reads to edit the keys of");
        }
        found
    }

    /// What [`Command::MoveKey`] does.
    pub(super) fn move_key(&mut self, key: &KeyRef, frame: u32) {
        let Some((id, value)) = self.timeline_to_edit() else { return };
        let planned = sequence::moved(&value, key, frame);
        let at = planned.as_ref().ok().and_then(|planned| when_of(&planned.after, key));
        if self.write_keys(id, "move a key", planned) {
            self.sequencer.selected = Some(key.clone());
            self.sequencer.picked_on = Some((id, at));
        }
    }

    /// What [`Command::AddKey`] does: the new key, at `frame`, is selected.
    pub(super) fn add_key(&mut self, lane: &Lane, name: Option<&str>, frame: u32) {
        let Some((id, value)) = self.timeline_to_edit() else { return };
        let planned = sequence::added(&value, lane, frame, name);
        // Where it went: an entry's place, or the camera key at the playhead that took focus.
        let index = planned.as_ref().ok().and_then(|planned| match planned.writes.first() {
            Some(Write::Insert { at, .. }) => Some(*at),
            _ => {
                let at = sequence::seconds_of(frame);
                lane.keys(&planned.after).iter().find(|(_, when)| when.start() == at).map(|(index, _)| *index)
            }
        });
        let selected = index.map(|index| KeyRef { lane: lane.clone(), index });
        let at = selected
            .as_ref()
            .zip(planned.as_ref().ok())
            .and_then(|(key, planned)| when_of(&planned.after, key));
        if self.write_keys(id, "add a key", planned) {
            self.sequencer.lane = Some(lane.clone());
            self.sequencer.selected = selected;
            self.sequencer.picked_on = Some((id, at));
        }
    }

    /// What [`Command::RemoveKey`] does.
    pub(super) fn remove_key(&mut self, key: &KeyRef) {
        let Some((id, value)) = self.timeline_to_edit() else { return };
        let planned = sequence::removed(&value, key);
        if self.write_keys(id, "remove a key", planned) {
            self.sequencer.selected = None;
        }
    }

    /// What [`Command::TimelineFight`] does.
    pub(super) fn timeline_fight(&mut self, scenario: &str) {
        let Some(id) = self.current_timeline() else {
            self.refuse("no timeline to play in a fight");
            return;
        };
        let path = self.documents.path(id).map(Path::to_owned);
        let fights = self.sequencer.fights(id, path.as_deref());
        match fights.listing.iter().position(|listed| *listed == scenario) {
            Some(at) => self.sequencer.fights.as_mut().expect("found above").picked = at,
            None if fights.listing.is_empty() => {
                self.refuse(format!(
                    "no zone's scenario lists the timeline, so it plays on the square, not {scenario}"
                ));
            }
            None => {
                let listing = fights.listing.join(", ");
                self.refuse(format!("scenario `{scenario}` doesn't list the timeline: {listing} do"));
            }
        }
    }

    /// The scenario the current timeline plays in, and those it could: none for one that plays on the square.
    #[must_use]
    pub fn timeline_fights(&mut self) -> Option<(&'static str, Vec<&'static str>)> {
        let id = self.current_timeline()?;
        let path = self.documents.path(id).map(Path::to_owned);
        let fights = self.sequencer.fights(id, path.as_deref());
        Some((fights.listing.get(fights.picked).copied()?, fights.listing.clone()))
    }

    /// What [`Command::PilotCamera`] does.
    pub(super) fn pilot_camera(&mut self, on: bool) {
        if on && self.current_timeline().is_none() {
            self.refuse("no timeline to fly the view over");
            return;
        }
        self.sequencer.pilot = on;
        // Piloting stopped or started in the middle of a target's drag ends the drag's gesture, as letting go does.
        if let Some(Grip::Target(held)) = self.sequencer.target.take()
            && held.begun
        {
            self.act(Command::End);
        }
    }

    /// Whether the view over the timeline is the pilot's.
    #[must_use]
    pub const fn piloting(&self) -> bool {
        self.sequencer.pilot
    }

    /// Whether safe frames are drawn over the viewport.
    #[must_use]
    pub const fn safe_frames(&self) -> bool {
        self.sequencer.safe_frames
    }

    /// What [`Command::KeyFromView`] does: the key it wrote is selected.
    pub(super) fn key_from_view(&mut self, view: &View, frame: u32) {
        let Some((id, value)) = self.timeline_to_edit() else { return };
        let planned = sequence::from_view(&value, frame, view);
        let index = planned.as_ref().ok().and_then(|planned| sequence::camera_key_on(&planned.after, frame));
        let at = index
            .and_then(|index| planned.as_ref().ok()?.after.camera.as_ref()?.keys.get(index))
            .map(|key| When::At(key.at));
        if self.write_keys(id, "camera key from view", planned) {
            self.sequencer.lane = Some(Lane::Camera);
            self.sequencer.selected = index.map(|index| KeyRef { lane: Lane::Camera, index });
            self.sequencer.picked_on = Some((id, at));
        }
    }

    /// Writes a planned key edit into `id`'s text as one edit, a step of its own or of the gesture under way, or says
    /// why it's refused. Whether it landed.
    fn write_keys(&mut self, id: AssetId, label: &str, planned: Result<Planned, String>) -> bool {
        let planned = match planned {
            Ok(planned) => planned,
            Err(why) => {
                self.refuse(why);
                return false;
            }
        };
        let document = self
            .documents
            .edit(id)
            .and_then(|document| document.as_any_mut().downcast_mut::<Document<TimelineDocument>>());
        let Some(document) = document else { return false };
        let result = document.together(label, |document| {
            planned.writes.iter().try_for_each(|write| land(document, label, write))
        });
        debug_assert!(
            result.is_err() || document.value() == Some(&planned.after),
            "the text reads as the edit was worked out"
        );
        let landed = result.is_ok();
        self.after_property_edit(Some(id), result.map_err(|error| error.to_string()));
        landed
    }

    /// Lets go of a key held on any timeline but `on`, a timeline that reads, closing its drag's gesture: the
    /// pane went to another document, or the one it was on stopped reading, with the button still down.
    fn let_go_unless_on(&mut self, on: Option<AssetId>) {
        if let Some(Held::Key { on: held_on, begun, .. }) = &self.sequencer.held
            && Some(*held_on) != on
        {
            let begun = *begun;
            self.sequencer.held = None;
            if begun {
                self.act(Command::End);
            }
        }
    }

    pub(super) fn sequencer_panel(&mut self, ui: &mut Ui) {
        let current = self.current_timeline();
        let reads = current.filter(|id| {
            self.documents.get::<TimelineDocument>(*id).is_some_and(|document| document.value().is_some())
        });
        self.let_go_unless_on(reads);
        let Some(id) = current else {
            ui.label("Open a timeline to scrub it.");
            return;
        };
        let Some(document) = self.documents.get::<TimelineDocument>(id) else { return };
        let Some(value) = document.value() else {
            self.sequencer.playing = None;
            ui.label("The timeline doesn't read, so the viewport plays nothing until it does.");
            return;
        };
        // The lane and the key picked are let go on another timeline, and the key once it isn't where it was.
        if let Some((on, at)) = &self.sequencer.picked_on {
            let key_moved = self.sequencer.selected.as_ref().is_some_and(|key| when_of(value, key) != *at);
            if *on != id {
                self.sequencer.lane = None;
                self.sequencer.selected = None;
            } else if key_moved {
                self.sequencer.selected = None;
            }
        }
        let (rows, length) = (rows(value), value.length);
        let cooked = self.sequencer.cooked(id, document);
        let last = frames_of(length);
        let mut frame = self.sequencer.frame_on(id).min(last);

        // Playing moves the playhead on the pass's clock, a frame of the game's at a time.
        if let Some(since) = self.sequencer.playing {
            let moved = ((self.now - since) * f64::from(RATE)).floor().max(0.0) as u32;
            if moved > 0 {
                frame = frame.saturating_add(moved).min(last);
                self.sequencer.playing = (frame < last).then_some(since + f64::from(moved) / f64::from(RATE));
            }
            ui.ctx().request_repaint();
        }
        // What a person asks, run once the pane has drawn, after the playhead playing moved.
        let mut asked = Vec::new();
        ui.horizontal(|ui| {
            if self.sequencer.playing.is_some() {
                if ui.button("Pause").clicked() {
                    asked.push(Command::PauseTimeline);
                }
            } else if ui.add_enabled(cooked.is_ok(), egui::Button::new("Play")).clicked() {
                asked.push(Command::PlayTimeline);
            }
            let mut scrubbed = frame;
            let slider = egui::Slider::new(&mut scrubbed, 0..=last).show_value(false).text("Playhead");
            if ui.add(slider).changed() {
                asked.push(Command::Scrub(scrubbed));
            }
            ui.label(format!("{:.2} s, frame {frame} of {last}", frame as f32 / RATE));
        });
        if let Err(why) = &cooked {
            ui.label(RichText::new(format!("It doesn't cook, so the viewport plays nothing: {why}")).weak());
        }
        self.key_buttons(ui, frame, &mut asked);
        self.view_buttons(ui, id, frame, &mut asked);

        // The lanes on one ruler: a press on a key holds it, on a name picks its lane, and anywhere else scrubs.
        let width = ui.available_width();
        let height = ROW * rows.len().max(1) as f32;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click_and_drag());
        let ruler = egui::Rect::from_min_max(rect.min + egui::vec2(NAMES, 0.0), rect.max);
        let x_of = |seconds: f32| ruler.min.x + ruler.width() * (seconds / length.max(1e-3)).clamp(0.0, 1.0);
        let frame_at = |x: f32| {
            let share = ((x - ruler.min.x) / ruler.width().max(1.0)).clamp(0.0, 1.0);
            (share * last as f32).round() as i64
        };
        let pressed = response.is_pointer_button_down_on();
        let pointer = response.interact_pointer_pos().filter(|_| pressed);
        match pointer {
            Some(at) if self.sequencer.held.is_none() => {
                let row = rows.get(((at.y - rect.min.y) / ROW).floor().max(0.0) as usize);
                let lane = row.and_then(|row| row.lane.clone());
                let near = |(_, when): &(usize, When)| match *when {
                    When::At(time) => (x_of(time) - at.x).abs() <= GRAB,
                    When::Span(from, to) => (x_of(from) - GRAB..=x_of(to) + GRAB).contains(&at.x),
                };
                let key = row
                    .and_then(|row| {
                        let mut hits = row.keys.iter().filter(|key| near(key));
                        if row.lane == Some(Lane::Cues) {
                            let distance = |when: When| (x_of(when.start()) - at.x).abs();
                            let &(index, when) =
                                hits.min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))?;
                            let (index, cycle) =
                                cue_pick(&row.keys, index, when, self.sequencer.selected.as_ref());
                            Some((index, when, cycle))
                        } else {
                            hits.next().map(|&(index, when)| (index, when, None))
                        }
                    })
                    .zip(lane.clone());
                self.sequencer.held = Some(if at.x < ruler.min.x {
                    self.sequencer.lane = lane.or(self.sequencer.lane.take());
                    let at =
                        self.sequencer.picked_on.take().filter(|(on, _)| *on == id).and_then(|(_, at)| at);
                    self.sequencer.picked_on = Some((id, at));
                    Held::Nothing
                } else if let Some(((index, when, cycle), lane)) = key {
                    let key = KeyRef { lane: lane.clone(), index };
                    self.sequencer.lane = Some(lane);
                    self.sequencer.selected = Some(key.clone());
                    self.sequencer.picked_on = Some((id, Some(when)));
                    let grab = frame_at(at.x) - i64::from(sequence::frame_of(when.start()));
                    Held::Key { on: id, key, grab, begun: false, cycle }
                } else {
                    Held::Playhead
                });
            }
            Some(_) => {}
            // Let go: a drag's gesture ends.
            None => {
                if let Some(Held::Key { key, begun, cycle, .. }) = self.sequencer.held.take() {
                    if begun {
                        asked.push(Command::End);
                    } else if let Some(index) = cycle
                        && self.sequencer.selected.as_ref() == Some(&key)
                    {
                        self.sequencer.selected = Some(KeyRef { index, ..key });
                    }
                }
            }
        }
        let in_gesture = self.documents.any(id).is_some_and(|document| document.in_gesture());
        if let (Some(at), Some(held)) = (pointer, &mut self.sequencer.held) {
            match held {
                Held::Playhead => {
                    let scrubbed = frame_at(at.x) as u32;
                    if scrubbed != frame || self.sequencer.playing.is_some() {
                        asked.push(Command::Scrub(scrubbed));
                    }
                }
                Held::Key { key, grab, begun, .. } => {
                    let to = u32::try_from((frame_at(at.x) - *grab).max(0)).unwrap_or(0).min(last);
                    let now = rows
                        .iter()
                        .find(|row| row.lane.as_ref() == Some(&key.lane))
                        .and_then(|row| row.keys.iter().find(|(index, _)| *index == key.index))
                        .map(|(_, when)| sequence::frame_of(when.start()));
                    if now.is_some_and(|now| now != to) {
                        // An undo or a save mid-drag ends the gesture: the rest of the drag is a step of its own.
                        if !*begun || !in_gesture {
                            asked.push(Command::Begin("move a key".to_owned()));
                            *begun = true;
                        }
                        asked.push(Command::MoveKey { key: key.clone(), to });
                    }
                }
                Held::Nothing => {}
            }
        }
        self.paint_rows(ui, rect, ruler, &rows, length, frame);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Tracks"));
        // A temporarily invalid length may clip the ruler. Keep the last playable
        // frame until the document cooks again or the user explicitly scrubs.
        if cooked.is_ok() {
            self.sequencer.playhead = Some((id, frame));
        }
        for command in asked {
            self.act(command);
        }
    }

    /// Add key, for the lane picked, with a name if its keys are named, and Remove key and its ease, for the key
    /// selected.
    fn key_buttons(&mut self, ui: &mut Ui, frame: u32, asked: &mut Vec<Command>) {
        let eased = self.sequencer.selected.as_ref().and_then(|key| {
            let document = self.documents.get::<TimelineDocument>(self.current_timeline()?)?.value()?;
            Some((sequence::ease_path(document, key).ok()?, sequence::ease_of(document, key)?))
        });
        let panel = &mut self.sequencer;
        ui.horizontal(|ui| {
            let Some(lane) = panel.lane.clone() else {
                ui.label(RichText::new("Press a lane's name to add keys to it.").weak());
                return;
            };
            ui.label(lane.label());
            let name = lane.takes().map(|what| {
                let edit = egui::TextEdit::singleline(&mut panel.name).hint_text(what).desired_width(150.0);
                ui.add(edit);
                panel.name.clone()
            });
            if ui.button("Add key").clicked() {
                asked.push(Command::AddKey { lane, name, at: frame });
            }
            if ui.add_enabled(panel.selected.is_some(), egui::Button::new("Remove key")).clicked()
                && let Some(key) = panel.selected.clone()
            {
                asked.push(Command::RemoveKey(key));
            }
            if let Some((path, ease)) = eased {
                ui.label("Ease");
                egui::ComboBox::from_id_salt("key ease").selected_text(format!("{ease:?}")).show_ui(
                    ui,
                    |ui| {
                        for other in [Ease::Linear, Ease::Smooth, Ease::Cut] {
                            if ui.selectable_label(other == ease, format!("{other:?}")).clicked()
                                && other != ease
                            {
                                asked.push(Command::SetProperty {
                                    path: path.clone(),
                                    value: format!("{other:?}"),
                                });
                            }
                        }
                    },
                );
            }
        });
    }

    /// Where the timeline plays, with a pick among the zones' scenarios that list it; Pilot, Camera key from view
    /// (while piloting, from the view the viewport last drew) and Safe frames (M6 T16b).
    fn view_buttons(&mut self, ui: &mut Ui, id: AssetId, frame: u32, asked: &mut Vec<Command>) {
        let path = self.documents.path(id).map(Path::to_owned);
        let fights = self.sequencer.fights(id, path.as_deref());
        let (listing, picked) = (fights.listing.clone(), fights.picked);
        ui.horizontal(|ui| {
            match listing.get(picked) {
                None => {
                    ui.label(RichText::new("Plays on the square: no zone's scenario lists it.").weak());
                }
                Some(picked) if listing.len() == 1 => {
                    ui.label(format!("Plays in {picked}'s fight, in its zone."));
                }
                Some(picked) => {
                    ui.label("Plays in the fight of");
                    egui::ComboBox::from_id_salt("timeline fight").selected_text(*picked).show_ui(ui, |ui| {
                        for scenario in &listing {
                            if ui.selectable_label(scenario == picked, *scenario).clicked()
                                && scenario != picked
                            {
                                asked.push(Command::TimelineFight((*scenario).to_owned()));
                            }
                        }
                    });
                }
            }
            let mut pilot = self.sequencer.pilot;
            if ui.checkbox(&mut pilot, "Pilot").changed() {
                asked.push(Command::PilotCamera(pilot));
            }
            // A pilot starts from a camera key, the frame's or the one the lane holds: with no camera keys, there's
            // none.
            let shot = self.documents.get::<TimelineDocument>(id).and_then(|document| document.value());
            let start = shot.and_then(|value| sequence::pilot_start(value, frame));
            if shot.is_some() && start.is_none() {
                ui.label(RichText::new("Pilot needs a camera track with a key.").weak());
            }
            let view = self.viewport.pilot().filter(|_| self.sequencer.pilot);
            if ui.add_enabled(view.is_some(), egui::Button::new("Camera key from view")).clicked()
                && let Some(view) = view
            {
                asked.push(Command::KeyFromView { view: view.key_view(start.as_ref()), at: frame });
            }
            let mut frames = self.sequencer.safe_frames;
            if ui.checkbox(&mut frames, "Safe frames").changed() {
                asked.push(Command::SafeFrames(frames));
            }
        });
    }

    /// The rows' names, bands and keys, the selected key and the lane picked marked, and the playhead.
    fn paint_rows(
        &self,
        ui: &Ui,
        rect: egui::Rect,
        ruler: egui::Rect,
        rows: &[Row],
        length: f32,
        frame: u32,
    ) {
        let x_of = |seconds: f32| ruler.min.x + ruler.width() * (seconds / length.max(1e-3)).clamp(0.0, 1.0);
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals();
        let picked = Color32::from_rgb(240, 190, 70);
        for (index, row) in rows.iter().enumerate() {
            let top = rect.min.y + ROW * index as f32;
            let band = egui::Rect::from_min_max(
                egui::pos2(ruler.min.x, top + 2.0),
                egui::pos2(ruler.max.x, top + ROW - 2.0),
            );
            painter.rect_filled(band, 2.0, visuals.faint_bg_color);
            let lane_picked = row.lane.is_some() && row.lane == self.sequencer.lane;
            painter.text(
                egui::pos2(rect.min.x, top + ROW * 0.5),
                egui::Align2::LEFT_CENTER,
                &row.name,
                egui::FontId::proportional(12.0),
                if lane_picked { picked } else { visuals.text_color() },
            );
            for &(key, when) in &row.keys {
                let selected = self.sequencer.selected.as_ref().is_some_and(|selected| {
                    Some(&selected.lane) == row.lane.as_ref() && selected.index == key
                });
                match when {
                    When::Span(from, to) => {
                        let span = egui::Rect::from_min_max(
                            egui::pos2(x_of(from), band.min.y + 3.0),
                            egui::pos2(x_of(to), band.max.y - 3.0),
                        );
                        painter.rect_filled(
                            span,
                            2.0,
                            if selected { picked } else { visuals.selection.bg_fill },
                        );
                    }
                    When::At(at) => {
                        let x = x_of(at);
                        let (width, colour) =
                            if selected { (3.0, picked) } else { (2.0, visuals.selection.stroke.color) };
                        painter.line_segment(
                            [egui::pos2(x, band.min.y), egui::pos2(x, band.max.y)],
                            (width, colour),
                        );
                    }
                }
            }
        }
        let x = x_of(frame as f32 / RATE);
        painter.line_segment(
            [egui::pos2(x, rect.min.y), egui::pos2(x, rect.max.y)],
            (1.5, Color32::from_rgb(230, 80, 60)),
        );
    }
}
