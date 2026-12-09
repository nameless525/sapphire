//! Ambience documents (M6 V9): `.ambience.ron` cooked to `.sambience`, a kind of mote and where and when it plays.
//!
//! The document and its checks are `sapphire_zone`'s ([`sapphire_zone::ambience`]). This module places it in the
//! cook: a source with a sidecar like any asset (`importer: Ambience(())`) whose own asset is the checked document.
//! A zone names an ambience by its sidecar's ID, its own and each atmosphere volume's, and the zone's cook reads each
//! one it names and holds its terms in the `.szone` ([`crate::zone`]), so a stage on the zone loads nothing more.

use std::path::{Path, PathBuf};

use sapphire_zone::{Ambience, ZoneError};
use serde::{Deserialize, Serialize};

use crate::cache::Stage;

/// Reads and checks the document. Bump the version whenever that changes output for the same document.
pub const IMPORTER: Stage = Stage { name: "ambience document", version: 1 };

/// The `.sambience` writer. Bump the version whenever it changes output for the same document.
pub const COOKER: Stage = Stage { name: "sambience", version: 1 };

/// What an ambience document's source's file name ends with.
pub const SOURCE_SUFFIX: &str = ".ambience.ron";

/// Import settings for ambience documents: none yet. A struct, so settings can join without changing existing
/// sidecars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AmbienceSettings {}

/// An ambience document that can't cook.
#[derive(Debug, thiserror::Error)]
pub enum AmbienceCookError {
    #[error("the document isn't UTF-8")]
    Encoding(#[from] std::str::Utf8Error),
    /// The document doesn't read, or a field of it is wrong: the error names it.
    #[error(transparent)]
    Document(#[from] ZoneError),
}

/// Whether `path` names an ambience document's source.
pub fn is_source(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(SOURCE_SUFFIX))
}

/// The cooked file a source at `relative` writes: `fireflies.ambience.ron` → `fireflies.sambience`.
pub fn output_path(relative: &Path, extension: &str) -> PathBuf {
    let name = relative.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let stem = &name[..name.len().saturating_sub(SOURCE_SUFFIX.len())];
    relative.with_file_name(format!("{stem}.{extension}"))
}

/// Reads and checks a document's bytes.
pub fn read(bytes: &[u8]) -> Result<Ambience, AmbienceCookError> {
    Ok(Ambience::parse(std::str::from_utf8(bytes)?)?)
}

/// Cooks a document's bytes, read again through the runtime's check.
pub fn cook(bytes: &[u8]) -> Result<Vec<u8>, AmbienceCookError> {
    let cooked = read(bytes)?.to_cooked()?;
    Ambience::read(&cooked)?;
    Ok(cooked.into_vec())
}

#[cfg(test)]
mod tests {
    use sapphire_zone::AMBIENCE_EXTENSION;

    use super::*;

    const FIREFLIES: &[u8] = include_bytes!("../../../content/ambience/fireflies.ambience.ron");

    #[test]
    fn a_source_is_known_by_its_whole_suffix() {
        assert!(is_source(Path::new("ambience/fireflies.ambience.ron")));
        assert!(is_source(Path::new("FIREFLIES.AMBIENCE.RON")));
        assert!(!is_source(Path::new("ambience.ron")));
        assert_eq!(
            output_path(Path::new("ambience/fireflies.ambience.ron"), AMBIENCE_EXTENSION),
            Path::new("ambience/fireflies.sambience")
        );
    }

    /// The shipped fireflies cook to bytes that read back as the document, the same every time.
    #[test]
    fn a_document_cooks_to_what_it_reads_as() {
        let cooked = cook(FIREFLIES).expect("cooks");
        assert_eq!(cooked, cook(FIREFLIES).expect("cooks"), "the same bytes");
        let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::new();
        aligned.extend_from_slice(&cooked);
        let read = Ambience::read(&aligned).expect("reads").to_native();
        assert_eq!(read, super::read(FIREFLIES).expect("reads"));
        assert_eq!(read.effect, "ambient_fireflies");
        let spoiled =
            std::str::from_utf8(FIREFLIES).expect("UTF-8").replacen("motes:", "motes: 0, mites:", 1);
        assert!(cook(spoiled.as_bytes()).is_err(), "a field it hasn't");
    }
}
