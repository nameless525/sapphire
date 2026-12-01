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

/// The zone `id` is, or is a layer of: `id` itself for a zone, the zone open that names it for a layer. `None` for
/// anything else, or a layer no zone open names.
#[must_use]
pub fn zone_of(set: &DocumentSet, id: AssetId) -> Option<AssetId> {
    if set.get::<ZoneDocument>(id).is_some() {
        return Some(id);
    }
    set.get::<ZoneLayer>(id)?;
    let path = lexical(set.path(id)?);
    set.ids().find(|&zone| layers_of(set, zone).iter().any(|(_, at, _)| *at == path))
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
            let open = set.ids().find(|&id| {
                set.get::<ZoneLayer>(id).is_some() && set.path(id).is_some_and(|path| lexical(path) == at)
            });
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

/// Whether every layer the zone of `id` names is open, refused by the first that isn't: what an edit that must
/// know every ID and claim of the zone's asks first, since a layer not open has its own that nothing sees.
pub fn all_open(set: &DocumentSet, id: AssetId) -> Result<(), ZoneEditError> {
    let Some(zone) = zone_of(set, id) else { return Ok(()) };
    match layers_of(set, zone).into_iter().find(|(_, _, open)| open.is_none()) {
        Some((named, _, _)) => Err(ZoneEditError::NotOpen(named)),
        None => Ok(()),
    }
}

/// Each ID the documents of the zone of `id` other than `id` have.
pub(super) fn others_ids(set: &DocumentSet, id: AssetId) -> Vec<String> {
    let family = family(set, id).into_iter().filter(|member| *member != id);
    family.filter_map(|member| dressing(set, member)?.1).flat_map(Dressing::ids).map(str::to_owned).collect()
}

/// The zone of `id` and each layer of it open, the zone first.
fn family(set: &DocumentSet, id: AssetId) -> Vec<AssetId> {
    let Some(zone) = zone_of(set, id) else { return vec![id] };
    let mut family = vec![zone];
    family.extend(layers_of(set, zone).into_iter().filter_map(|(_, _, open)| open));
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
    let zone = zone_of(set, from).ok_or(ZoneEditError::NotOfTheZone(from))?;
    if zone_of(set, to) != Some(zone) {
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
        set.bind_gesture();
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
