//! The cooked timeline (`.stimeline`): an rkyv archive, which the runtime copies out once at load.
//!
//! Two halves, because they live by different rules. [`TimelineSimulation`] is the simulation's, loaded
//! between steps and read inside them, and a replay pins a digest of it
//! ([`TimelineSimulation::digest`]). [`TimelinePresentation`] is everything else, which only the sequencer
//! reads and which can change with no replay moving.
//!
//! No upgrades, like every cooked format: a changed layout takes a version bump and recooks from its
//! document.
//!
//! [`Timeline::read`] takes bytes that came from a pack, which needn't have come from our cooker: bytecheck
//! rules out a bad archive, and [`Timeline::validate`] everything the runtime would otherwise have to
//! trust, by the same checks a document gets, so a field a document can't hold a pack can't either.

use std::collections::BTreeSet;

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::AlignedVec;
use xxhash_rust::xxh3::Xxh3;

use crate::document::{
    CameraTrack, LookKey, MAX_LENGTH, MAX_PER_MILLE, PlaceKey, PostTrack, ScalarKey, SubtitleKey,
    TimelineClock, TimelineError, check_camera, check_count, check_face, check_face_lane, check_looks,
    check_places, check_position, check_post, check_subtitles, check_times, tick_of,
};

/// Conventional file extension for cooked timelines.
pub const TIMELINE_EXTENSION: &str = "stimeline";

/// The most beats a timeline's simulation half may hold. A beat is a few nanoseconds on the step it falls
/// on, and a ramp takes one a step, so this is over a minute of nothing but ramps.
pub const MAX_BEATS: usize = 4096;

/// A cooked timeline. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::timeline"]
pub struct Timeline {
    pub simulation: TimelineSimulation,
    pub presentation: TimelinePresentation,
}

impl Versioned for Timeline {
    /// 1: M3 Q1. 2: M5 C5's faces and looks, in the presentation half. 3: M5 L8's focus, on the camera's
    /// keys. 4: M6 A23's face lane, a character's curves and face clips.
    const VERSION: u32 = 4;
}

/// All the simulation reads of a timeline. Everything here is in a replay's digest.
#[derive(Clone, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct TimelineSimulation {
    /// How many steps it holds input for: 0 for [`TimelineClock::Real`], which takes none.
    pub ticks: u32,
    /// By ascending tick, each before `ticks`, or at 0 if there are no ticks: then all of them fire on the
    /// first step after it.
    pub beats: Vec<Beat>,
}

/// Something that happens to the simulation at a step of a timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct Beat {
    /// The step, counting from 0: the first step after the timeline starts.
    pub tick: u32,
    pub what: BeatKind,
}

/// What a [`Beat`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum BeatKind {
    /// The world clock runs at this speed from the next step on, under `ScaleSource::Cinematic`.
    Scale { per_mille: u32 },
    /// Gameplay is told this, by the name's hash.
    Event { event: u64, value: i32 },
}

/// What only the sequencer reads of a timeline.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct TimelinePresentation {
    /// In seconds.
    pub length: f32,
    pub clock: TimelineClock,
    pub camera: Option<CameraTrack>,
    pub characters: Vec<CookedCharacter>,
    pub cues: Vec<CookedCue>,
    pub post: Vec<PostTrack>,
    pub subtitles: Vec<SubtitleKey>,
}

/// A character's part, by the hashes of its names.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedCharacter {
    pub role: u64,
    pub plays: Vec<CookedPlay>,
    pub places: Vec<PlaceKey>,
    pub faces: Vec<CookedFace>,
    pub looks: Vec<LookKey>,
    /// M6 A23: presets' weights over time, each preset once.
    pub curves: Vec<CookedCurve>,
    /// M6 A23: clips of morph weights alone, by strictly later, non-overlapping spans.
    pub face_clips: Vec<CookedFaceClip>,
}

/// A preset's weight over time (M6 A23), by its preset's name's hash.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedCurve {
    pub expression: u64,
    /// At least one, by strictly later times, each a weight of 0 to 1.
    pub keys: Vec<ScalarKey>,
}

/// A clip of morph weights alone over a span (M6 A23), by its name's hash in the character's graph.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedFaceClip {
    pub clip: u64,
    pub from: f32,
    pub to: f32,
}

/// An expression a face shows from a time on, by its preset's name's hash.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedFace {
    pub at: f32,
    pub expression: u64,
    pub weight: f32,
    pub blend: f32,
}

/// A row of a graph, played from its start.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedPlay {
    pub row: u64,
    pub from: f32,
    pub to: f32,
}

/// A row of the cue table, by its name's hash.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedCue {
    pub at: f32,
    pub cue: u64,
    pub place: [f32; 3],
}

impl Timeline {
    /// Whether any of its camera's keys has focus (M5 L8): what a game that may play it declares for the
    /// renderer's warm-up (`PipelineInventory::focus`).
    #[must_use]
    pub fn has_focus(&self) -> bool {
        self.presentation
            .camera
            .as_ref()
            .is_some_and(|camera| camera.keys.iter().any(|key| key.focus.is_some()))
    }

    pub fn to_cooked(&self) -> Result<AlignedVec, TimelineError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes, checking the envelope, the archive and every value the runtime reads
    /// ([`Self::validate`]). What it allocates, the bytes paid for.
    pub fn read(bytes: &[u8]) -> Result<Self, TimelineError> {
        let timeline = Self::from_archived(sapphire_serialize::access::<Self>(bytes)?);
        timeline.validate()?;
        Ok(timeline)
    }

    /// The timeline, from where the asset server holds it: it's a player and a simulation's to keep past
    /// any handle.
    #[must_use]
    pub fn from_archived(archived: &ArchivedTimeline) -> Self {
        rkyv::deserialize::<Self, rkyv::rancor::Error>(archived)
            .expect("an archive bytecheck accepted deserializes: it holds only plain values and strings")
    }

    /// Everything the runtime relies on without looking, for bytes that may be anyone's.
    pub fn validate(&self) -> Result<(), TimelineError> {
        let (simulation, presentation) = (&self.simulation, &self.presentation);
        let length = presentation.length;
        if !(length > 0.0 && length <= MAX_LENGTH) {
            return Err(TimelineError::invalid("length", format!("{length} is outside 0 to {MAX_LENGTH}")));
        }
        let ticks = match presentation.clock {
            TimelineClock::Real => 0,
            TimelineClock::Steps => tick_of(length),
        };
        if simulation.ticks != ticks || (presentation.clock == TimelineClock::Steps && ticks == 0) {
            let problem = format!("{} steps, for a timeline of {length} seconds", simulation.ticks);
            return Err(TimelineError::invalid("ticks", problem));
        }
        simulation.validate()?;
        if let Some(camera) = &presentation.camera {
            check_camera(camera, length)?;
        }
        check_count("characters", presentation.characters.len())?;
        let mut roles = BTreeSet::new();
        for (index, character) in presentation.characters.iter().enumerate() {
            if !roles.insert(character.role) {
                return Err(TimelineError::invalid(
                    format!("characters[{index}].role"),
                    "a role has a track already",
                ));
            }
            let plays = format!("characters[{index}].plays");
            check_count(&plays, character.plays.len())?;
            let mut last = None;
            for (at, play) in character.plays.iter().enumerate() {
                let bad = !(play.from >= 0.0 && play.to > play.from && play.to <= length)
                    || last.is_some_and(|last| play.from < last);
                if bad {
                    let problem = format!("{} to {} isn't in order within {length}", play.from, play.to);
                    return Err(TimelineError::invalid(format!("{plays}[{at}]"), problem));
                }
                last = Some(play.to);
            }
            check_places(&format!("characters[{index}].places"), &character.places, length)?;
            let faces = format!("characters[{index}].faces");
            check_count(&faces, character.faces.len())?;
            check_times(&faces, character.faces.iter().map(|key| key.at), length, false)?;
            for (at, key) in character.faces.iter().enumerate() {
                check_face(&format!("{faces}[{at}]"), key.at, length, key.weight, key.blend)?;
            }
            check_looks(&format!("characters[{index}].looks"), &character.looks, length)?;
            check_face_lane(
                &format!("characters[{index}]"),
                character.curves.iter().map(|curve| (&curve.keys[..], curve.expression)),
                character.face_clips.iter().map(|span| (span.from, span.to)),
                length,
            )?;
        }
        check_count("cues", presentation.cues.len())?;
        check_times("cues", presentation.cues.iter().map(|cue| cue.at), length, true)?;
        for (index, cue) in presentation.cues.iter().enumerate() {
            check_position(|| format!("cues[{index}].place"), cue.place)?;
        }
        check_post(&presentation.post, length)?;
        check_subtitles(&presentation.subtitles, length)
    }
}

impl TimelineSimulation {
    /// What the simulation relies on without looking.
    pub fn validate(&self) -> Result<(), TimelineError> {
        if self.beats.len() > MAX_BEATS {
            let problem = format!("{} beats, past the limit of {MAX_BEATS}", self.beats.len());
            return Err(TimelineError::invalid("beats", problem));
        }
        let mut last = 0;
        for (index, beat) in self.beats.iter().enumerate() {
            if beat.tick < last || beat.tick >= self.ticks.max(1) {
                let problem = format!("step {} isn't in order within {} steps", beat.tick, self.ticks);
                return Err(TimelineError::invalid(format!("beats[{index}].tick"), problem));
            }
            last = beat.tick;
            if let BeatKind::Scale { per_mille } = beat.what {
                if self.ticks == 0 {
                    let problem = "a timeline of no steps has no step for a time scale to run under";
                    return Err(TimelineError::invalid(format!("beats[{index}]"), problem));
                }
                if per_mille > MAX_PER_MILLE {
                    let problem = format!("{per_mille} is past the limit of {MAX_PER_MILLE}");
                    return Err(TimelineError::invalid(format!("beats[{index}]"), problem));
                }
            }
        }
        Ok(())
    }

    /// The hash of everything a run depends on: what a replay pins, in `tables_hash`, so a change here
    /// reads as changed tables rather than as a broken simulation. It hashes values, not an archive's
    /// layout, and they're all whole numbers.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut hasher = Xxh3::new();
        hasher.update(&self.ticks.to_le_bytes());
        hasher.update(&(self.beats.len() as u64).to_le_bytes());
        for beat in &self.beats {
            hasher.update(&beat.tick.to_le_bytes());
            match beat.what {
                BeatKind::Scale { per_mille } => {
                    hasher.update(&[0]);
                    hasher.update(&per_mille.to_le_bytes());
                }
                BeatKind::Event { event, value } => {
                    hasher.update(&[1]);
                    hasher.update(&event.to_le_bytes());
                    hasher.update(&value.to_le_bytes());
                }
            }
        }
        hasher.digest()
    }
}

#[cfg(test)]
mod tests {
    use sapphire_serialize::CookedError;

    use super::*;
    use crate::document::TimelineDocument;

    const CINEMATIC: &str = include_str!("../test_content/cinematic.timeline.ron");
    const CUTSCENE: &str = include_str!("../test_content/cutscene.timeline.ron");
    const FACE_LANE: &str = include_str!("../test_content/face_lane.timeline.ron");

    fn cook(text: &str) -> Timeline {
        TimelineDocument::from_ron(text).expect("the document reads").cook().expect("it cooks")
    }

    #[test]
    fn cooked_roles_are_unique_and_discrete_keys_must_have_a_visible_interval() {
        let mut timeline = cook(CUTSCENE);
        let tracks = &mut timeline.presentation.characters;
        tracks[1].role = tracks[0].role;
        assert_eq!(field_of(timeline.validate().unwrap_err()), "characters[1].role");
        let mut timeline = cook(CUTSCENE);
        timeline.presentation.characters[0].faces[1].at = timeline.presentation.length;
        assert_eq!(field_of(timeline.validate().unwrap_err()), "characters[0].faces[1].at");
        let mut timeline = cook(CUTSCENE);
        timeline.presentation.camera.as_mut().unwrap().keys[2].at = timeline.presentation.length;
        assert_eq!(field_of(timeline.validate().unwrap_err()), "camera.keys[2].at");
        timeline.presentation.camera.as_mut().unwrap().keys[2].ease = crate::Ease::Linear;
        timeline.presentation.cues.last_mut().unwrap().at = timeline.presentation.length;
        timeline.validate().unwrap();
    }

    /// The test document with `from` swapped for `to`, which must be there.
    fn with(text: &str, from: &str, to: &str) -> Result<TimelineDocument, TimelineError> {
        assert!(text.contains(from), "{from:?} isn't in the document");
        TimelineDocument::from_ron(&text.replacen(from, to, 1))
    }

    fn field_of(error: TimelineError) -> String {
        match error {
            TimelineError::Invalid { field, .. } => field,
            other => panic!("expected a named field, got {other}"),
        }
    }

    fn is_event(beat: &Beat) -> bool {
        matches!(beat.what, BeatKind::Event { .. })
    }

    #[test]
    fn beat_limit_counts_ramp_steps_and_events_before_materializing() {
        let mut document = TimelineDocument::from_ron(CINEMATIC).unwrap();
        document.length = 3600.0;
        document.camera = None;
        document.cues.clear();
        document.time_scale = vec![crate::ScaleKey { at: 0.0, per_mille: 250, ramp: 4095.0 / 60.0 }];
        document.events = vec![crate::EventKey { at: 0.0, event: "first".to_owned(), value: 1 }];
        let timeline = document.cook().unwrap();
        assert_eq!(timeline.simulation.beats.len(), MAX_BEATS);
        document.events.push(crate::EventKey { at: 0.0, event: "second".to_owned(), value: 2 });
        let error = document.check().unwrap_err();
        assert!(error.to_string().contains("4097 beats, past the limit of 4096"), "{error}");
        document.events[1].event.clear();
        assert_eq!(
            field_of(document.check().unwrap_err()),
            "events[1].event",
            "field errors still precede the beat limit"
        );
    }

    #[test]
    fn a_cook_is_repeatable_and_reads_back() {
        for text in [CINEMATIC, CUTSCENE, FACE_LANE] {
            let (one, two) = (cook(text).to_cooked().unwrap(), cook(text).to_cooked().unwrap());
            assert_eq!(*one, *two);
            assert_eq!(Timeline::read(&one).expect("what a cook writes reads"), cook(text));
        }
    }

    #[test]
    fn a_cutscenes_simulation_half_is_no_steps_long_with_its_events_on_the_first() {
        let timeline = cook(CUTSCENE);
        assert_eq!(timeline.simulation.ticks, 0);
        assert!(!timeline.simulation.beats.is_empty());
        assert!(timeline.simulation.beats.iter().all(|beat| beat.tick == 0 && is_event(beat)));
    }

    #[test]
    fn beats_fall_on_whole_steps_with_a_steps_time_scale_first() {
        let timeline = cook(CINEMATIC);
        assert_eq!(timeline.simulation.ticks, 150);
        let ticks: Vec<u32> = timeline.simulation.beats.iter().map(|beat| beat.tick).collect();
        assert!(ticks.is_sorted(), "{ticks:?}");
        let at_45: Vec<&Beat> = timeline.simulation.beats.iter().filter(|beat| beat.tick == 45).collect();
        assert!(matches!(at_45[0].what, BeatKind::Scale { per_mille: 300 }), "{at_45:?}");
        assert!(is_event(at_45[1]), "{at_45:?}");
    }

    #[test]
    fn a_ramp_is_a_beat_a_step_in_whole_numbers() {
        let timeline = cook(CINEMATIC);
        let ramp: Vec<(u32, u32)> = timeline
            .simulation
            .beats
            .iter()
            .filter_map(|beat| match beat.what {
                BeatKind::Scale { per_mille } if beat.tick > 45 => Some((beat.tick, per_mille)),
                _ => None,
            })
            .collect();
        // From 300 back to normal over 6 steps, on the steps after the key.
        assert_eq!(ramp, [(91, 416), (92, 533), (93, 650), (94, 766), (95, 883), (96, 1000)]);
    }

    #[test]
    fn the_digest_is_pinned_and_moves_with_every_field() {
        let simulation = cook(CINEMATIC).simulation;
        // One value on every architecture: all it hashes is whole numbers, from decimal text.
        assert_eq!(simulation.digest(), PINNED_DIGEST, "a change here moves every timeline's replays");

        let moved = |change: fn(&mut TimelineSimulation)| {
            let mut changed = simulation.clone();
            change(&mut changed);
            assert_ne!(changed.digest(), simulation.digest());
        };
        moved(|sim| sim.ticks += 1);
        moved(|sim| sim.beats[0].tick += 1);
        moved(|sim| {
            sim.beats.pop();
        });
        moved(|sim| {
            let scale = sim.beats.iter_mut().find(|beat| !is_event(beat)).expect("a scale");
            scale.what = BeatKind::Scale { per_mille: 301 };
        });
        moved(|sim| {
            let beat = sim.beats.iter_mut().find(|beat| is_event(beat)).expect("an event");
            let BeatKind::Event { value, .. } = &mut beat.what else { unreachable!() };
            *value += 1;
        });
        moved(|sim| {
            let beat = sim.beats.iter_mut().find(|beat| is_event(beat)).expect("an event");
            let BeatKind::Event { event, .. } = &mut beat.what else { unreachable!() };
            *event ^= 1;
        });
    }

    #[test]
    fn presentation_stays_out_of_the_digest() {
        let digest = cook(CINEMATIC).simulation.digest();
        let moved = with(CINEMATIC, "fov_degrees: 35.0", "fov_degrees: 36.0").unwrap();
        assert_eq!(moved.cook().unwrap().simulation.digest(), digest);
        // M5 C5: faces and looks are presentation's, so a cutscene with none has the digest it has with them.
        let mut plain = TimelineDocument::from_ron(CUTSCENE).unwrap();
        assert!(!plain.characters[0].faces.is_empty() && !plain.characters[0].looks.is_empty());
        let digest = plain.cook().unwrap().simulation.digest();
        plain.characters[0].faces.clear();
        plain.characters[0].looks.clear();
        assert_eq!(plain.cook().unwrap().simulation.digest(), digest);
    }

    /// M5 C5, L8 and M6 A23: a version 1 document loads as a version 4 one with no faces, looks, focus or face
    /// lane, a version 2 one with no focus or face lane, and a version 3 one with no face lane; a version past
    /// this build's, or before the first, doesn't.
    #[test]
    fn a_version_1_document_loads_and_others_are_refused() {
        assert!(CINEMATIC.contains("version: 1,"), "the cinematic is the version 1 document the tests keep");
        let old = TimelineDocument::from_ron(CINEMATIC).expect("version 1 loads");
        assert!(old.characters.iter().all(|track| track.faces.is_empty() && track.looks.is_empty()));
        for version in ["version: 2,", "version: 3,", "version: 4,"] {
            let current =
                with(CINEMATIC, "version: 1,", version).expect("and is a version 2, 3 and 4 document");
            assert_eq!(current, old, "{version}");
        }
        for version in ["version: 0,", "version: 5,"] {
            let error = with(CINEMATIC, "version: 1,", version).unwrap_err();
            assert!(matches!(error, TimelineError::Document(_)), "{version}: {error}");
        }
        // Writing it out says version 4, and leaves out the empty tracks, focus and face lane an older reader
        // wouldn't know.
        let text = sapphire_serialize::to_ron(&old).unwrap();
        let unknown =
            ["faces", "looks", "focus", "curves", "face_clips"].iter().any(|field| text.contains(field));
        assert!(text.contains("version: 4") && !unknown, "{text}");
        assert_eq!(TimelineDocument::from_ron(&text).unwrap(), old);
    }

    #[test]
    fn a_face_key_has_a_full_weight_and_the_usual_blend_unless_it_says() {
        let document = TimelineDocument::from_ron(CUTSCENE).unwrap();
        let faces = &document.characters[0].faces;
        assert_eq!((faces[0].weight, faces[0].blend), (0.8, 0.4));
        assert_eq!((faces[1].weight, faces[1].blend), (1.0, crate::DEFAULT_FACE_BLEND));
        let cooked = cook(CUTSCENE);
        let face = cooked.presentation.characters[0].faces[1];
        assert_eq!(face.expression, sapphire_core::Name::new("surprised").as_u64());
    }

    /// Each row: what to change in a test document, and the field the refusal must name.
    #[test]
    fn checks_name_the_field() {
        let cases: &[(&str, &str, &str, &str)] = &[
            (CINEMATIC, "length: 2.5", "length: 0.0", "length"),
            (CINEMATIC, "length: 2.5", "length: 0.001", "length"),
            (CINEMATIC, "length: 2.5", "length: 90000.0", "length"),
            (CINEMATIC, "blend_in: 0.15", "blend_in: -1.0", "camera.blend_in"),
            (CINEMATIC, "blend_out: 0.2", "blend_out: 1000.0", "camera.blend_out"),
            (CUTSCENE, "at: 3.0, eye", "at: 6.0, eye", "camera.keys[2].at"),
            (CUTSCENE, "at: 3.0, expression", "at: 6.0, expression", "characters[0].faces[1].at"),
            (CINEMATIC, "at: 2.0, eye", "at: 0.5, eye", "camera.keys[2].at"),
            (CINEMATIC, "at: 2.0, eye", "at: 9.0, eye", "camera.keys[2].at"),
            (CINEMATIC, "fov_degrees: 35.0", "fov_degrees: 0.5", "camera.keys[0].fov_degrees"),
            (CINEMATIC, "eye: (0.0, 1.6, -4.0)", "eye: (9e9, 1.6, -4.0)", "camera.keys[0].eye"),
            (CINEMATIC, "eye: (0.0, 1.6, -4.0)", "eye: (0.0, 1.4, 0.0)", "camera.keys[0].look_at"),
            (CINEMATIC, "per_mille: 300", "per_mille: 20000", "time_scale[0].per_mille"),
            (CINEMATIC, "at: 1.5, per_mille", "at: 0.5, per_mille", "time_scale[1].at"),
            (CINEMATIC, "at: 1.5, per_mille", "at: 2.45, per_mille", "time_scale[1].at"),
            (CINEMATIC, "ramp: 0.1", "ramp: -0.1", "time_scale[1].ramp"),
            (CINEMATIC, "at: 2.0, event", "at: 2.5, event", "events[2].at"),
            (CINEMATIC, "at: 2.0, event", "at: 0.5, event", "events[2].at"),
            (CINEMATIC, "event: \"guard_up\"", "event: \"\"", "events[0].event"),
            (CUTSCENE, "key: \"intro-first-line\"", "key: \"Hello, world!\"", "subtitles[0].key"),
            (CUTSCENE, "speaker: Some(\"hero-name\")", "speaker: Some(\"\")", "subtitles[0].speaker"),
            (CUTSCENE, "from: 3.0, to: 5.0", "from: 2.0, to: 5.0", "subtitles[1].from"),
            (CUTSCENE, "from: 3.0, to: 5.0", "from: 3.0, to: 3.0", "subtitles[1].to"),
            (CUTSCENE, "role: \"villain\"", "role: \"hero\"", "characters[1].role"),
            (
                CUTSCENE,
                "row: \"bow\", from: 0.5, to: 2.0",
                "row: \"bow\", from: 2.0, to: 1.0",
                "characters[0].plays[0].to",
            ),
            (CUTSCENE, "row: \"wave\", from: 2.5", "row: \"wave\", from: 1.5", "characters[0].plays[1].from"),
            (CUTSCENE, "yaw_degrees: 180.0", "yaw_degrees: inf", "characters[0].places[0].yaw_degrees"),
            (CUTSCENE, "(at: 5.0, value: 0.0)", "(at: 5.0, value: 1.0)", "post[0].keys[2].value"),
            (CUTSCENE, "parameter: Vignette", "parameter: Exposure", "post[1].parameter"),
            (CUTSCENE, "at: 1.0, cue", "at: 9.0, cue", "cues[0].at"),
            (CUTSCENE, "cue: \"bell\"", "cue: \"\"", "cues[0].cue"),
            (CUTSCENE, "(at: 3.0, expression", "(at: 1.0, expression", "characters[0].faces[1].at"),
            (CUTSCENE, "expression: \"surprised\"", "expression: \"\"", "characters[0].faces[1].expression"),
            (CUTSCENE, "weight: 0.8", "weight: 1.5", "characters[0].faces[0].weight"),
            (CUTSCENE, "blend: 0.4", "blend: -0.1", "characters[0].faces[0].blend"),
            (CUTSCENE, "(at: 4.5, look_at", "(at: 9.0, look_at", "characters[0].looks[2].at"),
            (CUTSCENE, "Some((2.0, 1.5, 2.0))", "Some((2.0, 9e9, 2.0))", "characters[0].looks[1].look_at"),
        ];
        for &(text, from, to, field) in cases {
            let error = with(text, from, to).expect_err(to);
            assert_eq!(field_of(error), field, "{from} → {to}");
        }
    }

    #[test]
    fn a_held_timeline_can_have_no_time_scale() {
        let text = CUTSCENE.replacen("time_scale: []", "time_scale: [(at: 0.0, per_mille: 500)]", 1);
        assert_eq!(field_of(TimelineDocument::from_ron(&text).unwrap_err()), "time_scale");
    }

    #[test]
    fn an_unknown_field_is_refused() {
        let error = with(CINEMATIC, "length: 2.5", "length: 2.5, lenght: 2.5").unwrap_err();
        assert!(matches!(error, TimelineError::Document(_)), "{error}");
    }

    #[test]
    fn hostile_bytes_are_refused_never_panicking() {
        let bytes = cook(CINEMATIC).to_cooked().unwrap();
        for length in 0..bytes.len() {
            let mut truncated = AlignedVec::<16>::new();
            truncated.extend_from_slice(&bytes[..length]);
            assert!(Timeline::read(&truncated).is_err(), "cut to {length} bytes");
        }
        // Every byte, turned over: either it's refused, or what it says passed the checks.
        for at in 0..bytes.len() {
            let mut flipped = AlignedVec::<16>::new();
            flipped.extend_from_slice(&bytes);
            flipped[at] ^= 0xff;
            if let Ok(timeline) = Timeline::read(&flipped) {
                timeline.validate().expect("read holds it to the rules");
            }
        }
    }

    #[test]
    fn another_kinds_bytes_are_refused() {
        #[derive(TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
        #[type_path = "sapphire::test"]
        struct Other {
            value: u32,
        }
        impl Versioned for Other {
            const VERSION: u32 = 1;
        }
        let other = sapphire_serialize::to_cooked(&Other { value: 7 }).unwrap();
        assert!(matches!(Timeline::read(&other), Err(TimelineError::Cooked(CookedError::Header(_)))));
    }

    /// Each row: a thing a document can't say, which bytes might, and the field it's refused by.
    #[test]
    fn values_a_document_cant_hold_a_pack_cant_either() {
        let good = cook(CINEMATIC);
        type Case = (&'static str, fn(&mut Timeline));
        let cases: &[Case] = &[
            ("length", |t| t.presentation.length = f32::NAN),
            ("length", |t| t.presentation.length = f32::INFINITY),
            ("ticks", |t| t.simulation.ticks = 1 << 30),
            ("beats[1].tick", |t| t.simulation.beats[1].tick = 0),
            ("beats[0].tick", |t| t.simulation.beats[0].tick = 1 << 20),
            ("beats[0]", |t| t.simulation.beats[0].what = BeatKind::Scale { per_mille: u32::MAX }),
            ("camera.keys[0].fov_degrees", |t| {
                t.presentation.camera.as_mut().unwrap().keys[0].fov_degrees = f32::NAN;
            }),
            ("camera.keys[1].at", |t| t.presentation.camera.as_mut().unwrap().keys[1].at = 0.0),
            ("camera.keys", |t| t.presentation.camera.as_mut().unwrap().keys.clear()),
        ];
        for &(field, tamper) in cases {
            let mut tampered = good.clone();
            tamper(&mut tampered);
            let bytes = tampered.to_cooked().unwrap();
            assert_eq!(field_of(Timeline::read(&bytes).unwrap_err()), field);
        }
    }

    /// M5 C5's faces and looks, as bytes might have them and no document can.
    #[test]
    fn a_face_or_look_a_document_cant_hold_a_pack_cant_either() {
        let good = cook(CUTSCENE);
        type Case = (&'static str, fn(&mut CookedCharacter));
        let cases: &[Case] = &[
            ("characters[0].faces[0].weight", |c| c.faces[0].weight = f32::NAN),
            ("characters[0].faces[1].blend", |c| c.faces[1].blend = f32::INFINITY),
            ("characters[0].faces[1].at", |c| c.faces[1].at = 0.0),
            ("characters[0].looks[0].look_at", |c| c.looks[0].look_at = Some([0.0, f32::NAN, 0.0])),
            ("characters[0].looks[2].at", |c| c.looks[2].at = 60.0),
        ];
        for &(field, tamper) in cases {
            let mut tampered = good.clone();
            tamper(&mut tampered.presentation.characters[0]);
            let bytes = tampered.to_cooked().unwrap();
            assert_eq!(field_of(Timeline::read(&bytes).unwrap_err()), field);
        }
    }

    /// M6 A23: a face lane cooks into the presentation half alone, reading back, its names hashed. (That a version 3
    /// document reads as before is `tests/digests.rs`' pinned digests and `a_version_1_document_loads_and_others_are_refused`.)
    #[test]
    fn a_face_lane_cooks_into_presentation_alone() {
        let timeline = cook(FACE_LANE);
        let hero = &timeline.presentation.characters[0];
        assert_eq!(hero.curves.len(), 2);
        assert_eq!(hero.curves[0].expression, sapphire_core::Name::new("happy").as_u64());
        assert_eq!(hero.curves[0].keys[1].ease, crate::Ease::Smooth);
        assert_eq!(hero.face_clips[0].clip, sapphire_core::Name::new("wince").as_u64());
        assert_eq!((hero.face_clips[1].from, hero.face_clips[1].to), (2.5, 3.0), "spans may touch");
        let mut plain = TimelineDocument::from_ron(FACE_LANE).unwrap();
        plain.characters[0].curves.clear();
        plain.characters[0].face_clips.clear();
        assert_eq!(
            plain.cook().unwrap().simulation,
            timeline.simulation,
            "the face lane is presentation alone"
        );
        assert_ne!(plain.cook().unwrap().presentation, timeline.presentation);
    }

    /// M6 A23: what a face lane can't say, refused by its field, in a document and in bytes a pack might hold.
    #[test]
    fn a_face_lane_refuses_by_field() {
        let cases: &[(&str, &str, &str)] = &[
            ("value: 0.8, ease: Smooth", "value: 1.5, ease: Smooth", "characters[0].curves[0].keys[1].value"),
            (
                "value: 0.8, ease: Smooth",
                "value: -0.1, ease: Smooth",
                "characters[0].curves[0].keys[1].value",
            ),
            ("(at: 3.0, value: 0.8)", "(at: 0.75, value: 0.8)", "characters[0].curves[0].keys[2].at"),
            ("(at: 3.5, value: 0.0)", "(at: 9.0, value: 0.0)", "characters[0].curves[0].keys[3].at"),
            ("expression: \"blinkLeft\"", "expression: \"happy\"", "characters[0].curves[1].expression"),
            ("expression: \"blinkLeft\"", "expression: \"\"", "characters[0].curves[1].expression"),
            (
                "keys: [(at: 2.0, value: 0.0), (at: 2.25, value: 1.0), (at: 2.5, value: 0.0)]",
                "keys: []",
                "characters[0].curves[1].keys",
            ),
            // One key would drive its preset for one instant, which a playhead on a real clock never lands on.
            (
                "keys: [(at: 2.0, value: 0.0), (at: 2.25, value: 1.0), (at: 2.5, value: 0.0)]",
                "keys: [(at: 2.25, value: 1.0)]",
                "characters[0].curves[1].keys",
            ),
            (
                "(clip: \"wince\", from: 1.5, to: 2.5)",
                "(clip: \"wince\", from: 1.5, to: 1.5)",
                "characters[0].face_clips[0].to",
            ),
            (
                "(clip: \"wince\", from: 2.5, to: 3.0)",
                "(clip: \"wince\", from: 2.0, to: 3.0)",
                "characters[0].face_clips[1].from",
            ),
            (
                "(clip: \"wince\", from: 2.5, to: 3.0)",
                "(clip: \"wince\", from: 2.5, to: 5.0)",
                "characters[0].face_clips[1].to",
            ),
            ("(clip: \"wince\", from: 1.5", "(clip: \"\", from: 1.5", "characters[0].face_clips[0].clip"),
        ];
        for &(from, to, field) in cases {
            let error = with(FACE_LANE, from, to).expect_err(to);
            assert_eq!(field_of(error), field, "{from} → {to}");
        }
        let unknown =
            with(FACE_LANE, "(clip: \"wince\", from: 1.5", "(clip: \"wince\", loops: true, from: 1.5");
        assert!(matches!(unknown.unwrap_err(), TimelineError::Document(_)));

        let good = cook(FACE_LANE);
        type Case = (&'static str, fn(&mut CookedCharacter));
        let cases: &[Case] = &[
            ("characters[0].curves[0].keys[1].value", |c| c.curves[0].keys[1].value = f32::NAN),
            ("characters[0].curves[0].keys[2].at", |c| c.curves[0].keys[2].at = 0.0),
            ("characters[0].curves[1].keys", |c| c.curves[1].keys.clear()),
            ("characters[0].curves[1].keys", |c| c.curves[1].keys.truncate(1)),
            ("characters[0].curves[1].expression", |c| c.curves[1].expression = c.curves[0].expression),
            ("characters[0].face_clips[0].to", |c| c.face_clips[0].to = f32::NAN),
            ("characters[0].face_clips[1].from", |c| c.face_clips[1].from = 1.0),
        ];
        for &(field, tamper) in cases {
            let mut tampered = good.clone();
            tamper(&mut tampered.presentation.characters[0]);
            let bytes = tampered.to_cooked().unwrap();
            assert_eq!(field_of(Timeline::read(&bytes).unwrap_err()), field);
        }
    }

    /// A timeline of no steps with a scale in it, which no document makes.
    #[test]
    fn a_time_scale_in_no_steps_is_refused() {
        let mut timeline = cook(CUTSCENE);
        timeline.simulation.beats[0].what = BeatKind::Scale { per_mille: 500 };
        let bytes = timeline.to_cooked().unwrap();
        assert_eq!(field_of(Timeline::read(&bytes).unwrap_err()), "beats[0]");
    }

    /// What the tests of a skip lean on: if these documents lost a track, those tests would hold nothing.
    #[test]
    fn the_test_documents_hold_every_track() {
        let cutscene = TimelineDocument::from_ron(CUTSCENE).unwrap();
        assert!(cutscene.camera.is_some());
        assert!(!cutscene.characters.is_empty() && !cutscene.cues.is_empty());
        assert!(!cutscene.post.is_empty() && !cutscene.subtitles.is_empty() && !cutscene.events.is_empty());
        let cinematic = TimelineDocument::from_ron(CINEMATIC).unwrap();
        assert!(!cinematic.time_scale.is_empty() && !cinematic.events.is_empty());
    }

    const PINNED_DIGEST: u64 = 2869729819227249548;

    /// The cutscene's first and last camera keys with focus (M5 L8): a version 3 document.
    fn focused(first: &str, last: &str) -> Result<TimelineDocument, TimelineError> {
        let text = CUTSCENE.replacen("version: 2,", "version: 3,", 1).replacen(
            "fov_degrees: 35.0)",
            &format!("fov_degrees: 35.0, focus: Some({first}))"),
            1,
        );
        with(
            &text,
            "fov_degrees: 40.0, ease: Cut)",
            &format!("fov_degrees: 40.0, ease: Cut, focus: Some({last}))"),
        )
    }

    const ON_HERO: &str = "(on: Role(\"hero\"), sharp: 0.3, near: 1.0, far: 6.0, blur: 0.01)";

    /// M5 L8: a focus key reads by each target, cooks into the presentation half and reads back, and moves no
    /// digest: the same document without it has the same simulation half.
    #[test]
    fn focus_keys_read_cook_and_move_no_digest() {
        let document = focused("(on: Distance(4.0), near: 0.5, far: 3.0, blur: 0.02)", ON_HERO).unwrap();
        let keys = &document.camera.as_ref().unwrap().keys;
        let first = keys[0].focus.as_ref().unwrap();
        assert_eq!((&first.on, first.sharp, first.blur), (&crate::FocusOn::Distance(4.0), 0.0, 0.02));
        assert!(keys[1].focus.is_none(), "a key without focus is sharp everywhere");
        assert_eq!(keys[2].focus.as_ref().unwrap().on, crate::FocusOn::Role("hero".to_owned()));
        let point =
            focused("(on: Point((0.0, 1.5, 0.0)), near: 1.0, far: 1.0, blur: 0.005)", ON_HERO).unwrap();
        let point = point.camera.unwrap().keys.swap_remove(0).focus.unwrap();
        assert!(matches!(point.on, crate::FocusOn::Point(_)));

        let timeline = document.cook().unwrap();
        assert!(timeline.has_focus() && !cook(CUTSCENE).has_focus() && !cook(CINEMATIC).has_focus());
        let bytes = timeline.to_cooked().unwrap();
        assert_eq!(Timeline::read(&bytes).unwrap(), timeline);
        assert_eq!(timeline.simulation, cook(CUTSCENE).simulation, "focus is presentation alone");
        assert_ne!(timeline.presentation, cook(CUTSCENE).presentation);
    }

    /// M5 L8: nonsense in a focus key is refused, naming its field; and a version 2 document (no focus) reads
    /// as it did, under the version that brought focus.
    #[test]
    fn focus_keys_refuse_nonsense_by_field() {
        let field = |first: &str| field_of(focused(first, ON_HERO).unwrap_err());
        let key = "camera.keys[0].focus";
        for (first, wrong) in [
            ("(on: Distance(0.0), near: 1.0, far: 1.0, blur: 0.01)", "on"),
            ("(on: Distance(-2.0), near: 1.0, far: 1.0, blur: 0.01)", "on"),
            ("(on: Point((0.0, 1e9, 0.0)), near: 1.0, far: 1.0, blur: 0.01)", "on"),
            ("(on: Role(\"\"), near: 1.0, far: 1.0, blur: 0.01)", "on"),
            ("(on: Distance(4.0), sharp: -1.0, near: 1.0, far: 1.0, blur: 0.01)", "sharp"),
            ("(on: Distance(4.0), near: 0.0, far: 1.0, blur: 0.01)", "near"),
            ("(on: Distance(4.0), near: 1.0, far: -1.0, blur: 0.01)", "far"),
            ("(on: Distance(4.0), near: 1.0, far: 1.0, blur: 0.0)", "blur"),
            ("(on: Distance(4.0), near: 1.0, far: 1.0, blur: 0.5)", "blur"),
        ] {
            assert_eq!(field(first), format!("{key}.{wrong}"), "{first}");
        }
        let unknown = focused("(on: Distance(4.0), near: 1.0, far: 1.0, blur: 0.01, aperture: 2.8)", ON_HERO);
        assert!(unknown.unwrap_err().to_string().contains("aperture"), "unknown fields are errors");
        let missing = focused("(on: Distance(4.0), far: 1.0, blur: 0.01)", ON_HERO);
        assert!(missing.unwrap_err().to_string().contains("near"));

        // Version 2 reads unchanged under version 3: no key has focus.
        let old = TimelineDocument::from_ron(CUTSCENE).unwrap();
        assert!(old.camera.unwrap().keys.iter().all(|key| key.focus.is_none()));
        // And a cooked camera key with nonsense in it is refused on read, as a document's would be.
        let mut timeline =
            focused("(on: Distance(4.0), near: 1.0, far: 1.0, blur: 0.01)", ON_HERO).unwrap().cook().unwrap();
        timeline.presentation.camera.as_mut().unwrap().keys[2].focus.as_mut().unwrap().blur = f32::NAN;
        let bytes = timeline.to_cooked().unwrap();
        assert_eq!(field_of(Timeline::read(&bytes).unwrap_err()), "camera.keys[2].focus.blur");
    }
}
