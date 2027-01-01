//! The timeline document (`.timeline.ron`): a cutscene or a cinematic, written by hand or by the editor.
//!
//! ```ron
//! (
//!     type: "sapphire::timeline::TimelineDocument",
//!     version: 5,
//!     data: (
//!         // Where the simulation is let go, in seconds. A blend out runs on past it.
//!         length: 6.0,
//!         // `Real` holds the simulation; `Steps` runs it beneath, input held.
//!         clock: Real,
//!         camera: Some((
//!             // Half-lives, as every blend of the director's is. 0 is a cut.
//!             blend_in: 0.3,
//!             blend_out: 0.25,
//!             // `Exact` is the author's framing, walls or no walls; `Clear` keeps the eye out of them.
//!             eye: Exact,
//!             keys: [
//!                 (at: 0.0, eye: (0.0, 1.6, -4.0), look_at: (0.0, 1.4, 0.0), fov_degrees: 35.0),
//!                 (at: 2.5, eye: (1.5, 1.6, -3.0), look_at: (0.0, 1.4, 0.0), fov_degrees: 30.0, ease: Smooth),
//!                 // A cut: the shot before holds until here, then this one starts. Its focus keeps the hero's
//!                 // head sharp, 0.3 m either side, and softens what's behind over 6 m to 1% of the picture's
//!                 // height; the keys before it have none, so they're sharp everywhere.
//!                 (at: 3.0, eye: (-2.0, 1.2, 2.0), look_at: (0.0, 1.5, 0.0), fov_degrees: 40.0, ease: Cut,
//!                     focus: Some((on: Role("hero"), sharp: 0.3, near: 1.0, far: 6.0, blur: 0.01))),
//!             ],
//!         )),
//!         characters: [(
//!             role: "hero",
//!             // A row of the character's animation graph, played from its start at `from`.
//!             plays: [(row: "bow", from: 0.5, to: 2.0)],
//!             places: [(at: 0.0, position: (0.0, 0.0, 0.0), yaw_degrees: 180.0)],
//!             // An expression preset of the character's VRM, by its name, held until the next key and
//!             // blended to over `blend` seconds. Once the timeline lets go, the face is its own again.
//!             faces: [(at: 1.0, expression: "happy", weight: 0.8, blend: 0.3)],
//!             // Where it looks, in the timeline's space: `None` hands the look back.
//!             looks: [(at: 0.5, look_at: Some((0.0, 1.5, 2.0))), (at: 4.0, look_at: None)],
//!             // A preset's weight over time, eased from key to key (the face lane, below).
//!             curves: [(expression: "happy", keys: [(at: 1.0, value: 0.0), (at: 1.5, value: 0.7, ease: Smooth), (at: 4.0, value: 0.0)])],
//!             // A clip of morph weights alone, from its start at `from` and held to `to`, over the body's row.
//!             face_clips: [(clip: "wince", from: 2.0, to: 3.0)],
//!         ), (
//!             role: "foe",
//!         )],
//!         // Who holds whom: a hold of the book, and the roles that take it in the book's order (below).
//!         holds: [(hold: "handshake", who: ["hero", "foe"], from: 2.5, to: 4.5)],
//!         // A row of the cue table: its effects, sounds, shake and screen effect, all at once.
//!         cues: [(at: 1.0, cue: "bell", place: Some((0.0, 2.0, 0.0)))],
//!         // How far from what the look resolved, ending on 0.
//!         post: [(parameter: Exposure, keys: [(at: 0.0, value: 0.0), (at: 1.0, value: -0.5), (at: 5.0, value: 0.0)])],
//!         // Keys for `sapphire_loc`, never text.
//!         subtitles: [(from: 1.0, to: 3.0, key: "intro-first-line", speaker: Some("hero-name"))],
//!         // `Steps` alone, in thousandths of normal speed.
//!         time_scale: [],
//!         events: [(at: 5.5, event: "boss_wakes")],
//!     ),
//! )
//! ```
//!
//! [`TimelineDocument::check`] names the field of everything wrong (`camera.keys[2].at`), and unknown
//! fields are errors.
//!
//! # Versions
//!
//! - **1** (M3 Q1): everything but a character's faces and looks.
//! - **2** (M5 C5): a character's `faces` and `looks`. Its `role` may name any character a game can find.
//! - **3** (M5 L8): a camera key's `focus` (see "Focus" below).
//! - **4** (M6 A23): a character's `curves` and `face_clips` (see "The face lane" below).
//! - **5** (M7 Q1): the timeline's `holds` (see "Who holds whom" below).
//!
//! Every addition so far is to the presentation half, as a field that defaults to nothing, so an older
//! document is a newer one with nothing in it, and [`TimelineDocument`]'s upgrade decodes it as it is.
//! The next such field costs the same: the field with `#[serde(default)]`, the version up by one, and the
//! upgrade's arm taking the number before it. The simulation half's digest
//! ([`crate::TimelineSimulation::digest`]) is what holds a committed timeline's replays whatever the
//! version, and `tests/digests.rs` pins every committed timeline's.
//!
//! # Focus
//!
//! A camera key may say what its shot keeps sharp ([`FocusKey`], M5 L8): depth of field on the desktop
//! tiers, authored as a cinematographer pulls focus rather than as a lens (no aperture, focal length or
//! sensor). The sharp plane passes through what [`FocusOn`] names: a distance from the eye, a place in
//! the timeline's space, or a character's head by its role, followed as it moves. `sharp` metres either
//! side stay sharp; blur grows to its largest over `near` metres in front of that range and `far` behind
//! it; and `blur` is the largest blur's radius as a fraction of the picture's height (at most
//! [`MAX_FOCUS_BLUR`]), so a key blurs alike at any size. Focus moves between keys as the shot does, by
//! the later key's ease, and a cut changes it at once; between a key with focus and one without, the blur
//! eases out (or in) around the one target. A move's cinematic is a timeline too, so it keys focus the
//! same way. Tiers without depth of field (Mobile-Low, and Mobile-High's main view) ignore it. It is
//! presentation alone, so no digest moves.
//!
//! # The face lane
//!
//! A character's face takes three kinds of key (M6 A23). [`FaceKey`]s are step holds, as since M5: an
//! expression from a time on, blended to. [`FaceCurve`]s are a preset's weight over time, key to key by each
//! key's ease, for a smile that grows under a line and fades. [`FaceClipSpan`]s play a clip of morph weights
//! alone (a wince, a breath) over whatever the body plays. Curves and clips layer over the face the pose and
//! the step holds make, by one rule (`sapphire_anim::FaceLayer`):
//!
//! - **A curve's preset** shows at the curve's weight in place of what the step holds give it, and a clip's
//!   morph target at the clip's weight in place of the pose's.
//! - **The mouth's visemes win while a line speaks:** a curve or clip on the mouth gives way to the line as
//!   much as it speaks, as a step hold's mouth does, and a curve's mouth override (a smile's, which VRM lets
//!   shut the mouth) never turns the line's visemes down, so a smile keeps the mouth moving by the line's
//!   phonemes while its other morphs stay.
//! - **The blink and the eyes stay the graph's** unless a key names them: a curve of a blink or a look
//!   preset, or a clip keying their morph targets, takes that family from the graph while it shows.
//!
//! A curve has two keys at least, and drives its preset from its first to its last. A clip's span has no
//! blend: the clip takes its targets at the span's start and lets them go at its end, so a clip whose first or
//! last frame isn't the pose's jumps there, as a curve that doesn't end on 0 does.
//!
//! The lane is presentation alone, so no digest moves, and a document before version 4 reads with none.
//!
//! # Who holds whom
//!
//! A [`HoldSpan`] says that some of the timeline's characters hold each other, from when to when (M7 Q1). It
//! names a hold of the book (`sapphire_stage`'s `HoldBook`), which says by which hands and places they take each
//! other and how fast, and it gives the book's people their roles, in the book's order. The book isn't here to
//! look in, so a hold that it lacks, or has for another number of people, is for whoever plays the timeline to
//! find. The checks are of what the document alone can say:
//!
//! - **A hold has 2 to [`MAX_HOLD_PEOPLE`] people,** each another role with a track here.
//! - **Holds are listed in the order they begin,** which is the order they're asked for in. They may overlap, and
//!   begin together.
//! - **One hold of the same people isn't on twice.** In another order they're other people: each of two may lay a
//!   hand on the other's shoulder.
//! - **At most [`MAX_HOLDS_ON`] are on at once.**
//! - **No hold joins two groups.** Whoever holds somebody is in their group, and stays in it for as long as they
//!   hold anybody, and two groups never become one (`sapphire_interaction`). So two pairs who hold each other
//!   apart can't be joined by a third hold. One hold of all four can have them, or the hold in the middle, begun
//!   before the second pair's. A group has [`MAX_HOLD_PEOPLE`] people at most, however many holds link them.
//!
//! A hold is on from `from` until just before `to`, so one may begin as another ends. Hands take their time to
//! let go, and until then their owners are still in their group. A hold that needs them out of it waits, and if they
//! are in another hold by then, it may wait for as long as that one lasts: leave a moment between the two. The times
//! of hands are the book's, so that isn't checked.
//!
//! The lane is presentation alone, so no digest moves, and a document before version 5 reads with none.
//!
//! Everything is plain and reflected, so the editor can edit a document by a
//! reflection path (`camera.keys[1].eye[1]`) and splice the text. Every position is in the timeline's own
//! space, which whoever plays it places: a cutscene at the zone's origin, a cinematic on who cast it.

use std::collections::BTreeSet;
use std::fmt::Debug;

use bevy_reflect::Reflect;
use sapphire_core::Name;
use sapphire_reflect::{Decoder, VersionError, Versioned};
use sapphire_serialize::{CookedError, DocumentError};
use sapphire_time::TICK_HZ;
use serde::{Deserialize, Serialize};

use crate::cooked::{
    Beat, BeatKind, CookedCharacter, CookedCue, CookedCurve, CookedFace, CookedFaceClip, CookedHold,
    CookedPlay, MAX_BEATS, Timeline, TimelinePresentation, TimelineSimulation,
};

/// The most entries any list of a timeline may hold.
pub const MAX_ENTRIES: usize = 1 << 16;
/// The most curves a character's face lane holds (M6 A23): one each of VRM 1.0's 18 expression presets.
pub const MAX_FACE_CURVES: usize = 18;
/// The most people a hold has, and the most that holds link together (M7 Q1): the largest group's,
/// `sapphire_interaction`'s `GroupSize::Six`, which this plain-data crate doesn't link.
pub const MAX_HOLD_PEOPLE: usize = 6;
/// The most holds on at once (M7 Q1): as many as whoever asks for them keeps count of.
pub const MAX_HOLDS_ON: usize = 8;
/// The longest name or key, in bytes.
pub const MAX_NAME: usize = 256;
/// The longest timeline, in seconds: an hour is past any cutscene, and keeps a tick well inside a `u32`.
pub const MAX_LENGTH: f32 = 3600.0;
/// How far from the origin a position may be, in metres: as far as a zone's coordinates reach, and past
/// any shot's.
pub const MAX_COORDINATE: f32 = 1_000_000.0;
/// The longest blend's half-life, in seconds.
pub const MAX_BLEND: f32 = 60.0;
/// The fastest a timeline may run the world, in thousandths of normal speed.
pub const MAX_PER_MILLE: u32 = 10_000;
/// How far a post parameter may move: more than any of them means anything at.
pub const MAX_POST_VALUE: f32 = 32.0;
/// The largest blur a focus key may ask for, as a fraction of the picture's height: `sapphire_look`'s
/// `MAX_FOCUS_BLUR`, which this plain-data crate doesn't link.
pub const MAX_FOCUS_BLUR: f32 = 0.02;
/// The longest a focus's ranges may reach, in metres: further than any shot looks.
pub const MAX_FOCUS_RANGE: f32 = 10_000.0;
/// Normal speed, in thousandths: where a timeline's first ramp starts from.
const NORMAL_PER_MILLE: u32 = 1000;

/// Which clock a timeline's playhead reads. See the [crate docs](crate).
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug, PartialEq, Eq))]
#[type_path = "sapphire::timeline"]
pub enum TimelineClock {
    /// Real seconds, with the simulation held at a step's edge: a cutscene.
    Real,
    /// The simulation's steps, unscaled, with it running beneath and input held: a cinematic in a fight.
    Steps,
}

/// How a key is arrived at, from the key before it.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug, PartialEq, Eq))]
#[type_path = "sapphire::timeline"]
pub enum Ease {
    #[default]
    Linear,
    /// Leaving the last key and reaching this one at no speed.
    Smooth,
    /// The key before holds until this one's time, then this one starts.
    Cut,
}

impl Ease {
    /// How far from the key before to this one, `share` of the way through the time between them.
    #[must_use]
    pub fn eased(self, share: f32) -> f32 {
        match self {
            Self::Linear => share,
            Self::Smooth => share * share * (3.0 - 2.0 * share),
            Self::Cut => 0.0,
        }
    }
}

/// What an authored shot asks of the eye.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug, PartialEq, Eq))]
#[type_path = "sapphire::timeline"]
pub enum EyeRule {
    /// The eye goes exactly where the key says, through anything: for a cutscene, placed by its author in
    /// a zone they can see.
    #[default]
    Exact,
    /// The eye keeps the collision's rule, stopping and sliding: for a cinematic, which plays wherever a
    /// fight happens to be.
    Clear,
}

/// A timeline document (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct TimelineDocument {
    /// In seconds: where the simulation is let go. A camera's blend out runs on past it.
    pub length: f32,
    pub clock: TimelineClock,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<CameraTrack>,
    #[serde(default)]
    pub characters: Vec<CharacterTrack>,
    /// Who holds whom (M7 Q1; the module docs' "Who holds whom"), in the order they begin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<HoldSpan>,
    /// Effects and sound, as rows of the cue table, in time order.
    #[serde(default)]
    pub cues: Vec<CueKey>,
    #[serde(default)]
    pub post: Vec<PostTrack>,
    /// In time order, one at a time.
    #[serde(default)]
    pub subtitles: Vec<SubtitleKey>,
    /// The world clock's speed, in time order. [`TimelineClock::Steps`] alone.
    #[serde(default)]
    pub time_scale: Vec<ScaleKey>,
    /// What gameplay is told, in time order.
    #[serde(default)]
    pub events: Vec<EventKey>,
}

impl Versioned for TimelineDocument {
    /// 1: M3 Q1. 2: M5 C5's faces and looks. 3: M5 L8's focus. 4: M6 A23's face lane. 5: M7 Q1's holds. See the
    /// [module docs](self).
    const VERSION: u32 = 5;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            // A version 1 document is a version 5 one with no faces, looks, focus, face lane or holds, a version 2
            // one with no focus, face lane or holds, a version 3 one with no face lane or holds, and a version 4
            // one with no holds.
            1..=4 => data.decode().map_err(VersionError::Decode),
            found => Err(VersionError::TooOld { found, oldest: 1 }),
        }
    }
}

/// The camera's shots, and how they blend with the gameplay camera.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct CameraTrack {
    /// In from the gameplay camera, as a half-life in seconds; 0 is a cut.
    #[serde(default)]
    pub blend_in: f32,
    /// Back to the gameplay camera, past the timeline's end, as a half-life in seconds; 0 is a cut.
    #[serde(default)]
    pub blend_out: f32,
    #[serde(default)]
    pub eye: EyeRule,
    /// At least one, by strictly later times.
    pub keys: Vec<CameraKey>,
}

/// One key of a camera's shot.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct CameraKey {
    /// In seconds.
    pub at: f32,
    /// Where it stands.
    pub eye: [f32; 3],
    /// What it looks at.
    pub look_at: [f32; 3],
    /// About where it looks, in degrees.
    #[serde(default)]
    pub roll_degrees: f32,
    /// The full vertical field of view.
    pub fov_degrees: f32,
    #[serde(default)]
    pub ease: Ease,
    /// What the shot keeps sharp, from here (M5 L8; the module docs' "Focus"). `None` is sharp everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<FocusKey>,
}

/// What a camera key keeps sharp, and how soft the rest goes (M5 L8; the module docs' "Focus").
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct FocusKey {
    /// What the sharp plane passes through.
    pub on: FocusOn,
    /// How far in front of and behind it stays fully sharp, in metres.
    #[serde(default)]
    pub sharp: f32,
    /// Over how many metres in front of the sharp range blur grows to its largest.
    pub near: f32,
    /// Over how many metres behind the sharp range blur grows to its largest.
    pub far: f32,
    /// The largest blur's radius, as a fraction of the picture's height: above 0, at most
    /// [`MAX_FOCUS_BLUR`].
    pub blur: f32,
}

/// What a [`FocusKey`]'s sharp plane passes through.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
pub enum FocusOn {
    /// This many metres in front of the eye, along its axis.
    Distance(f32),
    /// A place in the timeline's space.
    Point([f32; 3]),
    /// A character's head, by its role: any character a game can find, as a character track's `role`
    /// may name. Followed as it moves; while the game can't find it, the focus holds where it last was.
    Role(String),
}

/// A character's part: what its animation graph plays, and where it stands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct CharacterTrack {
    /// Unique among the timeline's characters: who plays it is for whoever plays the timeline to say.
    pub role: String,
    /// By strictly later, non-overlapping times. Outside them its graph goes on as it would have.
    #[serde(default)]
    pub plays: Vec<PlayRange>,
    /// By strictly later times. With none it stays where it is.
    #[serde(default)]
    pub places: Vec<PlaceKey>,
    /// Expressions its face shows, by strictly later times (M5 C5). Each holds until the next; before the
    /// first, and once the timeline lets go, the face is its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<FaceKey>,
    /// Where it looks, by strictly later times (M5 C5). Before the first, and once the timeline lets go,
    /// it looks where it would have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<LookKey>,
    /// Presets' weights over time (M6 A23; the module docs' "The face lane"), each preset at most once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<FaceCurve>,
    /// Clips of morph weights alone, played over whatever body row plays (M6 A23), by strictly later,
    /// non-overlapping times.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub face_clips: Vec<FaceClipSpan>,
}

/// A preset's weight over time (M6 A23): keys of 0 to 1, each arrived at by its ease, where a [`FaceKey`] holds
/// until the next. It drives its preset from its first key's time to its last's, and outside them leaves it to
/// the rest of the face, so a curve that doesn't end on 0 lets go with a jump. Over the face its pose and its
/// [`FaceKey`]s make, by the rule in the module docs' "The face lane".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct FaceCurve {
    /// A VRM 1.0 expression preset, by its name, as a [`FaceKey`]'s `expression`. The cook refuses any other.
    pub expression: String,
    /// At least two, by strictly later times, each `value` a weight of 0 to 1.
    pub keys: Vec<ScalarKey>,
}

/// A clip of morph weights alone over a span (M6 A23), played from its start at `from` and held at its end
/// until `to`, while the body plays whatever its row or graph does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct FaceClipSpan {
    /// A clip block of the character's animation graph, by its name, which is what binds and loads it, as a
    /// play's `row` names a row of it. The stage refuses one that keys a joint or doesn't fit the mesh.
    pub clip: String,
    pub from: f32,
    pub to: f32,
}

/// A hold of some of the timeline's characters (M7 Q1; the module docs' "Who holds whom"). How they take each
/// other is the book's to say, and how they move is their graphs'.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct HoldSpan {
    /// Its name in the book of holds.
    pub hold: String,
    /// The roles that take it, in the order the book lists its people.
    pub who: Vec<String>,
    /// From when they hold each other: the hands begin to come then.
    pub from: f32,
    /// Until when: the hands begin to let go then.
    pub to: f32,
}

impl HoldSpan {
    pub(crate) fn cooked(&self) -> CookedHold {
        let id = |name: &String| Name::new(name).as_u64();
        CookedHold {
            hold: id(&self.hold),
            who: self.who.iter().map(id).collect(),
            from: self.from,
            to: self.to,
        }
    }
}

/// How long a face takes to change when its key doesn't say, in seconds.
pub const DEFAULT_FACE_BLEND: f32 = 0.2;

fn full() -> f32 {
    1.0
}

fn default_face_blend() -> f32 {
    DEFAULT_FACE_BLEND
}

/// An expression a character's face shows from a time on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct FaceKey {
    pub at: f32,
    /// A VRM 1.0 expression preset, by its name: `happy`, `angry`, `sad`, `relaxed`, `surprised`, `aa`,
    /// `ih`, `ou`, `ee`, `oh`, `blink`, `blinkLeft`, `blinkRight`, `neutral` or a look. The cook refuses
    /// any other.
    pub expression: String,
    /// 0 to 1: 1 with none.
    #[serde(default = "full")]
    pub weight: f32,
    /// Seconds from the face before to this one, eased; 0 is at once. [`DEFAULT_FACE_BLEND`] with none.
    #[serde(default = "default_face_blend")]
    pub blend: f32,
}

/// Where a character looks from a time on: its eyes and head, as its look-at turns them toward a foe.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct LookKey {
    pub at: f32,
    /// In the timeline's space. `None` hands the look back to whatever had it, from this key's time.
    pub look_at: Option<[f32; 3]>,
    /// How it gets here from the key before, when both look somewhere.
    #[serde(default)]
    pub ease: Ease,
}

/// A row of a character's animation graph, played from its start.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct PlayRange {
    /// A combat row's move name in the character's graph, which is what binds its clip.
    pub row: String,
    pub from: f32,
    pub to: f32,
}

/// Where a character stands.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct PlaceKey {
    pub at: f32,
    /// Where its feet are.
    pub position: [f32; 3],
    /// About +Y; 0 faces +Z.
    #[serde(default)]
    pub yaw_degrees: f32,
    #[serde(default)]
    pub ease: Ease,
}

/// A row of the cue table, fired once as the playhead reaches it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct CueKey {
    pub at: f32,
    pub cue: String,
    /// Where its effects and sound happen: the timeline's origin with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f32; 3]>,
}

/// What a post track moves. Each animates for free: nothing here bakes a grading LUT, whose inputs are
/// meant to change at keys of a day rather than every frame.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug, PartialEq, Eq))]
#[type_path = "sapphire::timeline"]
pub enum PostParameter {
    /// Stops.
    Exposure,
    /// Bloom's intensity.
    Bloom,
    /// The vignette's intensity.
    Vignette,
    /// The wide glow's intensity.
    Diffusion,
}

/// One parameter's track: how far it stands from what the look resolved. Offsets rather than values, so
/// a track reads the same over any hour, and the look has nothing to jump back from where one ends on 0.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct PostTrack {
    /// Each at most once.
    pub parameter: PostParameter,
    /// At least one, by strictly later times, the last at 0.
    pub keys: Vec<ScalarKey>,
}

/// A number at a time.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct ScalarKey {
    pub at: f32,
    pub value: f32,
    #[serde(default)]
    pub ease: Ease,
}

/// A line of subtitles. It carries keys, which `sapphire_loc` resolves, and no text.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct SubtitleKey {
    pub from: f32,
    pub to: f32,
    /// The line's key.
    pub key: String,
    /// The key of who's speaking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

/// The world clock's speed from a time on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct ScaleKey {
    /// In seconds, which cook to the nearest step: a time scale is the simulation's.
    pub at: f32,
    /// Thousandths of normal speed.
    pub per_mille: u32,
    /// Over how many seconds from the speed before, cooked to a beat on each step. 0 is at once.
    #[serde(default)]
    pub ramp: f32,
}

/// Something gameplay is told, by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::timeline"]
#[serde(deny_unknown_fields)]
pub struct EventKey {
    pub at: f32,
    pub event: String,
    /// What it carries, for whoever knows the name.
    #[serde(default)]
    pub value: i32,
}

/// A timeline document that can't cook, or a cooked timeline the runtime refuses.
#[derive(Debug, thiserror::Error)]
pub enum TimelineError {
    #[error(transparent)]
    Document(#[from] Box<DocumentError>),
    #[error(transparent)]
    Cooked(#[from] CookedError),
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
}

impl TimelineError {
    pub(crate) fn invalid(field: impl Into<String>, problem: impl Into<String>) -> Self {
        Self::Invalid { field: field.into(), problem: problem.into() }
    }
}

/// The whole step `seconds` falls nearest, by IEEE's exact operations alone.
#[must_use]
pub(crate) fn tick_of(seconds: f32) -> u32 {
    (seconds * TICK_HZ as f32).round() as u32
}

/// `value`, if it's a number, within `0..=limit`.
pub(crate) fn check_time(
    field: impl FnOnce() -> String,
    value: f32,
    limit: f32,
) -> Result<(), TimelineError> {
    if !value.is_finite() {
        return Err(TimelineError::invalid(field(), "not a number"));
    }
    if !(0.0..=limit).contains(&value) {
        return Err(TimelineError::invalid(field(), format!("{value} is outside 0 to {limit}")));
    }
    Ok(())
}

pub(crate) fn check_position(
    field: impl FnOnce() -> String,
    position: [f32; 3],
) -> Result<(), TimelineError> {
    if position.iter().any(|value| !value.is_finite() || value.abs() > MAX_COORDINATE) {
        return Err(TimelineError::invalid(field(), format!("{position:?} is no place")));
    }
    Ok(())
}

fn check_finite(field: impl FnOnce() -> String, value: f32) -> Result<(), TimelineError> {
    if value.is_finite() { Ok(()) } else { Err(TimelineError::invalid(field(), "not a number")) }
}

fn check_name(field: impl FnOnce() -> String, name: &str) -> Result<(), TimelineError> {
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(TimelineError::invalid(field(), format!("a name is 1 to {MAX_NAME} bytes")));
    }
    Ok(())
}

/// A key `sapphire_loc` can look up: a Fluent identifier, optionally with an attribute after a dot.
fn check_key(field: impl FnOnce() -> String, key: &str) -> Result<(), TimelineError> {
    let good = (1..=MAX_NAME).contains(&key.len())
        && key.split('.').count() <= 2
        && key.split('.').all(|part| {
            let mut bytes = part.bytes();
            bytes.next().is_some_and(|first| first.is_ascii_alphabetic())
                && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        });
    if good {
        Ok(())
    } else {
        Err(TimelineError::invalid(
            field(),
            format!("{key:?} is no localization key: subtitles carry keys, not text"),
        ))
    }
}

/// That `times` rise, strictly unless `ties`, and all fall within `length`.
pub(crate) fn check_times(
    list: &str,
    times: impl Iterator<Item = f32>,
    length: f32,
    ties: bool,
) -> Result<(), TimelineError> {
    let mut last = None;
    for (index, at) in times.enumerate() {
        let field = || format!("{list}[{index}].at");
        check_time(field, at, length)?;
        if last.is_some_and(|last| if ties { at < last } else { at <= last }) {
            let order = if ties { "in time order" } else { "strictly later than the one before" };
            return Err(TimelineError::invalid(field(), format!("{at} isn't {order}")));
        }
        last = Some(at);
    }
    Ok(())
}

pub(crate) fn check_count(list: &str, count: usize) -> Result<(), TimelineError> {
    if count > MAX_ENTRIES {
        return Err(TimelineError::invalid(
            list,
            format!("{count} entries, past the limit of {MAX_ENTRIES}"),
        ));
    }
    Ok(())
}

pub(crate) fn check_camera(camera: &CameraTrack, length: f32) -> Result<(), TimelineError> {
    check_time(|| "camera.blend_in".to_owned(), camera.blend_in, MAX_BLEND)?;
    check_time(|| "camera.blend_out".to_owned(), camera.blend_out, MAX_BLEND)?;
    check_count("camera.keys", camera.keys.len())?;
    if camera.keys.is_empty() {
        return Err(TimelineError::invalid("camera.keys", "a camera track has at least one key"));
    }
    check_times("camera.keys", camera.keys.iter().map(|key| key.at), length, false)?;
    for (index, key) in camera.keys.iter().enumerate() {
        if index > 0 && key.at == length && key.ease == Ease::Cut {
            return Err(TimelineError::invalid(
                format!("camera.keys[{index}].at"),
                "a cut needs time to show before the timeline ends",
            ));
        }
        check_position(|| format!("camera.keys[{index}].eye"), key.eye)?;
        check_position(|| format!("camera.keys[{index}].look_at"), key.look_at)?;
        check_finite(|| format!("camera.keys[{index}].roll_degrees"), key.roll_degrees)?;
        if !(key.fov_degrees > 1.0 && key.fov_degrees < 170.0) {
            let problem = format!("{} isn't a field of view: above 1 and below 170 degrees", key.fov_degrees);
            return Err(TimelineError::invalid(format!("camera.keys[{index}].fov_degrees"), problem));
        }
        let along: f32 = (0..3)
            .map(|axis| {
                let distance = key.look_at[axis] - key.eye[axis];
                distance * distance
            })
            .sum();
        if along < 1e-6 {
            let problem = "it looks at where it stands";
            return Err(TimelineError::invalid(format!("camera.keys[{index}].look_at"), problem));
        }
        if let Some(focus) = &key.focus {
            check_focus(&format!("camera.keys[{index}].focus"), focus)?;
        }
    }
    Ok(())
}

/// A focus key's target and ranges, naming the field that's wrong.
pub(crate) fn check_focus(field: &str, focus: &FocusKey) -> Result<(), TimelineError> {
    match &focus.on {
        FocusOn::Distance(distance) => {
            if !(distance.is_finite() && *distance > 0.0 && *distance <= MAX_FOCUS_RANGE) {
                let problem = format!(
                    "{distance} isn't a distance in front of the eye: above 0, at most {MAX_FOCUS_RANGE}"
                );
                return Err(TimelineError::invalid(format!("{field}.on"), problem));
            }
        }
        FocusOn::Point(point) => check_position(|| format!("{field}.on"), *point)?,
        FocusOn::Role(role) => check_name(|| format!("{field}.on"), role)?,
    }
    check_time(|| format!("{field}.sharp"), focus.sharp, MAX_FOCUS_RANGE)?;
    for (name, growth) in [("near", focus.near), ("far", focus.far)] {
        check_time(|| format!("{field}.{name}"), growth, MAX_FOCUS_RANGE)?;
        if growth == 0.0 {
            let problem = "blur grows over some distance: above 0 metres";
            return Err(TimelineError::invalid(format!("{field}.{name}"), problem));
        }
    }
    check_time(|| format!("{field}.blur"), focus.blur, MAX_FOCUS_BLUR)?;
    if focus.blur == 0.0 {
        let problem = "a focus with no blur blurs nothing: leave `focus` out for a sharp shot";
        return Err(TimelineError::invalid(format!("{field}.blur"), problem));
    }
    Ok(())
}

pub(crate) fn check_places(field: &str, places: &[PlaceKey], length: f32) -> Result<(), TimelineError> {
    check_count(field, places.len())?;
    check_times(field, places.iter().map(|key| key.at), length, false)?;
    for (index, key) in places.iter().enumerate() {
        check_position(|| format!("{field}[{index}].position"), key.position)?;
        check_finite(|| format!("{field}[{index}].yaw_degrees"), key.yaw_degrees)?;
    }
    Ok(())
}

/// A face's weight and blend, wherever they come from.
pub(crate) fn check_face(
    field: &str,
    at: f32,
    length: f32,
    weight: f32,
    blend: f32,
) -> Result<(), TimelineError> {
    if at == length {
        return Err(TimelineError::invalid(
            format!("{field}.at"),
            "a face key needs time to show before the timeline ends",
        ));
    }
    check_time(|| format!("{field}.weight"), weight, 1.0)?;
    check_time(|| format!("{field}.blend"), blend, MAX_BLEND)
}

/// A character's face lane (M6 A23): each curve's preset named once, its keys in order and weights of 0 to 1,
/// and its clips' spans in order, not overlapping.
pub(crate) fn check_face_lane<'a>(
    field: &str,
    curves: impl ExactSizeIterator<Item = (&'a [ScalarKey], u64)>,
    clips: impl ExactSizeIterator<Item = (f32, f32)>,
    length: f32,
) -> Result<(), TimelineError> {
    let list = format!("{field}.curves");
    if curves.len() > MAX_FACE_CURVES {
        let problem = format!("{} curves, past one each of the {MAX_FACE_CURVES} presets", curves.len());
        return Err(TimelineError::invalid(list, problem));
    }
    let mut named = BTreeSet::new();
    for (index, (keys, expression)) in curves.enumerate() {
        if !named.insert(expression) {
            let problem = "its preset has a curve already";
            return Err(TimelineError::invalid(format!("{list}[{index}].expression"), problem));
        }
        let keys_field = format!("{list}[{index}].keys");
        check_count(&keys_field, keys.len())?;
        if keys.len() < 2 {
            return Err(TimelineError::invalid(
                keys_field,
                "a curve has two keys at least, its start and its end",
            ));
        }
        check_times(&keys_field, keys.iter().map(|key| key.at), length, false)?;
        for (at, key) in keys.iter().enumerate() {
            check_time(|| format!("{keys_field}[{at}].value"), key.value, 1.0)?;
        }
    }
    let list = format!("{field}.face_clips");
    check_count(&list, clips.len())?;
    let mut last = None;
    for (at, (from, to)) in clips.enumerate() {
        check_time(|| format!("{list}[{at}].from"), from, length)?;
        check_time(|| format!("{list}[{at}].to"), to, length)?;
        if to <= from {
            return Err(TimelineError::invalid(format!("{list}[{at}].to"), "it ends after it starts"));
        }
        if last.is_some_and(|last| from < last) {
            let problem = "it starts before the one before it ends";
            return Err(TimelineError::invalid(format!("{list}[{at}].from"), problem));
        }
        last = Some(to);
    }
    Ok(())
}

/// A hold as [`check_holds`] reads it, its names a document's or their hashes.
pub(crate) struct HoldRow<'a, N> {
    pub hold: &'a N,
    pub who: &'a [N],
    pub from: f32,
    pub to: f32,
}

/// The lane of holds (M7 Q1), by the rules in the module docs' "Who holds whom". `roles` are those with a track.
pub(crate) fn check_holds<'a, N: Ord + Debug + 'a>(
    roles: impl Iterator<Item = &'a N>,
    holds: &[HoldRow<'a, N>],
    length: f32,
) -> Result<(), TimelineError> {
    check_count("holds", holds.len())?;
    let roles: BTreeSet<&N> = roles.collect();
    // Those on as the next one begins, each with its group, which goes by the hold that began it.
    let mut on: Vec<(usize, usize)> = Vec::with_capacity(MAX_HOLDS_ON);
    for (index, hold) in holds.iter().enumerate() {
        let refuse = |name: &str, problem: String| {
            Err(TimelineError::invalid(format!("holds[{index}].{name}"), problem))
        };
        let (from, people) = (hold.from, hold.who.len());
        if !(2..=MAX_HOLD_PEOPLE).contains(&people) {
            return refuse(
                "who",
                format!("a hold has 2 to {MAX_HOLD_PEOPLE} people, and this one has {people}"),
            );
        }
        for (place, role) in hold.who.iter().enumerate() {
            let name = format!("who[{place}]");
            if hold.who[..place].contains(role) {
                return refuse(
                    &name,
                    format!("{role:?} is in it already: each of its people is another role"),
                );
            }
            if !roles.contains(role) {
                let problem = format!("{role:?} has no track: add `(role: {role:?})` to `characters`");
                return refuse(&name, problem);
            }
        }
        check_time(|| format!("holds[{index}].from"), from, length)?;
        check_time(|| format!("holds[{index}].to"), hold.to, length)?;
        if hold.to <= from {
            return refuse("to", format!("{} isn't later than its `from`, {from}", hold.to));
        }
        if let Some(before) = index.checked_sub(1).map(|before| holds[before].from).filter(|at| from < *at) {
            let problem =
                format!("the hold before it begins at {before}: list holds in the order they begin");
            return refuse("from", problem);
        }
        on.retain(|&(other, _)| from < holds[other].to);
        let same =
            |&&(other, _): &&(usize, usize)| (holds[other].hold, holds[other].who) == (hold.hold, hold.who);
        if let Some(&(other, _)) = on.iter().find(same) {
            let problem = format!(
                "holds[{other}] is the same hold of the same people until {}: make the two one, or begin this one then",
                holds[other].to
            );
            return refuse("from", problem);
        }
        if on.len() == MAX_HOLDS_ON {
            let problem = format!(
                "{MAX_HOLDS_ON} holds are on at {from} already, the most there can be: end one first"
            );
            return refuse("from", problem);
        }
        let meets = |other: usize| holds[other].who.iter().any(|role| hold.who.contains(role));
        let mut theirs = on.iter().filter(|(other, _)| meets(*other));
        let first = theirs.next().copied();
        let group = first.map_or(index, |(_, group)| group);
        if let (Some((first, _)), Some((other, _))) = (first, theirs.find(|(_, other)| *other != group)) {
            let problem = format!(
                "it would join the people of holds[{first}] and of holds[{other}], who hold each other apart, and two \
                 groups can't become one: write one hold of them all, or list and begin their holds so that each has \
                 somebody of those before it, as a b, then b c, then c d"
            );
            return refuse("who", problem);
        }
        on.push((index, group));
        let linked = on.iter().filter(|(_, other)| *other == group).flat_map(|(other, _)| holds[*other].who);
        let linked = linked.collect::<BTreeSet<_>>().len();
        if linked > MAX_HOLD_PEOPLE {
            let problem = format!(
                "with it {linked} people would be linked by holds, and a group has {MAX_HOLD_PEOPLE} at most: leave \
                 somebody out, or end another hold first"
            );
            return refuse("who", problem);
        }
    }
    Ok(())
}

pub(crate) fn check_looks(field: &str, looks: &[LookKey], length: f32) -> Result<(), TimelineError> {
    check_count(field, looks.len())?;
    check_times(field, looks.iter().map(|key| key.at), length, false)?;
    for (index, key) in looks.iter().enumerate() {
        if let Some(look_at) = key.look_at {
            check_position(|| format!("{field}[{index}].look_at"), look_at)?;
        }
    }
    Ok(())
}

pub(crate) fn check_post(post: &[PostTrack], length: f32) -> Result<(), TimelineError> {
    check_count("post", post.len())?;
    for (index, track) in post.iter().enumerate() {
        let keys = format!("post[{index}].keys");
        if post[..index].iter().any(|other| other.parameter == track.parameter) {
            let problem = format!("{:?} has a track already", track.parameter);
            return Err(TimelineError::invalid(format!("post[{index}].parameter"), problem));
        }
        check_count(&keys, track.keys.len())?;
        check_times(&keys, track.keys.iter().map(|key| key.at), length, false)?;
        for (at, key) in track.keys.iter().enumerate() {
            if !key.value.is_finite() || key.value.abs() > MAX_POST_VALUE {
                let problem = format!("{} is outside ±{MAX_POST_VALUE}", key.value);
                return Err(TimelineError::invalid(format!("{keys}[{at}].value"), problem));
            }
        }
        let Some(last) = track.keys.last() else {
            return Err(TimelineError::invalid(keys, "a post track has at least one key"));
        };
        if last.value != 0.0 {
            let problem = "a post track ends on 0, or the look jumps back when the timeline lets go of it";
            return Err(TimelineError::invalid(format!("{keys}[{}].value", track.keys.len() - 1), problem));
        }
    }
    Ok(())
}

pub(crate) fn check_subtitles(subtitles: &[SubtitleKey], length: f32) -> Result<(), TimelineError> {
    check_count("subtitles", subtitles.len())?;
    let mut last = 0.0;
    for (index, line) in subtitles.iter().enumerate() {
        check_time(|| format!("subtitles[{index}].from"), line.from, length)?;
        check_time(|| format!("subtitles[{index}].to"), line.to, length)?;
        if line.to <= line.from {
            return Err(TimelineError::invalid(
                format!("subtitles[{index}].to"),
                "a line ends after it starts",
            ));
        }
        if line.from < last {
            let problem = format!("{} starts before the line before it ends, at {last}", line.from);
            return Err(TimelineError::invalid(format!("subtitles[{index}].from"), problem));
        }
        last = line.to;
        check_key(|| format!("subtitles[{index}].key"), &line.key)?;
        if let Some(speaker) = &line.speaker {
            check_key(|| format!("subtitles[{index}].speaker"), speaker)?;
        }
    }
    Ok(())
}

impl TimelineDocument {
    /// Reads a document from RON text and checks it.
    pub fn from_ron(text: &str) -> Result<Self, TimelineError> {
        let document: Self = sapphire_serialize::from_ron(text).map_err(Box::new)?;
        document.check()?;
        Ok(document)
    }

    /// How many steps long its simulation half is.
    #[must_use]
    pub fn ticks(&self) -> u32 {
        match self.clock {
            TimelineClock::Real => 0,
            TimelineClock::Steps => tick_of(self.length),
        }
    }

    /// Checks everything, naming the field.
    pub fn check(&self) -> Result<(), TimelineError> {
        check_time(|| "length".to_owned(), self.length, MAX_LENGTH)?;
        if self.length <= 0.0 {
            return Err(TimelineError::invalid("length", "a timeline takes some time"));
        }
        if self.clock == TimelineClock::Steps && self.ticks() == 0 {
            return Err(TimelineError::invalid("length", "a `Steps` timeline is at least a step long"));
        }
        if let Some(camera) = &self.camera {
            check_camera(camera, self.length)?;
        }
        self.check_characters()?;
        self.check_holds()?;
        check_count("cues", self.cues.len())?;
        check_times("cues", self.cues.iter().map(|key| key.at), self.length, true)?;
        for (index, key) in self.cues.iter().enumerate() {
            check_name(|| format!("cues[{index}].cue"), &key.cue)?;
            if let Some(place) = key.place {
                check_position(|| format!("cues[{index}].place"), place)?;
            }
        }
        check_post(&self.post, self.length)?;
        check_subtitles(&self.subtitles, self.length)?;
        self.check_time_scale()?;
        check_count("events", self.events.len())?;
        check_times("events", self.events.iter().map(|key| key.at), self.length, true)?;
        for (index, key) in self.events.iter().enumerate() {
            check_name(|| format!("events[{index}].event"), &key.event)?;
            if self.clock == TimelineClock::Steps && tick_of(key.at) >= self.ticks() {
                let problem = "it falls on the timeline's end, which no step runs at";
                return Err(TimelineError::invalid(format!("events[{index}].at"), problem));
            }
        }
        self.beat_count().map(|_| ())
    }

    fn check_characters(&self) -> Result<(), TimelineError> {
        check_count("characters", self.characters.len())?;
        let mut roles = BTreeSet::new();
        for (index, track) in self.characters.iter().enumerate() {
            check_name(|| format!("characters[{index}].role"), &track.role)?;
            if !roles.insert(track.role.as_str()) {
                let problem = format!("{:?} has a track already", track.role);
                return Err(TimelineError::invalid(format!("characters[{index}].role"), problem));
            }
            let plays = format!("characters[{index}].plays");
            check_count(&plays, track.plays.len())?;
            let mut last = None;
            for (at, play) in track.plays.iter().enumerate() {
                check_name(|| format!("{plays}[{at}].row"), &play.row)?;
                check_time(|| format!("{plays}[{at}].from"), play.from, self.length)?;
                check_time(|| format!("{plays}[{at}].to"), play.to, self.length)?;
                if play.to <= play.from {
                    return Err(TimelineError::invalid(
                        format!("{plays}[{at}].to"),
                        "it ends after it starts",
                    ));
                }
                if last.is_some_and(|last| play.from < last) {
                    let problem = "it starts before the one before it ends";
                    return Err(TimelineError::invalid(format!("{plays}[{at}].from"), problem));
                }
                last = Some(play.to);
            }
            check_places(&format!("characters[{index}].places"), &track.places, self.length)?;
            let faces = format!("characters[{index}].faces");
            check_count(&faces, track.faces.len())?;
            check_times(&faces, track.faces.iter().map(|key| key.at), self.length, false)?;
            for (at, key) in track.faces.iter().enumerate() {
                check_name(|| format!("{faces}[{at}].expression"), &key.expression)?;
                check_face(&format!("{faces}[{at}]"), key.at, self.length, key.weight, key.blend)?;
            }
            check_looks(&format!("characters[{index}].looks"), &track.looks, self.length)?;
            for (at, curve) in track.curves.iter().enumerate() {
                check_name(|| format!("characters[{index}].curves[{at}].expression"), &curve.expression)?;
            }
            for (at, span) in track.face_clips.iter().enumerate() {
                check_name(|| format!("characters[{index}].face_clips[{at}].clip"), &span.clip)?;
            }
            check_face_lane(
                &format!("characters[{index}]"),
                track.curves.iter().map(|curve| (&curve.keys[..], Name::new(&curve.expression).as_u64())),
                track.face_clips.iter().map(|span| (span.from, span.to)),
                self.length,
            )?;
        }
        Ok(())
    }

    fn check_holds(&self) -> Result<(), TimelineError> {
        for (index, span) in self.holds.iter().enumerate() {
            check_name(|| format!("holds[{index}].hold"), &span.hold)?;
        }
        let rows: Vec<_> = self
            .holds
            .iter()
            .map(|span| HoldRow { hold: &span.hold, who: &span.who, from: span.from, to: span.to })
            .collect();
        check_holds(self.characters.iter().map(|track| &track.role), &rows, self.length)
    }

    fn check_time_scale(&self) -> Result<(), TimelineError> {
        check_count("time_scale", self.time_scale.len())?;
        if !self.time_scale.is_empty() && self.clock == TimelineClock::Real {
            let problem = "a `Real` timeline holds the simulation, so no step runs under its time scale";
            return Err(TimelineError::invalid("time_scale", problem));
        }
        let ticks = self.ticks();
        let mut free_from = 0;
        for (index, key) in self.time_scale.iter().enumerate() {
            check_time(|| format!("time_scale[{index}].at"), key.at, self.length)?;
            check_time(|| format!("time_scale[{index}].ramp"), key.ramp, self.length)?;
            if key.per_mille > MAX_PER_MILLE {
                let problem = format!("{} is past the limit of {MAX_PER_MILLE}", key.per_mille);
                return Err(TimelineError::invalid(format!("time_scale[{index}].per_mille"), problem));
            }
            let (at, ramp) = (tick_of(key.at), tick_of(key.ramp));
            if at < free_from {
                let problem =
                    format!("step {at} is before the key before it has finished, at step {free_from}");
                return Err(TimelineError::invalid(format!("time_scale[{index}].at"), problem));
            }
            let end = at + ramp;
            if end >= ticks {
                let problem = format!("it finishes on step {end}, past the timeline's last, {}", ticks - 1);
                return Err(TimelineError::invalid(format!("time_scale[{index}].at"), problem));
            }
            free_from = end + 1;
        }
        Ok(())
    }

    /// Called after temporal validation, so each ramp is bounded by the timeline's tick count.
    fn beat_count(&self) -> Result<usize, TimelineError> {
        let count = self
            .time_scale
            .iter()
            .fold(self.events.len(), |count, key| count + tick_of(key.ramp).max(1) as usize);
        if count > MAX_BEATS {
            let problem = format!("{count} beats, past the limit of {MAX_BEATS}");
            return Err(TimelineError::invalid("time_scale", problem));
        }
        Ok(count)
    }

    /// The beats by step, a step's time scale before its events and events in the document's order, with
    /// a refusal if there are more than a run should walk past.
    fn beats(&self) -> Result<Vec<Beat>, TimelineError> {
        let mut beats = Vec::with_capacity(self.beat_count()?);
        let mut speed = NORMAL_PER_MILLE;
        for key in &self.time_scale {
            let (at, ramp) = (tick_of(key.at), tick_of(key.ramp));
            // Whole numbers of per mille, so a ramp holds nothing a platform could round.
            let (from, to) = (i64::from(speed), i64::from(key.per_mille));
            if ramp == 0 {
                beats.push(Beat { tick: at, what: BeatKind::Scale { per_mille: key.per_mille } });
            }
            for step in 1..=ramp {
                let per_mille = from + (to - from) * i64::from(step) / i64::from(ramp);
                beats.push(Beat { tick: at + step, what: BeatKind::Scale { per_mille: per_mille as u32 } });
            }
            speed = key.per_mille;
        }
        for key in &self.events {
            // A timeline of no steps has one place for them: the first step after it.
            let tick = if self.ticks() == 0 { 0 } else { tick_of(key.at) };
            beats.push(Beat {
                tick,
                what: BeatKind::Event { event: Name::new(&key.event).as_u64(), value: key.value },
            });
        }
        // Stable, which is what keeps a step's time scale first and its events in order.
        beats.sort_by_key(|beat| beat.tick);
        Ok(beats)
    }

    /// The cooked form, after checking everything again: a document reflected into by an editor hasn't been
    /// through [`Self::from_ron`].
    pub fn cook(&self) -> Result<Timeline, TimelineError> {
        self.check()?;
        let timeline = Timeline {
            simulation: TimelineSimulation { ticks: self.ticks(), beats: self.beats()? },
            presentation: TimelinePresentation {
                length: self.length,
                clock: self.clock,
                camera: self.camera.clone(),
                characters: self
                    .characters
                    .iter()
                    .map(|track| CookedCharacter {
                        role: Name::new(&track.role).as_u64(),
                        plays: track
                            .plays
                            .iter()
                            .map(|play| CookedPlay {
                                row: Name::new(&play.row).as_u64(),
                                from: play.from,
                                to: play.to,
                            })
                            .collect(),
                        places: track.places.clone(),
                        faces: track
                            .faces
                            .iter()
                            .map(|key| CookedFace {
                                at: key.at,
                                expression: Name::new(&key.expression).as_u64(),
                                weight: key.weight,
                                blend: key.blend,
                            })
                            .collect(),
                        looks: track.looks.clone(),
                        curves: track
                            .curves
                            .iter()
                            .map(|curve| CookedCurve {
                                expression: Name::new(&curve.expression).as_u64(),
                                keys: curve.keys.clone(),
                            })
                            .collect(),
                        face_clips: track
                            .face_clips
                            .iter()
                            .map(|span| CookedFaceClip {
                                clip: Name::new(&span.clip).as_u64(),
                                from: span.from,
                                to: span.to,
                            })
                            .collect(),
                    })
                    .collect(),
                holds: self.holds.iter().map(HoldSpan::cooked).collect(),
                cues: self
                    .cues
                    .iter()
                    .map(|key| CookedCue {
                        at: key.at,
                        cue: Name::new(&key.cue).as_u64(),
                        place: key.place.unwrap_or([0.0; 3]),
                    })
                    .collect(),
                post: self.post.clone(),
                subtitles: self.subtitles.clone(),
            },
        };
        timeline.validate()?;
        Ok(timeline)
    }
}
