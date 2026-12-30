//! What a zone's documents hold each other to (M6 T2): a placement, or an instance, and the colliders it names.
//!
//! A zone's colliders are a document of their own, and a cook refuses a placement that moved without the
//! colliders that stand for it, or a collider without its placement (M4 X1). So an edit of a zone goes through
//! [`edit_with_colliders`]: whatever the edit is (a gizmo's drag of one number, a whole position typed, three
//! placements set at once), each placement or instance it moved takes the colliders it names with it, by as
//! far, and the zone's step and the colliders' are one [`crate::SetStep`], or one step of the set's gesture.
//!
//! It carries a move and a turn (M6 T9b): a collider turns about where its placement stands by as much as the
//! placement turned, and its own rotation with it, so a placement turned with a gizmo's ring stays held to what
//! stands for it. A scale leaves the colliders as they are, for the cook to judge (it refuses a placement shrunk
//! inside its colliders' sides), and so does an edit that adds or takes out placements or instances (their places
//! shift, so a place before and after needn't be one thing) or reorders them: [`duplicate`] and [`remove`] are
//! how those keep the colliders in step, a copy naming copies of its colliders and an entry taken out taking the
//! colliders only it named. A collider the colliders' document doesn't have is the cook's to name, and stays out
//! of it. A step that moved, made or took out colliders is bound ([`crate::SetStep::bound`]): undo and redo take
//! it whole or refuse it, never half.
//!
//! **IDs (M6 T8a):** a zone's placements, instances, lights and atmosphere volumes each have an ID, which a
//! path calls the entry by (`placements["3fa91c07"]`), so an editor's selection names the same entry however
//! the lists shift. An entry added here takes a fresh one ([`new_id`]). A version 1 document's IDs are its
//! entries' places, which an entry added or taken out would shift under the selection, so an edit of one that
//! adds or takes out such an entry is refused until the document is migrated ([`migrate`]): its text written
//! at version 2 with the IDs it already reads with, comments and layout kept, and nothing else changed.
//!
//! **Layers (M6 T8b):** a zone's placements, instances and lights may be in its layers, `.zonelayer.ron` documents
//! it names ([`layers`]). Each function here takes the zone or one of its layers, whichever holds the entries it's
//! asked about: a layer's entries take the zone's colliders with them as the zone's own do, an ID is unique across
//! the zone and every layer of it open, and [`move_to_layer`] moves entries from one of a zone's documents to another,
//! as one bound step of both.

use std::collections::{BTreeMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use bevy_reflect::{PartialReflect, Reflect, ReflectFromReflect, ReflectRef, TypeRegistry};
use sapphire_assets::AssetId;
use sapphire_colliders::{ColliderDocument, ColliderEntry, Rotation};
use sapphire_math::{Quat, Vec3, det};
use sapphire_reflect::Versioned;
use sapphire_zone::document::orientation;
use sapphire_zone::{
    AtmosphereVolume, EffectPlacement, IdList, Instance, Light, Placement, WindKind, ZoneDocument, ZoneError,
    ZoneFogVolume, ZoneLayer, ZoneShape, ZoneWindVolume,
};

use crate::document::{Document, Outcome, Refused};
use crate::kinds::Kind;
use crate::layout::{self, Splice};
use crate::path::{PropertyPath, Step};
use crate::set::{AnyDocument, DocumentSet, SetError};
use crate::spans::{self, Part};
use crate::{blank, text, walk, write};

pub mod layers;

pub use layers::{all_open, layers_of, move_to_layer, open_layers, taken_ids, zone_of};

/// Why a zone's edit didn't land. Every text is as it was.
#[derive(Debug, thiserror::Error)]
pub enum ZoneEditError {
    #[error(transparent)]
    Refused(#[from] Refused),
    /// The zone's colliders' document couldn't be opened to move with it.
    #[error("the zone's colliders can't be opened to move with it: {0}")]
    Colliders(#[from] SetError),
    /// It isn't open, or isn't a zone.
    #[error("no zone with the ID {0} is open")]
    NotAZone(AssetId),
    /// Two placements naming one collider moved apart, so there's no telling where it goes.
    #[error("collider `{0}` is named by things that moved apart: move them together")]
    MovedApart(String),
    /// It would add, take out, reorder or rename (`what`) an entry of a version 1 zone's `list`, whose IDs are
    /// its entries' places.
    #[error(
        "the zone is at version 1, whose IDs are its entries' places, which an edit that {what} its `{list}` \
         can't keep: migrate it to version 2 first (MigrateZone)"
    )]
    PlacesShift { list: &'static str, what: &'static str },
    /// An entry asked for by an ID another entry of the zone has.
    #[error("the zone has an entry called `{0}` already, and an ID names one thing in the zone")]
    Taken(String),
    /// No random number came for a new ID.
    #[error("no new ID: {0}")]
    Entropy(String),
    /// What a duplicate or a removal was asked of isn't an entry of one of the zone's lists, by its key.
    #[error("`{0}` isn't an entry of one of the zone's lists, by its ID or name")]
    NotAnEntry(String),
    /// A layer the zone names couldn't be opened (M6 T8b).
    #[error("the zone's layer {named:?} can't be opened: {error}")]
    Layer { named: String, error: SetError },
    /// A layer the zone names isn't open, so an edit that must know every ID and claim of the zone can't
    /// (M6 T8b): open it, or fix what keeps it from opening.
    #[error(
        "the zone's layer {0:?} isn't open, and what it holds is part of what this edit must know: open it"
    )]
    NotOpen(String),
    /// A move between two documents that aren't one zone and its layers (M6 T8b).
    #[error("{0} isn't the zone or a layer of it open")]
    NotOfTheZone(AssetId),
    /// What's asked of a layer is in a list a layer doesn't have (M6 T8b).
    #[error("`{0}` is in a list a layer doesn't have: a layer holds placements, instances and lights")]
    NotInALayer(String),
}

/// A document of a zone's that holds placements, instances and lights (M6 T8b): the zone, or a layer of it.
#[derive(Clone, Copy, Debug)]
enum Dressing<'a> {
    Zone(&'a ZoneDocument),
    Layer(&'a ZoneLayer),
}

impl<'a> Dressing<'a> {
    fn placements(self) -> &'a [Placement] {
        match self {
            Self::Zone(zone) => &zone.placements,
            Self::Layer(layer) => &layer.placements,
        }
    }

    fn instances(self) -> &'a [Instance] {
        match self {
            Self::Zone(zone) => &zone.instances,
            Self::Layer(layer) => &layer.instances,
        }
    }

    /// How many entries each list with IDs has, in [`IdList::ALL`]'s order: a layer has no volumes, no placed
    /// effects and no fog volumes.
    fn id_lengths(self) -> [usize; 7] {
        match self {
            Self::Zone(zone) => [
                zone.placements.len(),
                zone.instances.len(),
                zone.lights.len(),
                zone.volumes.len(),
                zone.wind_volumes.len(),
                zone.effects.len(),
                zone.fog_volumes.len(),
            ],
            Self::Layer(layer) => {
                [layer.placements.len(), layer.instances.len(), layer.lights.len(), 0, 0, 0, 0]
            }
        }
    }

    /// How many placements and instances it has.
    fn lengths(self) -> (usize, usize) {
        (self.placements().len(), self.instances().len())
    }

    /// How many IDs it has, and a hash of them in order and of its claims: whether an edit changed any, without
    /// keeping them.
    fn id_print(self) -> (usize, u64) {
        let mut hasher = DefaultHasher::new();
        let mut count = 0;
        let mut add = |id: &str| {
            id.hash(&mut hasher);
            count += 1;
        };
        match self {
            Self::Zone(zone) => zone.ids().for_each(|(_, _, id)| add(id)),
            Self::Layer(layer) => layer.ids().for_each(|(_, _, id)| add(id)),
        }
        self.claims().for_each(|claim| claim.hash(&mut hasher));
        (count, hasher.finish())
    }

    /// Each ID it has.
    fn ids(self) -> Vec<&'a str> {
        match self {
            Self::Zone(zone) => zone.ids().map(|(_, _, id)| id).collect(),
            Self::Layer(layer) => layer.ids().map(|(_, _, id)| id).collect(),
        }
    }

    /// The name of each collider its placements and instances claim.
    fn claims(self) -> impl Iterator<Item = &'a String> {
        let placements = self.placements().iter().flat_map(|placement| placement.colliders.iter());
        placements.chain(self.instances().iter().flat_map(|instance| instance.colliders.iter()))
    }

    /// Each placement and instance by its ID. Only a v1 zone derives these IDs from list positions.
    fn placed(self) -> Placements {
        count_placed(self.placements().len() + self.instances().len());
        placed(self.placements(), self.instances())
    }

    /// [`Self::placed`], of `reach`'s entries alone if it's known: those of them that are placements and instances.
    fn placed_in(self, reach: Option<&[(&'static str, usize)]>) -> Placements {
        let Some(reach) = reach else { return self.placed() };
        let placed_at = |list: &str, at: usize| match list {
            "placements" => self.placements().get(at).map(|p| (p.id.clone(), Placed::of_placement(p))),
            "instances" => self.instances().get(at).map(|p| (p.id.clone(), Placed::of_instance(p))),
            _ => None,
        };
        let placed: Placements = reach
            .iter()
            .filter_map(|&(list, at)| {
                let (id, entry) = placed_at(list, at)?;
                Some(((list, id), entry))
            })
            .collect();
        count_placed(placed.len());
        placed
    }
}

thread_local! {
    /// The placements and instances a zone's edit has looked at for colliders to carry on this thread: see
    /// [`placed_entries`].
    static PLACED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many placements and instances a zone's edits have looked at for colliders to carry on this thread, before
/// and after each edit (M6 T12d): every one of the zone's for an edit of unknown reach, and those a set names for
/// [`spell_with_colliders`]. It only grows: a caller reads it before and after the work it counts.
#[must_use]
pub fn placed_entries() -> u64 {
    PLACED.with(std::cell::Cell::get)
}

fn count_placed(entries: usize) {
    PLACED.with(|placed| placed.set(placed.get() + entries as u64));
}

/// A document's IDs and claims, by their print ([`Dressing::id_print`]).
type Kept = ((usize, u64), Vec<String>, Vec<String>);

thread_local! {
    /// The IDs and claims the last edit through [`edit_with_colliders_from`] left, by their print (M6 T8b): what
    /// the next starts from while the print is the same, so the frames of a drag copy them once. Only ever what a
    /// print stands for, so a stale one is never used.
    static KEPT: std::cell::RefCell<Option<Kept>> = const { std::cell::RefCell::new(None) };
}

/// The document `id` as what it dresses its zone with, if it's a zone or a layer of one: whether its IDs are its
/// entries' places (a version 1 zone), and its value, if it reads.
fn dressing(set: &DocumentSet, id: AssetId) -> Option<(bool, Option<Dressing<'_>>)> {
    if let Some(zone) = set.get::<ZoneDocument>(id) {
        return Some((zone.written_version() == Some(1), zone.value().map(Dressing::Zone)));
    }
    let layer = set.get::<ZoneLayer>(id)?;
    Some((false, layer.value().map(Dressing::Layer)))
}

/// All distinct collider documents affected by this edit, even for a shared layer.
fn colliders_named(set: &DocumentSet, id: AssetId) -> Result<Vec<AssetId>, ZoneEditError> {
    let mut ids = Vec::new();
    for zone in layers::zones_of(set, id) {
        layers::require_readable(set, zone)?;
        if let Some(colliders) =
            set.get::<ZoneDocument>(zone).and_then(Document::value).and_then(|zone| zone.colliders)
            && !ids.contains(&colliders)
        {
            ids.push(colliders);
        }
    }
    Ok(ids)
}

/// Where something a zone places stands, how it's turned, and the colliders it names.
#[derive(Clone, Debug, PartialEq)]
struct Placed {
    at: [f32; 3],
    turn: f32,
    rotation: Option<[f32; 3]>,
    colliders: Vec<String>,
}

impl Placed {
    fn of_placement(placement: &Placement) -> Self {
        Self {
            at: placement.at,
            turn: placement.turn,
            rotation: placement.rotation,
            colliders: placement.colliders.clone(),
        }
    }

    fn of_instance(instance: &Instance) -> Self {
        Self {
            at: instance.at,
            turn: instance.turn,
            rotation: instance.rotation,
            colliders: instance.colliders.clone(),
        }
    }

    /// Its yaw in degrees, if it's turned about +Y alone.
    fn yaw(&self) -> Option<f32> {
        match self.rotation {
            None => Some(self.turn),
            Some([pitch, yaw, roll]) if pitch == 0.0 && roll == 0.0 => Some(yaw),
            Some(_) => None,
        }
    }
}

type Placements = BTreeMap<(&'static str, String), Placed>;

fn placed(placements: &[Placement], instances: &[Instance]) -> Placements {
    let placements = placements.iter().map(|p| (("placements", p.id.clone()), Placed::of_placement(p)));
    let instances = instances.iter().map(|p| (("instances", p.id.clone()), Placed::of_instance(p)));
    placements.chain(instances).collect()
}

/// How a collider goes with what names it: from where that stood to where it stands, turned by `turn`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Carry {
    from: [f32; 3],
    to: [f32; 3],
    turn: Option<Turn>,
}

/// A turn a collider takes with what names it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Turn {
    by: Quat,
    /// In degrees, when what names it is turned about +Y alone before and after: how a collider's rotation about
    /// +Y says it.
    yaw: Option<f32>,
}

impl Carry {
    /// How `was` going to `now` carries what it names, if it moved or turned.
    fn of(was: &Placed, now: &Placed) -> Option<Self> {
        let turned = match (was.yaw(), now.yaw()) {
            // The same turn, however it's said: `turn` or `rotation`, or whole turns apart.
            (Some(from), Some(to)) => (to - from) % 360.0 != 0.0,
            _ => was.turn != now.turn || was.rotation != now.rotation,
        };
        if now.at == was.at && !turned {
            return None;
        }
        let turn = turned.then(|| match (was.yaw(), now.yaw()) {
            (Some(from), Some(to)) => {
                let yaw = to - from;
                Turn { by: det::quat_from_axis_angle(Vec3::Y, yaw.to_radians()), yaw: Some(yaw) }
            }
            _ => {
                let (from, to) = (orientation(was.turn, was.rotation), orientation(now.turn, now.rotation));
                Turn { by: det::quat_normalize(det::quat_mul(to, det::quat_conjugate(from))), yaw: None }
            }
        });
        Some(Self { from: was.at, to: now.at, turn })
    }

    /// Where a collider at `position` goes.
    fn position(&self, position: [f32; 3]) -> [f32; 3] {
        match self.turn {
            // In f64, so a collider standing where its placement does lands where it does, to the bit.
            None => std::array::from_fn(|axis| {
                (f64::from(position[axis]) + f64::from(self.to[axis]) - f64::from(self.from[axis])) as f32
            }),
            Some(turn) => {
                let offset = Vec3::from(position) - Vec3::from(self.from);
                (Vec3::from(self.to) + det::quat_rotate(turn.by, offset)).to_array()
            }
        }
    }

    /// How a collider turned by `rotation` is turned after, if this turns it: about +Y in degrees where both
    /// turns are, as a person writes one, and otherwise as a quaternion.
    fn rotation(&self, rotation: Rotation) -> Option<Rotation> {
        let turn = self.turn?;
        let about_y = |axis: [f32; 3]| axis[0] == 0.0 && axis[2] == 0.0 && axis[1] != 0.0;
        Some(match (turn.yaw, rotation) {
            (Some(yaw), Rotation::None) => {
                Rotation::AxisAngle { axis: [0.0, 1.0, 0.0], degrees: wrapped(yaw) }
            }
            // About -Y, a turn about +Y takes its degrees down.
            (Some(yaw), Rotation::AxisAngle { axis, degrees }) if about_y(axis) => {
                Rotation::AxisAngle { axis, degrees: wrapped(degrees + yaw * axis[1].signum()) }
            }
            (_, rotation) => {
                let was = match rotation {
                    Rotation::None => Quat::IDENTITY,
                    Rotation::AxisAngle { axis, degrees } => {
                        det::quat_from_axis_angle(Vec3::from(axis).normalize_or_zero(), degrees.to_radians())
                    }
                    Rotation::Quaternion(q) => Quat::from_array(q),
                };
                Rotation::Quaternion(det::quat_normalize(det::quat_mul(turn.by, was)).to_array())
            }
        })
    }

    /// Whether `other` takes a collider where this does.
    fn agrees(&self, other: &Self) -> bool {
        // A shared local pivot avoids magnifying angular roundoff at a distant world origin.
        // Allow 10 micrometres per axis for f32 endpoint rounding, and eight epsilons
        // per component for relative rotations (q and -q describe the same rotation).
        let pivot = std::array::from_fn(|axis| (self.from[axis] + other.from[axis]) * 0.5);
        let a = self.turn.map_or(Quat::IDENTITY, |turn| turn.by).to_array();
        let b = other.turn.map_or(Quat::IDENTITY, |turn| turn.by).to_array();
        self.position(pivot).into_iter().zip(other.position(pivot)).all(|(a, b)| (a - b).abs() <= 1e-5)
            && [1.0, -1.0]
                .into_iter()
                .any(|sign| a.into_iter().zip(b).all(|(a, b)| (a - sign * b).abs() <= 8.0 * f32::EPSILON))
    }
}

/// `degrees` into (-180, 180], as a collider's turn is written.
fn wrapped(degrees: f32) -> f32 {
    let wrapped = (degrees + 180.0).rem_euclid(360.0) - 180.0;
    if wrapped == -180.0 { 180.0 } else { wrapped }
}

type HeldEntries = BTreeMap<String, ([f32; 3], Rotation)>;

/// The zone's placements and instances and its colliders as they were when a gesture began (M6 T9b): what a drag
/// writes each frame's colliders from, so where they land depends on where the drag ends, never on how many
/// frames it took or the way the pointer went. Made by [`hold`], given to [`edit_with_colliders_from`].
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    placed: Placements,
    entries: BTreeMap<AssetId, HeldEntries>,
}

/// The zone `zone`, or a layer of one, and the zone's colliders as they are now, for a gesture to write from
/// ([`Held`]); its colliders' document opened if it isn't. None if it doesn't read.
pub fn hold(set: &mut DocumentSet, zone: AssetId) -> Option<Held> {
    let placed = dressing(set, zone)?.1?.placed();
    let mut entries = BTreeMap::new();
    for id in colliders_named(set, zone).ok()? {
        open_colliders(set, id).ok()?;
        let document = set.get::<ColliderDocument>(id)?.value()?;
        entries.insert(
            id,
            document
                .colliders
                .iter()
                .map(|entry| (entry.name.clone(), (entry.position, entry.rotation)))
                .collect(),
        );
    }
    Some(Held { placed, entries })
}

/// What an edit of a version 1 zone (`by_places`) was refused for: an entry of a list with IDs added or taken
/// out before its last, moved, or given an ID reads back with its place's ID, which isn't what the edit made,
/// so that's the reason given, by what the edit was.
fn shifted_places(refused: Refused, by_places: bool) -> ZoneEditError {
    let shift = match &refused {
        Refused::Disagrees { path } if by_places => path.parse::<PropertyPath>().ok().and_then(|path| {
            let list = match path.steps().first() {
                Some(Step::Field(field)) => IdList::of_field(field)?,
                _ => return None,
            };
            let what = match path.steps() {
                [.., Step::Field(last)] if last == "id" => "sets an ID in",
                _ => "adds to, takes from or reorders",
            };
            Some(ZoneEditError::PlacesShift { list: list.field(), what })
        }),
        _ => None,
    };
    shift.unwrap_or(ZoneEditError::Refused(refused))
}

/// Runs `edit` on the zone `zone`, or a layer of one (M6 T8b), and moves each collider a placement or instance it
/// moved names by as far, as one edit (see the [module docs](self)): a step of its own under `label`, or part of
/// the set's gesture. Refused, nothing changes.
pub fn edit_with_colliders(
    set: &mut DocumentSet,
    zone: AssetId,
    label: &str,
    edit: impl FnOnce(&mut dyn AnyDocument) -> Result<Outcome, Refused>,
) -> Result<Outcome, ZoneEditError> {
    edit_with_colliders_from(set, zone, label, None, edit)
}

/// [`edit_with_colliders`], each collider of a placement or instance the edit moves written from `held`, where
/// the gesture began, rather than from where the last frame left it (M6 T9b): a frame of a drag.
pub fn edit_with_colliders_from(
    set: &mut DocumentSet,
    zone: AssetId,
    label: &str,
    held: Option<&Held>,
    edit: impl FnOnce(&mut dyn AnyDocument) -> Result<Outcome, Refused>,
) -> Result<Outcome, ZoneEditError> {
    edit_reaching(set, zone, label, held, None, edit)
}

/// A literal set in a zone's document by [`spell_with_colliders`]: at `path`, spelled `literal`, with `place` the
/// path with its entries by their places where the caller found them by their keys, if it did
/// ([`Document::set_literal_placed`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spelled {
    pub path: PropertyPath,
    pub place: Option<PropertyPath>,
    pub literal: String,
}

/// Sets each of `spelled` in the zone `zone`, or a layer of one, as spelled, as one edit through
/// [`edit_with_colliders_from`], so what it moves or turns takes its colliders (M6 T12d). A set of a field of an
/// entry by its place, below the entry's ID and the colliders it claims, as a drag's frame is, can change no ID,
/// claim or list's length: the zone's IDs and claims aren't looked over before and after it, and only the entries
/// it sets are looked at for colliders to carry. Any other set is looked over whole, as an edit is.
pub fn spell_with_colliders(
    set: &mut DocumentSet,
    zone: AssetId,
    label: &str,
    held: Option<&Held>,
    spelled: &[Spelled],
) -> Result<Outcome, ZoneEditError> {
    let root = set.any(zone).ok_or(ZoneEditError::NotAZone(zone))?.value_reflect();
    let reach = spelled
        .iter()
        .map(|spelled| {
            let place = spelled
                .place
                .as_ref()
                .filter(|place| root.is_some_and(|root| walk::placed_as(root, &spelled.path, place)))?;
            match place.steps() {
                [Step::Field(list), Step::Index(at), Step::Field(field), ..]
                    if !matches!(field.as_str(), "id" | "name" | "colliders") =>
                {
                    Some((IdList::of_field(list)?.field(), *at))
                }
                _ => None,
            }
        })
        .collect::<Option<Vec<_>>>();
    edit_reaching(set, zone, label, held, reach.as_deref(), |document| {
        // A rigid translation may put one corner exactly on another corner's old position.
        // Validate the completed shape and guard it as one property on replay, even on a
        // frame moving only one coordinate. The ordinary set diffs down to its changed numbers.
        if let Some(first) = spelled.first()
            && let [Step::Field(list), _, Step::Field(field), _, ..] = first.path.steps()
            && list == "water"
            && field == "shape"
            && spelled.iter().all(|edit| edit.path.steps().starts_with(&first.path.steps()[..3]))
            && let Some(zone) = document.as_any_mut().downcast_mut::<Document<ZoneDocument>>()
        {
            return zone.set_fields(
                label,
                &first.path.prefix(3),
                spelled.iter().map(|edit| (&edit.path, edit.literal.as_str())),
            );
        }
        let mut outcome = Outcome::Unchanged;
        for spelled in spelled {
            let place = spelled.place.as_ref();
            if document.set_spelled_at(label, &spelled.path, place, &spelled.literal)? == Outcome::Changed {
                outcome = Outcome::Changed;
            }
        }
        Ok(outcome)
    })
}

/// [`edit_with_colliders_from`], with what the edit can change if it's known: `reach`, the entries of lists with
/// IDs it changes fields of below their IDs and claims, by their lists and places. With it the zone's IDs and
/// claims aren't looked over, and only those entries are looked at for colliders to carry; with `None`, they all
/// are.
fn edit_reaching(
    set: &mut DocumentSet,
    zone: AssetId,
    label: &str,
    held: Option<&Held>,
    reach: Option<&[(&'static str, usize)]>,
    edit: impl FnOnce(&mut dyn AnyDocument) -> Result<Outcome, Refused>,
) -> Result<Outcome, ZoneEditError> {
    let (by_places, value) = dressing(set, zone).ok_or(ZoneEditError::NotAZone(zone))?;
    let before = spans::timed(Part::Ids, || {
        value.map(|value| (value.placed_in(reach), value.lengths(), value.id_lengths()))
    });
    // The IDs and claims as they were, as a count and a hash: whether the edit changed any, at one pass over them.
    // An edit whose reach is known changes none, which a debug build checks.
    let print_ids = reach.is_none() || cfg!(debug_assertions);
    let had_ids = spans::timed(Part::Ids, || value.filter(|_| print_ids).map(Dressing::id_print));
    // And themselves, what an edit that changes them brings in or lets go of: kept from the last edit while they
    // are what it left, so a drag, whose frames change none, copies them once.
    let had_owned = had_ids.zip(value).filter(|_| reach.is_none()).map(|(print, value)| {
        let kept = KEPT.take().filter(|(kept, _, _)| *kept == print);
        kept.map_or_else(
            || {
                let ids: Vec<String> = value.ids().into_iter().map(str::to_owned).collect();
                (ids, value.claims().cloned().collect::<Vec<String>>())
            },
            |(_, ids, claims)| (ids, claims),
        )
    });
    set.together(label, |set| {
        let document = set.edit(zone).ok_or(ZoneEditError::NotAZone(zone))?;
        let outcome = edit(document).map_err(|refused| shifted_places(refused, by_places))?;
        let Some((before, was_long, had)) = before else { return Ok(outcome) };
        let Some((_, Some(value))) = dressing(set, zone) else { return Ok(outcome) };
        // An ID the edit brings in, typed or added, is none of the zone's other documents' (M6 T8b): an ID names
        // one thing in the zone, its layers' too. Only once the IDs have changed, which is the rare edit, and only
        // the IDs it hadn't: two documents that already share one, as a clean merge can leave them, refuse only
        // the edit that brings in another. An edit that brings one in must know every layer's, and one that lets a
        // collider go must know every layer's claims, so each asks that every layer is open.
        if reach.is_some() {
            debug_assert_eq!(
                had_ids,
                Some(value.id_print()),
                "an edit of known reach changed the zone's IDs"
            );
        }
        let now = spans::timed(Part::Ids, || reach.is_none().then(|| value.id_print()));
        if had_ids == now || reach.is_some() {
            // Nothing changed: kept for the next edit, as it is.
            if let (Some((ids, claims)), Some(now)) = (had_owned, now) {
                KEPT.set(Some((now, ids, claims)));
            }
        } else if had_ids.is_some() {
            let (kept, claimed) = had_owned
                .as_ref()
                .map(|(ids, claims)| (ids.as_slice(), claims.as_slice()))
                .unwrap_or_default();
            let kept: HashSet<&str> = kept.iter().map(String::as_str).collect();
            let new: Vec<&str> = value.ids().into_iter().filter(|id| !kept.contains(id)).collect();
            let claims: HashSet<&String> = value.claims().collect();
            let releases = claimed.iter().any(|name| !claims.contains(name));
            if !new.is_empty() || releases {
                all_open(set, zone)?;
            }
            if !new.is_empty() {
                let others: HashSet<String> = layers::others_ids(set, zone).into_iter().collect();
                if let Some(taken) = new.into_iter().find(|id| others.contains(*id)) {
                    return Err(ZoneEditError::Taken(taken.to_owned()));
                }
            }
        }
        let shifted = IdList::ALL
            .into_iter()
            .zip(value.id_lengths().into_iter().zip(had))
            .find(|(_, (now, was))| now != was);
        if let (true, Some((list, _))) = (by_places, shifted) {
            return Err(ZoneEditError::PlacesShift { list: list.field(), what: "adds to or takes from" });
        }
        // A placement added or taken out shifts the rest, so one place before and after needn't be one thing.
        if value.lengths() != was_long {
            return Ok(outcome);
        }
        let moves = spans::timed(Part::Ids, || {
            let after = value.placed_in(reach);
            let mut moves: BTreeMap<String, Carry> = BTreeMap::new();
            for (place, was) in &before {
                let Some(now) = after.get(place) else { continue };
                if now.colliders != was.colliders {
                    continue;
                }
                // From where the gesture began, if it's held there, so a drag back to the start puts them back.
                let start = held
                    .and_then(|held| held.placed.get(place))
                    .filter(|start| start.colliders == now.colliders);
                let carry = match (start, Carry::of(was, now)) {
                    (_, None) => continue,
                    (Some(start), Some(_)) => {
                        Carry::of(start, now).unwrap_or(Carry { from: now.at, to: now.at, turn: None })
                    }
                    (None, Some(carry)) => carry,
                };
                for name in &now.colliders {
                    if let Some(other) = moves.get(name) {
                        if !other.agrees(&carry) {
                            return Err(ZoneEditError::MovedApart(name.clone()));
                        }
                    } else {
                        moves.insert(name.clone(), carry);
                    }
                }
            }
            Ok(moves)
        })?;
        if moves.is_empty() {
            return Ok(outcome);
        }
        for id in colliders_named(set, zone)? {
            open_colliders(set, id)?;
            let document = set.edit(id).ok_or(ZoneEditError::NotAZone(id))?;
            let before = document.revision();
            for (name, carry) in &moves {
                let Some((position, rotation)) = entry_of(&*document, name) else { continue };
                let started = held.and_then(|held| held.entries.get(&id)?.get(name).copied());
                let (from, turned) = match started {
                    Some((from, was)) => (from, Some(carry.rotation(was).unwrap_or(was))),
                    None => (position, carry.rotation(rotation)),
                };
                let moved = carry.position(from);
                // A number at a time, as a person edits one: the bytes of the others stay as they were.
                for axis in (0..3).filter(|axis| moved[*axis].to_bits() != position[*axis].to_bits()) {
                    let text = write::canonical(&moved[axis], document.registry()).map_err(Refused::from)?;
                    document.set_ron(
                        label,
                        &collider_field(name, "position").join(Step::Index(axis)),
                        &text,
                    )?;
                }
                if let Some(turned) = turned.filter(|turned| *turned != rotation) {
                    let text = write::canonical(&turned, document.registry()).map_err(Refused::from)?;
                    document.set_ron(label, &collider_field(name, "rotation"), &text)?;
                }
            }
            // Missing collider entries move nothing and must not bind unrelated edits.
            if document.revision() != before {
                set.bind_gesture();
            }
        }
        Ok(outcome)
    })
}

/// The colliders' document `id`, opened if it isn't.
fn open_colliders(set: &mut DocumentSet, id: AssetId) -> Result<(), SetError> {
    if set.any(id).is_none() {
        // A path in the last scan can now belong to another file. Never open a replacement
        // (or give it a sidecar) on the strength of that scan.
        let verified = |set: &DocumentSet| {
            set.sidecars().source_of(id).filter(|path| {
                Kind::of(path) == Some(Kind::Colliders)
                    && path.is_file()
                    && crate::identity::read_id(&crate::identity::sidecar_path(path))
                        .is_ok_and(|found| found == id)
            })
        };
        let path = match verified(set) {
            Some(path) => path,
            None => {
                set.rescan()?;
                verified(set).ok_or(SetError::NotOpen(id))?
            }
        };
        if Kind::Colliders.open(set, &path)? != id {
            return Err(SetError::NotOpen(id));
        }
    }
    if set.get::<ColliderDocument>(id).and_then(Document::value).is_none() {
        return Err(SetError::DoesNotRead {
            path: set.path(id).ok_or(SetError::NotOpen(id))?.to_owned(),
            why: "expected a readable collider document".to_owned(),
        });
    }
    Ok(())
}

/// The path of the collider `name`.
fn collider_path(name: &str) -> PropertyPath {
    PropertyPath::root().join(Step::Field("colliders".to_owned())).join(Step::Key(name.to_owned()))
}

/// A field of the collider `name`.
fn collider_field(name: &str, field: &str) -> PropertyPath {
    collider_path(name).join(Step::Field(field.to_owned()))
}

/// Where the collider `name` stands and how it's turned, if the document has one of that name.
fn entry_of(document: &dyn AnyDocument, name: &str) -> Option<([f32; 3], Rotation)> {
    let colliders: &ColliderDocument =
        document.as_any().downcast_ref::<Document<ColliderDocument>>()?.value()?;
    let mut named = colliders.colliders.iter().filter(|entry| entry.name == name);
    let entry = named.next()?;
    named.next().is_none().then_some((entry.position, entry.rotation))
}

/// The zone `zone`'s colliders' document, opened if it isn't, if the zone names one: what a ray for the ground
/// meets (M6 T9b), as the editor has it now. A layer's are its zone's (M6 T8b).
pub fn colliders_of(set: &mut DocumentSet, zone: AssetId) -> Result<Option<AssetId>, ZoneEditError> {
    dressing(set, zone).ok_or(ZoneEditError::NotAZone(zone))?;
    let Some(id) = colliders_named(set, zone)?.into_iter().next() else { return Ok(None) };
    open_colliders(set, id)?;
    Ok(Some(id))
}

/// What [`duplicate`] made: each copy's path, in the order asked, and the IDs it gave them, in that order, for a
/// recording to make the same copies again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Duplicated {
    pub paths: Vec<PropertyPath>,
    pub ids: Vec<String>,
}

/// Copies each entry of the zone `zone` at `entries`, keyed paths of its lists' entries (`placements["3fa91c07"]`,
/// `spawners["gate"]`, `weather_plan?.regions["rain"]`), to the end of its list, as one edit (M6 T9b): the copy of
/// an entry of a list with IDs takes a fresh one (the next of `ids`, or one drawn at random once those run out),
/// and one with a name a fresh name (`gate-2`, the first number free). A copy of a placement or an instance names
/// copies of its colliders, each with a fresh name and standing where its original does, so moving the copy takes
/// its own. Refused for a path that isn't an entry, an ID of `ids` the zone has, and, in a version 1 zone, an
/// entry of a list with IDs. `zone` may be a layer of a zone (M6 T8b): its copies are its own, and an ID is fresh
/// across the zone and its layers.
pub fn duplicate(
    set: &mut DocumentSet,
    zone: AssetId,
    label: &str,
    entries: &[PropertyPath],
    ids: &[String],
) -> Result<Duplicated, ZoneEditError> {
    let (by_places, _) = dressing(set, zone).ok_or(ZoneEditError::NotAZone(zone))?;
    // Its copies' IDs and colliders' names are none of the zone's, every layer's too.
    all_open(set, zone)?;
    let colliders = colliders_named(set, zone)?;
    let mut taken = taken_ids(set, zone);
    set.together(label, |set| {
        let mut made = Duplicated::default();
        let mut ids = ids.iter();
        let mut copies = BTreeMap::new();
        for path in entries {
            let list = list_of(path)?;
            let with_ids = match list.steps() {
                [Step::Field(field)] => IdList::of_field(field),
                _ => None,
            };
            if let (true, Some(with_ids)) = (by_places, with_ids) {
                return Err(ZoneEditError::PlacesShift { list: with_ids.field(), what: "adds to" });
            }
            let document = set.any(zone).ok_or(ZoneEditError::NotAZone(zone))?;
            let value = document
                .value_reflect()
                .ok_or_else(|| Refused::ReadOnly("the zone doesn't read".to_owned()))?;
            let registry = document.registry();
            let entry = walk::get(value, path).map_err(Refused::from)?;
            let mut copy = concrete(entry, registry).ok_or_else(|| not_an_entry(path))?;
            let siblings = walk::get(value, &list).map_err(Refused::from)?;
            let at = match siblings.reflect_ref() {
                ReflectRef::List(items) => items.len(),
                _ => return Err(not_an_entry(path)),
            };
            let mut key = None;
            if with_ids.is_some() {
                let id = match ids.next() {
                    Some(id) if taken.contains(id) => return Err(ZoneEditError::Taken(id.clone())),
                    Some(id) => id.clone(),
                    None => new_id_among(&taken)?,
                };
                taken.push(id.clone());
                assign_field(copy.as_mut(), "id", &id, registry)?;
                made.ids.push(id.clone());
                key = Some(id);
            }
            if let Some(name) = text_field(copy.as_partial_reflect(), "name") {
                let fresh = fresh_name(&name, &names_in(siblings, "name"));
                assign_field(copy.as_mut(), "name", &fresh, registry)?;
                key.get_or_insert(fresh);
            }
            let key = key.ok_or_else(|| not_an_entry(path))?;
            let named: Vec<String> = field_of(copy.as_partial_reflect(), "colliders")
                .and_then(|field| field.try_downcast_ref::<Vec<String>>().cloned())
                .unwrap_or_default();
            if !colliders.is_empty() && !named.is_empty() {
                let renamed = copy_colliders(set, zone, &colliders, &named, &mut copies)?;
                let document = set.any(zone).ok_or(ZoneEditError::NotAZone(zone))?;
                assign_field(copy.as_mut(), "colliders", &renamed, document.registry())?;
            }
            insert_into(set, zone, label, &list, at, copy.as_partial_reflect())?;
            made.paths.push(list.join(Step::Key(key)));
        }
        for (id, copies) in copies {
            let document = colliders_document(set, id)?;
            let list = PropertyPath::root().join(Step::Field("colliders".to_owned()));
            for entry in copies {
                let at = document.value().map_or(0, |value| value.colliders.len());
                document.insert(label, &list, at, &entry)?;
            }
            set.bind_gesture();
        }
        Ok(made)
    })
}

/// Copies of the colliders `named` in the zone's colliders' document `colliders`, each with a name none has, put
/// in `copies`: the names a copy of what names them names, in their order. A name the document doesn't have stays
/// as it is, the cook's to name.
fn copy_colliders(
    set: &mut DocumentSet,
    zone: AssetId,
    colliders: &[AssetId],
    named: &[String],
    copies: &mut BTreeMap<AssetId, Vec<ColliderEntry>>,
) -> Result<Vec<String>, ZoneEditError> {
    // A shared entry can spell only one new name. Reserve it across all parents,
    // copying each parent's own geometry.
    let mut taken = layers::claimed(set, zone);
    for &id in colliders {
        open_colliders(set, id)?;
        let value = set.get::<ColliderDocument>(id).and_then(Document::value).ok_or(SetError::NotOpen(id))?;
        taken.extend(value.colliders.iter().map(|entry| entry.name.clone()));
    }
    let mut renamed = Vec::with_capacity(named.len());
    for name in named {
        let fresh = fresh_name(name, &taken);
        let mut copied = false;
        for &id in colliders {
            let value =
                set.get::<ColliderDocument>(id).and_then(Document::value).ok_or(SetError::NotOpen(id))?;
            if let Some(entry) = value.colliders.iter().find(|entry| entry.name == *name) {
                copies.entry(id).or_default().push(ColliderEntry { name: fresh.clone(), ..entry.clone() });
                copied = true;
            }
        }
        if copied {
            taken.push(fresh.clone());
            renamed.push(fresh);
        } else {
            renamed.push(name.clone());
        }
    }
    Ok(renamed)
}

/// Takes out each entry of the zone `zone` at `entries`, keyed paths as [`duplicate`] takes, as one edit (M6
/// T9b), and each collider that only they named, so the colliders' document holds nothing for what's gone.
/// Refused for a path that isn't an entry, and, in a version 1 zone, an entry of a list with IDs. `zone` may be a
/// layer of a zone (M6 T8b): a collider an entry of the zone or another of its layers names stays.
pub fn remove(
    set: &mut DocumentSet,
    zone: AssetId,
    label: &str,
    entries: &[PropertyPath],
) -> Result<(), ZoneEditError> {
    let (by_places, _) = dressing(set, zone).ok_or(ZoneEditError::NotAZone(zone))?;
    let colliders = colliders_named(set, zone)?;
    set.together(label, |set| {
        let mut named: Vec<String> = Vec::new();
        for path in entries {
            let list = list_of(path)?;
            if let ([Step::Field(field)], true) = (list.steps(), by_places)
                && let Some(with_ids) = IdList::of_field(field)
            {
                return Err(ZoneEditError::PlacesShift { list: with_ids.field(), what: "takes from" });
            }
            let document = set.any(zone).ok_or(ZoneEditError::NotAZone(zone))?;
            let value = document
                .value_reflect()
                .ok_or_else(|| Refused::ReadOnly("the zone doesn't read".to_owned()))?;
            let entry = walk::get(value, path).map_err(Refused::from)?;
            if let Some(names) =
                field_of(entry, "colliders").and_then(|field| field.try_downcast_ref::<Vec<String>>())
            {
                named.extend(names.iter().cloned());
            }
            set.edit(zone).ok_or(ZoneEditError::NotAZone(zone))?.remove_entry(label, path)?;
        }
        if named.is_empty() {
            return Ok(());
        }
        all_open(set, zone)?;
        named.sort_unstable();
        named.dedup();
        let mut took = false;
        for id in colliders {
            // A collider stays if any open zone using this document still claims it.
            let mut left = Vec::new();
            for parent in set.ids().filter(|&parent| {
                set.get::<ZoneDocument>(parent).and_then(Document::last_good).and_then(|zone| zone.colliders)
                    == Some(id)
            }) {
                all_open(set, parent)?;
                left.extend(layers::claimed(set, parent));
            }
            open_colliders(set, id)?;
            let document = colliders_document(set, id)?;
            for name in named.iter().filter(|name| !left.contains(name)) {
                if entry_of(&*document, name).is_some() {
                    document.remove(label, &collider_path(name))?;
                    took = true;
                }
            }
        }
        if took {
            set.bind_gesture();
        }
        Ok(())
    })
}

/// The list `path`, an entry of it by its key, is in.
fn list_of(path: &PropertyPath) -> Result<PropertyPath, ZoneEditError> {
    match path.split_last() {
        Some((list, Step::Key(_))) => Ok(list),
        _ => Err(not_an_entry(path)),
    }
}

fn not_an_entry(path: &PropertyPath) -> ZoneEditError {
    ZoneEditError::NotAnEntry(path.to_string())
}

/// Puts `value` at `at` in `list` of the zone `zone`, or a layer of one, as part of the set's step.
fn insert_into(
    set: &mut DocumentSet,
    zone: AssetId,
    label: &str,
    list: &PropertyPath,
    at: usize,
    value: &dyn PartialReflect,
) -> Result<Outcome, ZoneEditError> {
    let open = set.edit(zone).ok_or(ZoneEditError::NotAZone(zone))?.as_any_mut();
    if let Some(zone) = open.downcast_mut::<Document<ZoneDocument>>() {
        return Ok(zone.insert(label, list, at, value)?);
    }
    let layer = open.downcast_mut::<Document<ZoneLayer>>().ok_or(ZoneEditError::NotAZone(zone))?;
    Ok(layer.insert(label, list, at, value)?)
}

/// The colliders' document `id`, to edit as part of the set's step.
fn colliders_document(
    set: &mut DocumentSet,
    id: AssetId,
) -> Result<&mut Document<ColliderDocument>, ZoneEditError> {
    set.edit(id)
        .and_then(|open| open.as_any_mut().downcast_mut::<Document<ColliderDocument>>())
        .ok_or(ZoneEditError::NotAZone(id))
}

/// `entry` as a value of its own type, every field of it: what a copy is made from, whole, so a type whose
/// conversion needs every field converts.
fn concrete(entry: &dyn PartialReflect, registry: &TypeRegistry) -> Option<Box<dyn Reflect>> {
    let info = entry.get_represented_type_info()?;
    registry.get_type_data::<ReflectFromReflect>(info.type_id())?.from_reflect(entry)
}

/// The field `name` of a struct.
fn field_of<'v>(entry: &'v dyn PartialReflect, name: &str) -> Option<&'v dyn PartialReflect> {
    match entry.reflect_ref() {
        ReflectRef::Struct(fields) => fields.field(name),
        _ => None,
    }
}

/// A struct's text field `name`.
fn text_field(entry: &dyn PartialReflect, name: &str) -> Option<String> {
    field_of(entry, name)?.try_downcast_ref::<String>().cloned()
}

/// Puts `value` in the field `name` of `entry`.
fn assign_field(
    entry: &mut dyn Reflect,
    name: &str,
    value: &dyn PartialReflect,
    registry: &TypeRegistry,
) -> Result<(), ZoneEditError> {
    let path = PropertyPath::root().join(Step::Field(name.to_owned()));
    let slot = walk::get_mut(entry.as_partial_reflect_mut(), &path).map_err(Refused::from)?;
    walk::assign(slot, value, registry).map_err(|why| Refused::Document(why).into())
}

/// The text field `name` of each entry of `list`.
fn names_in(list: &dyn PartialReflect, name: &str) -> Vec<String> {
    match list.reflect_ref() {
        ReflectRef::List(items) => items.iter().filter_map(|item| text_field(item, name)).collect(),
        _ => Vec::new(),
    }
}

/// `name` with the first number from 2 after it that makes it none of `taken`: `gate-2`, `gate-3`. A name that
/// ends in such a number already counts on from it.
fn fresh_name(name: &str, taken: &[String]) -> String {
    let (stem, from) = match name.rsplit_once('-').map(|(stem, number)| (stem, number.parse::<u32>())) {
        Some((stem, Ok(number))) if !stem.is_empty() => (stem, number.saturating_add(1)),
        _ => (name, 2),
    };
    (from..=u32::MAX)
        .map(|number| format!("{stem}-{number}"))
        .find(|fresh| !taken.iter().any(|taken| taken == fresh))
        .unwrap_or_else(|| format!("{name}-copy"))
}

/// The schema version a document's text says it's written at, if it says.
#[must_use]
pub fn version_of(source: &str) -> Option<u32> {
    let tree = text::scan(source).ok()?;
    tree.version(source)
}

/// An ID no entry of `zone` has: eight hexadecimal digits, drawn at random, and again while one has it (the
/// `sapphire_zone::ids` module).
pub fn new_id(zone: &ZoneDocument) -> Result<String, ZoneEditError> {
    fresh_id(|id| zone.has_id(id))
}

/// An ID none of `taken` is (M6 T8b): what an entry of a zone with layers takes, `taken` being [`taken_ids`].
pub fn new_id_among(taken: &[String]) -> Result<String, ZoneEditError> {
    fresh_id(|id| taken.iter().any(|taken| taken == id))
}

fn fresh_id(taken: impl Fn(&str) -> bool) -> Result<String, ZoneEditError> {
    loop {
        let mut bytes = [0_u8; 4];
        getrandom::fill(&mut bytes).map_err(|error| ZoneEditError::Entropy(error.to_string()))?;
        let id = format!("{:08x}", u32::from_le_bytes(bytes));
        if !taken(&id) {
            return Ok(id);
        }
    }
}

/// The radius a wind volume [`add_entry`] adds starts with, in metres.
pub const NEW_WIND_RADIUS: f32 = 4.0;

/// The effect a placed effect [`add_entry`] adds starts as (M6 N9): embers drifting on the wind, looped, an effect
/// of the compiled-in library the world plays.
pub const NEW_EFFECT: &str = "ember_drift";

/// The radius a fog volume [`add_entry`] adds starts with, in metres (M6 V2).
pub const NEW_FOG_RADIUS: f32 = 8.0;

/// The density a fog volume [`add_entry`] adds starts with, per metre (M6 V2): a light mist.
pub const NEW_FOG_DENSITY: f32 = 0.05;

/// Adds a new entry to the end of `list`, one of the zone's lists with IDs, called `id`, or by an ID of its own
/// ([`new_id`]) when that's `None`: what an inspector's "add" does there, and what a recorded one replays, with
/// the ID it drew. A placement, an instance or a light starts as its type's `Default` (at the origin, unscaled,
/// a placement naming no prefab yet); an atmosphere volume, which has no look to start from, as its type's blank
/// ([`crate::blank`]); a wind volume (M6 Y1b), which needs a name and a strength, as a draught of 1 blowing +X
/// through a sphere of [`NEW_WIND_RADIUS`] m, named by its ID; a placed effect (M6 N9) as [`NEW_EFFECT`] at the
/// origin, looped; a fog volume (M6 V2) as a sphere of [`NEW_FOG_RADIUS`] m at the origin, [`NEW_FOG_DENSITY`] thick
/// in the height layer's colour, named by its ID. What else it starts as is for a person to fill in,
/// and the zone's checks may refuse it, as they would any edit. Returns the entry's ID.
pub fn add_entry(
    document: &mut Document<ZoneDocument>,
    label: &str,
    list: IdList,
    id: Option<&str>,
) -> Result<(Outcome, String), ZoneEditError> {
    let zone = document.value().ok_or_else(|| Refused::ReadOnly("the zone doesn't read".to_owned()))?;
    let taken: Vec<String> = zone.ids().map(|(_, _, id)| id.to_owned()).collect();
    add_entry_among(document, label, list, id, &taken)
}

/// [`add_entry`] in a zone or a layer of one (M6 T8b), its ID none of `taken`: [`taken_ids`] of the zone, so an ID
/// is unique across the zone and its layers. A layer holds placements, instances and lights alone.
///
/// A zone's placed effects aren't a layer's (M6 N9): like its sounds and volumes, they're the zone's own list.
pub fn add_entry_among(
    document: &mut dyn AnyDocument,
    label: &str,
    list: IdList,
    id: Option<&str>,
    taken: &[String],
) -> Result<(Outcome, String), ZoneEditError> {
    let path = PropertyPath::root().join(Step::Field(list.field().to_owned()));
    let open = document.as_any();
    let layered = !open.is::<Document<ZoneDocument>>();
    if layered && matches!(list, IdList::Volumes | IdList::WindVolumes | IdList::Effects | IdList::FogVolumes)
    {
        return Err(ZoneEditError::NotInALayer(path.to_string()));
    }
    let at = match (open.downcast_ref::<Document<ZoneDocument>>(), open.downcast_ref::<Document<ZoneLayer>>())
    {
        (Some(zone), _) if zone.written_version() == Some(1) => {
            return Err(ZoneEditError::PlacesShift { list: list.field(), what: "adds to" });
        }
        (Some(zone), _) => zone.value().map(|zone| zone.ids().filter(|(of, _, _)| *of == list).count()),
        (None, Some(layer)) => {
            layer.value().map(|layer| layer.ids().filter(|(of, _, _)| *of == list).count())
        }
        (None, None) => return Err(Refused::ReadOnly("it isn't a zone or a zone's layer".to_owned()).into()),
    };
    let at = at.ok_or_else(|| Refused::ReadOnly("the zone doesn't read".to_owned()))?;
    let id = match id {
        Some(id) if taken.iter().any(|taken| taken == id) => return Err(ZoneEditError::Taken(id.to_owned())),
        Some(id) => id.to_owned(),
        None => new_id_among(taken)?,
    };
    let given = id.clone();
    let entry: Box<dyn PartialReflect> = match list {
        IdList::Placements => Box::new(Placement { id, ..Placement::default() }),
        IdList::Instances => Box::new(Instance { id, ..Instance::default() }),
        IdList::Lights => Box::new(Light { id, ..Light::default() }),
        IdList::Volumes => {
            let registry = document.registry();
            let info = registry
                .get_type_info(std::any::TypeId::of::<AtmosphereVolume>())
                .ok_or_else(|| Refused::Document(format!("`{path}` has entries of no registered type")))?;
            let mut entry =
                blank::blank(info, registry).map_err(|error| Refused::Document(error.to_string()))?;
            let field = PropertyPath::root().join(Step::Field("id".to_owned()));
            let slot = walk::get_mut(entry.as_mut(), &field).map_err(Refused::from)?;
            walk::assign(slot, &id, registry).map_err(Refused::Document)?;
            entry
        }
        IdList::WindVolumes => Box::new(ZoneWindVolume {
            name: id.clone(),
            id,
            position: [0.0; 3],
            shape: ZoneShape::Sphere { radius: NEW_WIND_RADIUS },
            falloff: sapphire_zone::wind_volumes::DEFAULT_WIND_FALLOFF,
            kind: WindKind::Directional { velocity: [1.0, 0.0, 0.0] },
        }),
        IdList::Effects => Box::new(EffectPlacement {
            id,
            effect: NEW_EFFECT.to_owned(),
            looped: true,
            ..EffectPlacement::default()
        }),
        IdList::FogVolumes => Box::new(ZoneFogVolume {
            name: id.clone(),
            id,
            position: [0.0; 3],
            shape: ZoneShape::Sphere { radius: NEW_FOG_RADIUS },
            density: NEW_FOG_DENSITY,
            color: None,
            falloff: 0.0,
            edge: 0.0,
            darkness: 0.0,
        }),
    };
    let open = document.as_any_mut();
    let outcome = match open.downcast_mut::<Document<ZoneDocument>>() {
        Some(zone) => zone.insert(label, &path, at, entry.as_ref())?,
        None => {
            let layer = open.downcast_mut::<Document<ZoneLayer>>();
            let layer = layer.ok_or_else(|| Refused::ReadOnly("it isn't a zone's layer".to_owned()))?;
            layer.insert(label, &path, at, entry.as_ref())?
        }
    };
    Ok((outcome, given))
}

/// Why a zone's text couldn't be migrated. Nothing's written.
#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error(transparent)]
    Zone(#[from] ZoneError),
    #[error("the zone can't be migrated: {0}")]
    Text(String),
}

/// `source`, a zone's text at an older version, at today's: the version raised, every other byte as it was, and one
/// at version 1 with each placement, instance, light and atmosphere volume given the ID it reads with (its place,
/// `placement-3`) as its first field, in the file's layout. `None` for a zone already at today's. What it writes reads
/// as the very document `source` does, or it's refused.
pub fn migrate(source: &str) -> Result<Option<String>, MigrateError> {
    let zone = ZoneDocument::from_ron(source)?;
    match version_of(source) {
        Some(ZoneDocument::VERSION) => return Ok(None),
        Some(1 | 2) => {}
        found => {
            return Err(MigrateError::Text(format!("it says version {found:?}, and only 1 and 2 migrate")));
        }
    }
    // Version 2's entries write their IDs, which a version 1 reads past.
    let lists: &[IdList] = if version_of(source) == Some(1) { &IdList::ALL } else { &[] };
    let problem = |what: &str| MigrateError::Text(what.to_owned());
    let tree = text::scan(source).map_err(|error| problem(error.what))?;
    let version = tree.field("version").ok_or_else(|| problem("it names no version"))?;
    let mut splices = vec![Splice { range: version.span.clone(), text: ZoneDocument::VERSION.to_string() }];
    let body = tree.field("data").ok_or_else(|| problem("it has no data"))?;
    for &list in lists {
        let Some(entries) = body.field(list.field()) else { continue };
        for (index, entry) in entries.items().iter().enumerate() {
            let id = zone
                .id_at(list, index)
                .ok_or_else(|| problem("an entry the scan has and the value hasn't"))?;
            let quoted = format!("{id:?}");
            if let Some(written) = entry.field("id") {
                // A version 1 text that wrote one read with its place all the same, and now says so.
                splices.push(Splice { range: written.span.clone(), text: quoted });
                continue;
            }
            let inside = layout::inside(source, entry).ok_or_else(|| problem("an entry with no brackets"))?;
            let field = format!("id: {quoted}");
            splices.push(match entry.fields().first() {
                Some(first) => layout::insert_first(source, &inside, first.start, &field),
                None => layout::into_empty(source, inside, &field),
            });
        }
    }
    let migrated = layout::apply(source, &splices).ok_or_else(|| problem("its splices overlap"))?;
    if ZoneDocument::from_ron(&migrated)? != zone {
        return Err(problem("what it wrote doesn't read as what it read"));
    }
    Ok(Some(migrated))
}
