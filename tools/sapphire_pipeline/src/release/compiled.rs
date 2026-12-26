//! What a patch can't change because the app doesn't read it: a fight runs on the move sets and enemy minds
//! compiled into the app, and their packed copies serve live tuning alone. A patch that changed one would install
//! and play as before.

use std::path::{Path, PathBuf};

use sapphire_assets::manifest::Manifest;
use sapphire_assets::pack::{Toc, file_name};
use sapphire_assets::{AssetId, AssetKind};
use sapphire_moves::Enemy;

use super::fixed::Source;
use super::{ReleaseError, patch_size};

/// Refuses `release`, the cook in `packs`, as a patch of `from`, the release whose manifest is at `from_path`,
/// if a move set or an enemy in both isn't the same but for the enemy's look, which the stage draws from the
/// pack. A pack of `from` that isn't on the host can't be compared: the patch's size warns of it.
pub(super) fn check(
    from_path: &Path,
    from: &Manifest,
    packs: &Path,
    release: &Manifest,
) -> Result<(), ReleaseError> {
    let held = patch_size::host_of(from_path);
    let mut earlier = Vec::new();
    for pack in &from.packs {
        let path = patch_size::hosted_pack(held, &pack.header_hash);
        if path.is_file() {
            patch_size::check_format(from.version, &path)?;
            earlier.push((patch_size::read_toc(&path)?, path));
        }
    }
    for pack in &release.packs {
        let path = packs.join(file_name(&pack.name));
        let toc = patch_size::read_toc(&path)?;
        for entry in toc.entries() {
            if !matches!(entry.kind, AssetKind::MoveSet | AssetKind::Enemy) {
                continue;
            }
            let Some((before, before_path)) = earlier.iter().find(|(toc, _)| toc.find(entry.id).is_some())
            else {
                continue;
            };
            let old = before.find(entry.id).expect("found just now");
            let same = old.kind == entry.kind
                && (old.hash == entry.hash
                    || entry.kind == AssetKind::Enemy
                        && fights_alike((before_path, before), (&path, &toc), entry.id)?);
            if !same {
                return Err(ReleaseError::CompiledIn {
                    kind: entry.kind.name(),
                    id: entry.id,
                    pack: pack.name.clone(),
                    from: from.version,
                });
            }
        }
    }
    Ok(())
}

/// Whether the two packs' enemy `id` has one mind and one move set. One this build can't read, another version's,
/// isn't known to.
fn fights_alike(old: (&PathBuf, &Toc), new: (&PathBuf, &Toc), id: AssetId) -> Result<bool, ReleaseError> {
    let read = |(path, toc): (&PathBuf, &Toc)| {
        let entry = toc.find(id).expect("in both");
        Source { path, toc, entry }.decode(|bytes| Ok(Enemy::from_cooked(bytes).ok()))
    };
    Ok(match (read(old)?, read(new)?) {
        (Some(old), Some(new)) => old.moves == new.moves && old.mind == new.mind,
        _ => false,
    })
}
