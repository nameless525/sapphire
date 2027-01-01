//! A timeline document's keys as the sequencer edits them (M6 T16a): its lanes, a key by its place in its lane, and
//! what dragging, adding and removing one writes, worked out on the document's value and checked before a byte of
//! its text moves.
//!
//! A lane is one list of the document's keys: the camera's, its focus, a post parameter's, a character's places,
//! plays, faces, face curves (one lane a preset's curve), face clips and looks, the holds (one lane for each hold of
//! the same people), the cues and the subtitles. A key is
//! dragged to whole frames of [`RATE`], as the playhead goes, and the drag writes its time alone (a span's two ends,
//! moved together). A key keeps its place in its lane: a drag onto or past a neighbour is refused, so the list stays in
//! the order the document reads it in, and the key stays where it last could go. Cues may share a time, so one may
//! land on its neighbour's, but not past it; a span may touch its neighbour, never overlap it. Holds share one list, in
//! the order they begin, and other people's may overlap, so a hold is dragged no further than where its neighbour in
//! that list begins, whoever's that is.
//!
//! **Adding at the playhead.** A lane that interpolates (the camera, focus, post, places and looks) adds the value
//! it holds at that time, as [`sapphire_sequencer::TimelinePlayer`] samples it, so the shot at the playhead doesn't
//! change until the key is edited; the key arrives by the ease of the key after it, but a cut arrives as a line,
//! since the value held up to a cut is the one before it, and a cut here would throw the picture's history away.
//! Two focus keys around the playhead that aim by distance, or at points, give the plane between them; one that
//! aims at a role, or two kinds of aim, give the nearer's aim, which is the one approximation. Lanes of named things take the name and their defaults: a face its VRM 1.0 preset at
//! full weight and [`DEFAULT_FACE_BLEND`], a cue its row of the cue table at the timeline's origin, a play its row
//! of the graph and a subtitle its Fluent key, each of the two last for up to [`DEFAULT_SPAN`] seconds and no
//! further than the next one's start or the timeline's end, and a face clip its clip block of the character's graph
//! the same way. A face curve's lane adds the weight it holds, as a post track's does; a character's "face curves"
//! lane takes a preset, and adds to that preset's curve as its lane does, or starts the curve with two keys at
//! full weight, at the playhead and up to [`DEFAULT_SPAN`] on, since a curve drives its preset only from its first
//! key to its last (M6 A23). Removing one of a curve's last two keys removes the curve. The holds' own lane takes a
//! hold of the book and its people, as `handshake: hero, foe` ([`Lane::label`] has them so too), and adds that hold as
//! its lane does: for up to [`DEFAULT_SPAN`], no further than where the same people take it next (M7 Q1). A key that says how it's arrived at (the
//! camera's, post's, places', looks' and face curves') changes its ease by [`ease_path`], a property's set. Focus
//! where the shot has none is the lane's default ([`default_focus`]), since sharp everywhere is no focus to hold, and a place where a character has none is the
//! timeline's origin.
//!
//! Every edit is checked as the document's own [`TimelineDocument::check`] checks it, and refused with what it says,
//! so the sequencer never writes a timeline that doesn't cook; one that doesn't check already takes no key edits
//! until Properties mends it. Which Fluent keys the string tables hold is the cook's to say (spec §5.17): it refuses
//! a subtitle naming one they don't, by its field.

use bevy_reflect::PartialReflect;
use sapphire_assets::rig::ExpressionPreset;
use sapphire_sequencer::sample_look;
use sapphire_timeline::document::MAX_COORDINATE;
use sapphire_timeline::{
    CameraKey, CueKey, DEFAULT_FACE_BLEND, Ease, FaceClipSpan, FaceCurve, FaceKey, FocusKey, FocusOn,
    HoldSpan, LookKey, MAX_FOCUS_RANGE, PlaceKey, PlayRange, PostParameter, ScalarKey, SubtitleKey,
    TimelineDocument,
};
use serde::{Deserialize, Serialize};

use crate::app::RATE;

/// How long a play, a hold or a subtitle added at the playhead lasts, at most, in seconds.
pub const DEFAULT_SPAN: f32 = 2.0;

/// One list of a timeline's keys, as the sequencer shows it in a row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lane {
    /// The camera's keys.
    Camera,
    /// The camera's keys that say what the shot keeps sharp: focus is a camera key's, so dragging one drags its
    /// camera key, and removing one takes its focus away.
    Focus,
    /// A post parameter's track.
    Post(PostParameter),
    /// Where the character of this role stands.
    Places(String),
    /// The rows of its graph it plays, as spans.
    Plays(String),
    /// The expressions its face shows.
    Faces(String),
    /// Where to start a face curve (M6 A23): no keys of its own, and a preset's name adds to that preset's.
    Curves(String),
    /// One preset's face curve, by the character's role and the preset's name (M6 A23).
    Curve(String, String),
    /// Its face clips, as spans (M6 A23).
    FaceClips(String),
    /// Where it looks.
    Looks(String),
    /// Where to start a hold (M7 Q1): no keys of its own, and a hold's name with its people adds to that hold's.
    Holds,
    /// One hold of the same people, by its name in the book and their roles in the book's order, as spans (M7 Q1).
    Hold(String, Vec<String>),
    Cues,
    /// As spans.
    Subtitles,
}

/// A key, by its lane and its place in the lane's list: for [`Lane::Focus`], its place among the camera's keys, and for
/// [`Lane::Hold`], among all the timeline's holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRef {
    pub lane: Lane,
    pub index: usize,
}

/// Where a key is in time, in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    At(f32),
    /// From, to.
    Span(f32, f32),
}

impl When {
    /// Where it starts.
    #[must_use]
    pub const fn start(self) -> f32 {
        match self {
            Self::At(at) | Self::Span(at, _) => at,
        }
    }
}

/// A frame of [`RATE`] in seconds, as a key's time is written.
#[must_use]
pub fn seconds_of(frame: u32) -> f32 {
    frame as f32 / RATE
}

/// The whole frame of [`RATE`] nearest `seconds`.
#[must_use]
pub fn frame_of(seconds: f32) -> u32 {
    (seconds * RATE).round().max(0.0) as u32
}

impl Lane {
    /// Every lane `document` has, in the order the sequencer shows them: the camera's and its focus if it has a
    /// camera, each post track, each character's places, plays, faces, face curves and clips and looks, then the holds,
    /// the cues and the subtitles, which are there to add to even while they're empty.
    #[must_use]
    pub fn of(document: &TimelineDocument) -> Vec<Self> {
        let mut lanes = Vec::new();
        if document.camera.is_some() {
            lanes.extend([Self::Camera, Self::Focus]);
        }
        lanes.extend(document.post.iter().map(|track| Self::Post(track.parameter)));
        for track in &document.characters {
            let role = &track.role;
            lanes.extend([Self::Places(role.clone()), Self::Plays(role.clone()), Self::Faces(role.clone())]);
            lanes.push(Self::Curves(role.clone()));
            lanes
                .extend(track.curves.iter().map(|curve| Self::Curve(role.clone(), curve.expression.clone())));
            lanes.extend([Self::FaceClips(role.clone()), Self::Looks(role.clone())]);
        }
        lanes.push(Self::Holds);
        for span in &document.holds {
            let lane = Self::Hold(span.hold.clone(), span.who.clone());
            if !lanes.contains(&lane) {
                lanes.push(lane);
            }
        }
        lanes.extend([Self::Cues, Self::Subtitles]);
        lanes
    }

    /// What its row is called.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Camera => "Camera".to_owned(),
            Self::Focus => "Focus".to_owned(),
            Self::Post(parameter) => format!("Post: {parameter:?}"),
            Self::Places(role) => format!("{role}: places"),
            Self::Plays(role) => format!("{role}: plays"),
            Self::Faces(role) => format!("{role}: faces"),
            Self::Curves(role) => format!("{role}: face curves"),
            Self::Curve(role, expression) => format!("{role}: {expression}"),
            Self::FaceClips(role) => format!("{role}: face clips"),
            Self::Looks(role) => format!("{role}: looks"),
            Self::Holds => "Holds".to_owned(),
            Self::Hold(hold, who) => format!("{hold}: {}", who.join(", ")),
            Self::Cues => "Cues".to_owned(),
            Self::Subtitles => "Subtitles".to_owned(),
        }
    }

    /// What a key added to it is named by, if it takes a name: a face's preset, a cue's row, a play's row, a hold and
    /// its people or a subtitle's Fluent key.
    #[must_use]
    pub const fn takes(&self) -> Option<&'static str> {
        match self {
            Self::Faces(_) | Self::Curves(_) => Some("a VRM 1.0 expression preset"),
            Self::FaceClips(_) => Some("a face clip of the character's graph"),
            Self::Cues => Some("a row of the cue table"),
            Self::Plays(_) => Some("a row of the character's graph"),
            Self::Holds => Some("a hold of the book and who takes it, as `handshake: hero, foe`"),
            Self::Subtitles => Some("a Fluent key"),
            _ => None,
        }
    }

    /// Whether its keys are spans.
    const fn spans(&self) -> bool {
        matches!(self, Self::Plays(_) | Self::FaceClips(_) | Self::Hold(..) | Self::Subtitles)
    }

    /// Whether two entries of its list may share a time. Only where they begin is in order then, so other people's
    /// holds may overlap.
    const fn ties(&self) -> bool {
        matches!(self, Self::Cues | Self::Hold(..))
    }

    /// Why entry `index` of its list is no key of its own, if it isn't.
    fn not_its_own(&self, index: usize) -> String {
        match self {
            Self::Hold(..) => format!("holds[{index}] is no {}", self.label()),
            _ => format!("camera key {index} has no focus"),
        }
    }

    /// The character track of `role`'s place.
    fn character(document: &TimelineDocument, role: &str) -> Result<usize, String> {
        document
            .characters
            .iter()
            .position(|track| track.role == role)
            .ok_or_else(|| format!("the timeline has no character `{role}`"))
    }

    /// The place of the curve of `expression` in character track `track`'s curves.
    fn curve(document: &TimelineDocument, track: usize, expression: &str) -> Option<usize> {
        document.characters[track].curves.iter().position(|curve| curve.expression == expression)
    }

    /// The property path of its list.
    fn list(&self, document: &TimelineDocument) -> Result<String, String> {
        Ok(match self {
            Self::Camera | Self::Focus => {
                if document.camera.is_none() {
                    return Err("the timeline has no camera track: add one in Properties".to_owned());
                }
                "camera?.keys".to_owned()
            }
            Self::Post(parameter) => {
                let Some(index) = document.post.iter().position(|track| track.parameter == *parameter) else {
                    return Err(format!("the timeline has no {parameter:?} track: add one in Properties"));
                };
                format!("post[{index}].keys")
            }
            Self::Places(role) => format!("characters[{}].places", Self::character(document, role)?),
            Self::Plays(role) => format!("characters[{}].plays", Self::character(document, role)?),
            Self::Faces(role) => format!("characters[{}].faces", Self::character(document, role)?),
            Self::Curves(role) => format!("characters[{}].curves", Self::character(document, role)?),
            Self::Curve(role, expression) => {
                let track = Self::character(document, role)?;
                let Some(curve) = Self::curve(document, track, expression) else {
                    return Err(format!("`{role}` has no curve of `{expression}`"));
                };
                format!("characters[{track}].curves[{curve}].keys")
            }
            Self::FaceClips(role) => format!("characters[{}].face_clips", Self::character(document, role)?),
            Self::Looks(role) => format!("characters[{}].looks", Self::character(document, role)?),
            Self::Holds | Self::Hold(..) => "holds".to_owned(),
            Self::Cues => "cues".to_owned(),
            Self::Subtitles => "subtitles".to_owned(),
        })
    }

    /// Every key of its list, in the list's order, with where it is, and whether it's one the lane shows: for
    /// [`Self::Focus`], a camera key with focus, and for [`Self::Hold`], that hold of those people.
    fn all(&self, document: &TimelineDocument) -> Vec<(When, bool)> {
        let at = |at: f32| (When::At(at), true);
        let role = |role: &str| document.characters.iter().find(|track| track.role == role);
        match self {
            Self::Camera | Self::Focus => document
                .camera
                .iter()
                .flat_map(|camera| &camera.keys)
                .map(|key| {
                    let shown = !matches!(self, Self::Focus) || key.focus.is_some();
                    (When::At(key.at), shown)
                })
                .collect(),
            Self::Post(parameter) => document
                .post
                .iter()
                .filter(|track| track.parameter == *parameter)
                .flat_map(|track| &track.keys)
                .map(|key| at(key.at))
                .collect(),
            Self::Places(name) => {
                role(name).iter().flat_map(|track| &track.places).map(|key| at(key.at)).collect()
            }
            Self::Plays(name) => role(name)
                .iter()
                .flat_map(|track| &track.plays)
                .map(|play| (When::Span(play.from, play.to), true))
                .collect(),
            Self::Faces(name) => {
                role(name).iter().flat_map(|track| &track.faces).map(|key| at(key.at)).collect()
            }
            Self::Curves(_) | Self::Holds => Vec::new(),
            Self::Curve(name, expression) => role(name)
                .iter()
                .flat_map(|track| &track.curves)
                .filter(|curve| curve.expression == *expression)
                .flat_map(|curve| &curve.keys)
                .map(|key| at(key.at))
                .collect(),
            Self::FaceClips(name) => role(name)
                .iter()
                .flat_map(|track| &track.face_clips)
                .map(|span| (When::Span(span.from, span.to), true))
                .collect(),
            Self::Looks(name) => {
                role(name).iter().flat_map(|track| &track.looks).map(|key| at(key.at)).collect()
            }
            Self::Hold(hold, who) => document
                .holds
                .iter()
                .map(|span| (When::Span(span.from, span.to), span.hold == *hold && span.who == *who))
                .collect(),
            Self::Cues => document.cues.iter().map(|key| at(key.at)).collect(),
            Self::Subtitles => {
                document.subtitles.iter().map(|line| (When::Span(line.from, line.to), true)).collect()
            }
        }
    }

    /// The keys it shows, by their places in its list.
    #[must_use]
    pub fn keys(&self, document: &TimelineDocument) -> Vec<(usize, When)> {
        let all = self.all(document);
        all.into_iter()
            .enumerate()
            .filter(|(_, (_, shown))| *shown)
            .map(|(index, (when, _))| (index, when))
            .collect()
    }
}

/// One write of an edit, by property path.
#[derive(Debug)]
pub enum Write {
    /// A number, spelled as it goes in the file: a key's time.
    Literal {
        path: String,
        literal: String,
    },
    /// A whole entry into a list, at its place.
    Insert {
        list: String,
        at: usize,
        value: Box<dyn PartialReflect>,
    },
    /// A whole value.
    Set {
        path: String,
        value: Box<dyn PartialReflect>,
    },
    Remove {
        path: String,
    },
}

/// An edit worked out: its writes, in order, and the value they leave, which has checked clean.
#[derive(Debug)]
pub struct Planned {
    pub writes: Vec<Write>,
    pub after: TimelineDocument,
    /// The key to select in the result. Inserting a face curve selects its first key.
    pub selected: Option<KeyRef>,
}

/// A time as the file spells it: the shortest that reads back as the same `f32`, with its point.
fn spelled(seconds: f32) -> String {
    format!("{seconds:?}")
}

/// The edit, if the value it leaves checks: what the sequencer writes cooks.
fn checked(writes: Vec<Write>, after: TimelineDocument, selected: Option<KeyRef>) -> Result<Planned, String> {
    after.check().map_err(|error| format!("refused, as the timeline would read: {error}"))?;
    Ok(Planned { writes, after, selected })
}

/// That the timeline reads clean, so its lanes are in the order a key edit counts on.
fn ready(document: &TimelineDocument) -> Result<(), String> {
    document
        .check()
        .map_err(|error| format!("the timeline doesn't check, so its keys wait for Properties: {error}"))
}

/// The place of `role`'s character track, which [`Lane::list`] found.
fn role_at(document: &TimelineDocument, role: &str) -> usize {
    document.characters.iter().position(|track| track.role == role).expect("its lane's list was found")
}

/// `role`'s curve of `expression`, which [`Lane::list`] found.
fn curve_at<'a>(document: &'a mut TimelineDocument, role: &str, expression: &str) -> &'a mut FaceCurve {
    let track = role_at(document, role);
    let curves = &mut document.characters[track].curves;
    curves.iter_mut().find(|curve| curve.expression == expression).expect("its lane's list was found")
}

/// Moves `key` to start at `frame`: its time, or a span's two ends by the same frames. Refused onto or past a
/// neighbour (see the [module docs](self)), past the timeline's end, or where it is already.
pub fn moved(document: &TimelineDocument, key: &KeyRef, frame: u32) -> Result<Planned, String> {
    ready(document)?;
    let list = key.lane.list(document)?;
    let all = key.lane.all(document);
    let Some(&(when, shown)) = all.get(key.index) else {
        return Err(format!("{} has no key {}", key.lane.label(), key.index));
    };
    if !shown {
        return Err(key.lane.not_its_own(key.index));
    }
    let before = key.index.checked_sub(1).and_then(|index| all.get(index)).map(|(when, _)| *when);
    let after = all.get(key.index + 1).map(|(when, _)| *when);
    let to = seconds_of(frame);
    let moved = match when {
        When::At(_) => When::At(to),
        When::Span(from, end) => {
            let by = i64::from(frame) - i64::from(frame_of(from));
            let end = u32::try_from(i64::from(frame_of(end)) + by).map_err(|_| "it would end before 0")?;
            When::Span(to, seconds_of(end))
        }
    };
    if moved == when {
        return Err("the key is at that frame already".to_owned());
    }
    let end = match moved {
        When::At(at) | When::Span(_, at) => at,
    };
    if end > document.length {
        return Err(format!("it would go past the timeline's end, frame {}", frame_of(document.length)));
    }
    let neighbour = |which: &str, at: f32| {
        format!(
            "frame {frame} is on or past the key {which} it, at frame {}: a key keeps its place in its lane",
            frame_of(at)
        )
    };
    let ordered = |when: When| if key.lane.ties() { When::At(when.start()) } else { when };
    match (ordered(moved), before.map(ordered), after.map(ordered)) {
        (When::At(at), Some(When::At(before)), _) if at < before || (at == before && !key.lane.ties()) => {
            return Err(neighbour("before", before));
        }
        (When::At(at), _, Some(When::At(after))) if at > after || (at == after && !key.lane.ties()) => {
            return Err(neighbour("after", after));
        }
        (When::Span(from, _), Some(When::Span(_, before)), _) if from < before => {
            return Err(neighbour("before", before));
        }
        (When::Span(_, end), _, Some(When::Span(after, _))) if end > after => {
            return Err(neighbour("after", after));
        }
        _ => {}
    }
    let mut value = document.clone();
    set_time(&mut value, &key.lane, key.index, moved);
    let path = format!("{list}[{}]", key.index);
    let writes = match moved {
        When::At(at) => vec![Write::Literal { path: format!("{path}.at"), literal: spelled(at) }],
        When::Span(from, to) => vec![
            Write::Literal { path: format!("{path}.from"), literal: spelled(from) },
            Write::Literal { path: format!("{path}.to"), literal: spelled(to) },
        ],
    };
    checked(writes, value, Some(key.clone()))
}

/// Sets the time of `lane`'s key `index` in `document`'s value, as its writes do in the text.
fn set_time(document: &mut TimelineDocument, lane: &Lane, index: usize, when: When) {
    let (at, end) = match when {
        When::At(at) => (at, at),
        When::Span(from, to) => (from, to),
    };
    match lane {
        Lane::Camera | Lane::Focus => {
            document.camera.as_mut().expect("its lane's list was found").keys[index].at = at;
        }
        Lane::Post(parameter) => {
            let track = document.post.iter_mut().find(|track| track.parameter == *parameter);
            track.expect("its lane's list was found").keys[index].at = at;
        }
        Lane::Places(role) => {
            let track = role_at(document, role);
            document.characters[track].places[index].at = at;
        }
        Lane::Plays(role) => {
            let track = role_at(document, role);
            let play = &mut document.characters[track].plays[index];
            (play.from, play.to) = (at, end);
        }
        Lane::Faces(role) => {
            let track = role_at(document, role);
            document.characters[track].faces[index].at = at;
        }
        Lane::Curves(_) | Lane::Holds => unreachable!("it has no keys to move"),
        Lane::Curve(role, expression) => curve_at(document, role, expression).keys[index].at = at,
        Lane::FaceClips(role) => {
            let track = role_at(document, role);
            let span = &mut document.characters[track].face_clips[index];
            (span.from, span.to) = (at, end);
        }
        Lane::Looks(role) => {
            let track = role_at(document, role);
            document.characters[track].looks[index].at = at;
        }
        Lane::Hold(..) => {
            let span = &mut document.holds[index];
            (span.from, span.to) = (at, end);
        }
        Lane::Cues => document.cues[index].at = at,
        Lane::Subtitles => {
            let line = &mut document.subtitles[index];
            (line.from, line.to) = (at, end);
        }
    }
}

/// Takes `key` out of its lane: from [`Lane::Focus`], its camera key's focus.
pub fn removed(document: &TimelineDocument, key: &KeyRef) -> Result<Planned, String> {
    ready(document)?;
    let list = key.lane.list(document)?;
    match key.lane.all(document).get(key.index) {
        Some((_, true)) => {}
        Some((_, false)) => return Err(key.lane.not_its_own(key.index)),
        None => return Err(format!("{} has no key {}", key.lane.label(), key.index)),
    }
    let mut value = document.clone();
    let path = format!("{list}[{}]", key.index);
    if let Lane::Curve(role, expression) = &key.lane
        && key.lane.all(document).len() <= 2
    {
        // One of the curve's last two: the curve goes with it, since a curve has two keys at least.
        let track = role_at(document, role);
        let curve = Lane::curve(document, track, expression).expect("its lane's list was found");
        value.characters[track].curves.remove(curve);
        return checked(
            vec![Write::Remove { path: format!("characters[{track}].curves[{curve}]") }],
            value,
            None,
        );
    }
    let write = if key.lane == Lane::Focus {
        value.camera.as_mut().expect("its lane's list was found").keys[key.index].focus = None;
        Write::Set { path: format!("{path}.focus"), value: Box::new(None::<FocusKey>) }
    } else {
        remove_key(&mut value, &key.lane, key.index);
        Write::Remove { path }
    };
    checked(vec![write], value, None)
}

fn remove_key(document: &mut TimelineDocument, lane: &Lane, index: usize) {
    match lane {
        Lane::Camera | Lane::Focus => {
            document.camera.as_mut().expect("its lane's list was found").keys.remove(index);
        }
        Lane::Post(parameter) => {
            let track = document.post.iter_mut().find(|track| track.parameter == *parameter);
            track.expect("its lane's list was found").keys.remove(index);
        }
        Lane::Places(role) => {
            let track = role_at(document, role);
            document.characters[track].places.remove(index);
        }
        Lane::Plays(role) => {
            let track = role_at(document, role);
            document.characters[track].plays.remove(index);
        }
        Lane::Faces(role) => {
            let track = role_at(document, role);
            document.characters[track].faces.remove(index);
        }
        Lane::Curves(_) | Lane::Holds => unreachable!("it has no keys to remove"),
        Lane::Curve(role, expression) => {
            curve_at(document, role, expression).keys.remove(index);
        }
        Lane::FaceClips(role) => {
            let track = role_at(document, role);
            document.characters[track].face_clips.remove(index);
        }
        Lane::Looks(role) => {
            let track = role_at(document, role);
            document.characters[track].looks.remove(index);
        }
        Lane::Hold(..) => {
            document.holds.remove(index);
        }
        Lane::Cues => {
            document.cues.remove(index);
        }
        Lane::Subtitles => {
            document.subtitles.remove(index);
        }
    }
}

/// The focus a key with none gets in [`Lane::Focus`]: sharp at the key's look-at, 0.3 m either side, softening over
/// 1 m in front and 6 m behind to 1% of the picture's height, as the document's own example keys it.
#[must_use]
pub fn default_focus(key: &CameraKey) -> FocusKey {
    let distance: f32 = (0..3).map(|axis| (key.look_at[axis] - key.eye[axis]).powi(2)).sum::<f32>().sqrt();
    FocusKey { on: FocusOn::Distance(distance), sharp: 0.3, near: 1.0, far: 6.0, blur: 0.01 }
}

/// Adds a key to `lane` at `frame`, named `name` if the lane's keys are named (see the [module docs](self)).
pub fn added(
    document: &TimelineDocument,
    lane: &Lane,
    frame: u32,
    name: Option<&str>,
) -> Result<Planned, String> {
    ready(document)?;
    let list = lane.list(document)?;
    if let (Lane::Curves(role), Some(expression)) = (lane, name) {
        return add_to_curve(document, role, expression, frame);
    }
    if let (Lane::Holds, Some(name)) = (lane, name) {
        return added(document, &held_by(name)?, frame, None);
    }
    let name = match (lane.takes(), name) {
        (Some(what), None) => return Err(format!("{} takes {what}", lane.label())),
        (None, Some(_)) => return Err(format!("{} takes no name: it adds the value it holds", lane.label())),
        (Some(_), Some(name)) => Some(name.to_owned()),
        (None, None) => None,
    };
    let at = seconds_of(frame);
    if at > document.length {
        return Err(format!("frame {frame} is past the timeline's end, frame {}", frame_of(document.length)));
    }
    let all = lane.all(document);
    // Where it goes in its list: after every key before it, and after those at its time where they may tie.
    let place = all.partition_point(|(when, _)| {
        let start = when.start();
        if lane.ties() { start <= at } else { start < at }
    });
    if !lane.ties() && !lane.spans() && all.get(place).is_some_and(|(when, _)| when.start() == at) {
        if *lane == Lane::Focus {
            return add_focus_at_key(document, &list, place);
        }
        return Err(format!("{} has a key at frame {frame} already", lane.label()));
    }
    let mut value = document.clone();
    let entry: Box<dyn PartialReflect> = match lane {
        Lane::Camera | Lane::Focus => {
            let camera = value.camera.as_mut().expect("its lane's list was found");
            let mut key = held_camera(&camera.keys, at, place);
            if *lane == Lane::Focus && key.focus.is_none() {
                key.focus = Some(default_focus(&key));
            }
            camera.keys.insert(place, key.clone());
            Box::new(key)
        }
        Lane::Post(parameter) => {
            let track = value
                .post
                .iter_mut()
                .find(|track| track.parameter == *parameter)
                .expect("its lane's list was found");
            let (from, to, share) = between(&track.keys, at, |key| key.at, |key| key.ease);
            let (from, to) = (&track.keys[from], &track.keys[to]);
            let key = ScalarKey {
                at,
                value: lerp(from.value, to.value, share),
                ease: arriving(&track.keys, place),
            };
            track.keys.insert(place, key);
            Box::new(key)
        }
        Lane::Places(role) => {
            let track = &mut value.characters[role_at(document, role)];
            let key = if track.places.is_empty() {
                PlaceKey { at, position: [0.0; 3], yaw_degrees: 0.0, ease: Ease::Linear }
            } else {
                let (from, to, share) = between(&track.places, at, |key| key.at, |key| key.ease);
                let (from, to) = (&track.places[from], &track.places[to]);
                PlaceKey {
                    at,
                    position: lerp3(from.position, to.position, share),
                    yaw_degrees: lerp(from.yaw_degrees, to.yaw_degrees, share),
                    ease: arriving(&track.places, place),
                }
            };
            track.places.insert(place, key);
            Box::new(key)
        }
        Lane::Looks(role) => {
            let track = &mut value.characters[role_at(document, role)];
            let key =
                LookKey { at, look_at: sample_look(&track.looks, at), ease: arriving(&track.looks, place) };
            track.looks.insert(place, key);
            Box::new(key)
        }
        Lane::Curve(role, expression) => {
            let curve = curve_at(&mut value, role, expression);
            let (from, to, share) = between(&curve.keys, at, |key| key.at, |key| key.ease);
            let (from, to) = (&curve.keys[from], &curve.keys[to]);
            let key = ScalarKey {
                at,
                value: lerp(from.value, to.value, share),
                ease: arriving(&curve.keys, place),
            };
            curve.keys.insert(place, key);
            Box::new(key)
        }
        Lane::Curves(_) | Lane::Holds => unreachable!("a name adds to its own lane, above"),
        Lane::Faces(role) => {
            let expression = name.expect("named above");
            preset(&expression)?;
            let key = FaceKey { at, expression, weight: 1.0, blend: DEFAULT_FACE_BLEND };
            let track = &mut value.characters[role_at(document, role)];
            track.faces.insert(place, key.clone());
            Box::new(key)
        }
        Lane::Cues => {
            let key = CueKey { at, cue: name.expect("named above"), place: None };
            value.cues.insert(place, key.clone());
            Box::new(key)
        }
        Lane::Plays(_) | Lane::FaceClips(_) | Lane::Hold(..) | Lane::Subtitles => {
            // Its neighbours are the lane's own: another hold's spans may overlap it.
            let own = |(when, shown): &(When, bool)| shown.then_some(*when);
            let next = all[place..].iter().find_map(own).map(When::start);
            let before_ends = all[..place].iter().rev().find_map(own).map(|when| match when {
                When::Span(_, end) => end,
                When::At(at) => at,
            });
            if before_ends.is_some_and(|end| at < end) {
                return Err(format!("frame {frame} is inside the one before it: spans don't overlap"));
            }
            let end = (at + DEFAULT_SPAN).min(next.unwrap_or(f32::INFINITY)).min(document.length);
            // On a whole frame at or before it, as a drag leaves it.
            let mut whole = frame_of(end);
            if seconds_of(whole) > end {
                whole -= 1;
            }
            let end = seconds_of(whole);
            if end <= at {
                return Err(format!("no room at frame {frame}: the next one starts there"));
            }
            let named = || name.expect("named above");
            match lane {
                Lane::Plays(role) => {
                    let play = PlayRange { row: named(), from: at, to: end };
                    value.characters[role_at(document, role)].plays.insert(place, play.clone());
                    Box::new(play)
                }
                Lane::FaceClips(role) => {
                    let span = FaceClipSpan { clip: named(), from: at, to: end };
                    value.characters[role_at(document, role)].face_clips.insert(place, span.clone());
                    Box::new(span)
                }
                Lane::Hold(hold, who) => {
                    let span = HoldSpan { hold: hold.clone(), who: who.clone(), from: at, to: end };
                    value.holds.insert(place, span.clone());
                    Box::new(span)
                }
                _ => {
                    let line = SubtitleKey { from: at, to: end, key: named(), speaker: None };
                    value.subtitles.insert(place, line.clone());
                    Box::new(line)
                }
            }
        }
    };
    checked(
        vec![Write::Insert { list, at: place, value: entry }],
        value,
        Some(KeyRef { lane: lane.clone(), index: place }),
    )
}

/// The lane of the hold and the people that `name` says, as [`Lane::label`] writes them: `handshake: hero, foe`. Who
/// can take it is the document's to check.
fn held_by(name: &str) -> Result<Lane, String> {
    let Some((hold, who)) = name.split_once(':') else {
        return Err(format!("{name:?} says nobody who takes it: write `{name}: hero, foe`"));
    };
    Ok(Lane::Hold(hold.trim().to_owned(), who.split(',').map(|role| role.trim().to_owned()).collect()))
}

/// That `expression` is a VRM 1.0 preset's name, or why not.
fn preset(expression: &str) -> Result<(), String> {
    if ExpressionPreset::from_name(expression).is_some() {
        return Ok(());
    }
    let presets = ExpressionPreset::ALL.iter().map(|preset| preset.name()).collect::<Vec<_>>().join(", ");
    Err(format!("{expression:?} is no VRM 1.0 expression preset: {presets}"))
}

/// A key at `frame` on `role`'s curve of `expression` (M6 A23): the weight the curve holds there, as its own lane
/// adds, or, for a preset with no curve, a new curve of two keys at full weight, at the playhead and up to
/// [`DEFAULT_SPAN`] on.
fn add_to_curve(
    document: &TimelineDocument,
    role: &str,
    expression: &str,
    frame: u32,
) -> Result<Planned, String> {
    preset(expression)?;
    let track = Lane::character(document, role)?;
    if Lane::curve(document, track, expression).is_some() {
        return added(document, &Lane::Curve(role.to_owned(), expression.to_owned()), frame, None);
    }
    let at = seconds_of(frame);
    if at > document.length {
        return Err(format!("frame {frame} is past the timeline's end, frame {}", frame_of(document.length)));
    }
    // Its end up to a span on, on a whole frame at or before the timeline's end, as a span's is.
    let mut whole = frame_of((at + DEFAULT_SPAN).min(document.length));
    if seconds_of(whole) > document.length {
        whole -= 1;
    }
    let end = seconds_of(whole);
    if end <= at {
        return Err(format!("no room at frame {frame}: a curve has two keys, and the timeline ends there"));
    }
    let key = |at| ScalarKey { at, value: 1.0, ease: Ease::Linear };
    let curve = FaceCurve { expression: expression.to_owned(), keys: vec![key(at), key(end)] };
    let mut value = document.clone();
    let place = value.characters[track].curves.len();
    value.characters[track].curves.push(curve.clone());
    checked(
        vec![Write::Insert {
            list: format!("characters[{track}].curves"),
            at: place,
            value: Box::new(curve),
        }],
        value,
        Some(KeyRef { lane: Lane::Curve(role.to_owned(), expression.to_owned()), index: 0 }),
    )
}

/// The path of `key`'s ease, for a property's set, if its lane's keys say how they're arrived at: the camera's, its
/// focus's (its camera key's), post's, places', looks' and face curves' (M6 A23).
pub fn ease_path(document: &TimelineDocument, key: &KeyRef) -> Result<String, String> {
    let eased = matches!(
        key.lane,
        Lane::Camera | Lane::Focus | Lane::Post(_) | Lane::Places(_) | Lane::Looks(_) | Lane::Curve(..)
    );
    if !eased {
        return Err(format!("{}'s keys have no ease", key.lane.label()));
    }
    let list = key.lane.list(document)?;
    if key.index >= key.lane.all(document).len() {
        return Err(format!("{} has no key {}", key.lane.label(), key.index));
    }
    Ok(format!("{list}[{}].ease", key.index))
}

/// The ease of `key`, if its lane's keys have one: what [`ease_path`] sets.
#[must_use]
pub fn ease_of(document: &TimelineDocument, key: &KeyRef) -> Option<Ease> {
    let track = |role: &str| document.characters.iter().find(|track| track.role == role);
    match &key.lane {
        Lane::Camera | Lane::Focus => document.camera.as_ref()?.keys.get(key.index).map(|key| key.ease),
        Lane::Post(parameter) => document
            .post
            .iter()
            .find(|track| track.parameter == *parameter)?
            .keys
            .get(key.index)
            .map(|key| key.ease),
        Lane::Places(role) => track(role)?.places.get(key.index).map(|key| key.ease),
        Lane::Looks(role) => track(role)?.looks.get(key.index).map(|key| key.ease),
        Lane::Curve(role, expression) => {
            let curve = track(role)?.curves.iter().find(|curve| curve.expression == *expression)?;
            curve.keys.get(key.index).map(|key| key.ease)
        }
        _ => None,
    }
}

/// Focus for the camera key at `index`, which has none yet: the lane's default.
fn add_focus_at_key(document: &TimelineDocument, list: &str, index: usize) -> Result<Planned, String> {
    let mut value = document.clone();
    let key = &mut value.camera.as_mut().expect("a camera").keys[index];
    if key.focus.is_some() {
        return Err(format!("camera key {index} has focus already"));
    }
    let focus = default_focus(key);
    key.focus = Some(focus.clone());
    checked(
        vec![Write::Set { path: format!("{list}[{index}].focus"), value: Box::new(Some(focus)) }],
        value,
        Some(KeyRef { lane: Lane::Focus, index }),
    )
}

/// How a key added at `place` of `keys` arrives: by the ease of the key after it, which the stretch it splits had,
/// but a cut as a line, since up to a cut the value is the key before's, which is what the new key holds.
fn arriving<K: Eased>(keys: &[K], place: usize) -> Ease {
    match keys.get(place) {
        Some(next) if place > 0 && next.ease() != Ease::Cut => next.ease(),
        _ => Ease::Linear,
    }
}

/// A key that says how it's arrived at.
trait Eased {
    fn ease(&self) -> Ease;
}

impl Eased for CameraKey {
    fn ease(&self) -> Ease {
        self.ease
    }
}

impl Eased for ScalarKey {
    fn ease(&self) -> Ease {
        self.ease
    }
}

impl Eased for PlaceKey {
    fn ease(&self) -> Ease {
        self.ease
    }
}

impl Eased for LookKey {
    fn ease(&self) -> Ease {
        self.ease
    }
}

// What a lane holds at a time, as `sapphire_sequencer`'s player samples it (`player.rs`'s `between`, `lerp` and
// `sample_*`, and `focus.rs`'s `ShotFocus::between`): the same arithmetic, so a key added holds the same value.

/// The keys around `at`, by their places, and how far from the first to the second, eased: past the last, that key
/// twice; before the first, the first.
fn between<K>(
    keys: &[K],
    at: f32,
    time: impl Fn(&K) -> f32,
    ease: impl Fn(&K) -> Ease,
) -> (usize, usize, f32) {
    let index = keys.partition_point(|key| time(key) <= at).saturating_sub(1);
    let Some(to) = keys.get(index + 1) else { return (index, index, 0.0) };
    let share = ((at - time(&keys[index])) / (time(to) - time(&keys[index]))).clamp(0.0, 1.0);
    (index, index + 1, ease(to).eased(share))
}

fn lerp(from: f32, to: f32, share: f32) -> f32 {
    from + (to - from) * share
}

fn lerp3(from: [f32; 3], to: [f32; 3], share: f32) -> [f32; 3] {
    [lerp(from[0], to[0], share), lerp(from[1], to[1], share), lerp(from[2], to[2], share)]
}

/// The camera key the track holds at `at`, to go at `place`: its shot and its focus.
fn held_camera(keys: &[CameraKey], at: f32, place: usize) -> CameraKey {
    let (from, to, share) = between(keys, at, |key| key.at, |key| key.ease);
    let (from, to) = (&keys[from], &keys[to]);
    CameraKey {
        at,
        eye: lerp3(from.eye, to.eye, share),
        look_at: lerp3(from.look_at, to.look_at, share),
        roll_degrees: lerp(from.roll_degrees, to.roll_degrees, share),
        fov_degrees: lerp(from.fov_degrees, to.fov_degrees, share),
        ease: arriving(keys, place),
        focus: held_focus(from.focus.as_ref(), to.focus.as_ref(), share),
    }
}

/// The focus between two camera keys `share` of the way, eased: the side without focus is the other's target and
/// ranges with no blur. Two distances or two points hold the plane between; other pairs aim at the nearer's; a blur
/// that comes to nothing is no focus.
fn held_focus(from: Option<&FocusKey>, to: Option<&FocusKey>, share: f32) -> Option<FocusKey> {
    let none = |key: &FocusKey| FocusKey { blur: 0.0, ..key.clone() };
    let (a, b) = match (from, to) {
        (None, None) => return None,
        (Some(a), Some(b)) => (a.clone(), b.clone()),
        (Some(a), None) => (a.clone(), none(a)),
        (None, Some(b)) => (none(b), b.clone()),
    };
    // Two distances, or two points, hold the plane between them; a role, or two kinds of aim, the nearer's.
    let on = match (&a.on, &b.on) {
        (FocusOn::Distance(from), FocusOn::Distance(to)) => FocusOn::Distance(lerp(*from, *to, share)),
        (FocusOn::Point(from), FocusOn::Point(to)) => FocusOn::Point(lerp3(*from, *to, share)),
        _ if share < 0.5 => a.on.clone(),
        _ => b.on.clone(),
    };
    let focus = FocusKey {
        on,
        sharp: lerp(a.sharp, b.sharp, share),
        near: lerp(a.near, b.near, share),
        far: lerp(a.far, b.far, share),
        blur: lerp(a.blur, b.blur, share),
    };
    (focus.blur > 0.0).then_some(focus)
}

/// A view as a camera key frames it (M6 T16b): where it stands, what it looks at, and its full vertical field of view
/// in degrees. What "Camera key from view" takes from the pilot.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub eye: [f32; 3],
    pub look_at: [f32; 3],
    pub fov_degrees: f32,
}

/// The camera key the camera lane holds at `frame`, as [`added`] would add it there: what the timeline frames at
/// the playhead, which piloting starts from on a frame with no key of its own ([`pilot_start`]). `None` with no
/// camera track or no keys.
#[must_use]
pub fn held_shot(document: &TimelineDocument, frame: u32) -> Option<CameraKey> {
    let keys = &document.camera.as_ref()?.keys;
    (!keys.is_empty()).then(|| {
        let at = seconds_of(frame);
        held_camera(keys, at, keys.partition_point(|key| key.at < at))
    })
}

/// The camera key on `frame`, by its place: one whose time is that frame's, to the nearest whole frame.
#[must_use]
pub fn camera_key_on(document: &TimelineDocument, frame: u32) -> Option<usize> {
    let keys = &document.camera.as_ref()?.keys;
    keys.iter().position(|key| frame_of(key.at) == frame)
}

/// The camera key piloting starts from at `frame` (M6 T16b): the key on that frame, as it is, so a key from a view
/// nobody moved writes it back unchanged, even at a time off a whole frame; with none there, the one the camera lane
/// holds ([`held_shot`]). `None` with no camera track or no keys.
#[must_use]
pub fn pilot_start(document: &TimelineDocument, frame: u32) -> Option<CameraKey> {
    match camera_key_on(document, frame) {
        Some(index) => document.camera.as_ref().map(|camera| camera.keys[index].clone()),
        None => held_shot(document, frame),
    }
}

/// "Camera key from view" at `frame` (M6 T16b): the camera key on that frame takes `view`'s eye, look-at and field
/// of view, keeping its time, roll, ease and focus, a number at a time; with none there, a key is added as
/// [`added`] adds one, holding the lane's roll, ease and focus there, with `view`'s three. Each number is the
/// nearest `f32`, spelled shortest, as a drag's time is. Refused for a view that isn't numbers or past the end.
pub fn from_view(document: &TimelineDocument, frame: u32, view: &View) -> Result<Planned, String> {
    ready(document)?;
    let numbers = view.eye.iter().chain(&view.look_at).chain([&view.fov_degrees]);
    if !numbers.into_iter().all(|value| value.is_finite()) {
        return Err("a view's eye, look-at and field of view must be numbers".to_owned());
    }
    let list = Lane::Camera.list(document)?;
    let Some(index) = camera_key_on(document, frame) else {
        let mut planned = added(document, &Lane::Camera, frame, None)?;
        let (Some(Write::Insert { at, .. }), Some(camera)) =
            (planned.writes.first(), &mut planned.after.camera)
        else {
            unreachable!("a camera key is added by one insert");
        };
        let key = &mut camera.keys[*at];
        (key.eye, key.look_at) = (view.eye, view.look_at);
        key.fov_degrees = kept_fov(key.fov_degrees, view.fov_degrees);
        let key = key.clone();
        let at = *at;
        return checked(
            vec![Write::Insert { list, at, value: Box::new(key) }],
            planned.after,
            planned.selected,
        );
    };
    let mut after = document.clone();
    let key = &mut after.camera.as_mut().expect("its lane's list was found").keys[index];
    (key.eye, key.look_at) = (view.eye, view.look_at);
    let fov = kept_fov(key.fov_degrees, view.fov_degrees);
    let path = format!("{list}[{index}]");
    let mut writes = point_writes(&format!("{path}.eye"), view.eye);
    writes.extend(point_writes(&format!("{path}.look_at"), view.look_at));
    if fov.to_bits() != key.fov_degrees.to_bits() {
        key.fov_degrees = fov;
        writes.push(Write::Literal { path: format!("{path}.fov_degrees"), literal: spelled(fov) });
    }
    checked(writes, after, Some(KeyRef { lane: Lane::Camera, index }))
}

/// How near a view's field of view is to a key's to be the key's own, in degrees: the pilot never changes it, and a
/// camera's projection gives it back an `f32`'s rounding off (30 as 30.000002).
const SAME_FOV_DEGREES: f32 = 1e-5;

/// The field of view a key from view writes over `kept`: `kept` itself, to the bit, unless `view`'s differs from it
/// by more than [`SAME_FOV_DEGREES`].
fn kept_fov(kept: f32, view: f32) -> f32 {
    if (view - kept).abs() <= SAME_FOV_DEGREES { kept } else { view }
}

/// A point's three numbers, each by its own path, as a whole `[f32; 3]` can't be set by reflection.
fn point_writes(path: &str, point: [f32; 3]) -> Vec<Write> {
    (0..3)
        .map(|axis| Write::Literal { path: format!("{path}[{axis}]"), literal: spelled(point[axis]) })
        .collect()
}

/// What the gizmo moves of a camera key (M6 T16b): its look-at, its focus's point, or its focus's distance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    LookAt,
    FocusPoint,
    FocusDistance,
}

impl Target {
    /// The nearest a focus's distance is dragged to: 5 cm in front of the eye, as the timeline takes none at or behind
    /// it.
    pub const NEAREST_FOCUS: f32 = 0.05;

    /// The nearest a look-at is dragged to its key's eye, squared, summed as the timeline's check sums it: a
    /// millimetre, as the timeline takes no key that looks at where it stands.
    const NEAREST_LOOK_AT_SQUARED: f32 = 1e-6;

    /// The targets camera key `key` has to drag: its look-at, and its focus's point or distance; a focus on a
    /// role's head follows the role, and has none.
    #[must_use]
    pub fn of(key: &CameraKey) -> Vec<Self> {
        let focus = key.focus.as_ref().and_then(|focus| match focus.on {
            FocusOn::Point(_) => Some(Self::FocusPoint),
            FocusOn::Distance(_) => Some(Self::FocusDistance),
            FocusOn::Role(_) => None,
        });
        std::iter::once(Self::LookAt).chain(focus).collect()
    }

    /// The `SetProperty` paths and values that put this target of camera key `index` at `value`, a point's three
    /// numbers or a distance's one, each the nearest `f32` spelled shortest: only those that change, so a drag
    /// writes only its field, and only what moved of it. Each is held to what the timeline's check takes, so a drag
    /// never leaves the timeline refusing to cook: a distance to [`Self::NEAREST_FOCUS`] to [`MAX_FOCUS_RANGE`], a
    /// point's numbers to within [`MAX_COORDINATE`] of the origin, and a look-at that would land within a millimetre
    /// of the key's eye writes nothing, the look-at staying where it was.
    #[must_use]
    pub fn writes(self, key: &CameraKey, index: usize, value: [f32; 3]) -> Vec<(String, String)> {
        let value = match self {
            Self::FocusDistance => [value[0].clamp(Self::NEAREST_FOCUS, MAX_FOCUS_RANGE), 0.0, 0.0],
            Self::LookAt | Self::FocusPoint => {
                value.map(|number| number.clamp(-MAX_COORDINATE, MAX_COORDINATE))
            }
        };
        let path = format!("camera?.keys[{index}]");
        let (path, now): (String, Vec<f32>) = match (self, key.focus.as_ref().map(|focus| &focus.on)) {
            (Self::LookAt, _) => {
                let along: f32 = (0..3)
                    .map(|axis| {
                        let distance = value[axis] - key.eye[axis];
                        distance * distance
                    })
                    .sum();
                if along < Self::NEAREST_LOOK_AT_SQUARED {
                    return Vec::new();
                }
                (format!("{path}.look_at"), key.look_at.to_vec())
            }
            (Self::FocusPoint, Some(FocusOn::Point(point))) => {
                (format!("{path}.focus?.on[0]"), point.to_vec())
            }
            (Self::FocusDistance, Some(FocusOn::Distance(distance))) => {
                return if *distance == value[0] {
                    Vec::new()
                } else {
                    vec![(format!("{path}.focus?.on[0]"), spelled(value[0]))]
                };
            }
            _ => return Vec::new(),
        };
        (0..3)
            .filter(|&axis| now[axis] != value[axis])
            .map(|axis| (format!("{path}[{axis}]"), spelled(value[axis])))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sapphire_core::Name;
    use sapphire_look::PostParams;
    use sapphire_math::Vec3;
    use sapphire_sequencer::{Origin, TimelinePlayer};

    use super::*;

    const CUTSCENE: &str =
        include_str!("../../../crates/sapphire_timeline/test_content/cutscene.timeline.ron");

    fn cutscene() -> TimelineDocument {
        TimelineDocument::from_ron(CUTSCENE).expect("it reads")
    }

    /// The test cutscene, its first two camera keys focused on the hero by different ranges.
    fn focused() -> TimelineDocument {
        let text = CUTSCENE
            .replacen(
                "fov_degrees: 35.0)",
                r#"fov_degrees: 35.0, focus: Some((on: Role("hero"), sharp: 0.3, near: 1.0, far: 6.0, blur: 0.01)))"#,
                1,
            )
            .replacen(
                "fov_degrees: 30.0, ease: Smooth)",
                r#"fov_degrees: 30.0, ease: Smooth, focus: Some((on: Role("hero"), sharp: 0.5, near: 2.0, far: 4.0, blur: 0.02)))"#,
                1,
            );
        TimelineDocument::from_ron(&text).expect("it reads")
    }

    /// What every lane that holds a value shows at `frame`, by a player's one advance there, so its playhead is the
    /// frame's time exactly: the shot (with its focus's target and ranges), post, and the hero's place and look.
    fn shown(document: &TimelineDocument, frame: u32) -> String {
        let mut player = TimelinePlayer::new(Arc::new(document.cook().expect("it cooks")), Origin::default());
        player.advance(seconds_of(frame), None);
        let shot = player.shot().expect("a shot");
        // Project both aims along the shot's +Z as FocusFollow does. Compare the plane to a hundredth
        // of a millimetre, with the role's head where the test characters stand, and the ranges and blur exactly.
        let forward = shot.rotation * Vec3::Z;
        let head = |_| Some(Vec3::new(0.0, 1.5, 0.0));
        let focus = shot.focus.map(|focus| {
            let from = focus.from.distance(shot.eye, forward, &head).expect("a plane");
            let to = focus.to.distance(shot.eye, forward, &head).expect("a plane");
            (
                format!("{:.5}", from + (to - from) * focus.share),
                focus.sharp,
                focus.near,
                focus.far,
                focus.blur,
            )
        });
        let mut post = PostParams::default();
        player.apply_post(&mut post);
        let hero = player.character(Name::new("hero")).expect("the hero");
        format!(
            "{:?} {:?} {} {focus:?} {} {} {:?} {:?}",
            shot.eye,
            shot.rotation,
            shot.fov_y,
            post.exposure,
            post.vignette.intensity,
            hero.placed,
            hero.look
        )
    }

    /// Whether the shot at `frame` has focus.
    fn focus_shown(document: &TimelineDocument, frame: u32) -> bool {
        let mut player = TimelinePlayer::new(Arc::new(document.cook().expect("it cooks")), Origin::default());
        player.advance(seconds_of(frame), None);
        player.shot().expect("a shot").focus.is_some()
    }

    /// Adding a key to a lane that holds a value adds the value it holds: what the player shows at the playhead is
    /// the same to the bit, between linear and smooth keys, up to a cut, after the last and before the first.
    #[test]
    fn a_key_added_holds_what_its_lane_shows_at_the_playhead() {
        let document = focused();
        let lanes = [
            Lane::Camera,
            Lane::Focus,
            Lane::Post(PostParameter::Exposure),
            Lane::Post(PostParameter::Vignette),
            Lane::Places("hero".to_owned()),
            Lane::Looks("hero".to_owned()),
        ];
        for frame in [40, 100, 170, 290, 350] {
            for lane in &lanes {
                let planned = added(&document, lane, frame, None)
                    .unwrap_or_else(|why| panic!("{lane:?} takes a key at frame {frame}: {why}"));
                assert_eq!(planned.writes.len(), 1);
                if *lane == Lane::Focus && !focus_shown(&document, frame) {
                    // Where the shot has no focus there's none to hold: the key takes the lane's default.
                    let camera = planned.after.camera.as_ref().expect("a camera");
                    let key =
                        camera.keys.iter().find(|key| key.at == seconds_of(frame)).expect("the key added");
                    assert_eq!(key.focus, Some(default_focus(key)), "focus at frame {frame}");
                    continue;
                }
                assert_eq!(
                    shown(&planned.after, frame),
                    shown(&document, frame),
                    "{lane:?} at frame {frame}"
                );
            }
        }
        // Before the hero's first look, at 0.5 s: nothing, as a key that hands the look back says.
        let planned = added(&document, &Lane::Looks("hero".to_owned()), 12, None).expect("a look");
        assert_eq!(
            planned.after.characters[0].looks[0],
            LookKey { at: 0.2, look_at: None, ease: Ease::Linear }
        );
        assert_eq!(shown(&planned.after, 12), shown(&document, 12));
    }

    #[test]
    fn an_inserted_look_stays_local_until_playback() {
        let document = cutscene();
        let keys = &document.characters[0].looks;
        assert_eq!(sample_look(keys, 0.25), None);
        assert_eq!(sample_look(keys, 0.5), Some([0.0, 1.5, 2.0]));
        // A quarter of the way from 0 to 2, smoothstep gives a share of 5/32.
        let local = [0.3125, 1.5, 2.0];
        assert_eq!(sample_look(keys, 0.75), Some(local));
        assert_eq!(sample_look(keys, 4.5_f32.next_down()), Some([2.0, 1.5, 2.0]));
        assert_eq!(sample_look(keys, 4.5), None);
        assert_eq!(sample_look(keys, 5.0), None);

        let planned = added(&document, &Lane::Looks("hero".to_owned()), 45, None).expect("a look");
        assert_eq!(
            planned.after.characters[0].looks[1],
            LookKey { at: 0.75, look_at: Some(local), ease: Ease::Smooth }
        );
        let origin = Origin { position: Vec3::new(10.0, 2.0, 5.0), yaw: std::f32::consts::FRAC_PI_2 };
        for shot in [&document, &planned.after] {
            let mut player = TimelinePlayer::new(Arc::new(shot.cook().expect("it cooks")), origin);
            player.advance(0.75, None);
            let target = player.character(Name::new("hero")).expect("hero").look.expect("target");
            assert!(target.abs_diff_eq(Vec3::new(12.0, 3.5, 4.6875), 1e-5), "{target:?}");
        }
    }

    /// The test cutscene with its first two camera keys focused by `first` and `second`.
    fn aimed(first: &str, second: &str) -> TimelineDocument {
        let text = CUTSCENE
            .replacen(
                "fov_degrees: 35.0)",
                &format!("fov_degrees: 35.0, focus: Some((on: {first}, sharp: 0.3, near: 1.0, far: 6.0, blur: 0.01)))"),
                1,
            )
            .replacen(
                "fov_degrees: 30.0, ease: Smooth)",
                &format!(
                    "fov_degrees: 30.0, ease: Smooth, focus: Some((on: {second}, sharp: 0.5, near: 2.0, far: 4.0, blur: 0.02)))"
                ),
                1,
            );
        TimelineDocument::from_ron(&text).expect("it reads")
    }

    /// Two distances and two points hold the plane between them, so the focus shown is the same: the whole of it,
    /// its plane, ranges and blur. Aims of two kinds give the nearer's aim, the one approximation: its ranges and
    /// blur held, its plane the nearer key's.
    #[test]
    fn a_focus_added_between_two_aims_holds_their_plane_or_takes_the_nearers() {
        for (first, second) in
            [("Distance(2.0)", "Distance(5.0)"), ("Point((0.0, 1.0, 0.0))", "Point((1.0, 1.5, 2.0))")]
        {
            let document = aimed(first, second);
            for frame in [40, 100] {
                let planned = added(&document, &Lane::Focus, frame, None).expect("a focus");
                assert_eq!(
                    shown(&planned.after, frame),
                    shown(&document, frame),
                    "{first} to {second}, frame {frame}"
                );
            }
        }
        let document = aimed("Distance(2.0)", r#"Role("hero")"#);
        let nearer = |frame: u32| {
            let planned = added(&document, &Lane::Focus, frame, None).expect("a focus");
            let camera = planned.after.camera.expect("a camera");
            let key = camera.keys.into_iter().find(|key| key.at == seconds_of(frame)).expect("the key added");
            key.focus.expect("focus").on
        };
        // The keys are at 0 and 2.5 s, the second arriving smooth: 0.67 s in is short of half, 1.67 s past it.
        assert_eq!(nearer(40), FocusOn::Distance(2.0));
        assert_eq!(nearer(100), FocusOn::Role("hero".to_owned()));
    }

    /// A cue at a whole frame fires there whether the clock reaches it by steps or one jump.
    #[test]
    fn a_cue_dragged_to_a_frame_fires_on_that_frame() {
        let key = KeyRef { lane: Lane::Cues, index: 0 };
        let planned = moved(&cutscene(), &key, 45).expect("a frame of its own");
        assert_eq!(planned.after.cues[0].at, 0.75);
        let timeline = Arc::new(planned.after.cook().expect("it cooks"));
        let mut summed = TimelinePlayer::new(Arc::clone(&timeline), Origin::default());
        let fired_at = (1..=60)
            .find(|_| {
                summed.advance(1.0 / RATE, None);
                summed.fired().len() > 0
            })
            .expect("it fires");
        assert_eq!(fired_at, 45);
        let mut stepped = TimelinePlayer::new(timeline, Origin::default());
        stepped.advance(seconds_of(45), None);
        assert_eq!(stepped.fired().len(), 1, "at its own time");
    }

    /// Up to a cut the value is the key before's, so the key added there arrives as a line and holds it: no cut of
    /// its own to throw the picture's history away. Elsewhere it arrives as the stretch it splits did.
    #[test]
    fn a_key_added_before_a_cut_holds_the_shot_before_it() {
        let document = focused();
        let planned = added(&document, &Lane::Camera, 170, None).expect("a key");
        let key = &planned.after.camera.as_ref().expect("a camera").keys[2];
        let before = &document.camera.as_ref().expect("a camera").keys[1];
        assert_eq!((key.ease, key.eye, key.fov_degrees), (Ease::Linear, before.eye, before.fov_degrees));
        let smooth = added(&document, &Lane::Camera, 100, None).expect("a key");
        assert_eq!(smooth.after.camera.as_ref().expect("a camera").keys[1].ease, Ease::Smooth);
    }

    /// Focus where the shot has none is the lane's default, on the camera key at the playhead or a new one, and a
    /// key that has focus takes no more. Removing a focus key takes its focus, not its camera key.
    #[test]
    fn focus_is_added_where_there_is_none_and_removed_from_its_key() {
        let document = cutscene();
        let on_key = added(&document, &Lane::Focus, 150, None).expect("focus on the key at 2.5 s");
        assert!(matches!(on_key.writes[..], [Write::Set { .. }]), "{:?}", on_key.writes);
        let camera = on_key.after.camera.as_ref().expect("a camera");
        assert_eq!(camera.keys.len(), 3);
        assert_eq!(camera.keys[1].focus, Some(default_focus(&camera.keys[1])));
        assert_eq!(Lane::Focus.keys(&on_key.after), [(1, When::At(2.5))]);
        let again = added(&on_key.after, &Lane::Focus, 150, None).unwrap_err();
        assert!(again.contains("has focus already"), "{again}");
        let between = added(&document, &Lane::Focus, 60, None).expect("a new key");
        assert!(matches!(between.writes[..], [Write::Insert { at: 1, .. }]), "{:?}", between.writes);

        let taken = removed(&on_key.after, &KeyRef { lane: Lane::Focus, index: 1 }).expect("removed");
        assert_eq!(taken.after, document, "the key stays, without its focus");
        let none = removed(&document, &KeyRef { lane: Lane::Focus, index: 0 }).unwrap_err();
        assert!(none.contains("has no focus"), "{none}");
    }

    /// "Camera key from view" (M6 T16b) on the key at 3 s writes its eye, look-at and field of view a number at a
    /// time and keeps its roll, ease and focus; between keys it adds one that holds the lane's roll and ease there,
    /// with the view's three. Played to that key's time, the shot is the view's.
    #[test]
    fn a_key_from_view_replaces_the_keys_shot_or_adds_one() {
        let document = focused();
        let view = View { eye: [0.25, 1.75, -2.5], look_at: [0.1, 1.3, 0.2], fov_degrees: 33.5 };
        let on_key = from_view(&document, 180, &view).expect("the key at 3 s");
        let literals: Vec<(String, String)> = on_key
            .writes
            .iter()
            .map(|write| match write {
                Write::Literal { path, literal } => (path.clone(), literal.clone()),
                other => panic!("only numbers: {other:?}"),
            })
            .collect();
        let expected: Vec<(String, String)> = [
            ("eye[0]", "0.25"),
            ("eye[1]", "1.75"),
            ("eye[2]", "-2.5"),
            ("look_at[0]", "0.1"),
            ("look_at[1]", "1.3"),
            ("look_at[2]", "0.2"),
            ("fov_degrees", "33.5"),
        ]
        .map(|(path, literal)| (format!("camera?.keys[2].{path}"), literal.to_owned()))
        .into();
        assert_eq!(literals, expected);
        let (before, after) =
            (&document.camera.as_ref().unwrap().keys[2], &on_key.after.camera.as_ref().unwrap().keys[2]);
        assert_eq!(
            (after.at, after.roll_degrees, after.ease, &after.focus),
            (before.at, 4.0, Ease::Cut, &before.focus)
        );
        assert_eq!((after.eye, after.look_at, after.fov_degrees), (view.eye, view.look_at, view.fov_degrees));

        let between = from_view(&document, 100, &view).expect("a new key");
        assert!(matches!(between.writes[..], [Write::Insert { at: 1, .. }]), "{:?}", between.writes);
        let held = held_shot(&document, 100).expect("a shot");
        let added = &between.after.camera.as_ref().unwrap().keys[1];
        assert_eq!(
            *added,
            CameraKey { eye: view.eye, look_at: view.look_at, fov_degrees: view.fov_degrees, ..held }
        );
        let mut player =
            TimelinePlayer::new(Arc::new(between.after.cook().expect("it cooks")), Origin::default());
        player.advance(seconds_of(100), None);
        let shot = player.shot().expect("a shot");
        assert!(shot.eye.distance(Vec3::from(view.eye)) < 1e-5, "{:?}", shot.eye);
        assert!((shot.fov_y - view.fov_degrees.to_radians()).abs() < 1e-6);

        let nothing = View { eye: [f32::NAN, 0.0, 0.0], ..view };
        assert!(from_view(&document, 100, &nothing).unwrap_err().contains("must be numbers"));
    }

    /// A target's drag writes only the numbers of its field that change: a look-at's or a point's axes, a
    /// distance's one number; a focus on a role has no target.
    #[test]
    fn a_target_writes_only_what_moved_of_its_field() {
        let document = aimed("Point((0.0, 1.0, 0.0))", "Distance(5.0)");
        let keys = &document.camera.as_ref().unwrap().keys;
        assert_eq!(Target::of(&keys[0]), [Target::LookAt, Target::FocusPoint]);
        assert_eq!(Target::of(&keys[1]), [Target::LookAt, Target::FocusDistance]);
        assert_eq!(Target::of(&focused().camera.unwrap().keys[0]), [Target::LookAt]);
        let pair = |path: &str, value: &str| (path.to_owned(), value.to_owned());
        assert_eq!(
            Target::LookAt.writes(&keys[0], 0, [0.5, 1.4, 0.0]),
            [pair("camera?.keys[0].look_at[0]", "0.5")]
        );
        assert_eq!(
            Target::FocusPoint.writes(&keys[0], 0, [0.0, 1.25, -0.5]),
            [
                pair("camera?.keys[0].focus?.on[0][1]", "1.25"),
                pair("camera?.keys[0].focus?.on[0][2]", "-0.5")
            ]
        );
        assert_eq!(
            Target::FocusDistance.writes(&keys[1], 1, [3.5, 0.0, 0.0]),
            [pair("camera?.keys[1].focus?.on[0]", "3.5")]
        );
        assert!(Target::FocusDistance.writes(&keys[1], 1, [5.0, 0.0, 0.0]).is_empty());
        assert!(Target::FocusPoint.writes(&keys[1], 1, [1.0, 1.0, 1.0]).is_empty(), "not its focus");
    }

    /// A target dragged past what the timeline's check takes writes the nearest it takes: a distance pulled to the
    /// eye or behind it 5 cm in front of it, one pushed out to the focus's range, a point to within the bound on a
    /// coordinate. Written, the timeline still checks and cooks.
    #[test]
    fn a_target_dragged_past_what_the_timeline_takes_is_held_to_it() {
        let mut document = aimed("Point((0.0, 1.0, 0.0))", "Distance(5.0)");
        let keys = document.camera.as_ref().unwrap().keys.clone();
        let number =
            |writes: &[(String, String)], at: usize| -> f32 { writes[at].1.parse().expect("a number") };
        let behind = Target::FocusDistance.writes(&keys[1], 1, [-2.0, 0.0, 0.0]);
        assert_eq!(behind[0].0, "camera?.keys[1].focus?.on[0]");
        assert_eq!(number(&behind, 0), Target::NEAREST_FOCUS);
        let beyond = Target::FocusDistance.writes(&keys[1], 1, [1e9, 0.0, 0.0]);
        assert_eq!(number(&beyond, 0), MAX_FOCUS_RANGE);
        let point = Target::FocusPoint.writes(&keys[0], 0, [2e7, 1.0, f32::NEG_INFINITY]);
        assert_eq!(point.len(), 2, "{point:?}");
        assert_eq!((number(&point, 0), number(&point, 1)), (MAX_COORDINATE, -MAX_COORDINATE));
        let look = Target::LookAt.writes(&keys[1], 1, [0.0, -3e9, 0.0]);
        assert!(look.iter().all(|(_, literal)| literal.parse::<f32>().unwrap().abs() <= MAX_COORDINATE));
        // A look-at dragged onto the eye, within the millimetre the check refuses, stays; one just past it moves.
        let eye = keys[1].eye;
        assert!(Target::LookAt.writes(&keys[1], 1, [eye[0], eye[1], eye[2] + 5e-4]).is_empty());
        let near = Target::LookAt.writes(&keys[1], 1, [eye[0], eye[1], eye[2] + 2e-3]);
        assert!(!near.is_empty());

        let camera = document.camera.as_mut().unwrap();
        camera.keys[1].focus.as_mut().unwrap().on = FocusOn::Distance(number(&behind, 0));
        camera.keys[0].focus.as_mut().unwrap().on =
            FocusOn::Point([number(&point, 0), 1.0, number(&point, 1)]);
        document.check().expect("it checks");
        document.cook().expect("it cooks");
        let camera = document.camera.as_mut().unwrap();
        camera.keys[1].focus.as_mut().unwrap().on = FocusOn::Distance(number(&beyond, 0));
        document.check().expect("it checks at the far end too");
        let camera = document.camera.as_mut().unwrap();
        for (path, literal) in &near {
            let axis: usize = path[path.len() - 2..path.len() - 1].parse().expect("an axis");
            camera.keys[1].look_at[axis] = literal.parse().expect("a number");
        }
        document.check().expect("it checks with its look-at 2 mm from its eye");
    }

    /// Piloting starts from the key on the playhead's frame, as it is (M6 T16b), even at a time off a whole frame,
    /// where the shot the lane holds at the frame's time has moved on from it; off any key, from the shot the lane
    /// holds. A key from that key's own numbers rewrites nothing of it.
    #[test]
    fn the_pilot_starts_from_the_frames_own_key() {
        let text = CUTSCENE.replacen("(at: 2.5, eye:", "(at: 2.48, eye:", 1).replacen(
            "ease: Cut)",
            "ease: Linear)",
            1,
        );
        let document = TimelineDocument::from_ron(&text).expect("it reads");
        let key = document.camera.as_ref().unwrap().keys[1].clone();
        assert_eq!(frame_of(key.at), 149);
        let start = pilot_start(&document, 149).expect("a key");
        assert_eq!(start, key);
        let held = held_shot(&document, 149).expect("a shot");
        assert!(Vec3::from(held.eye).distance(Vec3::from(key.eye)) > 0.01, "{held:?}");
        assert_eq!(pilot_start(&document, 100), held_shot(&document, 100));

        let view = View { eye: key.eye, look_at: key.look_at, fov_degrees: key.fov_degrees };
        let written = from_view(&document, 149, &view).expect("the key on frame 149");
        assert_eq!(written.after, document, "nothing of it changes");
    }

    /// A key from view keeps the key's field of view, to the bit, where the view's is the key's within 1e-5°, as a
    /// camera's projection can give 30 back an `f32` off: it writes no number nobody changed.
    #[test]
    fn a_key_from_view_keeps_a_field_of_view_its_view_rounds() {
        let document = focused();
        let key = document.camera.as_ref().unwrap().keys[2].clone();
        let view = View {
            eye: [0.25, 1.75, -2.5],
            look_at: [0.1, 1.3, 0.2],
            fov_degrees: f32::from_bits(key.fov_degrees.to_bits() + 1),
        };
        assert_ne!(view.fov_degrees.to_bits(), key.fov_degrees.to_bits());
        let on_key = from_view(&document, 180, &view).expect("the key at 3 s");
        let paths: Vec<String> = on_key
            .writes
            .iter()
            .map(|write| match write {
                Write::Literal { path, .. } => path.clone(),
                other => panic!("only numbers: {other:?}"),
            })
            .collect();
        assert_eq!(paths.len(), 6, "{paths:?}");
        assert!(paths.iter().all(|path| !path.ends_with("fov_degrees")), "{paths:?}");
        let after = &on_key.after.camera.as_ref().unwrap().keys[2];
        assert_eq!(after.fov_degrees.to_bits(), key.fov_degrees.to_bits());

        let held = held_shot(&document, 100).expect("a shot");
        let near = View { fov_degrees: f32::from_bits(held.fov_degrees.to_bits() + 1), ..view };
        assert_ne!(near.fov_degrees.to_bits(), held.fov_degrees.to_bits());
        let between = from_view(&document, 100, &near).expect("a new key");
        let added = &between.after.camera.as_ref().unwrap().keys[1];
        assert_eq!(added.fov_degrees.to_bits(), held.fov_degrees.to_bits(), "{held:?}");
    }

    /// A drag writes only the key's time, snapped to frames: a span's two ends by the same frames.
    #[test]
    fn a_drag_writes_only_the_time() {
        let document = cutscene();
        let literals = |planned: Planned| -> Vec<(String, String)> {
            planned
                .writes
                .into_iter()
                .map(|write| match write {
                    Write::Literal { path, literal } => (path, literal),
                    other => panic!("only times: {other:?}"),
                })
                .collect()
        };
        let camera = moved(&document, &KeyRef { lane: Lane::Camera, index: 1 }, 120).expect("moved");
        assert_eq!(literals(camera), [("camera?.keys[1].at".to_owned(), "2.0".to_owned())]);
        let play =
            moved(&document, &KeyRef { lane: Lane::Plays("hero".to_owned()), index: 0 }, 36).expect("moved");
        assert_eq!(
            literals(play),
            [
                ("characters[0].plays[0].from".to_owned(), "0.6".to_owned()),
                ("characters[0].plays[0].to".to_owned(), "2.1".to_owned()),
            ]
        );
        let line = moved(&document, &KeyRef { lane: Lane::Subtitles, index: 1 }, 210).expect("moved");
        assert_eq!((line.after.subtitles[1].from, line.after.subtitles[1].to), (3.5, 5.5));
    }

    /// A key keeps its place in its lane: onto or past a neighbour is refused, but a cue may land on its
    /// neighbour's time; a span may touch its neighbour, and nothing goes past the end.
    #[test]
    fn a_drag_onto_or_past_a_neighbour_is_refused() {
        let document = cutscene();
        let camera = KeyRef { lane: Lane::Camera, index: 1 };
        for frame in [0, 180, 200] {
            let why = moved(&document, &camera, frame).unwrap_err();
            assert!(why.contains("a key keeps its place in its lane"), "{why}");
        }
        assert!(moved(&document, &camera, 179).is_ok());
        assert!(moved(&document, &camera, 150).unwrap_err().contains("at that frame already"));

        let cue = KeyRef { lane: Lane::Cues, index: 1 };
        assert!(moved(&document, &cue, 60).is_ok(), "onto its neighbour's time");
        assert!(moved(&document, &cue, 59).is_err(), "past it");

        let line = KeyRef { lane: Lane::Subtitles, index: 0 };
        assert!(moved(&document, &line, 0).is_ok());
        assert!(moved(&document, &line, 61).unwrap_err().contains("a key keeps its place"));
        let last = KeyRef { lane: Lane::Subtitles, index: 1 };
        assert!(moved(&document, &last, 240).is_ok(), "to the end");
        assert!(moved(&document, &last, 241).unwrap_err().contains("past the timeline's end"));
    }

    /// Named lanes take their names: a face a VRM 1.0 preset, any of the 18, at full weight and the default blend;
    /// a subtitle its key, for up to two seconds and never into the next line or past the end; a cue its row, on
    /// another's time if it likes.
    #[test]
    fn a_named_key_takes_its_name_and_its_lanes_defaults() {
        let document = cutscene();
        let faces = Lane::Faces("hero".to_owned());
        assert_eq!(ExpressionPreset::ALL.len(), 18);
        for preset in ExpressionPreset::ALL {
            let planned = added(&document, &faces, 120, Some(preset.name())).expect("a preset");
            let key = &planned.after.characters[0].faces[1];
            assert_eq!(
                (key.at, key.expression.as_str(), key.weight, key.blend),
                (2.0, preset.name(), 1.0, DEFAULT_FACE_BLEND)
            );
        }
        let grin = added(&document, &faces, 120, Some("grin")).unwrap_err();
        assert!(grin.contains("no VRM 1.0 expression preset"), "{grin}");
        assert!(added(&document, &faces, 120, None).unwrap_err().contains("takes a VRM 1.0"));
        assert!(added(&document, &Lane::Camera, 120, Some("a")).unwrap_err().contains("takes no name"));

        let line = added(&document, &Lane::Subtitles, 330, Some("intro-third-line")).expect("a line");
        let third = SubtitleKey { from: 5.5, to: 6.0, key: "intro-third-line".to_owned(), speaker: None };
        assert_eq!(line.after.subtitles[2], third);
        let inside = added(&document, &Lane::Subtitles, 120, Some("intro-third-line")).unwrap_err();
        assert!(inside.contains("inside the one before"), "{inside}");
        let text = added(&document, &Lane::Subtitles, 330, Some("Hello!")).unwrap_err();
        assert!(text.contains("no localization key"), "{text}");
        let cue = added(&document, &Lane::Cues, 60, Some("bell")).expect("a cue on another's time");
        assert_eq!(cue.after.cues[1], CueKey { at: 1.0, cue: "bell".to_owned(), place: None });
    }

    /// M6 A23: a character's face lanes: a row to start a curve by its preset, a row a curve, and the face clips as
    /// spans. A preset starts its curve as two keys at full weight, a span apart; another key holds the weight the
    /// curve has there, as the player samples it; a drag writes the key's time; one of a curve's last two keys
    /// removed takes the curve; and a face clip is placed as a play is.
    #[test]
    fn a_face_curve_is_started_keyed_dragged_and_eased_and_a_face_clip_placed() {
        let document = cutscene();
        let (curves, happy) =
            (Lane::Curves("hero".to_owned()), Lane::Curve("hero".to_owned(), "happy".to_owned()));
        let lanes = Lane::of(&document);
        assert!(lanes.contains(&curves) && !lanes.contains(&happy), "no curve yet");
        assert!(curves.keys(&document).is_empty());
        let grin = added(&document, &curves, 60, Some("grin")).unwrap_err();
        assert!(grin.contains("no VRM 1.0 expression preset"), "{grin}");

        let started = added(&document, &curves, 60, Some("happy")).expect("a curve");
        assert!(
            matches!(&started.writes[..], [Write::Insert { list, at: 0, .. }] if list == "characters[0].curves")
        );
        let curve = &started.after.characters[0].curves[0];
        let full = |at| ScalarKey { at, value: 1.0, ease: Ease::Linear };
        assert_eq!((curve.expression.as_str(), &curve.keys[..]), ("happy", &[full(1.0), full(3.0)][..]));
        let near_the_end =
            added(&document, &curves, frame_of(document.length) - 30, Some("sad")).expect("a curve");
        let sad = &near_the_end.after.characters[0].curves[0].keys;
        assert_eq!(sad[1].at, document.length, "up to the timeline's end");
        assert!(
            added(&document, &curves, frame_of(document.length), Some("sad"))
                .unwrap_err()
                .contains("no room")
        );
        let mut document = started.after;
        assert!(Lane::of(&document).contains(&happy));
        document.characters[0].curves[0].keys[1].value = 0.0;
        let held = added(&document, &happy, 120, None).expect("a key that holds");
        let by_preset = added(&document, &curves, 120, Some("happy")).expect("a key, by the preset");
        assert_eq!(
            format!("{:?}", by_preset.writes),
            format!("{:?}", held.writes),
            "as on the curve's own lane"
        );
        assert!(
            matches!(&held.writes[..], [Write::Insert { list, at: 1, .. }] if list == "characters[0].curves[0].keys")
        );
        let key = held.after.characters[0].curves[0].keys[1];
        let mut player = TimelinePlayer::new(Arc::new(document.cook().unwrap()), Origin::default());
        player.advance(2.0, None);
        let sampled = player.character(Name::new("hero")).unwrap().curves[0].unwrap().weight;
        assert_eq!(
            (key.at, key.value.to_bits()),
            (2.0, sampled.to_bits()),
            "the weight it holds, to the bit"
        );

        let dragged = moved(&document, &KeyRef { lane: happy.clone(), index: 1 }, 150).expect("a drag");
        assert!(
            matches!(&dragged.writes[..], [Write::Literal { path, literal }] if path == "characters[0].curves[0].keys[1].at" && literal == "2.5")
        );
        assert!(
            moved(&document, &KeyRef { lane: happy.clone(), index: 1 }, 60)
                .unwrap_err()
                .contains("keeps its place")
        );
        let key = KeyRef { lane: happy.clone(), index: 1 };
        assert_eq!(ease_path(&document, &key).as_deref(), Ok("characters[0].curves[0].keys[1].ease"));
        assert_eq!(ease_of(&document, &key), Some(Ease::Linear));
        assert!(ease_path(&document, &KeyRef { lane: Lane::Faces("hero".to_owned()), index: 0 }).is_err());

        let one_of_three =
            removed(&held.after, &KeyRef { lane: happy.clone(), index: 1 }).expect("one of three");
        assert!(
            matches!(&one_of_three.writes[..], [Write::Remove { path }] if path == "characters[0].curves[0].keys[1]")
        );
        let last =
            removed(&document, &KeyRef { lane: happy.clone(), index: 0 }).expect("one of the last two");
        assert!(matches!(&last.writes[..], [Write::Remove { path }] if path == "characters[0].curves[0]"));
        assert!(last.after.characters[0].curves.is_empty());

        let clips = Lane::FaceClips("hero".to_owned());
        assert!(
            added(&document, &clips, 90, None).unwrap_err().contains("a face clip of the character's graph")
        );
        let placed = added(&document, &clips, 90, Some("wince")).expect("a span");
        let span = &placed.after.characters[0].face_clips[0];
        assert_eq!((span.clip.as_str(), span.from, span.to), ("wince", 1.5, 3.5));
        let spanned = moved(&placed.after, &KeyRef { lane: clips, index: 0 }, 96).expect("both ends");
        assert_eq!(spanned.after.characters[0].face_clips[0].from, 1.6);
    }

    /// M7 Q1: a hold of the same people has one lane, however often they take it. The holds' lane starts one by its name and its
    /// people, for a span or up to where they take it again; a drag goes no further than where its neighbour begins,
    /// whoever's that is, and may go over it; and a hold the document refuses is refused with what it says.
    #[test]
    fn a_hold_is_started_by_its_people_dragged_and_removed() {
        let document = TimelineDocument::from_ron(include_str!(
            "../../../crates/sapphire_timeline/test_content/holds.timeline.ron"
        ))
        .expect("it reads");
        let hold = |hold: &str, who: [&str; 2]| Lane::Hold(hold.to_owned(), who.map(str::to_owned).into());
        let shake = hold("handshake", ["porter", "guest"]);
        let shoulder = hold("hand_on_shoulder", ["guest", "child"]);
        let lanes = Lane::of(&document);
        let holds = [Lane::Holds, shake.clone(), shoulder.clone(), Lane::Cues, Lane::Subtitles];
        assert_eq!(lanes[lanes.len() - 5..], holds, "a lane a hold, however often it's taken");
        assert_eq!(shake.label(), "handshake: porter, guest");
        assert_eq!(shake.keys(&document), [(0, When::Span(1.0, 3.0)), (2, When::Span(4.0, 5.0))]);

        let writes = |planned: &Planned| format!("{:?}", planned.writes);
        let named = added(&document, &Lane::Holds, 195, Some("handshake: porter,guest")).expect("a hold");
        assert!(matches!(&named.writes[..], [Write::Insert { list, at: 2, .. }] if list == "holds"));
        let span = &named.after.holds[2];
        assert_eq!((span.from, span.to), (3.25, 4.0), "up to where they take it again");
        assert_eq!(named.selected, Some(KeyRef { lane: shake.clone(), index: 2 }));
        let on_its_lane = added(&document, &shake, 195, None).expect("the same");
        assert_eq!(writes(&on_its_lane), writes(&named));
        let over = added(&document, &Lane::Holds, 60, Some("hug: child, guest")).expect("over the handshake");
        assert_eq!(
            (over.after.holds[1].from, over.after.holds[1].to),
            (1.0, 3.0),
            "after the one at its time"
        );

        for (frame, name, why) in [
            (60, "handshake", "write `handshake: hero, foe`"),
            (90, "handshake: porter, guest", "inside the one before it"),
            (60, "handshake: porter, cook", "`holds[1].who[1]`"),
        ] {
            let refused = added(&document, &Lane::Holds, frame, Some(name)).unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
        assert!(added(&document, &Lane::Holds, 60, None).unwrap_err().contains("a hold of the book and who"));

        let key = |lane: &Lane, index| KeyRef { lane: lane.clone(), index };
        let dragged = moved(&document, &key(&shoulder, 1), 60).expect("to where the handshake begins");
        assert_eq!((dragged.after.holds[1].from, dragged.after.holds[1].to), (1.0, 4.0));
        assert!(moved(&document, &key(&shoulder, 1), 59).unwrap_err().contains("past the key before it"));
        let twice = moved(&document, &key(&shake, 0), 121).unwrap_err();
        assert!(twice.contains("past the key after it"), "{twice}");
        let other = moved(&document, &key(&shake, 1), 130).unwrap_err();
        assert_eq!(other, "holds[1] is no handshake: porter, guest");
        assert_eq!(removed(&document, &key(&shake, 1)).unwrap_err(), other);

        let gone = removed(&document, &key(&shoulder, 1)).expect("removed");
        assert!(matches!(&gone.writes[..], [Write::Remove { path }] if path == "holds[1]"));
        assert!(!Lane::of(&gone.after).contains(&shoulder), "and its lane with it");
        assert!(ease_path(&document, &key(&shake, 0)).is_err());
    }

    /// Removing a key is refused where the document's own check would be (a post track's last key, which must end
    /// on 0), and a timeline that doesn't check takes no key edits.
    #[test]
    fn a_remove_the_document_refuses_is_refused() {
        let document = cutscene();
        let post = KeyRef { lane: Lane::Post(PostParameter::Exposure), index: 2 };
        let why = removed(&document, &post).unwrap_err();
        assert!(why.contains("post[0].keys[1].value"), "{why}");
        let face =
            removed(&document, &KeyRef { lane: Lane::Faces("hero".to_owned()), index: 0 }).expect("removed");
        assert!(matches!(&face.writes[..], [Write::Remove { path }] if path == "characters[0].faces[0]"));
        let mut broken = document;
        broken.length = -1.0;
        assert!(removed(&broken, &post).unwrap_err().contains("wait for Properties"));
    }
}
