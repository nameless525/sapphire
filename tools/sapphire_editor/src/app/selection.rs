//! The selection (M6 T2): objects by document and path, in as many documents as are open, and the fields they
//! share, which the Properties pane edits all at once.
//!
//! An object is an [`ObjectId`]: a document, by the ID its sidecar gives it, and a path into it, or the root for
//! the whole document. A path names each entry of a list by its key where it has one (M6 T8a): a zone's placement
//! by its ID (`placements["3fa91c07"]`), a spawner by its name, so what's selected stays selected when an edit, an
//! undo or a merge from disk moves it in its list. A path picked by its place (`placements[2]`) is held by its key. One edit of a shared field ([`Command::SetShared`]) sets it under each
//! object, as one step of undo however many documents it touches: a set step over each one's own
//! ([`sapphire_document::SetStep`]). A zone's edits go through [`edit_with_colliders`], so a placement moved by
//! one takes the colliders it names with it.
//!
//! A field is shared when every object has a value there; it shows its value when they all spell it alike, and
//! nothing when they don't. An object whose path stops reading after an edit or an undo leaves the selection.

use std::collections::BTreeMap;

use egui::{Color32, RichText, Ui};
use sapphire_assets::AssetId;
use sapphire_document::zone::Spelled;
use sapphire_document::{
    DocumentSet, ObjectId, PropertyKind, PropertyPath, Step, edit_with_colliders, walk, write,
};
use sapphire_zone::{IdList, ZoneDocument};

use super::{Editor, TypedAt};
use crate::commands::{Command, Picked};
use crate::edits::EditError;

/// A field every selected object has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SharedField {
    /// Under each object.
    pub path: PropertyPath,
    /// As every object spells it, or `None` where they differ.
    pub literal: Option<String>,
}

/// `path` under `object`.
fn under(object: &PropertyPath, path: &PropertyPath) -> PropertyPath {
    path.steps().iter().fold(object.clone(), |joined, step| joined.join(step.clone()))
}

/// The leaves under `object`, by their paths from it, as the file spells each or as its default would be. `keys`
/// finds its entries in its document's lists, for many objects of one document at once (M6 T12).
fn leaves(
    documents: &DocumentSet,
    keys: &mut BTreeMap<AssetId, walk::KeyIndex>,
    object: &ObjectId,
) -> Option<Vec<(PropertyPath, String)>> {
    let document = documents.any(object.document)?;
    let value = document.value_reflect()?;
    // By its entries' places, which a walk takes at once, where a key is looked for through its list.
    let plain = keys.entry(object.document).or_default().positional(value, &object.path).ok()?;
    let properties = document.properties_under(&plain).ok()?;
    let depth = object.path.steps().len();
    Some(
        properties
            .into_iter()
            .filter(|property| property.kind == PropertyKind::Leaf && property.path.steps().len() > depth)
            .filter_map(|property| {
                let literal = match &property.written {
                    Some(span) => document.text()[span.clone()].to_owned(),
                    None => {
                        write::canonical(walk::get(value, &property.path).ok()?, document.registry()).ok()?
                    }
                };
                let relative = PropertyPath::root();
                let relative = property.path.steps()[depth..]
                    .iter()
                    .fold(relative, |path, step| path.join(step.clone()));
                Some((relative, literal))
            })
            .collect(),
    )
}

/// The fields every object in `selection` has, in the first object's order.
pub(super) fn shared_fields(documents: &DocumentSet, selection: &[ObjectId]) -> Vec<SharedField> {
    let Some((first, rest)) = selection.split_first() else { return Vec::new() };
    let mut keys = BTreeMap::new();
    let Some(first) = leaves(documents, &mut keys, first) else { return Vec::new() };
    let mut fields: Vec<SharedField> =
        first.into_iter().map(|(path, literal)| SharedField { path, literal: Some(literal) }).collect();
    for object in rest {
        let Some(theirs) = leaves(documents, &mut keys, object) else { return Vec::new() };
        fields.retain_mut(|field| match theirs.iter().find(|(path, _)| *path == field.path) {
            Some((_, literal)) => {
                if field.literal.as_ref() != Some(literal) {
                    field.literal = None;
                }
                true
            }
            None => false,
        });
    }
    fields
}

/// Where a selected entry, named by its key, stood in its list when a command began: so one that renames it
/// (sets its `id`, or its `name` where it has no `id`) or undoes a rename keeps it selected by its new key.
#[derive(Clone, Debug)]
pub(super) struct Standing {
    object: ObjectId,
    list: PropertyPath,
    index: usize,
    len: usize,
}

/// How many entries the list at `path` has.
fn list_len(value: &dyn bevy_reflect::PartialReflect, path: &PropertyPath) -> Option<usize> {
    match walk::get(value, path).ok()?.reflect_ref() {
        bevy_reflect::ReflectRef::List(list) => Some(list.len()),
        _ => None,
    }
}

/// Whether `object` still reads in `documents`, its entries found through `keys`, an index of its document's lists
/// (M6 T12).
fn reads(documents: &DocumentSet, keys: &mut BTreeMap<AssetId, walk::KeyIndex>, object: &ObjectId) -> bool {
    documents
        .any(object.document)
        .and_then(|document| document.value_reflect())
        .is_some_and(|value| keys.entry(object.document).or_default().get(value, &object.path).is_ok())
}

/// Each document of `selection` with the revision of its text, sorted.
fn revisions(documents: &DocumentSet, selection: &[ObjectId]) -> Revisions {
    let mut revisions: Revisions = selection
        .iter()
        .filter_map(|object| Some((object.document, documents.file(object.document)?.revision())))
        .collect();
    revisions.sort_unstable();
    revisions.dedup();
    revisions
}

/// Each of a selection's documents with its revision, in order.
type Revisions = Vec<(AssetId, u64)>;

/// What was last worked out of the selection, each with the selection and its documents' revisions it was worked
/// out at (M6 T12): a pass that changed neither works out nothing again, where a district's box of a thousand
/// entries each looked for through its list of thousands, at every poll and every pass.
#[derive(Debug, Default)]
pub(super) struct Checked {
    /// The selection as last pruned.
    pruned: Option<(Vec<ObjectId>, Revisions)>,
    /// The fields it shares.
    shared: Option<(Vec<ObjectId>, Revisions, Vec<SharedField>)>,
}

impl Editor {
    /// What's selected, in the order it was picked.
    #[must_use]
    pub fn selection(&self) -> &[ObjectId] {
        &self.selection
    }

    /// A click can both finish a shared edit and pick something else. Commit (and record) the edit first.
    pub(super) fn can_select(&mut self) -> bool {
        if matches!(self.typed.as_ref().map(|typed| &typed.at), Some(TypedAt::Shared { .. }))
            && !self.take_typed()
        {
            self.refuse("fix or drop the shared value before changing the selection");
            return false;
        }
        true
    }

    /// Selects `picked` in place of what was: each a document open here, by its path, and a path that reads in it.
    pub(super) fn select_objects(&mut self, picked: &[Picked]) {
        if !self.can_select() {
            return;
        }
        let mut selection = Vec::with_capacity(picked.len());
        for picked in picked {
            let Some(document) = self.open_at(&picked.document) else {
                self.refuse(format!("{} isn't open", picked.document.display()));
                return;
            };
            let path = match picked.path.parse::<PropertyPath>() {
                Ok(path) => path,
                Err(error) => {
                    self.refuse(format!("`{}` isn't a path: {error}", picked.path));
                    return;
                }
            };
            let keyed = self
                .documents
                .any(document)
                .and_then(|open| open.value_reflect())
                .and_then(|value| walk::keyed(value, &path).ok());
            let Some(path) = keyed else {
                self.refuse(format!("{} has nothing at `{}`", picked.document.display(), picked.path));
                return;
            };
            let object = ObjectId { document, path };
            if !selection.contains(&object) {
                selection.push(object);
            }
        }
        self.selection = selection;
    }

    /// The document open at `path`, by its name or the file it is.
    pub(super) fn open_at(&self, path: &std::path::Path) -> Option<AssetId> {
        let same = |open: &std::path::Path| {
            open == path
                || matches!((std::fs::canonicalize(open), std::fs::canonicalize(path)), (Ok(a), Ok(b)) if a == b)
        };
        self.documents.ids().find(|id| self.documents.path(*id).is_some_and(same))
    }

    /// The selection as a command names it.
    pub(super) fn picked(&self, selection: &[ObjectId]) -> Vec<Picked> {
        selection
            .iter()
            .filter_map(|object| {
                let document = self.documents.path(object.document)?.to_owned();
                Some(Picked { document, path: object.path.to_string() })
            })
            .collect()
    }

    /// Lets go of what's selected that no longer reads.
    pub(super) fn prune_selection(&mut self) {
        let documents = &self.documents;
        let at = revisions(documents, &self.selection);
        // A revision a drag's frame made moved numbers in a held zone, and takes no entry away (M6 T12): what read
        // still does, and nothing is looked up again.
        let zone = &self.zone;
        let same = |(was, then): &(AssetId, u64), (is, now): &(AssetId, u64)| {
            was == is && (then == now || zone.only_dragged(*is, *then, *now))
        };
        if self.checked.pruned.as_ref().is_some_and(|(selection, then)| {
            *selection == self.selection
                && then.len() == at.len()
                && then.iter().zip(&at).all(|(a, b)| same(a, b))
        }) {
            // Only the revisions it was checked at move on, if they did: the selection isn't copied.
            if let Some((_, then)) = &mut self.checked.pruned
                && *then != at
            {
                *then = at;
            }
            return;
        }
        let mut keys = BTreeMap::new();
        for object in &mut self.selection {
            if reads(documents, &mut keys, object) {
                continue;
            }
            // Renamed in its place: the list as long as it was, and its entry there called something else.
            let Some(standing) = self.standings.iter().find(|standing| standing.object == *object) else {
                continue;
            };
            let Some(value) = documents.any(object.document).and_then(|document| document.value_reflect())
            else {
                continue;
            };
            if list_len(value, &standing.list) == Some(standing.len)
                && let Ok(path) = walk::keyed(value, &standing.list.join(Step::Index(standing.index)))
            {
                object.path = path;
            }
        }
        self.selection.retain(|object| reads(documents, &mut keys, object));
        self.checked.pruned = Some((self.selection.clone(), at));
    }

    /// Where each selected entry named by its key stands, before a command that may rename one.
    pub(super) fn stand_selection(&mut self) {
        let documents = &self.documents;
        // Each entry's place through one index of its document's lists (M6 T12): a command's start, not each
        // entry selected looking through its list.
        let mut keys: BTreeMap<AssetId, walk::KeyIndex> = BTreeMap::new();
        self.standings = (self.selection.iter())
            .filter_map(|object| {
                let (list, Step::Key(_)) = object.path.split_last()? else { return None };
                let value = documents.any(object.document)?.value_reflect()?;
                let plain = keys.entry(object.document).or_default().positional(value, &object.path).ok()?;
                let Some(Step::Index(index)) = plain.steps().last().cloned() else {
                    return None;
                };
                let len = list_len(value, &list)?;
                Some(Standing { object: object.clone(), list, index, len })
            })
            .collect();
    }

    /// Sets `path` under every object selected to `literal`, as one step: what [`Command::SetShared`] does.
    pub(super) fn set_shared(&mut self, path: &PropertyPath, literal: &str) -> Result<(), EditError> {
        if self.selection.is_empty() {
            return Err(EditError("nothing is selected".to_owned()));
        }
        let label = format!("edit {}", super::dispatch::last_step(path));
        let mut by_document: Vec<(AssetId, Vec<PropertyPath>)> = Vec::new();
        for object in &self.selection {
            let at = under(&object.path, path);
            match by_document.iter_mut().find(|(id, _)| *id == object.document) {
                Some((_, paths)) => paths.push(at),
                None => by_document.push((object.document, vec![at])),
            }
        }
        self.documents.together(&label, |documents| {
            for (id, paths) in &by_document {
                spell_all(documents, *id, &label, paths, literal)?;
            }
            Ok::<_, EditError>(())
        })?;
        if let Some(id) = self.elsewhere(by_document.iter().map(|(id, _)| *id)) {
            self.go_to(id);
        }
        Ok(())
    }

    /// The document to go to for an edit of `edited`, if it isn't one of the current one's. Undo and Save act on the
    /// current document and those it shares a history with, a zone's layers with its zone, so one of those edited is
    /// to be among them.
    pub(super) fn elsewhere(&self, edited: impl Iterator<Item = AssetId>) -> Option<AssetId> {
        let ours = self.current.map(|id| self.history_members(id)).unwrap_or_default();
        let mut last = None;
        for id in edited {
            if Some(id) == self.current || ours.contains(&id) {
                return None;
            }
            last = Some(id);
        }
        last.map(|id| sapphire_document::zone::zone_of(&self.documents, id).unwrap_or(id))
    }

    /// Sets one property of a document, as spelled, joining the set's gesture if one's under way: a zone's through
    /// [`edit_with_colliders`], so what it moves takes its colliders.
    pub(super) fn spell(
        &mut self,
        id: AssetId,
        label: &str,
        path: &PropertyPath,
        literal: &str,
    ) -> Result<(), EditError> {
        spell_all(&mut self.documents, id, label, std::slice::from_ref(path), literal)
    }

    /// The Properties pane's head while several objects are selected: the fields they share, each one edit of all.
    pub(super) fn selection_section(&mut self, ui: &mut Ui) {
        let at = revisions(&self.documents, &self.selection);
        let fields = match &self.checked.shared {
            Some((selection, then, fields)) if *selection == self.selection && *then == at => fields.clone(),
            _ => {
                let fields = shared_fields(&self.documents, &self.selection);
                self.checked.shared = Some((self.selection.clone(), at, fields.clone()));
                fields
            }
        };
        let documents = {
            let mut ids: Vec<AssetId> = self.selection.iter().map(|object| object.document).collect();
            ids.sort_unstable();
            ids.dedup();
            ids.len()
        };
        let what = if documents == 1 { "document" } else { "documents" };
        ui.label(RichText::new(format!("{} selected, in {documents} {what}", self.selection.len())).strong());
        if fields.is_empty() {
            ui.label(RichText::new("They share no field.").color(Color32::from_gray(150)));
            return;
        }
        let selection = egui::Id::unique(("shared value", &self.selection));
        egui::Grid::new("shared fields").num_columns(2).show(ui, |ui| {
            for field in fields {
                let name = field.path.to_string();
                ui.label(&name);
                let id = selection.with(&name);
                let at = |editor: &Editor| TypedAt::Shared {
                    objects: editor.selection.clone(),
                    path: field.path,
                    label: name,
                };
                let literal = field.literal.unwrap_or_default();
                self.text_field(ui, id, at, &literal);
                ui.end_row();
            }
        });
    }

    /// Selects or lets go of the object at `path` of the zone `zone` beside what's selected: a Cmd or Shift click on
    /// its row.
    pub(super) fn toggle_object(&mut self, zone: AssetId, path: PropertyPath) {
        let object = ObjectId { document: zone, path };
        let mut selection = self.selection.clone();
        match selection.iter().position(|selected| *selected == object) {
            Some(at) => {
                selection.remove(at);
            }
            None => selection.push(object),
        }
        let picked = self.picked(&selection);
        self.act(Command::SelectObjects(picked));
    }
}

/// The path of a zone's placement, by its ID.
pub(super) fn placement_path(id: &str) -> PropertyPath {
    PropertyPath::root().join(Step::Field("placements".to_owned())).join(Step::Key(id.to_owned()))
}

/// Where in `value`, the zone `zone`, the placement a selected object is: by its ID, or by its place if it has
/// none that's its own.
pub(super) fn placement_of(object: &ObjectId, zone: AssetId, value: &ZoneDocument) -> Option<usize> {
    if object.document != zone {
        return None;
    }
    match object.path.steps() {
        [Step::Field(list), Step::Key(id)] if list == "placements" => match value.find_id(id)? {
            (IdList::Placements, index) => Some(index),
            _ => None,
        },
        [Step::Field(list), Step::Index(index)] if list == "placements" => Some(*index),
        _ => None,
    }
}

impl Editor {
    /// Sets each property of the zone `id` to its literal, as spelled, as one edit joining the set's gesture if
    /// one's under way, through [`spell_in`], so what it moves or turns takes its colliders: from `held`, where a
    /// drag began, if it's a frame of one, with `found` the entry it moves, keyed and by its place.
    pub(super) fn spell_each(
        &mut self,
        id: AssetId,
        label: &str,
        (held, found): (Option<&sapphire_document::zone::Held>, Option<(&PropertyPath, &PropertyPath)>),
        spelled: &[(PropertyPath, String)],
    ) -> Result<(), EditError> {
        spell_in(&mut self.documents, id, label, (held, found), spelled)
    }
}

/// [`Editor::spell_each`] in `documents`: the zone `id`, or a layer of one (M6 T8b). A property of the entry `found`
/// names by its key (its first path) is set at its place there (the second): what an entry a drag moves is found by
/// (M6 T12d), so the set looks nothing up through a list, and the zone's IDs and claims aren't looked over.
pub(super) fn spell_in(
    documents: &mut DocumentSet,
    id: AssetId,
    label: &str,
    (held, found): (Option<&sapphire_document::zone::Held>, Option<(&PropertyPath, &PropertyPath)>),
    spelled: &[(PropertyPath, String)],
) -> Result<(), EditError> {
    let place = |path: &PropertyPath| {
        let (keyed, plain) = found?;
        let under = path.steps().strip_prefix(keyed.steps())?;
        Some(under.iter().fold(plain.clone(), |place, step| place.join(step.clone())))
    };
    let spelled: Vec<Spelled> = spelled
        .iter()
        .map(|(path, literal)| Spelled { path: path.clone(), place: place(path), literal: literal.clone() })
        .collect();
    sapphire_document::zone::spell_with_colliders(documents, id, label, held, &spelled).map(|_| ()).map_err(
        |error| match error {
            sapphire_document::ZoneEditError::Refused(refused) => EditError::from(refused),
            other => EditError(other.to_string()),
        },
    )
}

/// Sets each of `paths` in document `id` to `literal`, as one edit, joining the set's gesture if one's under way.
fn spell_all(
    documents: &mut DocumentSet,
    id: AssetId,
    label: &str,
    paths: &[PropertyPath],
    literal: &str,
) -> Result<(), EditError> {
    // A zone's layer's placements take the zone's colliders as the zone's own do (M6 T8b).
    if documents.get::<ZoneDocument>(id).is_some() || documents.get::<sapphire_zone::ZoneLayer>(id).is_some()
    {
        return edit_with_colliders(documents, id, label, |zone| {
            let mut outcome = sapphire_document::Outcome::Unchanged;
            for path in paths {
                if zone.set_spelled(label, path, literal)? == sapphire_document::Outcome::Changed {
                    outcome = sapphire_document::Outcome::Changed;
                }
            }
            Ok(outcome)
        })
        .map(|_| ())
        .map_err(|error| match error {
            sapphire_document::ZoneEditError::Refused(refused) => EditError::from(refused),
            other => EditError(other.to_string()),
        });
    }
    documents.together(label, |documents| {
        let Some(document) = documents.edit(id) else {
            return Err(EditError(format!("no document with the ID {id} is open")));
        };
        for path in paths {
            document.set_spelled(label, path, literal)?;
        }
        Ok(())
    })
}
