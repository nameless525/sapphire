//! A session as a host reads it back (M4 F3): its document, its frames and each run's replay and checksums,
//! all as of the last keep the document says it had.

use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use sapphire_gameplay::replay::{ChecksumFile, Replay, checksums_file_name};

use crate::document::{KeptRun, SessionDocument};
use crate::frames::{FrameRow, FramesError};
use crate::{DOCUMENT_FILE, FRAMES_FILE, journal};

/// A session that can't be read at all. A run that can't is said so on its own ([`RunFiles`]).
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("reading {path}: {source}")]
    Read { path: PathBuf, source: io::Error },
    #[error("{path}: {source}")]
    Document { path: PathBuf, source: Box<sapphire_serialize::DocumentError> },
    #[error("{path}: {source}")]
    Frames { path: PathBuf, source: FramesError },
    #[error("{path} holds {found} rows, short of the {expected} the session's document names")]
    FewerRows { path: PathBuf, found: usize, expected: u32 },
}

/// A run's file and the checksums the device reached, as of the document's ticks.
#[derive(Clone, Debug, PartialEq)]
pub struct RunFiles {
    pub replay: Replay,
    /// The run's checksums, under the file's stem, for the device's architecture.
    pub checksums: ChecksumFile,
}

/// A kept session, read: see the module.
#[derive(Clone, Debug)]
pub struct Kept {
    pub document: SessionDocument,
    /// `frames.csv`'s rows that the document counts.
    pub frames: Vec<FrameRow>,
    /// Each of the document's runs, in its order, or why it doesn't read.
    pub runs: Vec<Result<RunFiles, String>>,
}

impl Kept {
    /// Reads the session in `dir`, of any version.
    pub fn read(dir: &Path) -> Result<Self, ReadError> {
        let path = dir.join(DOCUMENT_FILE);
        let text =
            fs::read_to_string(&path).map_err(|source| ReadError::Read { path: path.clone(), source })?;
        let document = SessionDocument::from_ron(&text)
            .map_err(|source| ReadError::Document { path, source: Box::new(source) })?;
        let path = dir.join(FRAMES_FILE);
        // The rows past the document's are a later keep's, which a power cut may have left as any bytes at all.
        let counted = document.frames.map_or(usize::MAX, |rows| rows as usize);
        let frames = match fs::read(&path) {
            Ok(bytes) => FrameRow::read_first(&String::from_utf8_lossy(&bytes), counted)
                .map_err(|source| ReadError::Frames { path: path.clone(), source })?,
            // A session killed before its first keep.
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(source) => return Err(ReadError::Read { path, source }),
        };
        if let Some(rows) = document.frames.filter(|&rows| frames.len() < rows as usize) {
            return Err(ReadError::FewerRows { path, found: frames.len(), expected: rows });
        }
        let architecture = document.device.architecture.clone();
        let runs = document.runs.iter().map(|run| read_run(dir, run, &architecture)).collect();
        Ok(Self { document, frames, runs })
    }

    /// Writes each run's file and checksums where the document names them (`runs/<n>/<name>.sreplay` and
    /// `checksums.<architecture>.txt`), from its journal: so `sapphire_replay check --dir runs/<n>` plays it,
    /// and `--replay` draws it. A run that doesn't read is passed over, and a session from before version 2
    /// already has them.
    pub fn settle(&self, dir: &Path) -> io::Result<()> {
        for (run, files) in self.document.runs.iter().zip(&self.runs) {
            let (Some(_), Ok(files)) = (&run.journal, files) else { continue };
            let file = dir.join(&run.file);
            let checksums = file.with_file_name(checksums_file_name(files.checksums.architecture()));
            write_artifact(&file, &files.replay.encode())?;
            write_artifact(&checksums, files.checksums.to_text().as_bytes())?;
        }
        Ok(())
    }
}

/// Publish a host-side replay, checksum file or session report only after its complete contents
/// have reached disk. The temporary file is a sibling, so the rename stays on one filesystem.
pub fn write_artifact(path: &Path, bytes: &[u8]) -> io::Result<()> {
    publish(path, |file| file.write_all(bytes))
}

/// Flushes `file` to its disk, as far as its volume can: macOS's full flush is refused on some network volumes, which
/// may send the file only at a plain one, so that's where a full server says so.
fn flush(file: &fs::File) -> io::Result<()> {
    flush_with(file.sync_all(), || plain_flush(file))
}

/// `full`, a full flush's result, or `plain`'s where the volume refused it.
fn flush_with(full: io::Result<()>, plain: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let Err(error) = &full else { return full };
    // `ENOTTY` and macOS's `ENOTSUP`, which have no kind of their own.
    let unknown_call = cfg!(unix) && matches!(error.raw_os_error(), Some(25 | 45));
    let unsupported = matches!(error.kind(), io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported);
    if unknown_call || unsupported { plain() } else { full }
}

/// `fsync`, which [`fs::File::sync_all`] isn't on macOS and iOS.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn plain_flush(file: &fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;

    // SAFETY: the descriptor is the open file `file` holds through the call.
    if unsafe { libc::fsync(file.as_raw_fd()) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Nothing more to ask for: [`fs::File::sync_all`] is the plain flush.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn plain_flush(_file: &fs::File) -> io::Result<()> {
    Ok(())
}

fn publish(path: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    let mut index = 0_u64;
    let (temp, mut file) = loop {
        let temp = path.with_file_name(format!(".replay-{}-{index}.tmp", std::process::id()));
        match fs::File::create_new(&temp) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => index += 1,
            Err(error) => return Err(error),
            Ok(file) => break (temp, file),
        }
    };
    let result = write(&mut file).and_then(|()| flush(&file));
    drop(file);
    let result = result.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// The run's stem, which its checksums are under.
fn stem(file: &str) -> &str {
    let name = file.rsplit('/').next().unwrap_or(file);
    name.strip_suffix(".sreplay").unwrap_or(name)
}

/// Whether `path` leads to somewhere in `dir`: it climbs nowhere, and nothing on its way there is a link.
fn is_inside(dir: &Path, path: &str) -> bool {
    let mut at = dir.to_owned();
    Path::new(path).components().all(|part| {
        at.push(part);
        matches!(part, Component::Normal(_)) && !at.is_symlink()
    })
}

/// One run's file and checksums, from its journal or, before version 2, the files themselves.
fn read_run(dir: &Path, run: &KeptRun, architecture: &str) -> Result<RunFiles, String> {
    // The document came off a device: what it names is read, and written by `settle`, in the session alone.
    let beside = checksums_file_name(architecture);
    for path in [&run.file, &beside].into_iter().chain(&run.journal) {
        if path.is_empty() || !is_inside(dir, path) {
            return Err(format!("{path:?} isn't a path inside the session"));
        }
    }
    let name = stem(&run.file);
    let (replay, checksums) = match &run.journal {
        Some(path) => {
            let bytes = fs::read(dir.join(path)).map_err(|error| format!("reading {path}: {error}"))?;
            journal::read_with_commands(&bytes, (run.ticks, run.ended), run.commands, name, architecture)
                .map_err(|error| format!("{path}: {error}"))?
        }
        None => {
            let file = dir.join(&run.file);
            let bytes = fs::read(&file).map_err(|error| format!("reading it: {error}"))?;
            let replay = Replay::decode(&bytes).map_err(|error| error.to_string())?;
            // Another architecture's checksums are read where they are, if they are.
            let path = file.with_file_name(checksums_file_name(architecture));
            let checksums = match fs::read_to_string(&path) {
                Ok(text) => {
                    ChecksumFile::parse(&text).map_err(|error| format!("{}: {error}", path.display()))?
                }
                Err(error) => return Err(format!("reading {}: {error}", path.display())),
            };
            (replay, checksums)
        }
    };
    // Whether a replay here reaches them is for whoever plays it.
    let recorded = checksums.get(name).ok_or_else(|| format!("its checksums have no run named {name}"))?;
    if recorded.ticks() != run.ticks {
        return Err(format!(
            "its checksums hold {} ticks, and the session says {}",
            recorded.ticks(),
            run.ticks
        ));
    }
    if replay.ticks() != run.ticks {
        return Err(format!("its file holds {} ticks, and the session says {}", replay.ticks(), run.ticks));
    }
    Ok(RunFiles { replay, checksums })
}

#[test]
fn a_short_write_keeps_the_previous_file() {
    let dir = std::env::temp_dir().join(format!("sapphire_replay_publish_{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("checksums.txt");
    write_artifact(&file, b"original").unwrap();
    let result = publish(&file, |file| {
        file.write_all(b"partial")?;
        Err(io::Error::other("out of space"))
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&file).unwrap(), b"original");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

/// `/dev` refuses the full flush on macOS, as some network volumes do.
#[cfg(unix)]
#[test]
fn a_volume_that_cannot_flush_is_no_failure() {
    flush(&fs::File::open("/dev").unwrap()).unwrap();
}

/// A network volume can refuse the full flush and send the file only at the plain one, whose failure stands.
#[test]
fn a_plain_flush_that_failed_is_a_failure() {
    let refused = Err(io::ErrorKind::Unsupported.into());
    let error = flush_with(refused, || Err(io::ErrorKind::StorageFull.into())).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
}
