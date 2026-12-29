//! What a patch can't change because it's compiled into the app: a fight runs on the app's move sets and enemy
//! minds, and their packed copies serve live tuning alone, so a patch that changed one would install and play as
//! before. A dialogue is walked from its pack, but the app holds no script compiler, only the conditions it was
//! made with (`sapphire_script::baked`), so a patch that changed one would lose the player the conversation.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sapphire_assets::manifest::Manifest;
use sapphire_assets::pack::{Toc, file_name};
use sapphire_assets::{AssetId, AssetKind};
use sapphire_dialogue::Dialogue;
use sapphire_moves::Enemy;

use super::fixed::Source;
use super::{ReleaseError, patch_size};

/// Refuses `release`, the cook in `packs`, as a patch of `from`, the release whose manifest is at `from_path`,
/// if a move set or an enemy in both isn't the same but for the enemy's look, which the stage draws from the
/// pack. A pack of `from` that isn't on the host can't be compared: the patch's size warns of it.
///
/// Also refuses a dialogue whose conditions no dialogue of `from` has. An app build holds a baked copy of every
/// one its content has, which a test keeps, and each patch after it is held to the release before and to its
/// `min_app_build`, so what `from` has, the app has, if `from`'s own `min_app_build` is that of an app made with
/// its conditions. Nothing here can tell that of a release made without `--patch-from`. A dialogue's lines, graph
/// and voices may change as long as its conditions stay the same, in the same order. One that can't be compared, since
/// `from`'s packs aren't there, is refused too: a warning here would be a scene a player never sees.
pub(super) fn check(
    from_path: &Path,
    from: &Manifest,
    packs: &Path,
    release: &Manifest,
) -> Result<(), ReleaseError> {
    let held = patch_size::host_of(from_path);
    let mut earlier = Vec::new();
    let mut known = BTreeSet::new();
    for pack in &from.packs {
        let path = patch_size::hosted_pack(held, &pack.header_hash);
        if path.is_file() {
            patch_size::check_format(from.version, &path)?;
            let toc = patch_size::read_toc(&path)?;
            known.extend(conditions(&path, &toc)?.into_iter().filter_map(|(_, conditions)| conditions));
            earlier.push((toc, path));
        }
    }
    for pack in &release.packs {
        let path = packs.join(file_name(&pack.name));
        let toc = patch_size::read_toc(&path)?;
        for (id, conditions) in conditions(&path, &toc)? {
            if !conditions.is_some_and(|conditions| conditions.is_empty() || known.contains(&conditions)) {
                return Err(ReleaseError::Conditions { id, pack: pack.name.clone(), from: from.version });
            }
        }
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

/// The conditions' source of every dialogue in the pack at `path`: empty for one that asks none, and `None` for
/// one this build can't read, another version's.
fn conditions(path: &Path, toc: &Toc) -> Result<Vec<(AssetId, Option<String>)>, ReleaseError> {
    let dialogues = toc.entries().iter().filter(|entry| entry.kind == AssetKind::Dialogue);
    dialogues
        .map(|entry| {
            let read = |bytes: &[u8]| Ok(Dialogue::read(bytes).ok().map(|read| read.presentation.source));
            Ok((entry.id, Source { path, toc, entry }.decode(read)?))
        })
        .collect()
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
