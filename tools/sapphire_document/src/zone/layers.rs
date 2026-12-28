//! A zone's layers in the editor (M6 T8b): `.zonelayer.ron` documents a zone names, each holding more of its
//! placements, instances and lights, which a cook appends to the zone's own (`sapphire_zone::layers`).
//!
//! Opening a zone opens its layers with it ([`open_layers`]). Each is a document of its own, with its own text,
//! history and sidecar (the editor knows a document by its sidecar's ID; the cook reads a layer by the path its
//! zone gives, and no cook reads its sidecar). An edit of an entry lands in the document it's in, and takes the
//! zone's colliders with it as the zone's own entries do ([`super::edit_with_colliders`] takes a layer). An entry
//! is called by its ID across the zone and its layers, so a new one's ID is none of theirs ([`taken_ids`]), and a
//! move from one of the zone's documents to another ([`move_to_layer`]) keeps its ID, and the names of the
//! colliders it claims, as one bound step of both documents.

use std::path::{Component, Path, PathBuf};

use bevy_reflect::ReflectRef;
use sapphire_assets::AssetId;
use sapphire_zone::{IdList, ZoneDocument, ZoneLayer};

use super::{Dressing, ZoneEditError, concrete, dressing, insert_into, list_of};
use crate::document::Refused;
use crate::kinds::Kind;
use crate::path::{PropertyPath, Step};
use crate::set::DocumentSet;
use crate::walk;

/// A zone to display for `id`: itself, or the first open zone naming the layer.
/// Edits must consider every parent.
#[must_use]
pub fn zone_of(set: &DocumentSet, id: AssetId) -> Option<AssetId> {
    zones_of(set, id).into_iter().next()
}

/// Every open zone whose effective contents change when `id` changes.
pub(super) fn zones_of(set: &DocumentSet, id: AssetId) -> Vec<AssetId> {
    if set.get::<ZoneDocument>(id).is_some() {
        return vec![id];
    }
    if set.get::<ZoneLayer>(id).is_none() {
        return Vec::new();
    }
    set.ids().filter(|&zone| layers_of(set, zone).iter().any(|(_, _, open)| *open == Some(id))).collect()
}

/// Each layer the zone `zone` names, in its order: as it names it, where that is, and the document open there, if
/// one is. Empty for a zone that names none, has never read, or isn't open.
#[must_use]
pub fn layers_of(set: &DocumentSet, zone: AssetId) -> Vec<(String, PathBuf, Option<AssetId>)> {
    let (Some(document), Some(path)) = (set.get::<ZoneDocument>(zone), set.path(zone)) else {
        return Vec::new();
    };
    let Some(value) = document.value().or_else(|| document.last_good()) else { return Vec::new() };
    let directory = path.parent().unwrap_or(Path::new(""));
    value
        .layers
        .iter()
        .map(|named| {
            let at = lexical(&directory.join(named));
            // Keep the usual per-frame lookup off the filesystem. Only an alternate
            // spelling or an unopened layer needs the identity check.
            let layers = || set.ids().filter(|&id| set.get::<ZoneLayer>(id).is_some());
            let open = layers()
                .find(|&id| set.path(id) == Some(at.as_path()))
                .or_else(|| layers().find(|&id| set.path(id).is_some_and(|path| same_layer(path, &at))));
            (named.clone(), at, open)
        })
        .collect()
}

/// Opens each layer the zone `zone` names that isn't open: what opening a zone does, and what the editor does when
/// the zone starts naming one. Each that can be opened is, whatever the others do; what's returned is why each
/// that can't wasn't, in the zone's order. While one isn't open, the edits that hang on every layer's IDs and claims
/// are refused by its name ([`all_open`]).
pub fn open_layers(set: &mut DocumentSet, zone: AssetId) -> Vec<ZoneEditError> {
    layers_of(set, zone)
        .into_iter()
        .filter(|(_, _, open)| open.is_none())
        .filter_map(|(named, at, _)| {
            Kind::ZoneLayer.open(set, &at).err().map(|error| ZoneEditError::Layer { named, error })
        })
        .collect()
}

/// Checks that every ID and claim is known for each parent. Last-good values are for display only.
pub fn all_open(set: &DocumentSet, id: AssetId) -> Result<(), ZoneEditError> {
    for zone in zones_of(set, id) {
        require_readable(set, zone)?;
        for (named, _, open) in layers_of(set, zone) {
            require_readable(set, open.ok_or(ZoneEditError::NotOpen(named))?)?;
        }
    }
    Ok(())
}

pub(super) fn require_readable(set: &DocumentSet, id: AssetId) -> Result<(), ZoneEditError> {
    if !matches!(dressing(set, id), Some((_, Some(_)))) {
        let name = set.path(id).map_or_else(|| id.to_string(), |path| path.display().to_string());
        return Err(Refused::ReadOnly(format!("{name} doesn't read")).into());
    }
    Ok(())
}

/// Each ID the documents of the zone of `id` other than `id` have.
pub(super) fn others_ids(set: &DocumentSet, id: AssetId) -> Vec<String> {
    let family = family(set, id).into_iter().filter(|member| *member != id);
    family.filter_map(|member| dressing(set, member)?.1).flat_map(Dressing::ids).map(str::to_owned).collect()
}

/// Each parent and its open layers, shared members only once.
fn family(set: &DocumentSet, id: AssetId) -> Vec<AssetId> {
    let mut family = Vec::new();
    for zone in zones_of(set, id) {
        family.push(zone);
        for (_, _, open) in layers_of(set, zone) {
            if let Some(layer) = open
                && !family.contains(&layer)
            {
                family.push(layer);
            }
        }
    }
    if family.is_empty() {
        family.push(id);
    }
    family
}

/// What each document of the zone of `id` holds that reads, the zone first.
fn dressings(set: &DocumentSet, id: AssetId) -> Vec<Dressing<'_>> {
    family(set, id).into_iter().filter_map(|id| dressing(set, id)?.1).collect()
}

/// Each ID the zone of `id`, `id` being the zone or a layer of it, and every layer of it open have: what a new
/// entry's ID mustn't be.
#[must_use]
pub fn taken_ids(set: &DocumentSet, id: AssetId) -> Vec<String> {
    dressings(set, id).into_iter().flat_map(Dressing::ids).map(str::to_owned).collect()
}

/// The name of each collider a placement or instance of the zone of `id`, or of a layer of it open, claims.
pub(super) fn claimed(set: &DocumentSet, id: AssetId) -> Vec<String> {
    dressings(set, id).into_iter().flat_map(Dressing::claims).cloned().collect()
}

/// Moves each entry of `from` at `entries`, keyed paths of placements, instances and lights
/// (`placements["3fa91c07"]`), to the end of its list in `to`, as one step of both documents that undo takes back
/// whole: `from` and `to` are a zone and a layer of it, or two layers of one zone. Each keeps its ID, so a path
/// that called it calls it still, and the names of the colliders it claims, so the colliders' document is as it
/// was. Refused for a path that isn't such an entry of `from`, documents that aren't one zone's, and a version 1
/// zone, whose IDs are its entries' places. Nothing changes when it's refused.
pub fn move_to_layer(
    set: &mut DocumentSet,
    from: AssetId,
    entries: &[PropertyPath],
    to: AssetId,
    label: &str,
) -> Result<(), ZoneEditError> {
    let zones = zones_of(set, from);
    if zones.is_empty() {
        return Err(ZoneEditError::NotOfTheZone(from));
    }
    // Moving into or out of a shared layer would add or remove entries in other zones.
    if zones_of(set, to) != zones {
        return Err(ZoneEditError::NotOfTheZone(to));
    }
    if from == to || entries.is_empty() {
        return Ok(());
    }
    let lists: Vec<PropertyPath> = entries
        .iter()
        .map(|path| {
            let list = list_of(path)?;
            match list.steps() {
                [Step::Field(field)]
                    if matches!(
                        IdList::of_field(field),
                        Some(IdList::Placements | IdList::Instances | IdList::Lights)
                    ) =>
                {
                    Ok(list)
                }
                _ => Err(ZoneEditError::NotInALayer(path.to_string())),
            }
        })
        .collect::<Result<_, _>>()?;
    for (id, what) in [(from, "takes from"), (to, "adds to")] {
        if let (Some((true, _)), [Step::Field(field)]) = (dressing(set, id), lists[0].steps())
            && let Some(list) = IdList::of_field(field)
        {
            return Err(ZoneEditError::PlacesShift { list: list.field(), what });
        }
    }
    set.together(label, |set| {
        for (path, list) in entries.iter().zip(&lists) {
            let document = set.any(from).ok_or(ZoneEditError::NotAZone(from))?;
            let value =
                document.value_reflect().ok_or_else(|| Refused::ReadOnly("it doesn't read".to_owned()))?;
            let entry = walk::get(value, path).map_err(Refused::from)?;
            let moved = concrete(entry, document.registry()).ok_or_else(|| super::not_an_entry(path))?;
            set.edit(from).ok_or(ZoneEditError::NotAZone(from))?.remove_entry(label, path)?;
            let target = set.any(to).ok_or(ZoneEditError::NotAZone(to))?;
            let value =
                target.value_reflect().ok_or_else(|| Refused::ReadOnly("it doesn't read".to_owned()))?;
            let at = match walk::get(value, list).map(|list| list.reflect_ref()) {
                Ok(ReflectRef::List(items)) => items.len(),
                _ => 0,
            };
            insert_into(set, to, label, list, at, moved.as_partial_reflect())?;
        }
        // An entry is in one document or the other, never both or neither.
        set.bind_layer_move().map_err(|why| ZoneEditError::Entropy(why.to_string()))?;
        Ok(())
    })
}

/// `path` with each `.` taken out and each `..` taking out what's before it, as a zone names a layer.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Use the document set's identity check while both names exist. An open source
/// may be missing during a refresh, when its absolute spelling still identifies it.
fn same_layer(path: &Path, at: &Path) -> bool {
    if crate::identity::same_place(path, at) {
        return true;
    }
    if path.exists() && at.exists() {
        return false;
    }
    match (std::path::absolute(path), std::path::absolute(at)) {
        (Ok(path), Ok(at)) => lexical(&path) == lexical(&at),
        _ => lexical(path) == at,
    }
}

#[test]
fn a_layer_matches_its_relative_spelling_even_when_missing() {
    let absolute = std::env::current_dir().expect("current directory");
    for relative in ["Cargo.toml", "layers/../missing.zonelayer.ron"] {
        let path = Path::new(relative);
        assert!(same_layer(path, &absolute.join(relative)));
        assert!(same_layer(&absolute.join(relative), path));
    }
}
