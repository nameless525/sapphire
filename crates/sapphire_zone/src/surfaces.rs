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
//! )),
//! ```
//!
//! **Terrain is one kind, a field of its own.** A zone's terrain stands in the physics world past its collider set's
//! IDs, a cell a collider, and has no name in the set, so `terrain` names the kind of all of it. A kind per terrain
//! layer would need the layer weights under the foot, which live in the drawn tiles' splat textures, not in what
//! the physics world holds: a reading of its own, not a row here. A field rather than a row named `terrain`, so a
//! collider called that can't be mistaken for it.
//!
//! **Checked by field.** The document's check refuses a kind named twice, a row naming no kind the table defines, a
//! collider named twice, rows on a zone that names no `colliders`, `terrain` on one with no terrain and a print
//! out of range; the cook refuses a row naming a collider the zone's set doesn't have (`sapphire_pipeline`'s zone
//! cook, which holds the set). The cooked table is read back by the same rules (`Zone::read`).
//!
//! **Presentation only:** it cooks into [`ZonePresentation::surfaces`](crate::ZonePresentation), which no digest
//! reads, so giving a zone surfaces moves no replay. A zone with none cooks `None`.

use std::collections::BTreeSet;

use bevy_reflect::Reflect;
use sapphire_core::Name;
use serde::{Deserialize, Serialize};

use crate::cooked::ArchivedZonePresentation;
use crate::document::{MAX_ENTRIES, ZoneError, check_name};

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
    /// The kind of all of its terrain, if it has terrain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<String>,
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
    if surfaces.colliders.len() > MAX_ENTRIES {
        let problem = format!("{} is more than the {MAX_ENTRIES} it may hold", surfaces.colliders.len());
        return Err(ZoneError::invalid("surfaces.colliders", problem));
    }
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
    Ok(())
}

/// A checked document's surfaces, cooked: rows by ascending collider name, kinds by their place.
pub(crate) fn cook(
    surfaces: &ZoneSurfaces,
    colliders: bool,
    terrain: bool,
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
    Ok(CookedSurfaces {
        kinds: surfaces
            .kinds
            .iter()
            .map(|kind| CookedSurfaceKind { name: kind.name.clone(), print: kind.print })
            .collect(),
        colliders: rows,
        terrain: surfaces.terrain.as_deref().and_then(place),
    })
}

/// Whether a cooked zone's surfaces are ones a cook would write, whatever wrote them: at most
/// [`MAX_SURFACE_KINDS`] kinds, each named once and its print good, rows by ascending collider name each naming a
/// kind, and the terrain's kind one of them.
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
pub struct Ground {
    pub name: Name,
    pub print: Option<Print>,
}

/// A zone's surfaces resolved against the colliders its physics world stands on, once, at load: a collider's ID (its
/// place in the set the world was built from) to its kind, and every ID past the set to the terrain's. What a
/// footstep looks the ground under a foot up in, allocating nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceMap {
    kinds: Vec<Ground>,
    /// A kind's place in `kinds`, by collider ID.
    by_collider: Vec<Option<u8>>,
    terrain: Option<u8>,
}

impl SurfaceMap {
    /// `surfaces`, for a world built from colliders named `colliders`, in ID order: a row naming a collider the set
    /// doesn't have (which the cook refuses) names nothing.
    #[must_use]
    pub fn new<'a>(surfaces: &ArchivedCookedSurfaces, colliders: impl IntoIterator<Item = &'a str>) -> Self {
        let kinds = surfaces
            .kinds
            .iter()
            .map(|kind| Ground {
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
        Self { kinds, by_collider, terrain: surfaces.terrain.as_ref().copied() }
    }

    /// The kind of ground collider `id` is: a collider of the set by its row, an ID past the set the terrain's.
    /// `None` for ground no row names, which plays the step cue's default.
    #[must_use]
    pub fn ground(&self, id: u32) -> Option<Ground> {
        let place = match self.by_collider.get(id as usize) {
            Some(place) => *place,
            None => self.terrain,
        }?;
        self.kinds.get(usize::from(place)).copied()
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

    fn document(surfaces: &str, more: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0){more}, surfaces: Some(({surfaces}))))"#
        ))
    }

    const COLLIDERS: &str = r#", colliders: Some("0aec06e8-ef8a-4f60-8dce-1e159cc277fa")"#;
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
        let cooked = cook(surfaces, true, false).expect("cooks");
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
        };
        let cooked = cook(&surfaces, true, true).expect("cooks");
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
        let flat = cook(&ZoneSurfaces { terrain: None, ..surfaces }, true, false).expect("cooks");
        let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&flat).expect("archives");
        let archived = rkyv::access::<ArchivedCookedSurfaces, rkyv::rancor::Error>(&bytes).expect("reads");
        let flat = SurfaceMap::new(archived, ["lawn"]);
        assert_eq!(flat.ground(0).map(|ground| ground.name), Some(Name::new("grass")));
        assert_eq!(flat.ground(1), None, "with no terrain kind, past the set is nothing");
    }
}
