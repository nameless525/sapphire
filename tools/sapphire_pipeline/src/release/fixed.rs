//! The stock binding in game_combat::fight::stock_arena. Only read the warrior kind and two
//! graph programs. Other inputs already have decoded digests in the checked pack tables.
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use sapphire_assets::graph::v2::GraphProgram;
use sapphire_assets::pack::{Decoder, Entry, Toc, file_name};
use sapphire_assets::{AssetId, AssetKind};
use sapphire_moves::Enemy;

use super::{ReleaseError, ReleasedPack, patch_size};
use crate::meta;

pub(super) const FILE: &str = "fixed-bodies.blake3";
const HERO_MESH: AssetId = AssetId::from_text("6f8a81b6-29c4-485f-b161-847b001d561f");
const HERO_RIG: AssetId = AssetId::from_text("4b4073fd-44c5-8437-a712-1cccad486da3");
pub(super) const HERO_GRAPH: AssetId = AssetId::from_text("b7f2c9a4-6e13-4d8a-a5c0-1e94d7b23f68");
const WARRIOR: AssetId = AssetId::from_text("0a8af012-0a05-463c-8998-333a9c5d1f42");

pub(super) struct Source<'a> {
    pub path: &'a Path,
    pub toc: &'a Toc,
    pub entry: &'a Entry,
}

impl Source<'_> {
    pub fn decode<T>(&self, read: impl FnOnce(&[u8]) -> Result<T, String>) -> Result<T, ReleaseError> {
        let path = self.path;
        let range = self.toc.stored_range(self.entry);
        let mut stored = vec![0; (range.end - range.start) as usize];
        fs::File::open(path)
            .and_then(|mut file| {
                file.seek(SeekFrom::Start(range.start))?;
                file.read_exact(&mut stored)
            })
            .map_err(|source| ReleaseError::Io { path: path.to_owned(), source })?;
        let bytes = self
            .toc
            .decode_asset(self.entry, &stored, &mut Decoder::default())
            .map_err(|source| ReleaseError::Pack { path: path.to_owned(), source })?;
        read(&bytes).map_err(|reason| ReleaseError::FixedBody {
            path: path.to_owned(),
            id: self.entry.id,
            reason,
        })
    }
}

fn fingerprint(tables: &[(PathBuf, Toc)]) -> Result<Option<[u8; 32]>, ReleaseError> {
    let find =
        |id| tables.iter().find_map(|(path, toc)| toc.find(id).map(|entry| Source { path, toc, entry }));
    let mut inputs = BTreeMap::new();
    let mut meshes = vec![HERO_MESH];
    let mut graphs = vec![HERO_GRAPH];
    if let Some(kind) = find(WARRIOR) {
        let look = kind
            .decode(|bytes| Enemy::from_cooked(bytes).map(|enemy| enemy.look).map_err(|e| e.to_string()))?;
        inputs.insert(WARRIOR, kind.entry.hash);
        meshes.push(look.mesh);
        graphs.push(look.graph);
        if let Some(held) = look.held {
            meshes.push(held.mesh);
        }
    }
    if let Some(rig) = find(HERO_RIG) {
        inputs.insert(HERO_RIG, rig.entry.hash);
    }
    for id in meshes {
        if let Some(mesh) = find(id) {
            inputs.insert(id, mesh.entry.hash);
            for &dep in mesh.toc.dependencies(mesh.entry) {
                if let Some(skeleton) = find(dep)
                    && skeleton.entry.kind == AssetKind::Skeleton
                {
                    inputs.insert(dep, skeleton.entry.hash);
                }
            }
        }
    }
    for id in graphs {
        if let Some(graph) = find(id) {
            // Mirror sapphire_gameplay's BodyProfile fingerprint. Side variants, events and
            // the cosmetic blink are presentation. They can change independently of a recording.
            let mut fixed =
                graph.decode(|bytes| GraphProgram::read(bytes).map_err(|e| e.to_string()))?.for_fixed_step();
            fixed.blink = None;
            let bytes = fixed.to_cooked().map_err(|error| ReleaseError::FixedBody {
                path: graph.path.to_owned(),
                id,
                reason: error.to_string(),
            })?;
            inputs.insert(id, *blake3::hash(&bytes).as_bytes());
            for clip in fixed.clip_ids() {
                if let Some(source) = find(clip) {
                    inputs.insert(clip, source.entry.hash);
                }
            }
        }
    }
    let mut hash = blake3::Hasher::new();
    for (id, digest) in &inputs {
        hash.update(&id.to_bytes());
        hash.update(digest);
    }
    Ok((!inputs.is_empty()).then(|| *hash.finalize().as_bytes()))
}

pub(super) fn record(packs: &Path, released: &[ReleasedPack], writing: bool) -> Result<bool, ReleaseError> {
    let mut tables = Vec::new();
    for pack in released {
        let path = packs.join(file_name(&pack.name));
        let toc = patch_size::read_toc(&path)?;
        if toc.header().hash() != pack.header_hash {
            return Err(ReleaseError::Stale { path });
        }
        tables.push((path, toc));
    }
    // Standalone manifest files must be valid UTF-8. Compare the canonical spelling
    // as bytes so a new cook can also repair a corrupt previous record.
    let digest = fingerprint(&tables)?.map(|hash| super::hex(&hash).into_bytes());
    let path = packs.join(FILE);
    let io_error = |source| ReleaseError::Io { path: path.clone(), source };
    let current = match fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(io_error(error)),
    };
    if current != digest {
        if !writing {
            return Err(ReleaseError::Stale { path });
        }
        match &digest {
            Some(bytes) => meta::replace_file(&path, bytes).map_err(io_error)?,
            None => fs::remove_file(&path).map_err(io_error)?,
        }
    }
    Ok(digest.is_some())
}
