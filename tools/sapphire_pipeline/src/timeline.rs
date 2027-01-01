//! Timeline documents (M3 Q1): `.timeline.ron` cooked to `.stimeline`, a cutscene or a cinematic.
//!
//! The document, its checks and the cooked format all live in `sapphire_timeline`, a plain-data crate the
//! simulation and the sequencer read too. This module only places them in the cook: a source with a sidecar
//! like any asset (`importer: Timeline(())`) and no inputs besides itself, since what a timeline plays it
//! names, for the stage to have loaded. After every asset has cooked, the keys its subtitles show are checked
//! against every locale's table, as a dialogue's are ([`check_keys`], M6 T16a).

use std::path::{Path, PathBuf};

use sapphire_assets::rig::ExpressionPreset;
use sapphire_strings::{StringTable, key_shows};
use sapphire_timeline::{Timeline, TimelineDocument, TimelineError};
use serde::{Deserialize, Serialize};

use crate::cache::Stage;

/// Reads and checks the document. Bump the version whenever that changes output for the same document.
pub const IMPORTER: Stage = Stage { name: "timeline document", version: 1 };

/// The `.stimeline` writer. Bump the version whenever it changes output for the same document. 2: M5 C5's
/// faces and looks (`Timeline` version 2). 3: M5 L8's focus on the camera's keys (`Timeline` version 3). 4: M6
/// A23's face lane (`Timeline` version 4). 5: a face key or a camera cut at the timeline's very end is refused. 6: M7
/// Q1's holds (`Timeline` version 5).
pub const COOKER: Stage = Stage { name: "stimeline", version: 6 };

/// What a timeline source's file name ends with.
pub const SOURCE_SUFFIX: &str = ".timeline.ron";

/// Import settings for timeline documents: none yet. A struct, so settings can join without changing
/// existing sidecars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimelineSettings {}

/// A timeline document that can't cook.
#[derive(Debug, thiserror::Error)]
pub enum TimelineCookError {
    #[error("the document isn't UTF-8")]
    Encoding(#[from] std::str::Utf8Error),
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    #[error("`{field}`: {name:?} is no VRM 1.0 expression preset")]
    Expression { field: String, name: String },
}

/// Whether `path` names a timeline source.
pub fn is_source(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(SOURCE_SUFFIX))
}

/// The cooked file a timeline source at `relative` writes: `intro.timeline.ron` → `intro.stimeline`.
pub fn output_path(relative: &Path, extension: &str) -> PathBuf {
    let stem = crate::meta::source_stem(relative, SOURCE_SUFFIX);
    relative.with_file_name(format!("{stem}.{extension}"))
}

/// Cooks a document's bytes. A face key's or a face curve's expression must be a preset ([`ExpressionPreset`]),
/// which the timeline's own checks can't say: that crate is beneath the one that knows them. A face clip's is a
/// clip of the role's graph, which only whoever casts the role knows, as a play's row is, and a hold's name is one of
/// the book's, which a game may have its own of.
pub fn cook(bytes: &[u8]) -> Result<Vec<u8>, TimelineCookError> {
    let document = TimelineDocument::from_ron(std::str::from_utf8(bytes)?)?;
    for (index, track) in document.characters.iter().enumerate() {
        let faces = track.faces.iter().enumerate().map(|(at, key)| (("faces", at), &key.expression));
        let curves = track.curves.iter().enumerate().map(|(at, curve)| (("curves", at), &curve.expression));
        for ((list, at), expression) in faces.chain(curves) {
            if ExpressionPreset::from_name(expression).is_none() {
                let field = format!("characters[{index}].{list}[{at}].expression");
                return Err(TimelineCookError::Expression { field, name: expression.clone() });
            }
        }
    }
    Ok(document.cook()?.to_cooked()?.into_vec())
}

/// A key a timeline's subtitles show that a locale, with its fallbacks, has no string for.
#[derive(Debug, thiserror::Error)]
#[error("`{field}`: {key:?} is no string of locale `{locale}` or the locales it falls back to")]
pub struct MissingString {
    /// The subtitle's `key` or `speaker`, as `subtitles[2].key`.
    pub field: String,
    pub key: String,
    pub locale: String,
}

/// Each key a timeline's subtitles show, by its field: a line's, then who says it.
fn keys(timeline: &Timeline) -> impl Iterator<Item = (String, &str)> {
    timeline.presentation.subtitles.iter().enumerate().flat_map(|(index, line)| {
        let speaker = line.speaker.as_deref().map(|speaker| (format!("subtitles[{index}].speaker"), speaker));
        std::iter::once((format!("subtitles[{index}].key"), line.key.as_str())).chain(speaker)
    })
}

/// Refuses a key a timeline's subtitles show that a locale, with its fallbacks, has no string for (M6 T16a), as a
/// dialogue's are ([`crate::dialogue::check_keys`]). `timelines` holds each cooked timeline by its source's path;
/// what's refused is the first in their order, then the tables'.
pub fn check_keys(
    timelines: &[(PathBuf, Timeline)],
    tables: &[StringTable],
) -> Result<(), (PathBuf, MissingString)> {
    for table in tables {
        let mut chain = vec![table];
        chain.extend(
            table.fallback.iter().filter_map(|locale| tables.iter().find(|other| other.locale == *locale)),
        );
        for (path, timeline) in timelines {
            if let Some((field, key)) = keys(timeline).find(|(_, key)| key_shows(&chain, key).is_none()) {
                let missing = MissingString { field, key: key.to_owned(), locale: table.locale.clone() };
                return Err((path.clone(), missing));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use sapphire_assets::AssetKind;
    use sapphire_timeline::{TIMELINE_EXTENSION, Timeline};

    use super::*;

    const CUTSCENE: &[u8] =
        include_bytes!("../../../crates/sapphire_timeline/test_content/cutscene.timeline.ron");
    const FACE_LANE: &[u8] =
        include_bytes!("../../../crates/sapphire_timeline/test_content/face_lane.timeline.ron");

    const HOLDS: &[u8] = include_bytes!("../../../crates/sapphire_timeline/test_content/holds.timeline.ron");

    #[test]
    fn a_source_is_known_by_its_whole_suffix() {
        assert!(is_source(Path::new("sequences/intro.timeline.ron")));
        assert!(is_source(Path::new("INTRO.TIMELINE.RON")));
        assert!(!is_source(Path::new("sequences/intro.ron")));
        assert!(!is_source(Path::new("sequences/timeline.ron")));
    }

    #[test]
    fn a_source_cooks_beside_itself() {
        let output = output_path(Path::new("sequences/intro.timeline.ron"), TIMELINE_EXTENSION);
        assert_eq!(output, Path::new("sequences/intro.stimeline"));
    }

    #[test]
    fn what_cooks_reads_back_as_its_kind_and_a_cook_is_repeatable() {
        let (one, two) = (cook(CUTSCENE).unwrap(), cook(CUTSCENE).unwrap());
        assert_eq!(one, two);
        let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::new();
        aligned.extend_from_slice(&one);
        assert_eq!(Timeline::read(&aligned).unwrap().simulation.ticks, 0);
        assert_eq!(AssetKind::Timeline.references(&aligned).unwrap(), []);
        assert_eq!(crate::pack::kind(Path::new("intro.stimeline")), Some(AssetKind::Timeline));
    }

    #[test]
    fn a_bad_document_is_refused_with_its_field() {
        let text = std::str::from_utf8(CUTSCENE).unwrap().replacen("length: 6.0", "length: -1.0", 1);
        let message = cook(text.as_bytes()).unwrap_err().to_string();
        assert!(message.contains("`length`"), "{message}");
    }

    /// M7 Q1: a hold of somebody who isn't in the timeline is refused, with what to write.
    #[test]
    fn a_hold_of_somebody_who_isnt_there_is_refused_with_its_field() {
        let text = std::str::from_utf8(HOLDS).unwrap();
        assert!(cook(text.as_bytes()).is_ok());
        let message = cook(text.replacen("            (role: \"child\"),\n", "", 1).as_bytes()).unwrap_err();
        let message = message.to_string();
        assert!(message.contains("`holds[1].who[1]`") && message.contains("(role: \"child\")"), "{message}");
    }

    /// M5 C5: a face is a VRM preset, by the name VRM gives it.
    #[test]
    fn a_face_that_is_no_preset_is_refused_with_its_field() {
        let text = std::str::from_utf8(CUTSCENE).unwrap();
        assert!(cook(text.replacen("\"surprised\"", "\"blinkLeft\"", 1).as_bytes()).is_ok());
        let message =
            cook(text.replacen("\"surprised\"", "\"Surprised\"", 1).as_bytes()).unwrap_err().to_string();
        assert!(message.contains("`characters[0].faces[1].expression`"), "{message}");
    }

    /// M6 A23: a face curve's preset is refused by its field as a face key's is.
    #[test]
    fn a_curve_that_is_no_preset_is_refused_with_its_field() {
        let text = std::str::from_utf8(FACE_LANE).unwrap();
        assert!(cook(text.as_bytes()).is_ok());
        let message = cook(text.replacen("\"blinkLeft\"", "\"wink\"", 1).as_bytes()).unwrap_err().to_string();
        assert!(message.contains("`characters[0].curves[1].expression`"), "{message}");
        let message = cook(text.replacen("\"relaxed\"", "\"calm\"", 1).as_bytes()).unwrap_err().to_string();
        assert!(message.contains("`characters[0].faces[0].expression`"), "{message}");
    }
}
