//! Costume and skin variants (M6 C9): a character's other looks over one base mesh. The document is
//! `<name>.variant.ron`, a [`CharacterVariant`]; the cook resolves it against its base as that cook made it
//! and writes a [`Variant`] (`.svariant`), which a playable kind's `looks` name and W19 draws.
//!
//! ```ron
//! (
//!     type: "sapphire::assets::CharacterVariant",
//!     version: 1,
//!     data: (
//!         // The base character mesh, by its sidecar's ID: a skinned mesh.
//!         base: "2533d8d7-9400-4972-88f3-f99ff9473913",
//!         // Slots drawn with another material, by the base's slot names.
//!         materials: [(slot: "Cloth", material: "...")],
//!         // Slots not drawn at all.
//!         hidden: ["Hair"],
//!         // Static meshes placed at the skeleton's joints, by name: a held weapon's shape.
//!         attached: [(mesh: "...", joint: "head", offset: (0.0, 0.1, 0.0), rotation: (0.0, 0.0, 0.0, 1.0))],
//!     ),
//! )
//! ```
//!
//! A **skin** changes materials alone and a **costume** any of the three: one type, told apart by what it
//! holds. An attachment is a static mesh on a joint; a skinned part (a skirt bound to the base's skeleton) isn't
//! one, since drawing it shares the base's palette, which is W19's to build.
//!
//! **What's checked where.** [`CharacterVariant::check`] holds what the document says by itself: names that
//! aren't empty, no slot named twice or both hidden and re-materialled, finite sockets and unit rotations. The
//! cook holds it to its base on each cook (`sapphire_pipeline::variant`): every slot one of the base's, every
//! joint one of that cook's skeleton (a mobile skeleton cut can drop one), every material one its slot can take,
//! and every attachment a static mesh. What it writes is the base's slots and joints by index on that cook, so the
//! desktop and mobile files of one variant can differ. [`Variant::read`] checks the cooked bytes by themselves,
//! as the runtime reads them; that a slot's index is in range is the base's to say when W19 draws one, and that
//! a part's joint is, the kind's skeleton's as the stage wears the look (W19b).

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::{self, AlignedVec, CookedError};
use sapphire_serialize::{AssetId, DocumentError};
use serde::{Deserialize, Serialize};

/// What a cooked variant's file name ends with.
pub const VARIANT_EXTENSION: &str = "svariant";

/// A costume or skin variant's document, `<name>.variant.ron`. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::assets"]
#[serde(deny_unknown_fields)]
pub struct CharacterVariant {
    /// The base character mesh: a skinned mesh, whose slots and skeleton the rest name.
    pub base: AssetId,
    /// Slots drawn with another material, each named once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<SlotMaterialDocument>,
    /// Slots not drawn, by the base's names, each once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// Static meshes placed at joints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attached: Vec<AttachedDocument>,
}

impl Versioned for CharacterVariant {
    /// 1: M6 C9.
    const VERSION: u32 = 1;
}

/// One slot of the base drawn with another material.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotMaterialDocument {
    /// The base's name for the slot, as its sidecar binds it.
    pub slot: String,
    /// The material asset it draws with.
    pub material: AssetId,
}

/// A static mesh placed at a joint of the base's skeleton, as a playable kind's held weapon is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachedDocument {
    /// Its mesh, which has no skin.
    pub mesh: AssetId,
    /// The joint that carries it, by the skeleton's name.
    pub joint: String,
    /// Its place in the joint's space: a translation in metres and a rotation as a quaternion (x, y, z, w).
    pub offset: [f32; 3],
    pub rotation: [f32; 4],
}

/// A variant that can't be read or cooked.
#[derive(Debug, thiserror::Error)]
pub enum VariantError {
    /// Boxed: RON's errors are large.
    #[error(transparent)]
    Document(Box<DocumentError>),
    /// What's wrong, and where in the document: `materials[1].slot`.
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
    #[error(transparent)]
    Cooked(#[from] CookedError),
    /// Cooked data that isn't what any cook writes.
    #[error("cooked variant is damaged: {0}")]
    Damaged(String),
}

fn invalid(field: impl Into<String>, problem: impl Into<String>) -> VariantError {
    VariantError::Invalid { field: field.into(), problem: problem.into() }
}

/// Holds a socket to finite numbers and a unit rotation, naming `field`.
fn check_socket(field: &str, offset: &[f32; 3], rotation: &[f32; 4]) -> Result<(), VariantError> {
    if !offset.iter().chain(rotation).all(|value| value.is_finite()) {
        return Err(invalid(field, "its socket's numbers aren't all finite"));
    }
    let length = rotation.iter().map(|value| value * value).sum::<f32>();
    if !(0.98..=1.02).contains(&length) {
        return Err(invalid(format!("{field}.rotation"), "a rotation is a unit quaternion"));
    }
    Ok(())
}

impl CharacterVariant {
    /// Reads a document and checks what it can say by itself.
    pub fn parse(text: &str) -> Result<Self, VariantError> {
        let document: Self =
            sapphire_serialize::from_ron(text).map_err(|error| VariantError::Document(Box::new(error)))?;
        document.check()?;
        Ok(document)
    }

    /// Checks everything that needs nothing outside the document, naming the field: no empty name, no slot
    /// re-materialled or hidden twice or both, and every socket finite with a unit rotation.
    pub fn check(&self) -> Result<(), VariantError> {
        for (index, entry) in self.materials.iter().enumerate() {
            let field = format!("materials[{index}].slot");
            if entry.slot.is_empty() {
                return Err(invalid(field, "a slot's name is empty"));
            }
            if self.materials[..index].iter().any(|earlier| earlier.slot == entry.slot) {
                return Err(invalid(field, format!("slot `{}` is given a material twice", entry.slot)));
            }
        }
        for (index, slot) in self.hidden.iter().enumerate() {
            let field = format!("hidden[{index}]");
            if slot.is_empty() {
                return Err(invalid(field, "a slot's name is empty"));
            }
            if self.hidden[..index].contains(slot) {
                return Err(invalid(field, format!("slot `{slot}` is hidden twice")));
            }
            if self.materials.iter().any(|entry| entry.slot == *slot) {
                return Err(invalid(
                    field,
                    format!("slot `{slot}` is both hidden and given a material: a hidden slot draws nothing"),
                ));
            }
        }
        for (index, part) in self.attached.iter().enumerate() {
            let field = format!("attached[{index}]");
            if part.joint.is_empty() {
                return Err(invalid(format!("{field}.joint"), "a joint's name is empty"));
            }
            check_socket(&field, &part.offset, &part.rotation)?;
        }
        Ok(())
    }
}

/// A variant, cooked (`.svariant`): its document resolved against its base as one cook made it. See the
/// [module docs](self).
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::assets"]
pub struct Variant {
    /// The base character mesh.
    pub base: AssetId,
    /// Slots drawn with another material, by their index in the base mesh's `materials`: ascending, each once.
    pub materials: Vec<VariantMaterial>,
    /// Slots not drawn, by index: ascending, each once, none of them in [`Self::materials`].
    pub hidden: Vec<u32>,
    /// Static meshes at joints, in the document's order.
    pub attached: Vec<VariantPart>,
}

impl Versioned for Variant {
    /// 1: M6 C9.
    const VERSION: u32 = 1;
}

/// One slot drawn with another material, cooked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct VariantMaterial {
    /// The slot's index in the base mesh's `materials`.
    pub slot: u32,
    pub material: AssetId,
}

/// A static mesh at a joint, cooked. See [`AttachedDocument`].
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct VariantPart {
    pub mesh: AssetId,
    /// The joint's index in the base's skeleton as this cook made it.
    pub joint: u16,
    pub offset: [f32; 3],
    pub rotation: [f32; 4],
}

impl Variant {
    /// Writes it: the same bytes for the same variant, every time.
    pub fn to_cooked(&self) -> Result<AlignedVec, VariantError> {
        Ok(cooked::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, whose start must be 16-byte aligned, checking the envelope, the archive
    /// and what it says by itself: bytes from anywhere are refused as no cook writes them.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedVariant, VariantError> {
        let archived = cooked::access::<Self>(bytes)?;
        archived.check().map_err(|error| VariantError::Damaged(error.to_string()))?;
        Ok(archived)
    }

    /// The assets it depends on: its base, its materials and its attachments' meshes, sorted and once each.
    pub fn references(&self) -> Vec<AssetId> {
        let mut references: Vec<AssetId> = [self.base]
            .into_iter()
            .chain(self.materials.iter().map(|entry| entry.material))
            .chain(self.attached.iter().map(|part| part.mesh))
            .collect();
        references.sort_unstable();
        references.dedup();
        references
    }
}

impl ArchivedVariant {
    /// What it says by itself, naming the document's field where one is to blame.
    fn check(&self) -> Result<(), VariantError> {
        if !self.materials.windows(2).all(|pair| pair[0].slot < pair[1].slot) {
            return Err(invalid("materials", "slots out of order, or one twice"));
        }
        if !self.hidden.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(invalid("hidden", "slots out of order, or one twice"));
        }
        let mut materials = self.materials.iter().peekable();
        for hidden in self.hidden.iter() {
            while materials.next_if(|entry| entry.slot < *hidden).is_some() {}
            if materials.peek().is_some_and(|entry| entry.slot == *hidden) {
                return Err(invalid("hidden", "a hidden slot is given a material"));
            }
        }
        for (index, part) in self.attached.iter().enumerate() {
            let offset = part.offset.map(|v| v.to_native());
            let rotation = part.rotation.map(|v| v.to_native());
            check_socket(&format!("attached[{index}]"), &offset, &rotation)?;
        }
        Ok(())
    }

    /// It, out of the archive. The archive was checked when it was read ([`Variant::read`]).
    #[must_use]
    pub fn to_variant(&self) -> Variant {
        rkyv::deserialize::<Variant, rkyv::rancor::Error>(self)
            .expect("a checked variant deserializes: nothing in it can fail")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COSTUME: &str = r#"(
        type: "sapphire::assets::CharacterVariant",
        version: 1,
        data: (
            base: "2533d8d7-9400-4972-88f3-f99ff9473913",
            materials: [(slot: "Cloth", material: "0f1e2d3c-4b5a-4968-8776-655443322110")],
            hidden: ["Hair"],
            attached: [(
                mesh: "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d",
                joint: "head",
                offset: (0.0, 0.1, 0.0),
                rotation: (0.0, 0.0, 0.0, 1.0),
            )],
        ),
    )"#;

    fn document() -> CharacterVariant {
        CharacterVariant::parse(COSTUME).expect("parses")
    }

    fn cooked() -> Variant {
        let document = document();
        Variant {
            base: document.base,
            materials: vec![VariantMaterial { slot: 1, material: document.materials[0].material }],
            hidden: vec![3],
            attached: vec![VariantPart {
                mesh: document.attached[0].mesh,
                joint: 4,
                offset: [0.0, 0.1, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            }],
        }
    }

    #[test]
    fn it_reads_writes_and_cooks_the_same_bytes() {
        let text = sapphire_serialize::to_ron(&document()).expect("writes");
        assert_eq!(CharacterVariant::parse(&text).expect("reads what it wrote"), document());
        let variant = cooked();
        let bytes = variant.to_cooked().expect("cooks");
        assert_eq!(Variant::read(&bytes).expect("reads").to_variant(), variant);
        assert_eq!(bytes.as_slice(), cooked().to_cooked().unwrap().as_slice(), "the same bytes every time");
        assert_eq!(variant.references().len(), 3, "the base, a material and a mesh");
    }

    /// A skin holds only materials: the rest are left out of the text and read empty.
    #[test]
    fn a_skin_names_only_its_materials() {
        let mut skin = document();
        skin.hidden.clear();
        skin.attached.clear();
        let text = sapphire_serialize::to_ron(&skin).expect("writes");
        assert!(!text.contains("hidden") && !text.contains("attached"), "{text}");
        assert_eq!(CharacterVariant::parse(&text).expect("reads"), skin);
    }

    #[test]
    fn a_field_nobody_knows_is_refused() {
        let text = COSTUME.replacen("hidden:", "kind: Costume, hidden:", 1);
        let error = CharacterVariant::parse(&text).expect_err("no such field").to_string();
        assert!(error.contains("kind"), "{error}");
        let text = COSTUME.replacen("joint: \"head\",", "joint: \"head\", scale: 2.0,", 1);
        assert!(CharacterVariant::parse(&text).is_err(), "nor in an attachment");
    }

    /// One bad document per check: the message names the field.
    #[test]
    fn a_bad_document_names_the_field() {
        type Spoil = fn(&mut CharacterVariant);
        let cases: &[(&str, Spoil)] = &[
            ("`materials[0].slot`", |d| d.materials[0].slot.clear()),
            ("`materials[1].slot`", |d| d.materials.push(d.materials[0].clone())),
            ("`hidden[0]`", |d| d.hidden[0].clear()),
            ("`hidden[1]`", |d| d.hidden.push("Hair".to_owned())),
            ("`hidden[1]`", |d| d.hidden.push("Cloth".to_owned())),
            ("`attached[0].joint`", |d| d.attached[0].joint.clear()),
            ("`attached[0]`", |d| d.attached[0].offset[2] = f32::INFINITY),
            ("`attached[0].rotation`", |d| d.attached[0].rotation = [0.0, 0.0, 0.0, 2.0]),
        ];
        for (field, spoil) in cases {
            let mut document = document();
            spoil(&mut document);
            let error = document.check().expect_err(field).to_string();
            assert!(error.contains(field), "{field}: {error}");
        }
    }

    #[test]
    fn interleaved_materials_and_hidden_slots_are_disjoint() {
        let mut variant = cooked();
        let material = variant.materials[0].material;
        variant.materials = (0..4096).map(|i| VariantMaterial { slot: 2 * i, material }).collect();
        variant.hidden = (0..4096).map(|i| 2 * i + 1).collect();
        let bytes = variant.to_cooked().unwrap();
        assert_eq!(crate::AssetKind::Variant.references(&bytes).unwrap(), variant.references());
        *variant.hidden.last_mut().unwrap() -= 1;
        assert!(matches!(Variant::read(&variant.to_cooked().unwrap()), Err(VariantError::Damaged(_))));
    }

    /// Bytes from anywhere: what no cook writes is refused.
    #[test]
    fn a_damaged_variant_is_refused() {
        type Spoil = fn(&mut Variant);
        let cases: &[Spoil] = &[
            |v| v.materials.push(v.materials[0]),
            |v| v.hidden.insert(0, 5),
            |v| v.hidden.push(1),
            |v| v.attached[0].rotation = [0.0; 4],
        ];
        for spoil in cases {
            let mut variant = cooked();
            spoil(&mut variant);
            let bytes = variant.to_cooked().expect("cooks");
            assert!(matches!(Variant::read(&bytes), Err(VariantError::Damaged(_))), "{variant:?}");
        }
    }
}
