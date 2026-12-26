//! What the root remembers of a release that hasn't stood yet, and of one given up (see the
//! [crate docs](crate), "A release that never stands").

use std::io;
use std::path::{Path, PathBuf};

use crate::hex;

/// Starts a release gets to stand once, the launch that installed it among them.
pub(crate) const STARTS: u32 = 3;

/// The extension of a release's trial file, named by its signed manifest's hash: `<root>/<blake3>.trial`.
pub(crate) const TRIAL: &str = "trial";
/// The file naming the last release given up: `<root>/given-up`.
pub(crate) const GIVEN_UP: &str = "given-up";

/// An installed release that hasn't stood yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Trial {
    /// The app build its starts were made with: another build's say nothing of this one.
    pub(crate) app_build: u32,
    pub(crate) starts: u32,
    /// The signed manifest of the last patch that stood: empty for the release the app shipped.
    pub(crate) previous: Vec<u8>,
}

impl Trial {
    pub(crate) fn path(root: &Path, signed: &[u8]) -> PathBuf {
        root.join(hex(blake3::hash(signed).as_bytes())).with_extension(TRIAL)
    }

    /// The trial at `path`: none if there's no file. One that isn't as this build writes it still says its release
    /// hasn't stood, so that one gets its starts again, with the shipped release behind it: taken as none, a release
    /// that never stands would stay for good.
    pub(crate) fn read(path: &Path) -> io::Result<Option<Self>> {
        let trial = read_sealed(path)?.and_then(|body| Self::decode(&body));
        Ok(trial.or_else(|| path.exists().then(|| Self { app_build: 0, starts: 0, previous: Vec::new() })))
    }

    fn decode(body: &[u8]) -> Option<Self> {
        let (app_build, rest) = body.split_first_chunk::<4>()?;
        let (starts, previous) = rest.split_first_chunk::<4>()?;
        Some(Self {
            app_build: u32::from_le_bytes(*app_build),
            starts: u32::from_le_bytes(*starts),
            previous: previous.to_vec(),
        })
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let numbers = [self.app_build.to_le_bytes(), self.starts.to_le_bytes()].concat();
        seal(&[&numbers, &self.previous])
    }
}

/// The last release given up, and the app build that gave it up: another build may do better with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GivenUp {
    pub(crate) version: u64,
    pub(crate) app_build: u32,
}

impl GivenUp {
    pub(crate) fn read(root: &Path) -> io::Result<Option<Self>> {
        let Some(body) = read_sealed(&root.join(GIVEN_UP))? else { return Ok(None) };
        let Some((version, app_build)) = body.split_first_chunk::<8>() else { return Ok(None) };
        let Ok(app_build) = app_build.try_into() else { return Ok(None) };
        Ok(Some(Self { version: u64::from_le_bytes(*version), app_build: u32::from_le_bytes(app_build) }))
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        seal(&[&self.version.to_le_bytes(), &self.app_build.to_le_bytes()])
    }
}

/// `parts` after their hash, so a file torn or rotted reads as none.
fn seal(parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let mut sealed = blake3::hash(&body).as_bytes().to_vec();
    sealed.extend(body);
    sealed
}

fn read_sealed(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let sealed =
        bytes.split_first_chunk::<32>().filter(|(hash, body)| blake3::hash(body).as_bytes() == *hash);
    if sealed.is_none() {
        tracing::warn!(target: "sapphire::patch", path = %path.display(), "a damaged file is passed over");
    }
    Ok(sealed.map(|(_, body)| body.to_vec()))
}
