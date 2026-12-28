//! Scores (`.score.ron` documents, cooked to `.sscore`; M3 A1, spec §5.15): music as segments, each a loop of
//! stems that play together; which of a segment's stems play in each phase of a fight; how one segment moves to
//! another; and how loud each stem is along an intensity the game sets.
//!
//! ```ron
//! (
//!     type: "sapphire::assets::Score",
//!     version: 3,
//!     data: (
//!         tempo_bpm: 120.0,
//!         beats_per_bar: 4,
//!         segments: [
//!             // Every stem of a segment is exactly its bars long, and they loop together.
//!             (name: "calm", bars: 4, stems: [(name: "pad", sound: "4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c")]),
//!             (name: "fight", bars: 2, stems: [
//!                 (name: "pad", sound: "0e1f2a3b-4c5d-4e6f-8a9b-0c1d2e3f4a5b"),
//!                 // Louder the harder the fight: decibels on its level along the score's intensity.
//!                 (name: "drums", sound: "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d",
//!                     intensity: [(at: 0.0, value: -12.0), (at: 1.0, value: 0.0)]),
//!             ]),
//!         ],
//!         // By the names a game gives its phases: an encounter's are `waiting`, `running` and `cleared`.
//!         phases: [
//!             (name: "waiting", segment: "calm", play: ["pad"]),
//!             (name: "running", segment: "fight", play: ["pad", "drums"]),
//!         ],
//!         // Into the fight on the next beat with a hit, back to calm on the next bar.
//!         transitions: [
//!             (from: "calm", to: "fight", on: Beat, stinger: Some("2b3c4d5e-6f7a-4b8c-9d0e-1f2a3b4c5d6e")),
//!         ],
//!         intensity: Some((on: "intensity", default: 0.0)),
//!         fade_beats: 2.0,
//!         volume_db: -6.0,
//!     ),
//! )
//! ```
//!
//! A phase change within a segment lands on the segment's next bar, where the stems it starts fade in and those it
//! ends fade out, over `fade_beats`. A change to a phase of another segment is a transition: on the next bar or beat
//! of the segment playing, the new segment's stems start from their first frame, the old segment's fade out over
//! the transition's beats, and its stinger, a cue, starts on the same line. A pair of segments no transition names
//! moves on the bar, with no stinger, over `fade_beats`. A stem's `intensity` curve adds its decibels as the
//! parameter moves; a score names its parameter once.
//!
//! How far the music goes down under a voice line is the mix's ([`Mix`](crate::mix::Mix)'s ducking rules), not the
//! score's. Playing it, and holding stems to their bars, is `sapphire_audio`'s; the cook checks that each stem is a
//! sound of its segment's whole bars and each stinger a cue. The cooked form is the same type, so a score loads as
//! an asset whose dependencies are its stems' sounds and its stingers' cues.

use bevy_reflect::{Reflect, ReflectDeserialize, ReflectSerialize};
use sapphire_reflect::{Decoder, TypePath, VersionError, Versioned};
use sapphire_serialize::DocumentError;
use sapphire_serialize::cooked::{AlignedVec, CookedError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::AssetId;
use crate::cue::{CurvePoint, MAX_CURVE_POINTS, MAX_VOLUME_DB, SILENCE_DB};

/// Conventional file extension for cooked scores.
pub const SCORE_EXTENSION: &str = "sscore";

/// The most stems a segment may have: a mixer plays every one all the time, most of them silent.
pub const MAX_STEMS: usize = 8;

/// The most segments a score may have (M6 U9).
pub const MAX_SEGMENTS: usize = 8;

/// The most phases a score may name.
pub const MAX_PHASES: usize = 16;

/// The most transitions a score may name (M6 U9): one each way between every pair of its segments would be 56.
pub const MAX_TRANSITIONS: usize = 32;

/// The tempos a score may have, in beats a minute.
const TEMPO_RANGE: std::ops::RangeInclusive<f32> = 30.0..=300.0;

/// The most beats in a bar.
const MAX_BEATS_PER_BAR: u32 = 16;

/// The most bars a loop may be: a stem is decoded into memory whole.
const MAX_BARS: u32 = 64;

/// The name a version 2 score's one loop reads as (M6 U9).
pub const ONE_SEGMENT: &str = "main";

/// A score. See the [module docs](self).
#[derive(
    Reflect,
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[rkyv(derive(Debug))]
#[serde(deny_unknown_fields)]
#[type_path = "sapphire::assets"]
pub struct Score {
    /// Beats a minute, every segment's.
    pub tempo_bpm: f32,
    /// Beats in a bar: where a phase change may land.
    pub beats_per_bar: u32,
    /// The loops it moves between: at least one. A score starts at its phase's.
    pub segments: Vec<Segment>,
    /// Which segment and which of its stems play in each phase: at least one.
    pub phases: Vec<Phase>,
    /// How one segment moves to another (M6 U9), at most one for each pair: a pair none names moves on the bar,
    /// with no stinger, over [`Self::fade_beats`].
    #[serde(default)]
    pub transitions: Vec<Transition>,
    /// The parameter the stems' [`Stem::intensity`] curves read (M6 U9): none, and no stem may have one.
    #[serde(default)]
    pub intensity: Option<Intensity>,
    /// How long a stem takes to come in or go, from the bar a change lands on, in beats; and a transition's that
    /// names none.
    #[serde(default = "one_beat")]
    pub fade_beats: f32,
    /// The whole score's gain, in decibels.
    #[serde(default)]
    pub volume_db: f32,
}

fn one_beat() -> f32 {
    1.0
}

impl Versioned for Score {
    /// Version 3 (M6 U9) makes a score segments, each its own loop of its own stems, with transitions between
    /// them, stingers on them and an intensity the stems' levels follow; a version 2 score reads as one segment,
    /// [`ONE_SEGMENT`], playing as it did. Version 2 (M6 U2) moved how far the music goes down under a voice
    /// line, `duck_db`, into the mix's ducking rules ([`Mix`](crate::mix::Mix)).
    const VERSION: u32 = 3;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            1 => data.decode::<older::ScoreV1>().map(Into::into).map_err(VersionError::Decode),
            2 => data.decode::<older::ScoreV2>().map(Into::into).map_err(VersionError::Decode),
            found => Err(VersionError::TooOld { found, oldest: 1 }),
        }
    }
}

/// Versions 1 (M3 A1) and 2 (M6 U2), as their documents read: one loop of stems, and phases naming its stems.
/// Version 1 had the duck, which is refused by its field as it's read (fixed after M6 U2's review: a version 1 score
/// was refused as too old, naming nothing). A score without one reads as it is: what takes the music down under a
/// line is the mix's now, whatever the score says.
mod older {
    use serde::Deserialize;
    use serde::de::{Error, IgnoredAny};

    use super::{ONE_SEGMENT, Segment, one_beat};
    use crate::AssetId;

    /// Why an older score with a duck doesn't read.
    const NO_DUCK: &str = "a score's `duck_db` is gone since version 2: the mix's ducking rules take the music \
                           down under a line";

    /// An older score's duck, which must be none.
    fn no_duck<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<(), D::Error> {
        let _: IgnoredAny = IgnoredAny::deserialize(deserializer)?;
        Err(D::Error::custom(NO_DUCK))
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct StemV2 {
        name: String,
        sound: AssetId,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct PhaseV2 {
        name: String,
        play: Vec<String>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct ScoreV2 {
        tempo_bpm: f32,
        beats_per_bar: u32,
        bars: u32,
        stems: Vec<StemV2>,
        phases: Vec<PhaseV2>,
        #[serde(default = "one_beat")]
        fade_beats: f32,
        #[serde(default)]
        volume_db: f32,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct ScoreV1 {
        tempo_bpm: f32,
        beats_per_bar: u32,
        bars: u32,
        stems: Vec<StemV2>,
        phases: Vec<PhaseV2>,
        #[serde(default = "one_beat")]
        fade_beats: f32,
        #[serde(default)]
        volume_db: f32,
        #[serde(default, deserialize_with = "no_duck")]
        #[expect(dead_code, reason = "read only to refuse one")]
        duck_db: (),
    }

    impl From<ScoreV2> for super::Score {
        fn from(
            ScoreV2 { tempo_bpm, beats_per_bar, bars, stems, phases, fade_beats, volume_db }: ScoreV2,
        ) -> Self {
            let stems = stems
                .into_iter()
                .map(|StemV2 { name, sound }| super::Stem { name, sound, intensity: Vec::new() })
                .collect();
            Self {
                tempo_bpm,
                beats_per_bar,
                segments: vec![Segment { name: ONE_SEGMENT.to_owned(), bars, stems }],
                phases: phases
                    .into_iter()
                    .map(|PhaseV2 { name, play }| super::Phase {
                        name,
                        segment: ONE_SEGMENT.to_owned(),
                        play,
                    })
                    .collect(),
                transitions: Vec::new(),
                intensity: None,
                fade_beats,
                volume_db,
            }
        }
    }

    impl From<ScoreV1> for super::Score {
        fn from(
            ScoreV1 { tempo_bpm, beats_per_bar, bars, stems, phases, fade_beats, volume_db, .. }: ScoreV1,
        ) -> Self {
            ScoreV2 { tempo_bpm, beats_per_bar, bars, stems, phases, fade_beats, volume_db }.into()
        }
    }
}

/// One of a score's segments (M6 U9): a loop of stems that play together, as a version 2 score was whole.
#[derive(
    Reflect,
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[rkyv(derive(Debug))]
#[serde(deny_unknown_fields)]
pub struct Segment {
    /// What phases and transitions call it.
    pub name: String,
    /// The loop's length in bars, which every stem of it is.
    pub bars: u32,
    /// What plays together: 1 to [`MAX_STEMS`].
    pub stems: Vec<Stem>,
}

impl Segment {
    /// The stem called `name`, by its place in [`Self::stems`].
    pub fn stem(&self, name: &str) -> Option<usize> {
        self.stems.iter().position(|stem| stem.name == name)
    }
}

/// One of a segment's stems.
#[derive(
    Reflect,
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[rkyv(derive(Debug))]
#[serde(deny_unknown_fields)]
pub struct Stem {
    /// What phases call it.
    pub name: String,
    /// The sound, by asset ID: the segment's loop exactly.
    pub sound: AssetId,
    /// Decibels on its level along the score's [`Intensity`] (M6 U9), as a cue's volume curve reads its parameter:
    /// straight between points, lowest `at` first, flat past the ends, each value from [`SILENCE_DB`],
    /// which is silent whatever the score's volume, to [`MAX_VOLUME_DB`]. None leaves it as the phase has it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intensity: Vec<CurvePoint>,
}

/// One of a score's phases.
#[derive(
    Reflect,
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[rkyv(derive(Debug))]
#[serde(deny_unknown_fields)]
pub struct Phase {
    /// What a game calls it.
    pub name: String,
    /// The segment it plays, by name (M6 U9).
    pub segment: String,
    /// The segment's stems that play in it, by name. The rest are silent.
    pub play: Vec<String>,
}

/// How one segment moves to another (M6 U9).
#[derive(
    Reflect,
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[rkyv(derive(Debug))]
#[serde(deny_unknown_fields)]
pub struct Transition {
    /// The segment it leaves, by name.
    pub from: String,
    /// The segment it enters, by name: another.
    pub to: String,
    /// The line it lands on: the next bar or beat of `from`, as it plays.
    #[serde(default)]
    pub on: Boundary,
    /// A cue, by asset ID, that starts on the line: a hit that marks the move.
    #[serde(default)]
    pub stinger: Option<AssetId>,
    /// How long `from`'s stems take to go, from the line, in beats: none takes the score's
    /// [`fade_beats`](Score::fade_beats).
    #[serde(default)]
    pub fade_beats: Option<f32>,
}

/// Where a [`Transition`] lands.
#[derive(
    Reflect,
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[rkyv(derive(Debug))]
pub enum Boundary {
    /// The next bar line of the segment playing.
    #[default]
    Bar,
    /// The next beat.
    Beat,
}

/// The parameter a score's stems' levels follow (M6 U9).
#[derive(
    Reflect,
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[reflect(Serialize, Deserialize)]
#[rkyv(derive(Debug))]
#[serde(deny_unknown_fields)]
pub struct Intensity {
    /// Its name: a number among the game's frame parameters (`sapphire_audio`'s `AudioFrame::parameters`).
    pub on: String,
    /// Its value when the game gives none.
    #[serde(default)]
    pub default: f32,
}

/// What's wrong with a score or a voice-line document, said as a cue's errors say it.
#[derive(Debug, thiserror::Error)]
pub enum DocumentProblem {
    /// The document isn't one of these at all: the wrong type or a version out of reach.
    #[error(transparent)]
    Document(Box<DocumentError>),
    /// Malformed RON, or a value of the wrong kind. `text` is the document's own line, which names
    /// the field.
    #[error("line {line}, column {column}: {message}: `{text}`")]
    Malformed { line: usize, column: usize, message: String, text: String },
    /// A value that parsed but can't be played.
    #[error("`{field}`: {problem}")]
    Field { field: &'static str, problem: String },
}

/// Reads a document, saying where it's malformed by its own line.
pub(crate) fn read_document<T: Versioned + DeserializeOwned + TypePath>(
    text: &str,
) -> Result<T, DocumentProblem> {
    sapphire_serialize::from_ron::<T>(text).map_err(|error| match error {
        DocumentError::Parse(spanned) => {
            let (line, column, quoted) = sapphire_serialize::document::parse_location(text, &spanned);
            DocumentProblem::Malformed {
                line,
                column,
                message: spanned.code.to_string(),
                text: quoted.to_owned(),
            }
        }
        other => DocumentProblem::Document(Box::new(other)),
    })
}

/// A score that can't be read.
#[derive(Debug, thiserror::Error)]
pub enum ScoreError {
    #[error(transparent)]
    Document(#[from] DocumentProblem),
    #[error(transparent)]
    Cooked(#[from] CookedError),
}

/// Whether `name` can name something: not empty, and no space at either end.
fn named(name: &str) -> bool {
    !name.is_empty() && name.trim() == name
}

impl Score {
    /// Reads and checks a score document.
    pub fn from_document(text: &str) -> Result<Self, ScoreError> {
        let score: Self = read_document(text)?;
        score.check()?;
        Ok(score)
    }

    /// Checks that every value can be played, naming the first that can't by its field.
    pub fn check(&self) -> Result<(), DocumentProblem> {
        let field = |field, problem: String| Err(DocumentProblem::Field { field, problem });
        if !(self.tempo_bpm.is_finite() && TEMPO_RANGE.contains(&self.tempo_bpm)) {
            let (least, most) = (TEMPO_RANGE.start(), TEMPO_RANGE.end());
            return field("tempo_bpm", format!("{} isn't from {least} to {most}", self.tempo_bpm));
        }
        if !(1..=MAX_BEATS_PER_BAR).contains(&self.beats_per_bar) {
            let beats = self.beats_per_bar;
            return field("beats_per_bar", format!("{beats} isn't from 1 to {MAX_BEATS_PER_BAR}"));
        }
        if let Some(problem) = self.segments_problem() {
            return field("segments", problem);
        }
        if let Some(problem) = self.phases_problem() {
            return field("phases", problem);
        }
        if let Some(problem) = self.transitions_problem() {
            return field("transitions", problem);
        }
        if let Some(intensity) = &self.intensity {
            if !named(&intensity.on) {
                return field("intensity", format!("{:?} isn't a parameter's name", intensity.on));
            }
            if !intensity.default.is_finite() {
                return field("intensity", format!("its default {} isn't a value", intensity.default));
            }
        }
        let shortest = self.shortest_loop_beats();
        if !(self.fade_beats.is_finite() && (0.0..=shortest).contains(&self.fade_beats)) {
            let fade = self.fade_beats;
            return field("fade_beats", format!("{fade} isn't from 0 to the shortest loop's {shortest}"));
        }
        if !(self.volume_db.is_finite() && self.volume_db <= MAX_VOLUME_DB) {
            return field("volume_db", format!("{} isn't up to {MAX_VOLUME_DB}", self.volume_db));
        }
        Ok(())
    }

    /// What's wrong with the segments and their stems, if anything, by its path.
    fn segments_problem(&self) -> Option<String> {
        let count = self.segments.len();
        if !(1..=MAX_SEGMENTS).contains(&count) {
            return Some(format!("{count} segments isn't from 1 to {MAX_SEGMENTS}"));
        }
        for (index, segment) in self.segments.iter().enumerate() {
            let at = format!("segments[{index}]");
            if !named(&segment.name) {
                return Some(format!("{at}: {:?} isn't a name", segment.name));
            }
            if self.segments[..index].iter().any(|earlier| earlier.name == segment.name) {
                return Some(format!("`{}` is named twice", segment.name));
            }
            if !(1..=MAX_BARS).contains(&segment.bars) {
                return Some(format!("{at}.bars: {} isn't from 1 to {MAX_BARS}", segment.bars));
            }
            let stems = segment.stems.len();
            if !(1..=MAX_STEMS).contains(&stems) {
                return Some(format!("{at}.stems: {stems} stems isn't from 1 to {MAX_STEMS}"));
            }
            for (place, stem) in segment.stems.iter().enumerate() {
                let at = format!("{at}.stems[{place}]");
                if !named(&stem.name) {
                    return Some(format!("{at}: {:?} isn't a name", stem.name));
                }
                if segment.stems[..place].iter().any(|earlier| earlier.name == stem.name) {
                    return Some(format!("`{}` is named twice in `{}`", stem.name, segment.name));
                }
                if let Some(problem) = self.intensity_problem(&stem.intensity) {
                    return Some(format!("{at}.intensity: {problem}"));
                }
            }
        }
        None
    }

    /// What's wrong with a stem's intensity curve, if anything.
    fn intensity_problem(&self, points: &[CurvePoint]) -> Option<String> {
        if points.is_empty() {
            return None;
        }
        if self.intensity.is_none() {
            return Some("the score names no intensity for it to follow".to_owned());
        }
        if points.len() > MAX_CURVE_POINTS {
            return Some(format!("{} points is over {MAX_CURVE_POINTS}", points.len()));
        }
        for (index, point) in points.iter().enumerate() {
            if !point.at.is_finite() {
                return Some(format!("points[{index}]: {} isn't a value", point.at));
            }
            if !(SILENCE_DB..=MAX_VOLUME_DB).contains(&point.value) {
                return Some(format!(
                    "points[{index}]: {} isn't from {SILENCE_DB} to {MAX_VOLUME_DB} dB",
                    point.value
                ));
            }
            if index > 0 && point.at <= points[index - 1].at {
                return Some(format!(
                    "points[{index}]: {} after {} isn't above it",
                    point.at,
                    points[index - 1].at
                ));
            }
        }
        None
    }

    /// What's wrong with the phases, if anything.
    fn phases_problem(&self) -> Option<String> {
        let count = self.phases.len();
        if !(1..=MAX_PHASES).contains(&count) {
            return Some(format!("{count} phases isn't from 1 to {MAX_PHASES}"));
        }
        for (index, phase) in self.phases.iter().enumerate() {
            if !named(&phase.name) {
                return Some(format!("phases[{index}]: {:?} isn't a name", phase.name));
            }
            if self.phases[..index].iter().any(|earlier| earlier.name == phase.name) {
                return Some(format!("`{}` is named twice", phase.name));
            }
            let Some(segment) = self.segment(&phase.segment) else {
                return Some(format!("`{}` plays `{}`, which isn't a segment", phase.name, phase.segment));
            };
            let segment = &self.segments[segment];
            if let Some(unknown) = phase.play.iter().find(|name| segment.stem(name).is_none()) {
                return Some(format!(
                    "`{}` plays `{unknown}`, which isn't a stem of `{}`",
                    phase.name, segment.name
                ));
            }
        }
        None
    }

    /// What's wrong with the transitions, if anything.
    fn transitions_problem(&self) -> Option<String> {
        let count = self.transitions.len();
        if count > MAX_TRANSITIONS {
            return Some(format!("{count} transitions is over {MAX_TRANSITIONS}"));
        }
        for (index, transition) in self.transitions.iter().enumerate() {
            let at = format!("transitions[{index}]");
            let Some(from) = self.segment(&transition.from) else {
                return Some(format!("{at}.from: `{}` isn't a segment", transition.from));
            };
            if self.segment(&transition.to).is_none() {
                return Some(format!("{at}.to: `{}` isn't a segment", transition.to));
            }
            if transition.from == transition.to {
                return Some(format!("{at}: `{}` to itself isn't a transition", transition.from));
            }
            let pair = |other: &Transition| other.from == transition.from && other.to == transition.to;
            if self.transitions[..index].iter().any(pair) {
                return Some(format!("{at}: `{}` to `{}` is named twice", transition.from, transition.to));
            }
            let loop_beats = self.loop_beats(&self.segments[from]);
            if let Some(fade) = transition.fade_beats
                && !(fade.is_finite() && (0.0..=loop_beats).contains(&fade))
            {
                return Some(format!(
                    "{at}.fade_beats: {fade} isn't from 0 to `{}`'s loop of {loop_beats}",
                    transition.from
                ));
            }
        }
        None
    }

    /// The segment called `name`, by its place in [`Self::segments`].
    pub fn segment(&self, name: &str) -> Option<usize> {
        self.segments.iter().position(|segment| segment.name == name)
    }

    /// The phase called `name`, by its place in [`Self::phases`].
    pub fn phase(&self, name: &str) -> Option<usize> {
        self.phases.iter().position(|phase| phase.name == name)
    }

    /// How the segment at `from` moves to the one at `to`, by their places: none if no transition names the pair.
    pub fn transition(&self, from: usize, to: usize) -> Option<&Transition> {
        let (from, to) = (&self.segments[from].name, &self.segments[to].name);
        self.transitions.iter().find(|transition| transition.from == *from && transition.to == *to)
    }

    /// Every stem's sound, segment by segment.
    pub fn sounds(&self) -> impl Iterator<Item = AssetId> + '_ {
        self.segments.iter().flat_map(|segment| segment.stems.iter().map(|stem| stem.sound))
    }

    /// Every stinger's cue, in the order the transitions name them.
    pub fn stingers(&self) -> impl Iterator<Item = AssetId> + '_ {
        self.transitions.iter().filter_map(|transition| transition.stinger)
    }

    /// `segment`'s loop in beats.
    pub fn loop_beats(&self, segment: &Segment) -> f32 {
        (self.beats_per_bar * segment.bars) as f32
    }

    /// The shortest segment's loop, in beats: how long a fade may be, at most.
    fn shortest_loop_beats(&self) -> f32 {
        self.segments.iter().map(|segment| self.loop_beats(segment)).fold(f32::INFINITY, f32::min)
    }

    /// `segment`'s loop in seconds.
    pub fn loop_seconds(&self, segment: &Segment) -> f64 {
        f64::from(self.beats_per_bar * segment.bars) * 60.0 / f64::from(self.tempo_bpm)
    }

    /// How many frames a stem of `segment` at `sample_rate` must be: the loop's length, if that's a whole number
    /// of frames to within a hundredth of one. Otherwise no stem at that rate loops in step with the bars.
    pub fn stem_frames(&self, segment: &Segment, sample_rate: u32) -> Option<u64> {
        let frames = self.loop_seconds(segment) * f64::from(sample_rate);
        let whole = frames.round();
        ((frames - whole).abs() < 0.01).then_some(whole as u64)
    }

    pub fn to_cooked(&self) -> Result<AlignedVec, CookedError> {
        sapphire_serialize::to_cooked(self)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and every value.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedScore, ScoreError> {
        Ok(Self::checked(bytes)?.0)
    }

    /// Keeps the native score used for validation when the caller needs an owned value.
    pub fn from_cooked(bytes: &[u8]) -> Result<Self, ScoreError> {
        Ok(Self::checked(bytes)?.1)
    }

    fn checked(bytes: &[u8]) -> Result<(&ArchivedScore, Self), ScoreError> {
        let archived = sapphire_serialize::access::<Self>(bytes)?;
        let score = archived.to_owned_score();
        score.check()?;
        Ok((archived, score))
    }
}

impl ArchivedScore {
    /// The score as plain data.
    pub fn to_owned_score(&self) -> Score {
        rkyv::deserialize::<Score, rkyv::rancor::Error>(self)
            .expect("an archive that passed its check deserializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD: &str = "4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c";
    const DRUMS: &str = "0e1f2a3b-4c5d-4e6f-8a9b-0c1d2e3f4a5b";
    const HIT: &str = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d";
    const PHASES: &str = r#"phases: [(name: "waiting", segment: "calm", play: ["pad"]), (name: "running", segment: "fight", play: ["pad", "drums"])],"#;

    /// The good document's segments, the fight's drums following the intensity by `points`.
    fn segments(points: &str) -> String {
        format!(
            r#"segments: [(name: "calm", bars: 4, stems: [(name: "pad", sound: "{PAD}")]), (name: "fight", bars: 2, stems: [(name: "pad", sound: "{PAD}"), (name: "drums", sound: "{DRUMS}", intensity: [{points}])])],"#
        )
    }

    /// A good version 3 document, with `field`'s line replaced by `line`: two segments, a transition between them
    /// with a stinger, and an intensity the fight's drums follow.
    fn document(field: &str, line: &str) -> String {
        let segments = segments("(at: 0.0, value: -12.0), (at: 1.0, value: 0.0)");
        let transitions =
            format!(r#"transitions: [(from: "calm", to: "fight", on: Beat, stinger: Some("{HIT}"))],"#);
        let lines = [
            ("tempo_bpm", "tempo_bpm: 120.0,"),
            ("beats_per_bar", "beats_per_bar: 4,"),
            ("segments", segments.as_str()),
            ("phases", PHASES),
            ("transitions", transitions.as_str()),
            ("intensity", r#"intensity: Some((on: "intensity")),"#),
            ("fade_beats", ""),
            ("volume_db", ""),
        ];
        let data: String = lines
            .iter()
            .map(|&(name, default)| if name == field { line } else { default })
            .map(|line| format!("        {line}\n"))
            .collect();
        format!("(\n    type: \"sapphire::assets::Score\",\n    version: 3,\n    data: (\n{data}    ),\n)\n")
    }

    fn error_of(field: &str, line: &str) -> String {
        Score::from_document(&document(field, line)).expect_err(line).to_string()
    }

    fn good() -> Score {
        Score::from_document(&document("", "")).unwrap()
    }

    /// A version 2 document of one loop, with `line` after its fade.
    fn version_2(line: &str) -> String {
        format!(
            r#"(
    type: "sapphire::assets::Score",
    version: 2,
    data: (
        tempo_bpm: 120.0,
        beats_per_bar: 4,
        bars: 4,
        stems: [(name: "pad", sound: "{PAD}"), (name: "drums", sound: "{DRUMS}")],
        phases: [(name: "waiting", play: ["pad"]), (name: "running", play: ["pad", "drums"])],
        fade_beats: 2.0,
        {line}
    ),
)
"#
        )
    }

    #[test]
    fn a_score_reads_with_its_defaults_and_cooks_back() {
        let score = good();
        assert_eq!((score.fade_beats, score.volume_db), (1.0, 0.0));
        assert_eq!(score.phase("running"), Some(1));
        assert_eq!(score.segment("fight"), Some(1));
        assert_eq!(score.segments[1].stem("drums"), Some(1));
        assert_eq!(score.intensity, Some(Intensity { on: "intensity".to_owned(), default: 0.0 }));
        let transition = score.transition(0, 1).expect("calm to fight");
        assert_eq!((transition.on, transition.fade_beats), (Boundary::Beat, None));
        assert!(score.transition(1, 0).is_none(), "fight to calm takes the default");
        assert_eq!(score.sounds().count(), 3);
        assert_eq!(score.stingers().collect::<Vec<_>>(), [HIT.parse::<AssetId>().unwrap()]);
        let cooked = score.to_cooked().unwrap();
        assert_eq!(Score::read(&cooked).unwrap().to_owned_score(), score);
        assert_eq!(Score::from_cooked(&cooked).unwrap(), score);
    }

    #[test]
    fn a_loop_of_whole_frames_says_how_long_a_stem_is() {
        let score = good();
        let (calm, fight) = (&score.segments[0], &score.segments[1]);
        assert_eq!((score.loop_seconds(calm), score.loop_seconds(fight)), (8.0, 4.0));
        assert_eq!(score.stem_frames(calm, 32_000), Some(256_000));
        assert_eq!(score.stem_frames(fight, 48_000), Some(192_000));
        let odd = Score { tempo_bpm: 97.0, ..score.clone() };
        assert_eq!(odd.stem_frames(calm, 44_100), None, "16 beats at 97 isn't a whole number of frames");
    }

    #[test]
    fn a_bad_value_names_its_field() {
        for (field, line) in [
            ("tempo_bpm", "tempo_bpm: 1000.0,"),
            ("beats_per_bar", "beats_per_bar: 0,"),
            ("fade_beats", "fade_beats: -1.0,"),
            // Past the fight's loop of eight beats, the shortest.
            ("fade_beats", "fade_beats: 9.0,"),
            ("volume_db", "volume_db: 40.0,"),
            ("segments", "segments: [],"),
            ("phases", "phases: [],"),
            ("intensity", r#"intensity: Some((on: "")),"#),
            ("intensity", r#"intensity: Some((on: "intensity", default: inf)),"#),
        ] {
            let message = error_of(field, line);
            assert!(message.contains(&format!("`{field}`")), "{line}: {message}");
        }
    }

    /// M6 U9: each segment's own rules, by its path.
    #[test]
    fn a_segment_is_named_once_and_holds_its_own_stems() {
        let fight = format!(r#"(name: "fight", bars: 2, stems: [(name: "pad", sound: "{PAD}")])"#);
        let pad = format!(r#"(name: "pad", sound: "{PAD}")"#);
        let many: Vec<String> =
            (0..=MAX_STEMS).map(|n| format!(r#"(name: "s{n}", sound: "{PAD}")"#)).collect();
        for (calm, expected) in [
            (format!(r#"(name: "fight", bars: 4, stems: [{pad}])"#), "`fight` is named twice"),
            (format!(r#"(name: "", bars: 4, stems: [{pad}])"#), "segments[0]: \"\" isn't a name"),
            (format!(r#"(name: "calm", bars: 65, stems: [{pad}])"#), "segments[0].bars: 65"),
            (r#"(name: "calm", bars: 4, stems: [])"#.to_owned(), "segments[0].stems: 0 stems"),
            (
                format!(r#"(name: "calm", bars: 4, stems: [{}])"#, many.join(", ")),
                "9 stems isn't from 1 to 8",
            ),
            (
                format!(r#"(name: "calm", bars: 4, stems: [{pad}, (name: "pad", sound: "{DRUMS}")])"#),
                "`pad` is named twice in `calm`",
            ),
        ] {
            let text = document("segments", &format!("segments: [{calm}, {fight}],"));
            let message = Score::from_document(&text).expect_err(&calm).to_string();
            assert!(message.contains("`segments`") && message.contains(expected), "{calm}: {message}");
        }
    }

    #[test]
    fn a_phase_plays_only_its_segments_stems() {
        let message = error_of("phases", r#"phases: [(name: "running", segment: "calm", play: ["drums"])],"#);
        assert!(message.contains("`running` plays `drums`, which isn't a stem of `calm`"), "{message}");
        let message = error_of("phases", r#"phases: [(name: "running", segment: "boss", play: [])],"#);
        assert!(message.contains("`running` plays `boss`, which isn't a segment"), "{message}");
        let twice = r#"phases: [(name: "waiting", segment: "calm", play: []), (name: "waiting", segment: "calm", play: [])],"#;
        assert!(error_of("phases", twice).contains("`waiting` is named twice"));
        let unsegmented = error_of("phases", r#"phases: [(name: "waiting", play: [])],"#);
        assert!(unsegmented.contains("segment"), "version 3's phase names its segment: {unsegmented}");
    }

    #[test]
    fn a_transition_joins_two_segments_once() {
        for (line, expected) in [
            (r#"transitions: [(from: "boss", to: "fight")],"#, "transitions[0].from: `boss` isn't a segment"),
            (r#"transitions: [(from: "calm", to: "boss")],"#, "transitions[0].to: `boss` isn't a segment"),
            (r#"transitions: [(from: "calm", to: "calm")],"#, "`calm` to itself isn't a transition"),
            (
                r#"transitions: [(from: "calm", to: "fight"), (from: "calm", to: "fight", on: Beat)],"#,
                "`calm` to `fight` is named twice",
            ),
            // The fight's loop is eight beats.
            (
                r#"transitions: [(from: "fight", to: "calm", fade_beats: Some(9.0))],"#,
                "transitions[0].fade_beats",
            ),
        ] {
            let message = error_of("transitions", line);
            assert!(message.contains("`transitions`") && message.contains(expected), "{line}: {message}");
        }
        let unknown = error_of("transitions", r#"transitions: [(from: "calm", to: "fight", at: Bar)],"#);
        assert!(unknown.contains("at"), "an unknown field is refused: {unknown}");
    }

    #[test]
    fn a_stems_intensity_needs_the_scores_and_rising_points() {
        let without = error_of("intensity", "");
        assert!(
            without.contains("segments[1].stems[1].intensity: the score names no intensity"),
            "{without}"
        );
        for (points, expected) in [
            ("(at: 1.0, value: 0.0), (at: 0.5, value: -6.0)", "points[1]: 0.5 after 1 isn't above it"),
            ("(at: 0.0, value: -90.0)", "points[0]: -90 isn't from -60 to 24 dB"),
            ("(at: inf, value: 0.0)", "points[0]: inf isn't a value"),
        ] {
            let message = error_of("segments", &segments(points));
            assert!(message.contains(expected), "{points}: {message}");
        }
        let many: Vec<String> = (0..=MAX_CURVE_POINTS).map(|n| format!("(at: {n}.0, value: 0.0)")).collect();
        assert!(error_of("segments", &segments(&many.join(", "))).contains("9 points is over 8"));
    }

    /// M6 U9: a version 2 score reads as one segment of its loop, [`ONE_SEGMENT`], its phases that segment's, with
    /// no transition and no intensity: what plays it plays it as version 2 did.
    #[test]
    fn a_version_2_score_reads_as_one_segment() {
        let score = Score::from_document(&version_2("volume_db: -6.0,")).unwrap();
        assert_eq!(score.segments.len(), 1);
        let segment = &score.segments[0];
        assert_eq!((segment.name.as_str(), segment.bars, segment.stems.len()), (ONE_SEGMENT, 4, 2));
        assert!(segment.stems.iter().all(|stem| stem.intensity.is_empty()));
        assert!(score.phases.iter().all(|phase| phase.segment == ONE_SEGMENT));
        assert_eq!(score.phases[1].play, ["pad", "drums"]);
        assert_eq!((score.transitions.len(), score.intensity.as_ref()), (0, None));
        assert_eq!((score.fade_beats, score.volume_db), (2.0, -6.0));
        let message = Score::from_document(&version_2("transitions: [],")).unwrap_err().to_string();
        assert!(message.contains("transitions"), "version 2 had no transitions: {message}");
    }

    /// A version 1 score (M6 U2, fixed after its review) reads as it is if it names no duck, and one that does is
    /// refused by its field, since the duck is the mix's now. A version before 1 is too old.
    #[test]
    fn a_version_1_score_reads_without_a_duck_and_is_refused_with_one() {
        let older = |line: &str| Score::from_document(&version_2(line).replace("version: 2", "version: 1"));
        assert_eq!(older("").unwrap(), Score::from_document(&version_2("")).unwrap());
        let message = older("duck_db: -10.0,").unwrap_err().to_string();
        assert!(message.contains("`duck_db` is gone since version 2"), "{message}");
        assert!(message.contains("duck_db: -10.0"), "the document's own line: {message}");
        assert!(Score::from_document(&version_2("").replace("version: 2", "version: 0")).is_err());
    }

    #[test]
    fn a_malformed_document_quotes_its_line() {
        let message = error_of("tempo_bpm", r#"tempo_bpm: "fast","#);
        assert!(message.contains(r#"`tempo_bpm: "fast",`"#), "{message}");
    }

    /// M6 U9: the shipped score, at version 3, is its version 2 self: one segment of the same stems, bars and phases.
    #[test]
    fn the_shipped_score_is_its_version_2_self() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../content/audio/generated/music/lantern.score.ron");
        let shipped = Score::from_document(&std::fs::read_to_string(path).unwrap()).unwrap();
        let stems = [
            ("pad", "29ffa8d4-b916-4d46-8b8f-cb8f0af76cb7"),
            ("pulse", "42cf919e-36b4-4d9c-add5-9b9b0949ad18"),
            ("drums", "5c40acf9-f47f-4cea-9a41-cf89f8e0b90d"),
            ("bells", "a7e89534-a6cb-455f-8d08-2a40d683a6f8"),
            ("toll", "9b5c6a92-5f58-40b9-9311-fc6f46b034bc"),
        ];
        let stems: Vec<String> =
            stems.iter().map(|(name, id)| format!(r#"(name: "{name}", sound: "{id}")"#)).collect();
        let older = format!(
            r#"(
    type: "sapphire::assets::Score",
    version: 2,
    data: (
        tempo_bpm: 120.0,
        beats_per_bar: 4,
        bars: 4,
        stems: [{}],
        phases: [
            (name: "waiting", play: ["pad"]),
            (name: "running", play: ["pad", "pulse", "drums", "bells"]),
            (name: "cleared", play: ["pad", "bells"]),
            (name: "tolling", play: ["pad", "pulse", "drums", "toll"]),
        ],
        fade_beats: 2.0,
        volume_db: -12.0,
    ),
)
"#,
            stems.join(", ")
        );
        assert_eq!(shipped, Score::from_document(&older).unwrap());
    }
}
