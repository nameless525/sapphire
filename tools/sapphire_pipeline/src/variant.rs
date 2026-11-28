//! Costume and skin variants (M6 C9): `.variant.ron` cooked to `.svariant`, a character's other look over its
//! base mesh, which a playable kind's `looks` name.
//!
//! The document, its own checks and the cooked format are `sapphire_assets::variant`'s. This module places
//! them in the cook: a source with a sidecar like any asset (`importer: Variant(())`) that reads its base as
//! this cook made it, and so cooks after the materials (`cook.rs`, beside the move sets). Each name becomes an
//! index on the cook that writes it:
//!
//! - a slot in `materials` or `hidden` is one of the base mesh's after its merges, by the name its sidecar binds
//!   or, for a merge group (M5 L15), the group's name. A group's slot takes no material, since its vertices' UVs
//!   address the merge's atlas, and its members aren't slots of their own; a group that merges on one cook only
//!   makes its name and its members slots on one cook only, which no variant names ([`slots`]);
//! - a material is a material asset of the tree that the slot can take: the slot's own family, and for an anime
//!   character material its surface (body, face, hair or eye), since a face's material shades by its SDF map and
//!   an eye's draws through the hair;
//! - a joint is one of the base's skeleton on that cook, so one the mobile skeleton cut (M6 C8) drops is refused
//!   on mobile alone, as a held weapon's is;
//! - an attachment is a static mesh: a skinned one is drawn with a palette, and sharing the base's is W19's.
//!
//! Each refusal names its field and what it named (`` `materials[1].slot`: the base `test_character.glb` has no
//! slot `cape` ``). The base's mesh, its skeleton, each slot's material and each attachment's mesh are the cook's
//! inputs by their keys, so a change to any of them cooks the variant again and checks it again.
//!
//! `check` judges the worn result against the base's role ([`crate::check`]): the base without its hidden slots,
//! with its attachments.

use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_assets::material::{MaterialFamily, MaterialFlags};
use sapphire_assets::variant::{CharacterVariant, Variant, VariantError, VariantMaterial, VariantPart};
use serde::{Deserialize, Serialize};

use crate::cache::Stage;
use crate::cook::Cook;
use crate::merge::{Cooks, MergeGroup};

/// Reads and checks the document. Bump the version whenever that changes output for the same document.
pub const IMPORTER: Stage = Stage { name: "variant document", version: 1 };

/// The `.svariant` writer. Bump the version whenever it changes output for the same document and base.
pub const COOKER: Stage = Stage { name: "svariant", version: 1 };

/// What a variant's source's file name ends with.
pub const SOURCE_SUFFIX: &str = ".variant.ron";

/// Import settings for variants: none yet. A struct, so settings can join without changing existing sidecars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VariantSettings {}

/// A variant that can't cook.
#[derive(Debug, thiserror::Error)]
pub enum VariantCookError {
    #[error("the document isn't UTF-8")]
    Encoding(#[from] std::str::Utf8Error),
    #[error(transparent)]
    Variant(#[from] VariantError),
    /// What's wrong against its base, and where in the document.
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
    /// A cooked input this cook wrote that doesn't read back: the base's mesh, its skeleton or a material.
    #[error("the cooked {what} {} doesn't read: {why}", path.display())]
    Input { what: &'static str, path: PathBuf, why: String },
}

/// A refusal of `field`, saying why.
pub fn invalid(field: impl Into<String>, problem: impl Into<String>) -> VariantCookError {
    VariantCookError::Invalid { field: field.into(), problem: problem.into() }
}

/// Whether `path` names a variant's source.
pub fn is_source(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(SOURCE_SUFFIX))
}

/// The cooked file a source at `relative` writes: `summer.variant.ron` → `summer.svariant`.
pub fn output_path(relative: &Path, extension: &str) -> PathBuf {
    let name = relative.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let stem = &name[..name.len().saturating_sub(SOURCE_SUFFIX.len())];
    relative.with_file_name(format!("{stem}.{extension}"))
}

/// Reads and checks a document's bytes: what it says by itself.
pub fn read(bytes: &[u8]) -> Result<CharacterVariant, VariantCookError> {
    Ok(CharacterVariant::parse(std::str::from_utf8(bytes)?)?)
}

/// What a slot draws with, which a material given to it must match: its family, and an anime character's
/// surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Takes {
    pub family: MaterialFamily,
    /// `None` but for the anime character family.
    pub surface: Option<Surface>,
}

/// What part of a character an anime character material shades, by its permutation's flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Body,
    Face,
    Hair,
    Eye,
}

impl Surface {
    fn name(self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::Face => "face",
            Self::Hair => "hair",
            Self::Eye => "eye",
        }
    }
}

impl Takes {
    /// What a cooked material of `family` with flags `flags` draws as.
    pub fn of(family: MaterialFamily, flags: u32) -> Self {
        let has = |flag: MaterialFlags| flags & flag.bits() != 0;
        let surface = (family == MaterialFamily::AnimeCharacter).then(|| {
            if has(MaterialFlags::FACE) {
                Surface::Face
            } else if has(MaterialFlags::HAIR) {
                Surface::Hair
            } else if has(MaterialFlags::EYE) {
                Surface::Eye
            } else {
                Surface::Body
            }
        });
        Self { family, surface }
    }

    /// What it is in a message: "an anime character face material", "a foliage material".
    fn describe(self) -> String {
        let what = match self.surface {
            Some(surface) => format!("{} {}", self.family.name(), surface.name()),
            None => self.family.name().to_owned(),
        };
        let article = if what.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
        format!("{article} {what} material")
    }
}

/// What an attachment's mesh is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attachment {
    /// A mesh with no skin: what a variant attaches.
    Static,
    /// A skinned mesh, on the base's skeleton or not.
    Skinned { on_base: bool },
}

/// The base as one cook made it, which a variant is resolved against.
pub struct Base<'a> {
    /// Its name in messages: its file name.
    pub name: &'a str,
    /// Its slots after merges, in the cooked mesh's order, each with what it draws with.
    pub slots: &'a [(String, Takes)],
    /// Its skeleton's joints on this cook, in order.
    pub joints: &'a [String],
    /// The joints this cook's skeleton cut drops from it.
    pub dropped: &'a [String],
    /// Its sidecar's merge groups, on every cook.
    pub merge: &'a [MergeGroup],
    pub cook: Cook,
}

/// The slots a new variant of a base whose sidecar binds `bindings` and merges `merge` lists, each with the
/// material bound to it ([`crate::scaffold::new_variant`]): every bound slot but a merge group's members, which
/// are no slot of their own where the group merges. A group's own slot takes no material ([`slots`]), so it
/// isn't listed either: a slot a variant doesn't list draws what the base binds.
pub fn listed<'a>(
    bindings: impl IntoIterator<Item = (&'a String, &'a AssetId)>,
    merge: &[MergeGroup],
) -> Vec<(String, AssetId)> {
    let member = |slot: &str| merge.iter().any(|group| group.slots.iter().any(|name| name == slot));
    bindings.into_iter().filter(|(slot, _)| !member(slot)).map(|(slot, &id)| (slot.clone(), id)).collect()
}

/// The cook a group merging on `cooks` (not every cook) merges on, by name.
fn only(cooks: Cooks) -> &'static str {
    match cooks {
        Cooks::Desktop => "desktop",
        Cooks::Mobile => "mobile",
        Cooks::Every => "every",
    }
}

/// Refuses `slot` at `field` where a merge group of `merge` makes it no slot to name on `cook`: a group's name
/// or member when the group merges on one cook only, a member of a group merged on every cook, and, when
/// `material`, a group's own slot.
fn merged(
    field: &str,
    slot: &str,
    base: &str,
    merge: &[MergeGroup],
    material: bool,
) -> Result<(), VariantCookError> {
    for group in merge {
        let member = group.slots.iter().any(|name| name == slot);
        if group.name != slot && !member {
            continue;
        }
        let members = group.slots.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
        if group.cooks != Cooks::Every {
            return Err(invalid(
                field,
                format!(
                    "`{slot}` is a slot of the base `{base}` on one cook only: its merge group `{}` merges {members} \
                     on the {} cook alone; merge it on every cook (`cooks: Every`) or name no slot of it",
                    group.name,
                    only(group.cooks)
                ),
            ));
        }
        if member {
            return Err(invalid(
                field,
                format!(
                    "`{slot}` is merged into the base `{base}`'s slot `{}` with {members}, so it's no slot of its \
                     own: name `{}`",
                    group.name, group.name
                ),
            ));
        }
        if material {
            return Err(invalid(
                field,
                format!(
                    "`{slot}` is the base `{base}`'s merge group of {members}, whose UVs address the merge's atlas, \
                     so it takes no other material: hide it, or take the merge out of the base's sidecar"
                ),
            ));
        }
    }
    Ok(())
}

/// The index of the base's slot `slot` for `field`, by name.
fn slot_index<'a>(
    field: &str,
    slot: &str,
    base: &str,
    mut slots: impl Iterator<Item = &'a str> + Clone,
) -> Result<u32, VariantCookError> {
    match slots.clone().position(|name| name == slot) {
        Some(index) => Ok(u32::try_from(index).expect("a mesh's slots fit u32")),
        None => {
            let names: Vec<&str> = slots.by_ref().collect();
            Err(invalid(
                field,
                format!("the base `{base}` has no slot `{slot}`: its slots are {}", names.join(", ")),
            ))
        }
    }
}

/// The document's slots by index on a base whose slots are `slots`, by name, and whose sidecar merges `merge`:
/// what it re-materials (ascending by slot) and what it hides (ascending). What `check` judges a worn result by,
/// and the first step of [`resolve`]. A merge group's slot takes no material, its members are no slots, and a
/// group that merges on one cook only names no slot (see the [module docs](self)).
pub fn slots<'a>(
    document: &CharacterVariant,
    base: &str,
    slots: impl Iterator<Item = &'a str> + Clone,
    merge: &[MergeGroup],
) -> Result<(Vec<VariantMaterial>, Vec<u32>), VariantCookError> {
    let mut materials = Vec::with_capacity(document.materials.len());
    for (index, entry) in document.materials.iter().enumerate() {
        let field = format!("materials[{index}].slot");
        merged(&field, &entry.slot, base, merge, true)?;
        let slot = slot_index(&field, &entry.slot, base, slots.clone())?;
        materials.push(VariantMaterial { slot, material: entry.material });
    }
    let mut hidden = Vec::with_capacity(document.hidden.len());
    for (index, slot) in document.hidden.iter().enumerate() {
        let field = format!("hidden[{index}]");
        merged(&field, slot, base, merge, false)?;
        hidden.push(slot_index(&field, slot, base, slots.clone())?);
    }
    materials.sort_unstable_by_key(|entry| entry.slot);
    hidden.sort_unstable();
    Ok((materials, hidden))
}

/// Resolves `document` against `base` on its cook (see the [module docs](self)): `material` says what a material
/// asset of the tree draws as (`None` for an ID that's no material of it), and `attachment` what a mesh of the
/// tree is (`None` for one that's no mesh of it).
pub fn resolve(
    document: &CharacterVariant,
    base: &Base<'_>,
    material: impl Fn(AssetId) -> Option<Takes>,
    attachment: impl Fn(AssetId) -> Option<Attachment>,
) -> Result<Variant, VariantCookError> {
    let names = base.slots.iter().map(|(name, _)| name.as_str());
    slots(document, base.name, names, base.merge)?;
    for (index, entry) in document.materials.iter().enumerate() {
        let field = format!("materials[{index}].material");
        let Some(given) = material(entry.material) else {
            return Err(invalid(field, format!("{} is no material of this content tree", entry.material)));
        };
        let (_, takes) = base.slots.iter().find(|(name, _)| *name == entry.slot).expect("resolved above");
        if given != *takes {
            return Err(invalid(
                field,
                format!(
                    "slot `{}` of the base `{}` draws with {}, and {} is {}",
                    entry.slot,
                    base.name,
                    takes.describe(),
                    entry.material,
                    given.describe()
                ),
            ));
        }
    }
    let mut attached = Vec::with_capacity(document.attached.len());
    for (index, part) in document.attached.iter().enumerate() {
        let field = format!("attached[{index}].mesh");
        match attachment(part.mesh) {
            None => return Err(invalid(field, format!("{} is no mesh of this content tree", part.mesh))),
            Some(Attachment::Skinned { on_base: false }) => {
                return Err(invalid(
                    field,
                    format!(
                        "{} is skinned to another skeleton than the base `{}`'s: attach a static mesh",
                        part.mesh, base.name
                    ),
                ));
            }
            Some(Attachment::Skinned { on_base: true }) => {
                return Err(invalid(
                    field,
                    format!(
                        "{} is skinned to the base `{}`'s skeleton: a skinned part draws with the base's palette, \
                         which no variant shares yet, so attach a static mesh at a joint",
                        part.mesh, base.name
                    ),
                ));
            }
            Some(Attachment::Static) => {}
        }
        let field = format!("attached[{index}].joint");
        let joint = match base.joints.iter().position(|name| *name == part.joint) {
            Some(joint) => u16::try_from(joint).expect("a skeleton's joints fit u16"),
            None if base.dropped.contains(&part.joint) => {
                return Err(invalid(
                    field,
                    format!(
                        "the {} cook's skeleton cut (the base's sidecar's `joints`) drops `{}` from the base `{}`: \
                         attach it to a joint the cut keeps",
                        base.cook.name(),
                        part.joint,
                        base.name
                    ),
                ));
            }
            None => {
                return Err(invalid(
                    field,
                    format!("the base `{}`'s skeleton has no joint `{}`", base.name, part.joint),
                ));
            }
        };
        attached.push(VariantPart { mesh: part.mesh, joint, offset: part.offset, rotation: part.rotation });
    }
    let names = base.slots.iter().map(|(name, _)| name.as_str());
    let (materials, hidden) = slots(document, base.name, names, base.merge)?;
    Ok(Variant { base: document.base, materials, hidden, attached })
}

#[cfg(test)]
mod tests {
    use sapphire_assets::variant::{AttachedDocument, SlotMaterialDocument, VARIANT_EXTENSION};

    use super::*;

    const CLOTH: AssetId = AssetId::from_bytes([1; 16]);
    const FACE: AssetId = AssetId::from_bytes([2; 16]);
    const HAT: AssetId = AssetId::from_bytes([3; 16]);
    const SKIRT: AssetId = AssetId::from_bytes([4; 16]);
    const OTHER: AssetId = AssetId::from_bytes([5; 16]);

    fn body() -> Takes {
        Takes::of(MaterialFamily::AnimeCharacter, 0)
    }

    fn face() -> Takes {
        Takes::of(MaterialFamily::AnimeCharacter, MaterialFlags::FACE.bits())
    }

    fn base_slots() -> Vec<(String, Takes)> {
        let hair = Takes::of(MaterialFamily::AnimeCharacter, MaterialFlags::HAIR.bits());
        [("Skin", body()), ("Cloth", body()), ("Face", face()), ("Hair", hair)]
            .into_iter()
            .map(|(name, takes)| (name.to_owned(), takes))
            .collect()
    }

    fn joints() -> Vec<String> {
        ["hips", "spine", "head", "hair_0"].map(str::to_owned).to_vec()
    }

    fn costume() -> CharacterVariant {
        CharacterVariant {
            base: AssetId::from_bytes([9; 16]),
            materials: vec![
                SlotMaterialDocument { slot: "Face".to_owned(), material: FACE },
                SlotMaterialDocument { slot: "Cloth".to_owned(), material: CLOTH },
            ],
            hidden: vec!["Hair".to_owned()],
            attached: vec![AttachedDocument {
                mesh: HAT,
                joint: "head".to_owned(),
                offset: [0.0, 0.1, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            }],
        }
    }

    fn materials(id: AssetId) -> Option<Takes> {
        match id {
            CLOTH => Some(body()),
            FACE => Some(face()),
            _ => None,
        }
    }

    fn meshes(id: AssetId) -> Option<Attachment> {
        match id {
            HAT => Some(Attachment::Static),
            SKIRT => Some(Attachment::Skinned { on_base: true }),
            OTHER => Some(Attachment::Skinned { on_base: false }),
            _ => None,
        }
    }

    fn resolved(
        document: &CharacterVariant,
        dropped: &[String],
        cook: Cook,
    ) -> Result<Variant, VariantCookError> {
        let (slots, joints) = (base_slots(), joints());
        let base =
            Base { name: "test_character.glb", slots: &slots, joints: &joints, dropped, merge: &[], cook };
        resolve(document, &base, materials, meshes)
    }

    #[test]
    fn a_source_is_known_by_its_whole_suffix_and_cooks_beside_itself() {
        assert!(is_source(Path::new("character/summer.variant.ron")));
        assert!(is_source(Path::new("SUMMER.VARIANT.RON")));
        assert!(!is_source(Path::new("character/variant.ron")));
        let output = output_path(Path::new("character/summer.variant.ron"), VARIANT_EXTENSION);
        assert_eq!(output, Path::new("character/summer.svariant"));
    }

    /// Names become indices on the base: slots ascending whatever the document's order, the joint by this cook's
    /// skeleton. The cooked bytes read back through the runtime's check, the same every time.
    #[test]
    fn a_costume_resolves_to_its_base_s_indices() {
        let variant = resolved(&costume(), &[], Cook::Desktop).expect("resolves");
        assert_eq!(
            variant.materials,
            [VariantMaterial { slot: 1, material: CLOTH }, VariantMaterial { slot: 2, material: FACE }]
        );
        assert_eq!(variant.hidden, [3]);
        assert_eq!(variant.attached[0].joint, 2);
        let bytes = variant.to_cooked().expect("cooks");
        assert_eq!(Variant::read(&bytes).expect("reads").to_variant(), variant);
        let again = resolved(&costume(), &[], Cook::Desktop).unwrap().to_cooked().unwrap();
        assert_eq!(bytes.as_slice(), again.as_slice());
    }

    /// One bad variant per check against the base: the message names the field and what it named.
    #[test]
    fn a_variant_its_base_can_t_wear_names_the_field() {
        type Spoil = fn(&mut CharacterVariant);
        let cases: &[(&str, &str, Spoil)] = &[
            ("`materials[1].slot`", "no slot `cape`", |d| d.materials[1].slot = "cape".to_owned()),
            ("`hidden[0]`", "no slot `Tail`", |d| d.hidden[0] = "Tail".to_owned()),
            ("`materials[1].material`", "no material", |d| d.materials[1].material = HAT),
            ("`materials[0].material`", "face material, and", |d| d.materials[0].material = CLOTH),
            ("`attached[0].mesh`", "no mesh", |d| d.attached[0].mesh = CLOTH),
            ("`attached[0].mesh`", "another skeleton", |d| d.attached[0].mesh = OTHER),
            ("`attached[0].mesh`", "the base `test_character.glb`'s skeleton", |d| {
                d.attached[0].mesh = SKIRT
            }),
            ("`attached[0].joint`", "no joint `crown`", |d| d.attached[0].joint = "crown".to_owned()),
        ];
        for (field, says, spoil) in cases {
            let mut document = costume();
            spoil(&mut document);
            let error = resolved(&document, &[], Cook::Desktop).expect_err(field).to_string();
            assert!(error.contains(field) && error.contains(says), "{field}: {error}");
        }
    }

    /// A joint the mobile cut drops is refused on that cook by its field, saying so, and kept where it isn't cut.
    #[test]
    fn a_joint_the_cut_drops_is_refused_on_that_cook() {
        let mut document = costume();
        document.attached[0].joint = "hair_1".to_owned();
        let dropped = vec!["hair_1".to_owned()];
        let error = resolved(&document, &dropped, Cook::Mobile).expect_err("cut").to_string();
        assert!(
            error.contains("`attached[0].joint`") && error.contains("mobile cook's skeleton cut"),
            "{error}"
        );
        let mut joints = joints();
        joints.push("hair_1".to_owned());
        let slots = base_slots();
        let base = Base {
            name: "base",
            slots: &slots,
            joints: &joints,
            dropped: &[],
            merge: &[],
            cook: Cook::Desktop,
        };
        assert_eq!(resolve(&document, &base, materials, meshes).expect("uncut").attached[0].joint, 4);
    }

    #[test]
    fn a_skin_needs_no_skeleton_of_its_own() {
        let mut skin = costume();
        skin.hidden.clear();
        skin.attached.clear();
        let variant = resolved(&skin, &[], Cook::Mobile).expect("resolves");
        assert!(variant.hidden.is_empty() && variant.attached.is_empty());
        assert_eq!(variant.materials.len(), 2);
    }

    /// A merge group's slot takes no material but can be hidden, its members are no slots, and a group merging on
    /// one cook only names no slot on either; a new variant lists none of a group's members.
    #[test]
    fn a_merged_slot_takes_no_material_and_a_one_cook_merge_names_no_slot() {
        let group = |cooks| MergeGroup {
            name: "body".to_owned(),
            slots: vec!["skin".to_owned(), "top".to_owned()],
            cooks,
        };
        let every = [group(Cooks::Every)];
        let names = ["face", "body"];
        let document = |materials: &[&str], hidden: &[&str]| CharacterVariant {
            base: AssetId::from_bytes([1; 16]),
            materials: materials
                .iter()
                .map(|&slot| SlotMaterialDocument {
                    slot: slot.to_owned(),
                    material: AssetId::from_bytes([2; 16]),
                })
                .collect(),
            hidden: hidden.iter().map(|&slot| slot.to_owned()).collect(),
            attached: Vec::new(),
        };
        let refused = |document: &CharacterVariant, merge: &[MergeGroup], names: &[&str]| match slots(
            document,
            "hero.vrm",
            names.iter().copied(),
            merge,
        )
        .unwrap_err()
        {
            VariantCookError::Invalid { field, problem } => (field, problem),
            other => panic!("{other}"),
        };
        let (field, problem) = refused(&document(&["body"], &[]), &every, &names);
        assert_eq!(field, "materials[0].slot");
        assert!(
            problem.contains("atlas, so it takes no other material") && problem.contains("`skin`, `top`"),
            "{problem}"
        );
        let (_, hidden) =
            slots(&document(&[], &["body"]), "hero.vrm", names.iter().copied(), &every).unwrap();
        assert_eq!(hidden, [1]);
        let (field, problem) = refused(&document(&[], &["top"]), &every, &names);
        assert_eq!(field, "hidden[0]");
        assert!(problem.contains("so it's no slot of its own: name `body`"), "{problem}");
        // Merged on mobile only: the desktop's `top` and the phones' `body` are each one cook's.
        let mobile = [group(Cooks::Mobile)];
        for (slot, names) in
            [("top", ["face", "skin", "top"].as_slice()), ("body", ["face", "body"].as_slice())]
        {
            let (field, problem) = refused(&document(&[], &[slot]), &mobile, names);
            assert_eq!(field, "hidden[0]");
            assert!(problem.contains("merges `skin`, `top` on the mobile cook alone"), "{problem}");
        }

        let bindings: std::collections::BTreeMap<String, AssetId> = [("face", 3), ("skin", 4), ("top", 5)]
            .into_iter()
            .map(|(slot, byte)| (slot.to_owned(), AssetId::from_bytes([byte; 16])))
            .collect();
        assert_eq!(listed(&bindings, &every), [("face".to_owned(), AssetId::from_bytes([3; 16]))]);
        assert_eq!(listed(&bindings, &[]).len(), 3);
    }
}
