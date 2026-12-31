//! What a zone's ground is made of, for footsteps and their prints (M6 A6), as presentation alone.
//!
//! A zone's `surfaces` names its kinds of ground (`stone`, `grass`, …) and says which kind each of its colliders
//! is, by the collider's name in the zone's set, and which its terrain is. A footstep casts down at the foot,
//! maps the collider it meets through this table to a kind, and passes the kind's name as the step cue's
//! `surface` (`sapphire_audio::SURFACE`, the switch U4a's `step` cue plays on); ground no row names plays the
//! switch's default, as before. Each kind may say how a foot marks it, its [`Print`]: the shape of the stamp, its
//! shade, how long it lasts and what fills it back in, which V7's footprints read. This module defines the
//! print's types and checks them; it draws nothing.
//!
//! ```ron
//! surfaces: Some((
//!     kinds: [
//!         (name: "stone"),
//!         (name: "grass", print: Some((shape: 1, shade: (0.85, 0.9, 0.8), lifetime: 20.0))),
//!         (name: "snow", print: Some((shape: 0, shade: (0.7, 0.75, 0.85), lifetime: 120.0, refill: Snow))),
//!     ],
//!     colliders: [(collider: "lawn_0", surface: "grass"), (collider: "square", surface: "stone")],
//!     terrain: Some("grass"),
//!     layers: [(layer: "rock", surface: "stone")],
//! )),
//! ```
//!
//! **Terrain is a field of its own, and a kind a layer.** A zone's terrain stands in the physics world past its
//! collider set's IDs, a cell a collider, and has no name in the set, so `terrain` names the kind of all of it. A
//! field rather than a row named `terrain`, so a collider called that can't be mistaken for it. Since M6 W13b
//! `layers` names a kind for a layer of the terrain's layer table, by the layer's name there: a foot on terrain
//! takes the kind of the layer that weighs most under it ([`GroundLayers`](crate::terrain::GroundLayers), read
//! from the cooked tiles' control maps), and a layer no row names takes `terrain`'s, as all of it did before. The
//! zone names the kinds rather than the table, since the zone defines its kinds and one table may serve several
//! zones. The cook resolves each row to the layer's index in the table it reads and refuses a name the table
//! lacks (`surfaces.layers[i].layer`); the zone cooks again when its table moves, since it depends on it.
//!
//! **Checked by field.** The document's check refuses a kind named twice, a row naming no kind the table defines, a
//! collider named twice, rows on a zone that names no `colliders`, `terrain` or `layers` on one with no terrain, a
//! layer named twice and a print out of range; the cook refuses a row naming a collider the zone's set doesn't
//! have or a layer its table doesn't (`sapphire_pipeline`'s zone cook, which holds both). The cooked table is
//! read back by the same rules (`Zone::read`).
//!
//! **Presentation only:** it cooks into [`ZonePresentation::surfaces`](crate::ZonePresentation), which no digest
//! reads, so giving a zone surfaces moves no replay. A zone with none cooks `None`.

use std::collections::BTreeSet;

use bevy_reflect::Reflect;
use sapphire_core::Name;
use serde::{Deserialize, Serialize};

use crate::cooked::ArchivedZonePresentation;
use crate::document::{MAX_ENTRIES, ZoneError, check_name};
use crate::props::ArchivedCookedPropLook;
use crate::terrain::MAX_LAYERS;

/// The most kinds of ground a zone may name: a cooked row's kind is a byte.
pub const MAX_SURFACE_KINDS: usize = 32;
/// How many stamp shapes a print may choose among: V7's atlas of eight generated shapes.
pub const PRINT_SHAPES: u8 = 8;
/// The longest a print may last, in seconds: past ten minutes a print is a decal, not a step.
pub const MAX_PRINT_LIFETIME: f32 = 600.0;

/// A zone's ground (see the [module docs](self)), as its document writes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneSurfaces {
    /// Its kinds of ground, each named once: what a footstep's cue switches on.
    pub kinds: Vec<SurfaceKind>,
    /// Which kind each collider is, by its name in the zone's set, each collider once. A collider no row names
    /// plays the step cue's default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colliders: Vec<ColliderSurface>,
    /// The kind of all of its terrain, if it has terrain: of each layer [`Self::layers`] doesn't name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<String>,
    /// The kind of a layer of its terrain (M6 W13b), by the layer's name in the terrain's layer table, each layer
    /// once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<LayerSurface>,
}

/// A terrain layer's kind of ground (M6 W13b).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct LayerSurface {
    /// The layer's name in the terrain's layer table.
    pub layer: String,
    /// One of the table's kinds.
    pub surface: String,
}

/// A kind of ground.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct SurfaceKind {
    /// What a footstep's cue hears as its `surface`: a case of the `step` cue's switch, or its default.
    pub name: String,
    /// How a foot marks it: none leaves no print.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print: Option<Print>,
}

/// A collider's kind of ground.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ColliderSurface {
    /// The collider's name in the zone's set.
    pub collider: String,
    /// One of the table's kinds.
    pub surface: String,
}

/// How a foot marks a kind of ground (the `print` column V7's footprints read): the same plain value in the document
/// and in the cooked zone. A print stands where the foot planted, turned by the foot's yaw and laid on the ground's
/// normal there, which the footstep carries.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
#[rkyv(derive(Debug))]
pub struct Print {
    /// Which of the stamp shapes, 0 to [`PRINT_SHAPES`] − 1.
    pub shape: u8,
    /// What the print multiplies the ground under it by, linear RGB, each 0 to 1: 1 leaves it as it is.
    pub shade: [f32; 3],
    /// Seconds from a step until its print has faded, above 0 and at most [`MAX_PRINT_LIFETIME`].
    pub lifetime: f32,
    /// What fills it back in sooner.
    #[serde(default, skip_serializing_if = "Refill::is_lifetime")]
    pub refill: Refill,
}

/// What fills a print back in before its lifetime ends: one of the weather's accumulated shares, as it rises.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[rkyv(derive(Debug))]
pub enum Refill {
    /// Nothing: it fades over its lifetime alone.
    #[default]
    Lifetime,
    /// Falling snow.
    Snow,
    /// Blown sand.
    Sand,
    /// Rain, as the ground's wetness rises.
    Wetness,
}

impl Refill {
    #[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
    fn is_lifetime(&self) -> bool {
        *self == Self::Lifetime
    }
}

impl Print {
    /// Whether it's a print V7 can stamp, or the name of the field that isn't and what's wrong with it.
    pub fn check(&self) -> Result<(), (&'static str, String)> {
        if self.shape >= PRINT_SHAPES {
            return Err(("shape", format!("{} isn't one of the {PRINT_SHAPES} shapes, 0 to 7", self.shape)));
        }
        if !self.shade.iter().all(|channel| channel.is_finite() && (0.0..=1.0).contains(channel)) {
            return Err(("shade", format!("{:?} isn't three shares from 0 to 1", self.shade)));
        }
        if !(self.lifetime.is_finite() && self.lifetime > 0.0 && self.lifetime <= MAX_PRINT_LIFETIME) {
            let problem = format!("{} s isn't above 0 and at most {MAX_PRINT_LIFETIME} s", self.lifetime);
            return Err(("lifetime", problem));
        }
        Ok(())
    }
}

/// A zone's ground, cooked: see [`ZoneSurfaces`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedSurfaces {
    /// In the document's order, at most [`MAX_SURFACE_KINDS`].
    pub kinds: Vec<CookedSurfaceKind>,
    /// By ascending collider name, as a collider set is, each a kind's place in [`Self::kinds`].
    pub colliders: Vec<CookedColliderSurface>,
    /// The terrain's kind, by its place in [`Self::kinds`].
    pub terrain: Option<u8>,
    /// Each terrain layer's kind the document names (M6 W13b), by ascending layer index in the terrain's layer
    /// table, each layer once.
    pub layers: Vec<CookedLayerSurface>,
}

/// A terrain layer's kind, cooked (M6 W13b).
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedLayerSurface {
    /// The layer's index in the terrain's layer table, below [`MAX_LAYERS`].
    pub layer: u8,
    /// A kind's place in [`CookedSurfaces::kinds`].
    pub surface: u8,
}

/// A kind of ground, cooked.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedSurfaceKind {
    pub name: String,
    pub print: Option<Print>,
}

/// A collider's kind, cooked.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedColliderSurface {
    pub collider: String,
    pub surface: u8,
}

fn check_collider_count(count: usize) -> Result<(), ZoneError> {
    if count > MAX_ENTRIES {
        return Err(ZoneError::invalid(
            "surfaces.colliders",
            format!("{count} is more than the {MAX_ENTRIES} it may hold"),
        ));
    }
    Ok(())
}

/// Whether a document's surfaces are some a cook can take, given whether the zone names colliders and has terrain,
/// naming the field of what isn't.
pub(crate) fn check(surfaces: &ZoneSurfaces, colliders: bool, terrain: bool) -> Result<(), ZoneError> {
    let invalid = |field: String| move |problem: String| ZoneError::invalid(field, problem);
    if surfaces.kinds.len() > MAX_SURFACE_KINDS {
        let problem =
            format!("{} kinds is more than the {MAX_SURFACE_KINDS} a zone may name", surfaces.kinds.len());
        return Err(ZoneError::invalid("surfaces.kinds", problem));
    }
    let mut names = BTreeSet::new();
    for (index, kind) in surfaces.kinds.iter().enumerate() {
        let field = |name: &str| format!("surfaces.kinds[{index}].{name}");
        check_name(&kind.name).map_err(invalid(field("name")))?;
        if !names.insert(Name::new(&kind.name).as_u64()) {
            let problem = format!("`{}` is a kind named before, or one hashing to its name", kind.name);
            return Err(ZoneError::invalid(field("name"), problem));
        }
        if let Some(print) = &kind.print {
            print
                .check()
                .map_err(|(name, problem)| ZoneError::invalid(field(&format!("print.{name}")), problem))?;
        }
    }
    let defined = |name: &str| surfaces.kinds.iter().any(|kind| kind.name == name);
    let undefined = |name: &str| format!("`{name}` isn't one of `surfaces.kinds`");
    check_collider_count(surfaces.colliders.len())?;
    if !surfaces.colliders.is_empty() && !colliders {
        return Err(ZoneError::invalid(
            "surfaces.colliders",
            "it names colliders, and the zone names no `colliders`",
        ));
    }
    let mut seen = BTreeSet::new();
    for (index, row) in surfaces.colliders.iter().enumerate() {
        let field = |name: &str| format!("surfaces.colliders[{index}].{name}");
        check_name(&row.collider).map_err(invalid(field("collider")))?;
        if !seen.insert(row.collider.as_str()) {
            return Err(ZoneError::invalid(field("collider"), format!("`{}` is named twice", row.collider)));
        }
        if !defined(&row.surface) {
            return Err(ZoneError::invalid(field("surface"), undefined(&row.surface)));
        }
    }
    if let Some(kind) = &surfaces.terrain {
        if !terrain {
            return Err(ZoneError::invalid("surfaces.terrain", "the zone has no `terrain` for it to name"));
        }
        if !defined(kind) {
            return Err(ZoneError::invalid("surfaces.terrain", undefined(kind)));
        }
    }
    if surfaces.layers.len() > MAX_LAYERS {
        let problem =
            format!("{} rows is more than a layer table's {MAX_LAYERS} layers", surfaces.layers.len());
        return Err(ZoneError::invalid("surfaces.layers", problem));
    }
    if !surfaces.layers.is_empty() && !terrain {
        return Err(ZoneError::invalid(
            "surfaces.layers",
            "the zone has no `terrain` for its layers to be of",
        ));
    }
    let mut layers = BTreeSet::new();
    for (index, row) in surfaces.layers.iter().enumerate() {
        let field = |name: &str| format!("surfaces.layers[{index}].{name}");
        check_name(&row.layer).map_err(invalid(field("layer")))?;
        if !layers.insert(row.layer.as_str()) {
            return Err(ZoneError::invalid(field("layer"), format!("`{}` is named twice", row.layer)));
        }
        if !defined(&row.surface) {
            return Err(ZoneError::invalid(field("surface"), undefined(&row.surface)));
        }
    }
    Ok(())
}

/// A checked document's surfaces, cooked: rows by ascending collider name, kinds by their place, and layers' rows
/// by their index among `layers`, the names of its terrain's layer table in order (M6 W13b), refusing a row that
/// names a layer the table lacks.
pub(crate) fn cook(
    surfaces: &ZoneSurfaces,
    colliders: bool,
    terrain: bool,
    layers: &[String],
) -> Result<CookedSurfaces, ZoneError> {
    check(surfaces, colliders, terrain)?;
    let place =
        |name: &str| surfaces.kinds.iter().position(|kind| kind.name == name).map(|place| place as u8);
    let mut rows: Vec<CookedColliderSurface> = surfaces
        .colliders
        .iter()
        .filter_map(|row| {
            Some(CookedColliderSurface { collider: row.collider.clone(), surface: place(&row.surface)? })
        })
        .collect();
    rows.sort_unstable_by(|first, second| first.collider.cmp(&second.collider));
    let mut layer_rows = Vec::with_capacity(surfaces.layers.len());
    for (index, row) in surfaces.layers.iter().enumerate() {
        let layer = layers.iter().position(|name| *name == row.layer).filter(|&layer| layer < MAX_LAYERS);
        let Some(layer) = layer else {
            let problem = format!("`{}` isn't one of the terrain's layers", row.layer);
            return Err(ZoneError::invalid(format!("surfaces.layers[{index}].layer"), problem));
        };
        let surface = place(&row.surface).expect("a checked row names a kind");
        layer_rows.push(CookedLayerSurface { layer: layer as u8, surface });
    }
    layer_rows.sort_unstable_by_key(|row| row.layer);
    Ok(CookedSurfaces {
        kinds: surfaces
            .kinds
            .iter()
            .map(|kind| CookedSurfaceKind { name: kind.name.clone(), print: kind.print })
            .collect(),
        colliders: rows,
        terrain: surfaces.terrain.as_deref().and_then(place),
        layers: layer_rows,
    })
}

/// Whether a cooked zone's surfaces are ones a cook would write, whatever wrote them: at most
/// [`MAX_SURFACE_KINDS`] kinds, each named once and its print good, rows by ascending collider name each naming a
/// kind, the terrain's kind one of them, and its layers' rows by ascending layer below [`MAX_LAYERS`], each naming
/// a kind.
pub(crate) fn validate(presentation: &ArchivedZonePresentation) -> Result<(), ZoneError> {
    let Some(surfaces) = presentation.surfaces.as_ref() else { return Ok(()) };
    let invalid =
        |what: String| move |problem: String| ZoneError::invalid(format!("surfaces' {what}"), problem);
    if surfaces.kinds.len() > MAX_SURFACE_KINDS {
        return Err(invalid("kinds".to_owned())(format!(
            "more than the {MAX_SURFACE_KINDS} a zone may name"
        )));
    }
    let mut names = BTreeSet::new();
    for kind in surfaces.kinds.iter() {
        let what = format!("kind `{}`", kind.name.as_str());
        check_name(kind.name.as_str()).map_err(invalid(what.clone()))?;
        if !names.insert(Name::new(kind.name.as_str()).as_u64()) {
            return Err(invalid(what)("is named twice".to_owned()));
        }
        if let Some(print) = kind.print.as_ref() {
            let print = print_of(print);
            print.check().map_err(|(field, problem)| {
                invalid(what.clone())(format!("its print's `{field}`: {problem}"))
            })?;
        }
    }
    check_collider_count(surfaces.colliders.len())?;
    let kinds = surfaces.kinds.len();
    let mut previous: Option<&str> = None;
    for row in surfaces.colliders.iter() {
        let what = format!("collider `{}`", row.collider.as_str());
        check_name(row.collider.as_str()).map_err(invalid(what.clone()))?;
        if previous.is_some_and(|previous| previous >= row.collider.as_str()) {
            return Err(invalid(what)("is out of order".to_owned()));
        }
        previous = Some(row.collider.as_str());
        if usize::from(row.surface) >= kinds {
            return Err(invalid(what)(format!("names kind {}, past the {kinds} there are", row.surface)));
        }
    }
    if let Some(terrain) = surfaces.terrain.as_ref()
        && usize::from(*terrain) >= kinds
    {
        return Err(invalid("terrain".to_owned())(format!(
            "names kind {terrain}, past the {kinds} there are"
        )));
    }
    let mut previous: Option<u8> = None;
    for row in surfaces.layers.iter() {
        let what = format!("layer {}", row.layer);
        if usize::from(row.layer) >= MAX_LAYERS || previous.is_some_and(|previous| previous >= row.layer) {
            return Err(invalid(what)("is out of order or past a table's layers".to_owned()));
        }
        previous = Some(row.layer);
        if usize::from(row.surface) >= kinds {
            return Err(invalid(what)(format!("names kind {}, past the {kinds} there are", row.surface)));
        }
    }
    Ok(())
}

fn print_of(print: &ArchivedPrint) -> Print {
    Print {
        shape: print.shape,
        shade: print.shade.each_ref().map(|channel| channel.to_native()),
        lifetime: print.lifetime.to_native(),
        refill: match print.refill {
            ArchivedRefill::Lifetime => Refill::Lifetime,
            ArchivedRefill::Snow => Refill::Snow,
            ArchivedRefill::Sand => Refill::Sand,
            ArchivedRefill::Wetness => Refill::Wetness,
        },
    }
}

/// A kind of ground as a footstep reads it: its name, what the step cue's `surface` is, and its print.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundKind {
    /// Whether the contact is on terrain, which feathers snow more broadly than mesh ground.
    pub terrain: bool,
    pub name: Name,
    pub print: Option<Print>,
}

/// A zone's surfaces resolved against the colliders its physics world stands on, once, at load: a collider's ID (its
/// place in the set the world was built from) to its kind, and every ID past the set to the terrain's, or to the
/// kind of the terrain layer under the foot where the zone names one (M6 W13b); past the terrain's cells, where
/// [`Self::with_terrain_cells`] says where they end, a frozen body's ice (M6 V6b), which reads no kind. What a
/// footstep looks the ground under a foot up in, allocating nothing. It knows what the zone's props are made of as well
/// ([`Self::prop`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceMap {
    kinds: Vec<GroundKind>,
    /// A kind's place in `kinds`, by collider ID.
    by_collider: Vec<Option<u8>>,
    terrain: Option<u8>,
    /// A kind's place in `kinds`, by terrain layer: `terrain`'s for a layer no row names.
    layers: [Option<u8>; MAX_LAYERS],
    /// Whether any row names a layer's kind, so a footstep on terrain asks which layer it's on.
    names_layers: bool,
    /// What each prop is made of, by the ID its zone's document gives it, in the order of those.
    props: Vec<(u64, Name)>,
    /// The first ID past the terrain's cells, if [`Self::with_terrain_cells`] said: the zone's ice from there.
    past_terrain: Option<usize>,
}

impl SurfaceMap {
    /// `surfaces`, for a world built from colliders named `colliders`, in ID order: a row naming a collider the set
    /// doesn't have (which the cook refuses) names nothing.
    #[must_use]
    pub fn new<'a>(surfaces: &ArchivedCookedSurfaces, colliders: impl IntoIterator<Item = &'a str>) -> Self {
        let kinds = surfaces
            .kinds
            .iter()
            .map(|kind| GroundKind {
                terrain: false,
                name: Name::intern(kind.name.as_str()),
                print: kind.print.as_ref().map(print_of),
            })
            .collect();
        let rows = &surfaces.colliders;
        let by_collider = colliders
            .into_iter()
            .map(|name| {
                let found = rows.binary_search_by(|row| row.collider.as_str().cmp(name)).ok()?;
                Some(rows[found].surface)
            })
            .collect();
        let terrain = surfaces.terrain.as_ref().copied();
        let mut layers = [terrain; MAX_LAYERS];
        for row in surfaces.layers.iter() {
            if let Some(layer) = layers.get_mut(usize::from(row.layer)) {
                *layer = Some(row.surface);
            }
        }
        Self {
            kinds,
            by_collider,
            terrain,
            layers,
            names_layers: !surfaces.layers.is_empty(),
            props: Vec::new(),
            past_terrain: None,
        }
    }

    /// As it is, with what a zone's `props` are made of (M7 D3b): one that doesn't say has no kind, as ground no row names.
    #[must_use]
    pub fn with_props(mut self, props: &[ArchivedCookedPropLook]) -> Self {
        let surface = |look: &ArchivedCookedPropLook| {
            Some((look.id.to_native(), Name::intern(look.surface.as_deref()?)))
        };
        self.props = props.iter().filter_map(surface).collect();
        self.props.sort_unstable_by_key(|&(id, _)| id);
        self
    }

    /// What the prop with this ID ([`CookedPropLook::id`](crate::CookedPropLook::id)) is made of, if its zone says.
    #[must_use]
    pub fn prop(&self, id: u64) -> Option<Name> {
        let at = self.props.binary_search_by_key(&id, |&(id, _)| id).ok()?;
        Some(self.props[at].1)
    }

    /// As it is, for a world whose statics past the set are the terrain's `cells` and then the zone's ice (M6 V6b,
    /// `sapphire_gameplay::zone::zone_statics`): an ID past those cells reads no kind, so a step on the ice plays
    /// the step cue's default and lays no print, rather than the kind of the bed's layer under it. Ice with a kind of
    /// its own is owed: a row in the surfaces naming it.
    #[must_use]
    pub fn with_terrain_cells(self, cells: usize) -> Self {
        Self { past_terrain: Some(self.by_collider.len() + cells), ..self }
    }

    /// The kind of ground collider `id` is: a collider of the set by its row, an ID past the set the terrain's.
    /// `None` for ground no row names, which plays the step cue's default.
    #[must_use]
    pub fn ground(&self, id: u32) -> Option<GroundKind> {
        self.ground_on(id, || None)
    }

    /// As [`Self::ground`], where an ID past the set (the terrain) takes the kind of the layer `layer` says is
    /// under the foot (M6 W13b), if the zone names any layer's kind, and `layer` is asked only then. A layer no
    /// row names, or none (`None`: off the tiles, or no tiles read), takes the terrain's kind.
    #[must_use]
    pub fn ground_on(&self, id: u32, layer: impl FnOnce() -> Option<u8>) -> Option<GroundKind> {
        if self.past_terrain.is_some_and(|past| id as usize >= past) {
            return None;
        }
        let place = match self.by_collider.get(id as usize) {
            Some(place) => *place,
            None if self.names_layers => {
                layer().and_then(|layer| self.layers.get(usize::from(layer)).copied()).unwrap_or(self.terrain)
            }
            None => self.terrain,
        }?;
        let kind = *self.kinds.get(usize::from(place))?;
        Some(GroundKind { terrain: id as usize >= self.by_collider.len(), ..kind })
    }

    /// Whether it names a kind for any terrain layer (M6 W13b): only then does a footstep read the layers.
    #[must_use]
    pub fn names_layers(&self) -> bool {
        self.names_layers
    }

    /// Whether it names no ground at all: a zone with no surfaces.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ZoneDocument;

    #[test]
    fn collider_count_is_bounded_without_walking_the_rows() {
        check_collider_count(MAX_ENTRIES).unwrap();
        assert!(
            check_collider_count(MAX_ENTRIES + 1).unwrap_err().to_string().contains("surfaces.colliders")
        );
    }

    fn document(surfaces: &str, more: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0){more}, surfaces: Some(({surfaces}))))"#
        ))
    }

    const COLLIDERS: &str = r#", colliders: Some("0aec06e8-ef8a-4f60-8dce-1e159cc277fa")"#;
    const TERRAIN: &str = r#", terrain: Some("7c1f3c52-9a0e-4d1c-8f43-5b2e6a1d9c70")"#;
    const KINDS: &str = r#"kinds: [(name: "stone"), (name: "grass", print: Some((shape: 1, shade: (0.85, 0.9, 0.8), lifetime: 20.0)))]"#;

    fn field_of(result: Result<ZoneDocument, ZoneError>) -> String {
        match result {
            Err(ZoneError::Invalid { field, .. }) => field,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_table_reads_writes_back_and_cooks_its_rows_by_collider_name() {
        let text = format!(
            r#"{KINDS}, colliders: [(collider: "square", surface: "stone"), (collider: "lawn", surface: "grass")]"#
        );
        let read = document(&text, COLLIDERS).expect("a good table");
        let surfaces = read.surfaces.as_ref().expect("there");
        assert_eq!(surfaces.kinds[1].print.expect("a print").refill, Refill::Lifetime);
        let written = sapphire_serialize::to_ron(&read).expect("writes");
        assert!(!written.contains("refill") && !written.contains("terrain"), "{written}");
        assert_eq!(ZoneDocument::from_ron(&written).expect("reads back"), read);
        let cooked = cook(surfaces, true, false, &[]).expect("cooks");
        let rows: Vec<(&str, u8)> =
            cooked.colliders.iter().map(|row| (row.collider.as_str(), row.surface)).collect();
        assert_eq!(rows, [("lawn", 1), ("square", 0)]);
    }

    /// Every mistake is refused by the field that makes it.
    #[test]
    fn a_table_is_checked_by_field() {
        let row =
            |collider: &str, surface: &str| format!(r#"(collider: "{collider}", surface: "{surface}")"#);
        let rows = |rows: &[String]| format!("{KINDS}, colliders: [{}]", rows.join(", "));
        let layer = |layer: &str, surface: &str| format!(r#"(layer: "{layer}", surface: "{surface}")"#);
        let layers = |rows: &[String]| format!("{KINDS}, layers: [{}]", rows.join(", "));
        let cases = [
            (rows(&[row("lawn", "sand")]), COLLIDERS, "surfaces.colliders[0].surface"),
            (
                rows(&[row("lawn", "grass"), row("lawn", "stone")]),
                COLLIDERS,
                "surfaces.colliders[1].collider",
            ),
            (rows(&[row("", "grass")]), COLLIDERS, "surfaces.colliders[0].collider"),
            (rows(&[row("lawn", "grass")]), "", "surfaces.colliders"),
            (r#"kinds: [(name: "stone"), (name: "stone")]"#.to_owned(), "", "surfaces.kinds[1].name"),
            (r#"kinds: [(name: "")]"#.to_owned(), "", "surfaces.kinds[0].name"),
            (format!(r#"{KINDS}, terrain: Some("grass")"#), "", "surfaces.terrain"),
            (layers(&[layer("rock", "stone")]), "", "surfaces.layers"),
            (layers(&[layer("rock", "stone"), layer("rock", "grass")]), TERRAIN, "surfaces.layers[1].layer"),
            (layers(&[layer("rock", "sand")]), TERRAIN, "surfaces.layers[0].surface"),
            (layers(&[layer("", "stone")]), TERRAIN, "surfaces.layers[0].layer"),
            (
                r#"kinds: [(name: "mud", print: Some((shape: 8, shade: (1.0, 1.0, 1.0), lifetime: 1.0)))]"#
                    .to_owned(),
                "",
                "surfaces.kinds[0].print.shape",
            ),
            (
                r#"kinds: [(name: "mud", print: Some((shape: 0, shade: (1.2, 1.0, 1.0), lifetime: 1.0)))]"#
                    .to_owned(),
                "",
                "surfaces.kinds[0].print.shade",
            ),
            (
                r#"kinds: [(name: "mud", print: Some((shape: 0, shade: (1.0, 1.0, 1.0), lifetime: 0.0)))]"#
                    .to_owned(),
                "",
                "surfaces.kinds[0].print.lifetime",
            ),
        ];
        for (text, more, field) in cases {
            assert_eq!(field_of(document(&text, more)), field, "{text}");
        }
        let many =
            (0..=MAX_SURFACE_KINDS).map(|index| format!(r#"(name: "kind_{index}")"#)).collect::<Vec<_>>();
        assert_eq!(field_of(document(&format!("kinds: [{}]", many.join(", ")), "")), "surfaces.kinds");
    }

    /// A map takes a collider's row by its ID in the world's set, the terrain's past the set, and nothing for what
    /// no row names.
    #[test]
    fn a_map_finds_a_colliders_kind_by_its_id_and_the_terrains_past_the_set() {
        let surfaces = ZoneSurfaces {
            kinds: vec![
                SurfaceKind { name: "stone".to_owned(), print: None },
                SurfaceKind { name: "grass".to_owned(), print: None },
            ],
            colliders: vec![
                ColliderSurface { collider: "square".to_owned(), surface: "stone".to_owned() },
                ColliderSurface { collider: "lawn".to_owned(), surface: "grass".to_owned() },
            ],
            terrain: Some("grass".to_owned()),
            layers: Vec::new(),
        };
        let cooked = cook(&surfaces, true, true, &[]).expect("cooks");
        let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&cooked).expect("archives");
        let archived = rkyv::access::<ArchivedCookedSurfaces, rkyv::rancor::Error>(&bytes).expect("reads");
        // The world's set, sorted by name as a cooked set is: `crate`, `lawn`, `square`, then the terrain's cells.
        let map = SurfaceMap::new(archived, ["crate", "lawn", "square"]);
        let name = |id| map.ground(id).map(|ground| ground.name);
        assert_eq!(name(0), None, "no row names the crate");
        assert_eq!(name(1), Some(Name::new("grass")));
        assert_eq!(name(2), Some(Name::new("stone")));
        assert_eq!(name(3), Some(Name::new("grass")), "the terrain's first cell");
        assert_eq!(name(40), Some(Name::new("grass")));
        let flat = cook(&ZoneSurfaces { terrain: None, ..surfaces }, true, false, &[]).expect("cooks");
        let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&flat).expect("archives");
        let archived = rkyv::access::<ArchivedCookedSurfaces, rkyv::rancor::Error>(&bytes).expect("reads");
        let flat = SurfaceMap::new(archived, ["lawn"]);
        assert_eq!(flat.ground(0).map(|ground| ground.name), Some(Name::new("grass")));
        assert_eq!(flat.ground(1), None, "with no terrain kind, past the set is nothing");
    }

    /// A layer's row (M6 W13b) cooks to the layer's index in the table and names the terrain's kind where that
    /// layer is under the foot; a layer no row names, and ground off the tiles, keep the terrain's kind; a row
    /// naming a layer the table lacks is refused by its field. Colliders never ask for a layer.
    #[test]
    fn a_layers_row_names_the_terrain_under_a_foot_on_that_layer() {
        let surfaces = ZoneSurfaces {
            kinds: vec![
                SurfaceKind { name: "stone".to_owned(), print: None },
                SurfaceKind { name: "grass".to_owned(), print: None },
                SurfaceKind { name: "dirt".to_owned(), print: None },
            ],
            colliders: vec![ColliderSurface { collider: "square".to_owned(), surface: "stone".to_owned() }],
            terrain: Some("grass".to_owned()),
            layers: vec![
                LayerSurface { layer: "rock".to_owned(), surface: "stone".to_owned() },
                LayerSurface { layer: "path".to_owned(), surface: "dirt".to_owned() },
            ],
        };
        let table = ["meadow", "path", "rock"].map(str::to_owned);
        let cooked = cook(&surfaces, true, true, &table).expect("cooks");
        let rows: Vec<(u8, u8)> = cooked.layers.iter().map(|row| (row.layer, row.surface)).collect();
        assert_eq!(rows, [(1, 2), (2, 0)], "by ascending layer");
        let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&cooked).expect("archives");
        let archived = rkyv::access::<ArchivedCookedSurfaces, rkyv::rancor::Error>(&bytes).expect("reads");
        let map = SurfaceMap::new(archived, ["square"]);
        assert!(map.names_layers());
        let on = |id, layer: Option<u8>| map.ground_on(id, || layer).map(|ground| ground.name);
        assert_eq!(on(1, Some(2)), Some(Name::new("stone")), "rock");
        assert!(map.ground_on(1, || Some(2)).unwrap().terrain);
        assert!(!map.ground(0).unwrap().terrain, "same kind on a mesh");
        assert_eq!(on(1, Some(1)), Some(Name::new("dirt")), "the path");
        assert_eq!(on(1, Some(0)), Some(Name::new("grass")), "the meadow, no row's: the terrain's");
        assert_eq!(on(1, None), Some(Name::new("grass")), "off the tiles: the terrain's");
        assert_eq!(on(0, Some(2)), Some(Name::new("stone")), "a collider's own row");
        // Past the terrain's cells, the zone's ice (M6 V6b) reads no kind, whatever layer lies under it.
        let iced = map.clone().with_terrain_cells(4);
        let on = |id, layer: Option<u8>| iced.ground_on(id, || layer).map(|ground| ground.name);
        assert_eq!(
            (on(0, None), on(4, Some(2))),
            (Some(Name::new("stone")), Some(Name::new("stone"))),
            "set, cell"
        );
        assert_eq!((on(5, Some(2)), on(5, None), iced.ground(9)), (None, None, None), "the ice");
        let plain = map.ground(1).map(|ground| ground.name);
        assert_eq!(plain, Some(Name::new("grass")), "no layer read: the terrain's");
        let short = ["meadow", "path"].map(str::to_owned);
        match cook(&surfaces, true, true, &short) {
            Err(ZoneError::Invalid { field, .. }) => assert_eq!(field, "surfaces.layers[0].layer"),
            other => panic!("{other:?}"),
        }
    }
}
