//! A host batch's identity. A commit alone doesn't say which preset was mounted, or
//! which changes a dirty build contained. Keep the inputs beside the logs and bind
//! each status to them, including one moved back from a different batch.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use bevy_reflect::TypePath;
use sapphire_core::log::{DEFAULT_FILTER, FILTER_ENV};
use sapphire_reflect::Versioned;
use serde::{Deserialize, Serialize};

use super::manifest::{ScaleBench, Smoke};
use super::{Paths, Status};

const FILE: &str = "preparation.ron";

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::testkit"]
#[serde(deny_unknown_fields)]
struct Preparation {
    preset: String,
    manifest: String,
    smoke: Option<(u32, String)>,
    sandbox: PathBuf,
    replays: PathBuf,
    content: PathBuf,
    digests: BTreeMap<PathBuf, String>,
}

impl Versioned for Preparation {
    const VERSION: u32 = 1;
}

/// Hash every mounted file, including a variant's sibling cook. Frame each name
/// and digest separately so a file cannot be confused with two shorter ones.
fn digest(path: &Path) -> std::io::Result<blake3::Hash> {
    let mut hash = blake3::Hasher::new();
    let kind = fs::symlink_metadata(path)?.file_type();
    if kind.is_dir() {
        hash.update(b"directory");
        let names: BTreeSet<_> = fs::read_dir(path)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<Result<_, _>>()?;
        for name in names {
            let bytes = name.as_encoded_bytes();
            hash.update(&(bytes.len() as u64).to_le_bytes()).update(bytes);
            hash.update(digest(&path.join(name))?.as_bytes());
        }
    } else if kind.is_file() {
        hash.update(b"file");
        std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    } else {
        return Err(std::io::Error::other("expected a prepared file or directory"));
    }
    Ok(hash.finalize())
}

impl Preparation {
    fn measure(manifest: &ScaleBench, paths: &Paths, smoke: Option<Smoke>) -> Result<Self, String> {
        let content = paths.desktop.parent().ok_or("no preset in the desktop cook's path")?;
        // xtask's prepared layout is <preset>/<cook>. A standalone
        // bench-content cook instead uses <preset>/with-content/<cook>.
        let preset_dir = if content.ends_with("with-content") {
            content.parent().ok_or("no preset above with-content")?
        } else {
            content
        };
        let preset = preset_dir.file_name().and_then(|s| s.to_str()).ok_or("no preset in the cook's path")?;
        if paths.desktop != content.join("desktop") || paths.mobile != content.join("mobile") {
            return Err("both cooks must come from the same prepared preset".into());
        }
        if smoke.is_none() && preset != manifest.preset {
            return Err(format!(
                "prepared preset {preset}, expected {} (use --smoke or prepare again)",
                manifest.preset
            ));
        }
        let mut files = BTreeSet::from([
            paths.sandbox.clone(),
            paths.replays.clone(),
            std::env::current_exe().map_err(|e| e.to_string())?,
        ]);
        for cook in [&paths.desktop, &paths.mobile] {
            files.insert(cook.clone());
            for variant in manifest.runs.iter().flat_map(|run| &run.variants) {
                files.insert(variant.content_dir(cook));
            }
        }
        let mut digests = BTreeMap::new();
        for path in files {
            let hash = digest(&path).map_err(|error| format!("hashing {}: {error}", path.display()))?;
            digests.insert(path, hash.to_string());
        }
        Ok(Self {
            preset: preset.to_owned(),
            manifest: manifest.digest.clone(),
            smoke: smoke.map(|smoke| (smoke.frames, smoke.size.into())),
            sandbox: paths.sandbox.clone(),
            replays: paths.replays.clone(),
            content: content.to_owned(),
            digests,
        })
    }

    fn check_statuses(&self, manifest: &ScaleBench, out: &Path) -> Result<String, String> {
        let text = sapphire_serialize::to_ron(self).map_err(|e| e.to_string())?;
        let stamp = format!("preparation={} {FILTER_ENV}={DEFAULT_FILTER} ", blake3::hash(text.as_bytes()));
        for unit in manifest.every_unit(None).into_iter().filter(|unit| unit.device.is_none()) {
            if let Some(status) = Status::read(out, &unit.name)
                && !status.command.starts_with(&stamp)
            {
                return Err(format!("{}: status from another or unknown preparation", unit.name));
            }
        }
        Ok(stamp)
    }
}

fn read(out: &Path) -> Result<Option<Preparation>, String> {
    let path = out.join(FILE);
    match fs::read_to_string(&path) {
        Ok(text) => {
            sapphire_serialize::from_ron(&text).map(Some).map_err(|e| format!("{}: {e}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub(super) fn bind(manifest: &ScaleBench, paths: &Paths, smoke: Option<Smoke>) -> Result<String, String> {
    let current = Preparation::measure(manifest, paths, smoke)?;
    let stored = read(&paths.out)?;
    if stored.as_ref().is_some_and(|saved| saved != &current) {
        return Err(format!(
            "{}: different preset, manifest, smoke settings or prepared files. Keep the old logs separately before starting a new batch",
            paths.out.display()
        ));
    }
    let stamp = current.check_statuses(manifest, &paths.out)?;
    if stored.is_none() {
        let path = paths.out.join(FILE);
        let text = sapphire_serialize::to_ron(&current).map_err(|e| e.to_string())?;
        fs::File::create_new(&path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(stamp)
}

/// Recheck the actual files before using previous results. Device-only folders
/// don't have host inputs. A host status without a preparation is historical.
pub fn verify(manifest: &ScaleBench, out: &Path, smoke: Option<Smoke>) -> Result<Option<String>, String> {
    let Some(saved) = read(out)? else {
        if manifest
            .every_unit(None)
            .iter()
            .any(|unit| unit.device.is_none() && Status::read(out, &unit.name).is_some())
        {
            return Err("historical logs without a preparation identity are diagnostic only".into());
        }
        return Ok(None);
    };
    let paths = Paths {
        desktop: saved.content.join("desktop"),
        mobile: saved.content.join("mobile"),
        sandbox: saved.sandbox.clone(),
        replays: saved.replays.clone(),
        out: out.to_owned(),
    };
    if saved != Preparation::measure(manifest, &paths, smoke)? {
        return Err(format!(
            "{}: manifest, smoke settings or prepared files changed since the run",
            out.display()
        ));
    }
    saved.check_statuses(manifest, out)?;
    Ok(Some(saved.preset))
}
