//! `sapphire_pipeline check` (M6 C1): spec §3.4's content budgets and the content rules, read from a source
//! tree, as one rule set for the content tests, CI and an artist's tools.
//!
//! # Roles and their rows
//!
//! A mesh's sidecar names the role it is cast in, and so the row of [`ROWS`] it must meet on each cook:
//!
//! ```ron
//! budget: (role: Hero),
//! ```
//!
//! The hero's row is spec §3.4's: 80,000 triangles at LOD0 on desktop and 30,000 on mobile, 200 and 140
//! joints, 6 and 4 material slots after merges, and maps of 2048 and 1024 a side. The others are proposals
//! (spec §3.4 has an enemy's 8,000 triangles and a boss's 20,000 on desktop, and says a phone draws the
//! desktop's LOD1, which the mobile cook keeps by skipping LOD0; nothing about the ambient cast): the
//! per-character rows, joints, slots and maps, are every role's, and an ambient figure, drawn by the crowd,
//! is held to less. A tree (M6 G6a) is no character: its row is proposed for the generated species, a mesh of
//! bark and leaf cards with no skin, its two slots, and a leaf atlas of 1024 a side, 512 on the phones. Its
//! triangles are the same on both cooks: its levels are the foliage bake's card-thinned ones (M6 G3;
//! simplification would merge its cards), and both cooks keep all four, LOD0 first. Ground cover (M6 G6b), a bush, a
//! fern, flowers, a grass clump or a rock, is held to a smaller row of the same shape: two slots, maps of 512
//! a side and 256 on the phones.
//!
//! Each role mesh is cooked to memory on both cooks as a cook of its tree would cook it, merges included
//! ([`cook::cook_mesh_in`]'s way), and measured there: LOD0's triangles, the skin's joints, and the material
//! slots left after its merges. Its maps are every texture the materials its sidecar binds name, sized as
//! [`texture::cooked_size`] plans each cook's top level under its sidecar's cap, with nothing encoded.
//! A face map's size follows from validating its masks. Other character maps are generated to learn their
//! size. A merge's atlases aren't sized here: the merge refuses one past its own limit when it plans.
//!
//! # The rules
//!
//! | Rule | Severity | What it finds |
//! |---|---|---|
//! | `triangles`, `joints`, `slots`, `map-size` | error | A role mesh over its row on a cook. |
//! | `material-document` | error | A material that cannot be read. Its maps cannot be measured. |
//! | `uncapped-map` | error | A map an anime character material names that stores over 1024 a side on mobile: a map over 1K with no mobile cap. The mobile cook alone: on desktop, only a role mesh's maps are held, by `map-size`. |
//! | `device-size` | error | Any texture, procedural texture or generated map (a ramp's width among them) a cook can't store within what every GPU of its tier loads ([`texture::stored_limit`]: 8192 on desktop, 4096 on mobile), since it has no mips to drop to it; or one whose sidecar's `max_size` asks a cook for more than that, which the cook holds to the limit whatever it says (M6 Z3). A waiver passes `check`, never the cook. |
//! | `non-ascii-path` | error | A source whose path under the root isn't ASCII: file systems store such names in different forms (macOS decomposes them), so a tree checked out elsewhere can name another file. |
//! | `misplaced-role` | error | A role on a sidecar that isn't a mesh's. |
//! | `orphaned-sidecar` | warning | A sidecar whose source is missing. Standalone checks name the sidecar. Cooks report it separately from the asset index. |
//! | `unchecked-map` | warning | A role mesh binding a material or map that isn't in the tree checked (a check of a subfolder): `map-size` judges none of them, and one warning names them all (M6 Z3). |
//! | `input-outside-tree` | warning | An image a map document names (an ILM's, a face SDF's or a layer mask's) that `..` takes out of the tree checked: it cooks where the file is, and on no checkout of the tree alone (M6 Z3). |
//! | `unbound-slot` | warning | A role mesh's slot no material document is bound to: it draws the material its importer made. |
//! | `vroid-eye-layer` | warning | A VRM's unbound slot named as VRoid Studio names an eye's part (`EyeExtra_00_EYE`) that [`vroid_eye_layer`] doesn't know: it fell back to drawing no eye layer. |
//! | `vroid-region-light` | warning | A VRM's unbound slot named as VRoid names hair or skin but without its group (`Hair_00_hair`): it fell back to no region light ([`vroid_region_gi`]). |
//! | `duplicate-spring-name` | warning | A VRM whose spring chains share a name: a cloth sheet names chains, so it can't name these. |
//! | `duplicate-texture` | warning | A texture source with the same bytes as another, under its own ID. |
//! | `unmarked-export` | warning | A glTF source that authors outline normals (`_OUTLINE_NORMAL`) with no mark of the Sapphire Blender add-on ([`gltf::addon_export`]): if Blender's exporter wrote it without the add-on, or the add-on before 0.3.1, its outline normals on a turned or scaled rig may be in another space than its normals, so re-export it with the add-on. Also a glTF whose JSON doesn't read, so its mark can't be (the cook refuses it with the reason). Only the JSON is read, a GLB's JSON chunk without its buffers ([`gltf::read_json`]). |
//! | `gltf-instancing` | warning | A glTF or VRM source whose nodes draw instances on the GPU (`EXT_mesh_gpu_instancing`), which the importer doesn't read: each such node's mesh is drawn once, and the warning counts the instances dropped ([`gltf::dropped_instances`]). A file that requires the extension is refused by the cook. |
//! | `fbx-set-name` | warning | An FBX source with a UV or color set whose name is near one the importer reads the anime data from by name (`sapphire_data`, `_MATERIAL_ID`, `_OUTLINE_NORMAL`) but isn't it, such as `Sapphire_Data` or `material_id`, or one of those names on the other kind of set (a color set named `_OUTLINE_NORMAL`): its data is read as plain coordinates or colors, or not at all ([`fbx::warnings`], M6 C13). Also an FBX that doesn't read (the cook refuses it with the reason). |
//! | `fbx-material-property` | warning | An FBX material's user property named as a material extra (`shade_color`, `outline_color`, `character_shading`, `rim_regions`, `rim_<setting>`, or `rim` itself) whose value can't be read as it, such as Blender's FBX export of a property group or an array of arrays, which it writes as Python's text: the setting keeps its default. Export glTF for it, or write it as JSON ([`fbx::UnreadableProperty`], M6 C13). |
//! | `fbx-srgb-ids` | warning | An FBX mesh whose material IDs are all among 0, 4, 6 and 7, with a 4 or a 6: what IDs 2 and 5 read as when `_MATERIAL_ID` was exported as sRGB, which no tolerance can tell from the real ones. If 2 or 5 were painted, export the set linear (M6 C13). |
//! | `fbx-transparency-texture` | warning | An FBX material with a texture on its transparency (`TransparentColor`, `TransparencyFactor`), such as hair or leaf cards: the importer doesn't read it, so nothing is cut out or see-through where the texture says ([`fbx::warnings`]). |
//! | `texture-wrap` | warning | A glTF, VRM or FBX material with a texture its file clamps or mirrors on an axis where the mesh's UVs leave 0 to 1: every material map repeats, so the image tiles there ([`gltf::lost_wraps`], [`vrm::lost_wraps`], [`fbx::warnings`]). UVs that stay inside aren't warned of. |
//! | `unlit-emission` | warning | A VRM's expression, the file's or its sidecar's, that sets the emission of a material whose own is black in every region, its bound document's or else its file's: the shader draws no emission for such a material, so the expression shows nothing ([`vrm::emission_binds`]). |
//! | `lod-names` | warning | A glTF or FBX source with mesh nodes at LOD0 and at an authored level, named `<mesh>_LOD<n>` (`n` from 1) or a level group's later children, whose sidecar doesn't ask for authored LODs (`lods: (authored: true)`, [`crate::authored_levels`], M6 C14): every level imports into LOD0, drawn together, and the simplifier makes the levels. A lone far level (only `Rock_LOD1`) draws alone and isn't warned of. Also an FBX whose level groups don't read (a child named for another level, a group inside a group), which cooks every level together, and, asked or not, a node named near a level (`_lod1`, `_Lod1`), which is read as LOD0. |
//! | `sheet` | error | An effect sheet whose document names a wrong field ([`EffectSheetDocument::problem`]) or doesn't read, whose painting is missing or isn't its grid's size, an effects library that doesn't read (so its sheets can't be checked), or one whose emitter names an ID that's no sheet of the tree (M6 N4a). |
//! | `atlas-budget` | error | An effects library whose sheets' frames take more than its atlas holds on a cook: [`ATLAS_BUDGET_DESKTOP`] or [`ATLAS_BUDGET_MOBILE`], each layer at its whole chain, or more than [`ATLAS_MAX_LAYERS`] layers, the most a device's texture array holds. |
//! | `vine-off-face` | warning | A wall stroke's vine (M6 G10) of a foliage document that hangs on no face 60° or steeper of a zone that names the document: a collider or the terrain moved since it was painted, so paint it again ([`wall::hangs_on`], M6 G11). One finding a stroke, with how many of its vines. Read from the zone's colliders' document and its terrain; a tree's trunk, which joins a zone's colliders as it cooks, and a placed prefab's collider (the bench's marker stone) aren't among them, so a vine hung on one is warned of falsely, and this never fails a check. |
//! | `stale-waiver`, `unexplained-waiver` | error | A waiver nothing needs, or one with no reason. |
//! | `foliage-document` | error | A foliage document (M6 G1a) that doesn't read, a field of it that's wrong, named, a kind's model that isn't a static mesh source of the tree, or a `strokes` entry naming no foliage tile of the tree or one that doesn't read (M6 G7). |
//! | `idle-strokes` | warning | A foliage document's tile holding strokes of a kind that grass alone places (M6 G8): a tile thins what a cook places, and grass is placed at run time by the terrain's cover, so they do nothing. `content-check` says it as a note. |
//! | `zone-document` | error | A zone document that doesn't read, a field of it that's wrong, named (an atmosphere volume's shape, blend or strength among them, a wind volume's shape, radius, falloff, kind or count, M6 Y1b, and a fog volume's shape, density, colour, falloff, edge or count, M6 V2), an atmosphere volume's look (M6 V1) that's missing, doesn't read as a day or keys `grade`, or a prop's kind (M7 D3b) that's missing or doesn't read as one. |
//! | `cue-group` | error | A cue whose `group` names a voice group no mix of the tree has (M6 U3's backfill): it would play limited by no group. A cue that doesn't read is the cook's to refuse. |
//! | `terrain-document` | error | A terrain document (M6 W12a) that doesn't read or a field of it that's wrong, named: an empty or non-finite height range, a tile outside its cells or a cell with none; its layer table that isn't one of the tree's or doesn't read; a tile that isn't one of the tree's or whose header is malformed. For each zone that names a terrain, the terrain read against the zone's grid as a cook would: a cell size that isn't whole 2 m steps, a tile of the wrong size, a control map's layer past the table, spare bits set, and neighbours whose edge samples differ. |
//! | `variant` | error | A costume or skin variant (M6 C9) whose document doesn't read, whose base isn't a mesh source of the tree, one of whose slots the base hasn't on a cook (or is a merge group's, as [`variant::slots`] refuses), or one of whose attachments is no mesh source of the tree, so its worn result can't be judged. The rest is the cook's to refuse by its field: a joint, a material its slot can't draw with, a skinned attachment. |
//!
//! Warnings never fail a check; errors do, unless waived.
//!
//! # Variants
//!
//! A costume or skin variant (M6 C9, [`crate::variant`]) is judged as worn, against its base's role, on each cook,
//! by the same rows: the base's LOD0 without its hidden slots' triangles, with its attachments' LOD0 triangles;
//! the base's joints; the base's slots less the hidden ones, with its attachments' slots; and the maps of what's
//! drawn: each shown slot's material (the variant's where it gives one, else the base's binding, or for a merge
//! group's slot its members' bindings, as the base is judged) and the attachments' bound materials. A variant
//! whose base has no role isn't judged. Its findings are the variant's. One the base's sidecar waives is waived
//! for the variant too where the worn figure is no higher than the base's on that cook (a skin's joints, which
//! are always its base's): the reviewer's judgment of the base covers it. A figure over the base's, a costume's
//! cape over a base waived for its triangles, is a new judgment, waived only by the variant's own sidecar's
//! `budget`. A role on a variant's sidecar is `misplaced-role`: the base's role is the variant's. Only the bases
//! some variant names keep their measured facts for this.
//!
//! # Waivers
//!
//! A source's sidecar may waive a rule for that source, with its reason:
//!
//! ```ron
//! budget: (
//!     role: Hero,
//!     waive: [(rule: Slots, why: "pixiv's sample keeps VRoid's 13 materials as authored: its face, eyes and hair can't merge")],
//! ),
//! ```
//!
//! A waiver covers every cook unless it names one, so a rule broken on the phones alone is waived there alone,
//! and the same rule broken on desktop still fails:
//!
//! ```ron
//! waive: [(rule: Joints, cook: Some(Mobile), why: "…")],
//! ```
//!
//! A waived finding is still reported, with its reason. A waiver that finds nothing to waive on its cooks is an
//! error, so one outlives its cause only until the next check, and so is one whose `why` is empty. Every cook
//! lists the waivers that cover it in its report ([`CookReport::waivers`](crate::cook::CookReport::waivers)); no
//! cook judges a source by these rules or stops on them. The `budget` section is read by the check alone: it's
//! in no cook key, so adding one to a sidecar recooks nothing (the asset index, which records the check, keys
//! by every sidecar's bytes: [`crate::index`]).
//!
//! **The sidecar's version:** a waiver's `cook` is written only when set, so every sidecar written before it
//! reads and writes the same bytes, and `AssetMeta` stays at version 1, as it did when `budget` came; a sidecar
//! whose waiver names a cook doesn't read in a pipeline from before it, which refuses the field by name.
//!
//! # What a cook keeps of the check
//!
//! [`CHECKER`] is the check as cache keys know it: bump its version with any change to a rule or a message,
//! since the asset index that records the check's findings ([`crate::index`]) keys by it, and with any change
//! to what it keeps of a source (the records `MeshFacts`, `Generated` and `RigFacts`) or how it
//! measures them, since what it keeps is keyed by it too. A row of [`ROWS`] needs no bump: the index's key
//! holds the rows themselves. Beside a cook ([`check_resolved`] given [`Kept`]), the check keeps
//! what it measures of a source in the content cache, under that source's cook key: a mesh on each cook (its
//! LOD0's triangles, its joints and its slots, cooked to memory, keyed too by its merge groups' inputs on that
//! cook, which the other cook's key may not hold), a VRM's spring chains and emission binds, and a generated
//! map's size. So a cook with one source changed measures that one again and takes the rest from the cache, as
//! [`Work`] counts. A check of its own ([`check()`]) keeps nothing.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_assets::effect_sheet::{
    ATLAS_BUDGET_DESKTOP, ATLAS_BUDGET_MOBILE, ATLAS_MAX_LAYERS, LAYER_SIZE, atlas_bytes,
};
use sapphire_assets::material::{AnyMaterialDocument, RegionGi};
use sapphire_assets::mesh::{Mesh, SlotMaterial};
use sapphire_zone::foliage::wall;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize, Serializer};

use crate::audio;
use crate::cache::{Cache, CacheError, CacheKey, Dependency, Stage};
use crate::cook::{self, Cook, CookError};
use crate::effect_sheet::EffectSheetDocument;
use crate::effects;
use crate::foliage;
use crate::import::image::{SourceFormat, header_size};
use crate::import::vrm::{self, vroid_eye_layer, vroid_region_gi};
use crate::import::{fbx, gltf};
use crate::material;
use crate::meta::{ImportSettings, SourceAsset};
use crate::procedural::ProceduralError;
use crate::sources::{HeldSource, Sources};
use crate::terrain;
use crate::texture::{self, MaxSize, TextureClass, TextureError, TextureSettings};
use crate::variant;
use crate::zone;
use crate::{audit, character_maps, merge, procedural};

/// The check, as cache keys know it: bump the version with any change to a rule or a message, or to what it
/// keeps of a source (`MeshFacts`, `Generated`, a VRM's spring names) or how it measures it, or the asset
/// index and what the check keeps serve the old one. A row of [`ROWS`] is in the index's key and needs no
/// bump ([module docs](self)).
///
/// 2: M6 C9, `MeshFacts::slot_triangles` and the `variant` rule.
/// 3: M6 W12a, the terrain's rules.
/// 4: M6 T8b, the `zone-document` rule reads a zone with its layers, so it finds what one of them holds wrong, and
/// says a cook's whole chain of reasons, not the document's alone.
/// 5: M6 G11, the `vine-off-face` rule.
/// 6: M6 G8, the `idle-strokes` rule.
/// 7: M6 Z3, the `device-size` rule over every map of the tree.
/// 7, too: each row rule's message names the sidecar field that meets it, or its waiver.
/// 7, too: `terrain-document` names a layers or tile file by its path under the root.
/// 7, too: `unchecked-map`, of a role mesh's materials and maps outside the tree checked.
/// 7, too: `input-outside-tree`, of a map document's image that `..` takes out of the tree.
/// 8: M6 C13, the `fbx-set-name`, `fbx-material-property` and `fbx-srgb-ids` rules.
/// 9: M6 C14, the `lod-names` rule.
/// 10: measure shared meshes against the owner's skeleton on each cook.
/// 11: a field model must bake foliage and bind a foliage material.
/// 12: report orphaned sidecars during standalone checks.
/// 13: flag redundant waivers and only count additional level names when present.
/// 14: report malformed materials and skip only their dependent measurements.
/// 15: the `gltf-instancing` rule.
/// 16: the `fbx-transparency-texture` rule.
/// 17: the `texture-wrap` rule.
/// 18: the `unlit-emission` rule.
/// 19: M7 D3b, the `zone-document` rule reads each kind a zone's props name.
pub const CHECKER: Stage = Stage { name: "content check", version: 19 };

/// The cook a check runs beside, under whose keys it keeps what it measures of each source
/// ([`check_resolved`]).
#[derive(Clone, Copy)]
pub struct Kept<'a> {
    pub cache: &'a Cache,
    /// The cook whose keys these are.
    pub cook: Cook,
    /// Each cooked asset's cook key by its ID: a source's own asset's is under the source's ID.
    pub keys: &'a HashMap<AssetId, CacheKey>,
}

/// What a check measured anew and what it took from the content cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Meshes cooked to memory, a cook of a mesh each.
    pub meshes: Counted,
    /// VRMs' rigs read for their spring chains.
    pub rigs: Counted,
    /// Generated maps measured for their size.
    pub maps: Counted,
}

/// How many measurements a check made anew, and how many it took from the cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    pub anew: u32,
    pub kept: u32,
}

impl fmt::Display for Work {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { meshes, rigs, maps } = self;
        write!(
            f,
            "{} mesh cook(s) to memory and {} from the cache, {} rig(s) read and {} from the cache, {} map(s) \
             measured and {} from the cache",
            meshes.anew, meshes.kept, rigs.anew, rigs.kept, maps.anew, maps.kept
        )
    }
}

/// What a sidecar's `budget` says: see the [module docs](self).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    /// The role a mesh is cast in, whose row of [`ROWS`] it must meet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// The rules this source waives, each with its reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waive: Vec<Waiver>,
}

/// What a character is cast as, which picks its row of spec §3.4 ([`ROWS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Role {
    /// A playable character.
    Hero,
    /// A kind of enemy, twelve to a fight on desktop and six on mobile.
    Enemy,
    /// A boss: one to a fight.
    Boss,
    /// A zone's ambient cast, the crowd.
    Ambient,
    /// A tree a foliage field places (M6 G6a): bark and leaf cards, no skin.
    Tree,
    /// Ground cover a foliage field places (M6 G6b): a bush, a fern, flowers, a grass clump or a rock.
    Cover,
}

impl Role {
    /// Every role, in [`ROWS`]' order.
    pub const ALL: [Self; 6] = [Self::Hero, Self::Enemy, Self::Boss, Self::Ambient, Self::Tree, Self::Cover];

    /// The role's name in reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Hero => "hero",
            Self::Enemy => "enemy",
            Self::Boss => "boss",
            Self::Ambient => "ambient",
            Self::Tree => "tree",
            Self::Cover => "cover",
        }
    }

    /// The role [`Self::name`] calls `name`, as the command line names it (`new-character --role enemy`).
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.name() == name)
    }

    /// The role's row on `cook`.
    pub fn limits(self, cook: Cook) -> Limits {
        let [desktop, mobile] = ROWS[self as usize];
        match cook {
            Cook::Desktop => desktop,
            Cook::Mobile => mobile,
        }
    }

    /// The `max_size` a map `side` texels a side takes to meet the role's row on each cook (`map-size`): its
    /// row's side on a cook it's over, and none on a cook it fits, so a map within the row keeps its sidecar.
    pub fn map_cap(self, side: u32) -> MaxSize {
        let cap = |cook| NonZeroU32::new(self.limits(cook).map).filter(|cap| side > cap.get());
        MaxSize { desktop: cap(Cook::Desktop), mobile: cap(Cook::Mobile) }
    }
}

/// What a role allows on one cook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Limits {
    /// Triangles at LOD0, as the cook stores it (the mobile cook's LOD0 is the first level it keeps).
    pub triangles: u32,
    /// Joints in the skin, secondary (spring) joints included.
    pub joints: u32,
    /// Material slots, after the cook's merges.
    pub slots: u32,
    /// The longest side any of its maps stores.
    pub map: u32,
}

const fn limits(triangles: u32, joints: u32, slots: u32, map: u32) -> Limits {
    Limits { triangles, joints, slots, map }
}

/// Each role's row, in [`Role::ALL`]'s order, desktop then mobile: spec §3.4's hero; the enemy's and the
/// boss's desktop triangles are its proposals, and their mobile ones the same, since spec §3.4's phone draws
/// the desktop's LOD1 (a level the mobile cook keeps by skipping LOD0, so under the same number); the ambient
/// row is proposed here (M6 C1), the tree's (M6 G6a) and ground cover's (M6 G6b), for the maintainer.
///
/// The asset index's key holds these rows, so a changed row judges every source again with no bump to
/// [`CHECKER`]; what the check keeps of a source (`MeshFacts`, `Generated`) reads no row, so it is kept.
pub const ROWS: [[Limits; 2]; 6] = [
    [limits(80_000, 200, 6, 2048), limits(30_000, 140, 4, 1024)],
    [limits(8_000, 200, 6, 2048), limits(8_000, 140, 4, 1024)],
    [limits(20_000, 200, 6, 2048), limits(20_000, 140, 4, 1024)],
    [limits(4_000, 64, 2, 1024), limits(4_000, 64, 1, 512)],
    [limits(12_000, 0, 2, 1024), limits(12_000, 0, 2, 512)],
    [limits(2_000, 0, 2, 512), limits(2_000, 0, 2, 256)],
];

/// The longest side a character's map may store on mobile, whatever its role (spec §3.4's part budget):
/// past it, `uncapped-map`.
pub const MOBILE_MAP: u32 = 1024;

/// One waived rule, with its reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waiver {
    pub rule: Rule,
    /// The cook it waives the rule on: every cook when `None`. Written only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cook: Option<Cook>,
    /// Why the source may break the rule: a sentence a reviewer can judge.
    pub why: String,
}

impl Waiver {
    /// Whether it covers a finding on `cook` (`None` for a rule that depends on no cook): one that names a
    /// cook covers that cook's findings alone.
    pub fn covers(&self, cook: Option<Cook>) -> bool {
        self.cook.is_none_or(|waived| cook == Some(waived))
    }
}

/// A rule of the check: see the table in the [module docs](self). Adding one, or changing what one finds or
/// says, bumps [`CHECKER`], since the asset index keeps the findings under it; a rule that reads more of a
/// source than `MeshFacts` or `Generated` keep changes those records, which the bump covers too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Rule {
    Triangles,
    Joints,
    Slots,
    MapSize,
    UncappedMap,
    DeviceSize,
    NonAsciiPath,
    MisplacedRole,
    UnboundSlot,
    VroidEyeLayer,
    VroidRegionLight,
    DuplicateSpringName,
    DuplicateTexture,
    UnmarkedExport,
    FbxSetName,
    FbxMaterialProperty,
    FbxSrgbIds,
    LodNames,
    Sheet,
    AtlasBudget,
    StaleWaiver,
    UnexplainedWaiver,
    FoliageDocument,
    IdleStrokes,
    ZoneDocument,
    CueGroup,
    Variant,
    TerrainDocument,
    VineOffFace,
    UncheckedMap,
    InputOutsideTree,
    OrphanedSidecar,
    MaterialDocument,
    GltfInstancing,
    FbxTransparencyTexture,
    TextureWrap,
    UnlitEmission,
}

impl Rule {
    /// The rule's name in reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Triangles => "triangles",
            Self::Joints => "joints",
            Self::Slots => "slots",
            Self::MapSize => "map-size",
            Self::UncappedMap => "uncapped-map",
            Self::DeviceSize => "device-size",
            Self::NonAsciiPath => "non-ascii-path",
            Self::MisplacedRole => "misplaced-role",
            Self::UnboundSlot => "unbound-slot",
            Self::VroidEyeLayer => "vroid-eye-layer",
            Self::VroidRegionLight => "vroid-region-light",
            Self::DuplicateSpringName => "duplicate-spring-name",
            Self::DuplicateTexture => "duplicate-texture",
            Self::UnmarkedExport => "unmarked-export",
            Self::FbxSetName => "fbx-set-name",
            Self::FbxMaterialProperty => "fbx-material-property",
            Self::FbxSrgbIds => "fbx-srgb-ids",
            Self::LodNames => "lod-names",
            Self::Sheet => "sheet",
            Self::AtlasBudget => "atlas-budget",
            Self::StaleWaiver => "stale-waiver",
            Self::UnexplainedWaiver => "unexplained-waiver",
            Self::FoliageDocument => "foliage-document",
            Self::IdleStrokes => "idle-strokes",
            Self::ZoneDocument => "zone-document",
            Self::CueGroup => "cue-group",
            Self::Variant => "variant",
            Self::TerrainDocument => "terrain-document",
            Self::VineOffFace => "vine-off-face",
            Self::UncheckedMap => "unchecked-map",
            Self::InputOutsideTree => "input-outside-tree",
            Self::OrphanedSidecar => "orphaned-sidecar",
            Self::MaterialDocument => "material-document",
            Self::GltfInstancing => "gltf-instancing",
            Self::FbxTransparencyTexture => "fbx-transparency-texture",
            Self::TextureWrap => "texture-wrap",
            Self::UnlitEmission => "unlit-emission",
        }
    }

    pub fn severity(self) -> Severity {
        match self {
            Self::UnboundSlot
            | Self::VroidEyeLayer
            | Self::VroidRegionLight
            | Self::DuplicateSpringName
            | Self::DuplicateTexture
            | Self::UnmarkedExport
            | Self::FbxSetName
            | Self::FbxMaterialProperty
            | Self::FbxSrgbIds
            | Self::LodNames
            | Self::VineOffFace
            | Self::IdleStrokes
            | Self::UncheckedMap
            | Self::InputOutsideTree
            | Self::OrphanedSidecar
            | Self::GltfInstancing
            | Self::FbxTransparencyTexture
            | Self::TextureWrap
            | Self::UnlitEmission => Severity::Warning,
            Self::Triangles
            | Self::Joints
            | Self::Slots
            | Self::MapSize
            | Self::UncappedMap
            | Self::DeviceSize
            | Self::NonAsciiPath
            | Self::MisplacedRole
            | Self::Sheet
            | Self::AtlasBudget
            | Self::StaleWaiver
            | Self::UnexplainedWaiver
            | Self::FoliageDocument
            | Self::ZoneDocument
            | Self::CueGroup
            | Self::Variant
            | Self::TerrainDocument
            | Self::MaterialDocument => Severity::Error,
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Whether an unwaived finding fails the check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// A waiver a cooked source's sidecar holds that covers a cook, as that cook lists it
/// ([`CookReport::waivers`](crate::cook::CookReport::waivers)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waived {
    pub source: PathBuf,
    pub rule: Rule,
    pub why: String,
}

/// Every waiver `assets`' sidecars hold that covers `cook`, in their order.
pub fn waivers(assets: &[SourceAsset], cook: Cook) -> Vec<Waived> {
    assets
        .iter()
        .flat_map(|asset| {
            let waive = asset.meta.budget.as_ref().map_or(&[][..], |budget| &budget.waive);
            waive.iter().filter(|waiver| waiver.covers(Some(cook))).map(|waiver| Waived {
                source: asset.path.clone(),
                rule: waiver.rule,
                why: waiver.why.clone(),
            })
        })
        .collect()
}

/// What a check found: see the [module docs](self).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// Each mesh judged at its role, by source.
    pub meshes: Vec<Judged>,
    /// How many maps anime character materials name, each held to `uncapped-map`.
    pub character_maps: u32,
    /// Every finding, waived ones too, by source, rule and cook.
    pub findings: Vec<Finding>,
}

impl Report {
    /// The findings that fail the check: errors no waiver covers.
    pub fn failures(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().filter(|finding| finding.fails())
    }

    /// Whether the check passes: no [`Self::failures`].
    pub fn passes(&self) -> bool {
        self.failures().next().is_none()
    }

    /// The findings of `rule` about `source` (a path under the root, `/` between its parts).
    pub fn of<'a>(&'a self, source: &'a str, rule: Rule) -> impl Iterator<Item = &'a Finding> {
        self.findings.iter().filter(move |finding| finding.source == source && finding.rule == rule)
    }
}

/// A mesh measured against its role's row.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Judged {
    pub source: String,
    #[serde(serialize_with = "role_name")]
    pub role: Role,
    /// Desktop, then mobile.
    pub cooks: Vec<Measured>,
}

/// A role mesh on one cook, with its row.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Measured {
    #[serde(serialize_with = "cook_name")]
    pub cook: Cook,
    pub triangles: u32,
    pub joints: u32,
    pub slots: u32,
    /// The longest side of its largest map (0 with none).
    pub map: u32,
    pub limits: Limits,
}

/// One thing a rule found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// The source it's about, under the root, with `/` between its parts: the one whose sidecar may waive it.
    pub source: String,
    #[serde(serialize_with = "rule_name")]
    pub rule: Rule,
    pub severity: Severity,
    /// The cook it was found on, for the rules that depend on one.
    #[serde(serialize_with = "optional_cook_name")]
    pub cook: Option<Cook>,
    pub message: String,
    /// The waiver's reason, if the source's sidecar waives the rule.
    pub waived: Option<String>,
    /// Whether `waived` is a variant's base's waiver (M6 C9), which the variant's own sidecar then needn't
    /// repeat: a repeat waives nothing, so it's stale.
    #[serde(skip)]
    pub inherited: bool,
}

impl Finding {
    /// Whether it fails the check: an error with no waiver.
    pub fn fails(&self) -> bool {
        self.severity == Severity::Error && self.waived.is_none()
    }
}

fn role_name<S: Serializer>(role: &Role, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(role.name())
}

fn rule_name<S: Serializer>(rule: &Rule, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(rule.name())
}

fn cook_name<S: Serializer>(cook: &Cook, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(cook.name())
}

fn optional_cook_name<S: Serializer>(cook: &Option<Cook>, serializer: S) -> Result<S::Ok, S::Error> {
    match cook {
        Some(cook) => serializer.serialize_some(cook.name()),
        None => serializer.serialize_none(),
    }
}

/// A check that couldn't be made: its tree doesn't resolve, or a source it reads doesn't read or cook.
#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    #[error("checking {}", path.display())]
    Cook {
        path: PathBuf,
        #[source]
        source: Box<CookError>,
    },
    #[error("checking {}: failed to read it", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("checking {}: {why}", path.display())]
    Invalid { path: PathBuf, why: String },
    #[error(transparent)]
    Cache(#[from] CacheError),
}

/// Checks the source tree under `root`, as a locked cook resolves it, by every rule: see the
/// [module docs](self). It reads the tree's files alone, and writes and caches nothing.
pub fn check(root: &Path) -> Result<Report, CheckError> {
    let files = Sources::default();
    let resolved = cook::resolve_tree(root, &files)
        .map_err(|source| CheckError::Cook { path: root.to_owned(), source: Box::new(source) })?;
    let (mut report, _) = check_resolved(root, &resolved.assets, &files, None)?;
    note_orphans(root, &resolved.orphaned, &mut report);
    Ok(report)
}

// A cook reports missing sources separately. Their sidecars have no asset to index or waive a rule on.
fn note_orphans(root: &Path, orphaned: &[PathBuf], report: &mut Report) {
    if !orphaned.is_empty() {
        let rule = Rule::OrphanedSidecar;
        report.findings.extend(orphaned.iter().map(|path| Finding {
            source: audit::relative(path, root),
            rule,
            severity: rule.severity(),
            cook: None,
            message: "this sidecar has no source. Move it beside its source or delete it".to_owned(),
            waived: None,
            inherited: false,
        }));
        // Stable so a source's findings keep their rule and cook order.
        report.findings.sort_by(|a, b| a.source.cmp(&b.source));
    }
}

/// A successful scratch cook already made this target's role meshes. Reuse only outputs
/// that still match that cook. A missing or changed output falls back to the source.
pub(crate) fn after_cook(
    root: &Path,
    cook: Cook,
    cooked: &cook::CookReport,
) -> Result<(Report, Work), CheckError> {
    let wanted: HashSet<_> = cooked
        .resolved
        .iter()
        .filter(|asset| {
            asset.meta.cook
                && asset.meta.importer.mesh().is_some()
                && (asset.meta.budget.as_ref().and_then(|budget| budget.role).is_some()
                    || (cook == Cook::Desktop && matches!(asset.meta.importer, ImportSettings::Vrm(_))))
        })
        .map(|asset| asset.meta.id)
        .collect();
    let mut facts = HashMap::new();
    for asset in cooked.assets.iter().filter(|asset| wanted.contains(&asset.id)) {
        if let Ok(bytes) = cook::read_cooked(asset)
            && blake3::hash(&bytes) == asset.output_hash
            && let Ok(mesh) = Mesh::from_cooked(&bytes)
        {
            facts.insert((asset.id, cook as u8), MeshFacts::of(&mesh));
        }
    }
    let (mut report, work) = check_with_facts(root, &cooked.resolved, &cooked.sources, None, facts)?;
    note_orphans(root, &cooked.orphaned_sidecars, &mut report);
    Ok((report, work))
}

/// [`check()`], of the tree under `root` as `resolved` already says it resolves, read through `files`: what a cook's
/// asset index records ([`crate::index`]). Beside a cook (`kept`), what it measures of each source is kept in the cache
/// under that source's cook key, and taken from it ([module docs](self)); [`Work`] says which.
pub fn check_resolved(
    root: &Path,
    resolved: &[SourceAsset],
    files: &Sources,
    kept: Option<Kept<'_>>,
) -> Result<(Report, Work), CheckError> {
    check_with_facts(root, resolved, files, kept, HashMap::new())
}

fn check_with_facts(
    root: &Path,
    resolved: &[SourceAsset],
    files: &Sources,
    kept: Option<Kept<'_>>,
    facts: HashMap<(AssetId, u8), MeshFacts>,
) -> Result<(Report, Work), CheckError> {
    let assets: Vec<&SourceAsset> = resolved.iter().filter(|asset| asset.meta.cook).collect();
    let by_id: HashMap<AssetId, &SourceAsset> = assets.iter().map(|asset| (asset.meta.id, *asset)).collect();
    let mut check = Checker {
        root,
        by_id: &by_id,
        files,
        kept,
        materials: HashMap::new(),
        maps: HashMap::new(),
        facts,
        findings: Vec::new(),
        work: Work::default(),
    };

    for asset in &assets {
        check.path(asset);
    }
    let character_maps = check.character_maps(&assets)?;
    check.device_sizes(&assets)?;
    check.inputs_outside(&assets)?;
    let mut meshes = Vec::new();
    // The bases some variant names, whose cooks and figures the variants are judged over: kept for those alone.
    let variants: Vec<&SourceAsset> = assets
        .iter()
        .copied()
        .filter(|asset| matches!(asset.meta.importer, ImportSettings::Variant(_)))
        .collect();
    let bases: HashSet<AssetId> = variants
        .iter()
        .filter_map(|asset| read(asset, files).ok().and_then(|bytes| variant::read(&bytes).ok()))
        .map(|document| document.base)
        .collect();
    let mut role_meshes: HashMap<AssetId, ([MeshFacts; 2], Judged)> = HashMap::new();
    for asset in &assets {
        let role = asset.meta.budget.as_ref().and_then(|budget| budget.role);
        let Some(settings) = asset.meta.importer.mesh() else {
            if role.is_some() {
                let message = "a role is a mesh's, and this source isn't one: it has no triangles or joints to \
                               judge, so remove `budget.role` from its sidecar";
                check.find(asset, Rule::MisplacedRole, None, message.to_owned());
            }
            continue;
        };
        let vrm = match &asset.meta.importer {
            ImportSettings::Vrm(settings) => Some(settings),
            _ => None,
        };
        if matches!(asset.meta.importer, ImportSettings::Gltf(_)) {
            check.addon_mark(asset);
        }
        if matches!(asset.meta.importer, ImportSettings::Gltf(_) | ImportSettings::Vrm(_)) {
            check.gltf_instancing(asset);
            check.texture_wraps(asset);
        }
        if matches!(asset.meta.importer, ImportSettings::Fbx(_)) {
            check.fbx_set_names(asset);
        }
        if matches!(asset.meta.importer, ImportSettings::Gltf(_) | ImportSettings::Fbx(_)) {
            check.lod_names(asset, settings.lods.is_authored());
        }
        if role.is_none() && vrm.is_none() {
            continue;
        }
        if check.invalid_merge(settings) {
            continue;
        }
        let desktop = check.cook(asset, Cook::Desktop)?;
        let judged = match role {
            Some(role) => {
                let mobile = check.cook(asset, Cook::Mobile)?;
                let judged = check.judge(asset, role, &settings.materials, [&desktop, &mobile])?;
                meshes.push(judged.clone());
                check.unbound_slots(asset, &desktop);
                Some((mobile, judged))
            }
            None => None,
        };
        if let Some(settings) = vrm {
            check.vroid_names(asset, &desktop);
            check.vrm_rig(asset, settings)?;
        }
        if let Some((mobile, judged)) = judged
            && bases.contains(&asset.meta.id)
        {
            role_meshes.insert(asset.meta.id, ([desktop, mobile], judged));
        }
    }
    for asset in variants {
        meshes.extend(check.variant(asset, &role_meshes)?);
    }
    check.duplicate_textures(&assets)?;
    check.sheets(&assets)?;
    check.foliage_documents(&assets)?;
    check.zone_documents(&assets)?;
    check.terrain_documents(&assets)?;
    check.wall_vines(&assets)?;
    check.cue_groups(&assets)?;
    let Checker { mut findings, work, .. } = check;
    waive(&assets, root, &mut findings);
    findings.sort_by(|a, b| {
        (&a.source, a.rule, a.cook.map(|cook| cook as u8)).cmp(&(
            &b.source,
            b.rule,
            b.cook.map(|cook| cook as u8),
        ))
    });
    meshes.sort_by(|a, b| a.source.cmp(&b.source));
    Ok((Report { meshes, character_maps, findings }, work))
}

/// What the check reads of a mesh's cook, as the cache keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MeshFacts {
    /// LOD0's, as the cook stores it.
    triangles: u32,
    /// The skin's, secondary joints included; 0 without one.
    joints: u32,
    /// Each material slot after merges, by name, and whether a material document is bound to it.
    slots: Vec<(String, bool)>,
    /// LOD0's triangles of each slot, in `slots`' order: what a variant (M6 C9) that hides a slot draws less.
    slot_triangles: Vec<u32>,
}

/// What a mesh draws on one cook, as a row judges it.
#[derive(Clone, Copy, Debug)]
struct Counts {
    /// At LOD0.
    triangles: u32,
    joints: u32,
    /// After merges.
    slots: u32,
}

impl Counts {
    /// `mesh`'s, but for the slots `hidden` (indices), which draw nothing.
    fn of(mesh: &MeshFacts, hidden: &[u32]) -> Self {
        let less: u32 = hidden.iter().filter_map(|&slot| mesh.slot_triangles.get(slot as usize)).sum();
        Self {
            triangles: mesh.triangles - less,
            joints: mesh.joints,
            slots: (mesh.slots.len() - hidden.len()) as u32,
        }
    }
}

impl MeshFacts {
    fn of(mesh: &Mesh) -> Self {
        Self {
            triangles: mesh
                .lods
                .first()
                .map_or(0, |lod| lod.submeshes.iter().map(|submesh| submesh.index_count / 3).sum()),
            joints: mesh.skin.as_ref().map_or(0, |skin| skin.joint_count),
            slots: mesh
                .materials
                .iter()
                .map(|slot| (slot.name.to_string(), !matches!(slot.material, SlotMaterial::Embedded(_))))
                .collect(),
            slot_triangles: (0..mesh.materials.len() as u32)
                .map(|slot| {
                    let lod = mesh.lods.first();
                    let of_slot = lod.into_iter().flat_map(|lod| &lod.submeshes);
                    of_slot
                        .filter(|submesh| submesh.material == slot)
                        .map(|submesh| submesh.index_count / 3)
                        .sum()
                })
                .collect(),
        }
    }

    /// The slots no material document is bound to, which draw what their importer made.
    fn unbound(&self) -> impl Iterator<Item = &str> {
        self.slots.iter().filter(|(_, bound)| !bound).map(|(name, _)| name.as_str())
    }
}

struct MaterialFacts {
    maps: Vec<AssetId>,
    foliage: bool,
    /// An anime character material whose every region's emission is black.
    unlit: bool,
}

/// What the check reads of a VRM's rig, as the cache keeps it.
#[derive(Serialize, Deserialize)]
struct RigFacts {
    /// Each name more than one spring chain has, with how many have it.
    shared_springs: Vec<(String, u32)>,
    emission: Vec<vrm::EmissionBind>,
}

/// A generated map's size and class, as the cache keeps it.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Generated {
    width: u32,
    height: u32,
    class: TextureClass,
}

/// A key's input that is another file or asset, as the check's keys encode a [`Dependency`].
#[derive(Serialize)]
enum Input<'a> {
    File(&'a str, [u8; blake3::OUT_LEN]),
    Asset(AssetId, CacheKey),
}

impl<'a> From<&'a Dependency> for Input<'a> {
    fn from(dependency: &'a Dependency) -> Self {
        match dependency {
            Dependency::File { path, hash } => Self::File(path, *hash.as_bytes()),
            Dependency::Asset { id, key } => Self::Asset(*id, *key),
        }
    }
}

/// A cook's stored size, or the texture cooker's reason it has none.
type Planned = Result<(u32, u32), TextureError>;

/// The record `key` holds in `cache`, or `make`'s, kept there; `counted` counts which. With no key, `make`'s.
fn kept<R: Serialize + DeserializeOwned>(
    kept: Option<(&Cache, CacheKey)>,
    counted: &mut Counted,
    make: impl FnOnce() -> Result<R, CheckError>,
) -> Result<R, CheckError> {
    if let Some((cache, key)) = kept
        && let Some(bytes) = cache.get(&key)?
        && let Ok(record) = sapphire_serialize::postcard::from_bytes(&bytes)
    {
        counted.kept += 1;
        return Ok(record);
    }
    let record = make()?;
    counted.anew += 1;
    if let Some((cache, key)) = kept {
        let bytes =
            sapphire_serialize::postcard::to_allocvec(&record).expect("a check's record always encodes");
        cache.put(&key, &bytes)?;
    }
    Ok(record)
}

/// The size a map stores on each cook, under its sidecar's cap, as the texture cooker plans it: desktop, then
/// mobile ([`Cook::ALL`]'s order).
#[derive(Clone, Copy)]
struct MapShape([(u32, u32); 2]);

impl MapShape {
    /// The size `cook` stores.
    fn cooked(&self, cook: Cook) -> (u32, u32) {
        self.0[cook as usize]
    }
}

/// A check under way: the tree's cooked sources by ID, the cook it keeps its measurements beside, each map's
/// shape once read, what's been found and what it measured.
struct Checker<'a> {
    root: &'a Path,
    by_id: &'a HashMap<AssetId, &'a SourceAsset>,
    /// The cook's reads, or the check's own.
    files: &'a Sources,
    kept: Option<Kept<'a>>,
    /// Every material read once. None means its diagnostic has already been recorded.
    materials: HashMap<AssetId, Option<MaterialFacts>>,
    maps: HashMap<AssetId, Option<MapShape>>,
    /// Each mesh's facts on a cook once measured, by its ID and the cook: a variants' shared attachment (M6 C9)
    /// is measured once a run, kept or not.
    facts: HashMap<(AssetId, u8), MeshFacts>,
    findings: Vec<Finding>,
    work: Work,
}

impl<'a> Checker<'a> {
    fn name(&self, path: &Path) -> String {
        audit::relative(path, self.root)
    }

    /// Where what the check measures of `source` as `part` is kept, keyed by `inputs` besides its cook key:
    /// nowhere beside no cook, or for a source the cook made no asset of.
    fn key(
        &self,
        source: &SourceAsset,
        part: &str,
        inputs: &impl Serialize,
    ) -> Option<(&'a Cache, CacheKey)> {
        let kept = self.kept?;
        let own = kept.keys.get(&source.meta.id)?;
        Some((kept.cache, CacheKey::check(CHECKER, part, &(kept.cook.name(), own, inputs))))
    }

    fn find(&mut self, asset: &SourceAsset, rule: Rule, cook: Option<Cook>, message: String) {
        let source = self.name(&asset.path);
        let severity = rule.severity();
        self.findings.push(Finding { source, rule, severity, cook, message, waived: None, inherited: false });
    }

    /// `non-ascii-path`.
    fn path(&mut self, asset: &SourceAsset) {
        let name = self.name(&asset.path);
        if let Some(part) = name.split('/').find(|part| !part.is_ascii()) {
            self.find(
                asset,
                Rule::NonAsciiPath,
                None,
                format!(
                    "\"{part}\" isn't ASCII: file systems store such names in different forms, so a checkout \
                     elsewhere can spell another file; rename it in ASCII"
                ),
            );
        }
    }

    /// The shape of the map `id`, or `None` for an ID that isn't a map source of the tree (which its
    /// material's cook refuses).
    fn shape(&mut self, id: AssetId) -> Result<Option<MapShape>, CheckError> {
        if let Some(shape) = self.maps.get(&id) {
            return Ok(*shape);
        }
        let shape = match self.by_id.get(&id) {
            Some(source) => self.map_shape(source)?,
            None => None,
        };
        self.maps.insert(id, shape);
        Ok(shape)
    }

    /// The shape of the map `source` cooks to, or `None` for a source that isn't a map: a generated map's
    /// size is kept beside a cook. A cook that can't store it within what its devices load, or whose `max_size`
    /// asks for more than that, is `device-size`'s; that cook's shape is then the source's own size.
    fn map_shape(&mut self, source: &SourceAsset) -> Result<Option<MapShape>, CheckError> {
        let path = &source.path;
        let invalid = |why: String| CheckError::Invalid { path: path.clone(), why };
        let files = self.files;
        let read =
            || files.bytes(path).map_err(|error| CheckError::Read { path: path.clone(), source: error });
        // Each cook's size, or the texture cooker's reason it has none.
        let (max_size, planned): (MaxSize, Vec<Planned>) = match &source.meta.importer {
            ImportSettings::Texture(settings) => {
                let format =
                    SourceFormat::from_path(path).ok_or_else(|| invalid("not an image".to_owned()))?;
                let (width, height) = header_size(&read()?, format)
                    .ok_or_else(|| invalid("its header doesn't read".to_owned()))?;
                let planned = Cook::ALL.map(|cook| texture::cooked_size(settings, cook, width, height));
                (settings.max_size, planned.into())
            }
            ImportSettings::ProceduralTexture(settings) => {
                let bytes = read()?;
                let mut planned = Vec::with_capacity(Cook::ALL.len());
                for cook in Cook::ALL {
                    planned.push(match procedural::cooked_size(&bytes, settings, cook) {
                        Ok(size) => Ok(size),
                        Err(ProceduralError::Texture(error)) => Err(*error),
                        Err(error) => return Err(invalid(error.to_string())),
                    });
                }
                (settings.max_size, planned)
            }
            // A generated map is the size of what it's generated from.
            ImportSettings::CharacterMap(map, max_size) => {
                let key = self.key(source, "map", &());
                let Generated { width, height, class } = kept(key, &mut self.work.maps, || {
                    let ([width, height], class) = character_maps::measure(path, &read()?, map, files)
                        .map_err(|error| invalid(error.to_string()))?;
                    Ok(Generated { width, height, class })
                })?;
                let settings = TextureSettings { class, max_size: *max_size };
                let planned = Cook::ALL.map(|cook| texture::cooked_size(&settings, cook, width, height));
                (*max_size, planned.into())
            }
            _ => return Ok(None),
        };
        let mut sizes = [(0, 0); 2];
        for (cook, planned) in Cook::ALL.into_iter().zip(planned) {
            let limit = texture::stored_limit(cook);
            if let Some(cap) = max_size.of(cook).filter(|cap| cap.get() > limit) {
                let field = cap_field(&source.meta.importer, cook, limit);
                let message = format!(
                    "its sidecar asks the {cook} cook for {cap} a side, over {limit}, the most every GPU it's for \
                     loads: the cook stores at most {limit} whatever it says, so cap it at {limit} or less ({field})"
                );
                self.find(source, Rule::DeviceSize, Some(cook), message);
            }
            sizes[cook as usize] = match planned {
                Ok(size) => size,
                // What it would store, could the cook's devices load it.
                Err(error @ TextureError::OverLimit { width, height, .. }) => {
                    self.find(source, Rule::DeviceSize, Some(cook), error.to_string());
                    (width, height)
                }
                Err(error) => return Err(invalid(error.to_string())),
            };
        }
        Ok(Some(MapShape(sizes)))
    }

    /// `device-size`, over every map of the tree, which [`Self::map_shape`] finds as it reads each.
    fn device_sizes(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        for asset in assets {
            self.shape(asset.meta.id)?;
        }
        Ok(())
    }

    /// `input-outside-tree`: each image a map document names that `..` takes out of the tree checked. It cooks
    /// here, where the file is, and on no checkout of the tree alone.
    fn inputs_outside(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        for asset in assets {
            let ImportSettings::CharacterMap(settings, _) = &asset.meta.importer else { continue };
            // A document that doesn't read is its cook's to refuse.
            let Ok(inputs) = character_maps::inputs(settings.kind(), &read(asset, self.files)?) else {
                continue;
            };
            for input in inputs {
                let Ok(resolved) = character_maps::resolve_input(&asset.path, &input) else { continue };
                // Under the root with no `..` left: a root of `.` keeps the `..` that leaves it.
                let inside = resolved.strip_prefix(self.root).is_ok_and(|under| {
                    !under.components().any(|component| component == std::path::Component::ParentDir)
                });
                if !inside {
                    let message = format!(
                        "it names {input:?}, outside the tree checked: if that is the content root, a checkout \
                         hasn't the image, so move it in, beside the document; if not, check the content root"
                    );
                    self.find(asset, Rule::InputOutsideTree, None, message);
                }
            }
        }
        Ok(())
    }

    /// `uncapped-map`, over every map an anime character material names; returns how many there are.
    fn character_maps(&mut self, assets: &[&SourceAsset]) -> Result<u32, CheckError> {
        let mut maps: Vec<AssetId> = Vec::new();
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Material(_)))
        {
            let document = match material::read(&read(asset, self.files)?) {
                Ok(document) => document,
                Err(error) => {
                    self.find(asset, Rule::MaterialDocument, None, error.to_string());
                    self.materials.insert(asset.meta.id, None);
                    continue;
                }
            };
            let facts = MaterialFacts {
                maps: document.textures().into_iter().flatten().collect(),
                foliage: matches!(document, AnyMaterialDocument::Foliage(_)),
                unlit: match &document {
                    AnyMaterialDocument::AnimeCharacter(material) => !vrm::draws_emission(material),
                    _ => false,
                },
            };
            if let AnyMaterialDocument::AnimeCharacter(_) = document {
                for &id in &facts.maps {
                    if !maps.contains(&id) {
                        maps.push(id);
                    }
                }
            }
            self.materials.insert(asset.meta.id, Some(facts));
        }
        let mut count = 0;
        for id in maps {
            let Some(shape) = self.shape(id)? else { continue };
            count += 1;
            let map = self.by_id[&id];
            let (width, height) = shape.cooked(Cook::Mobile);
            if width.max(height) > MOBILE_MAP {
                self.find(
                    map,
                    Rule::UncappedMap,
                    Some(Cook::Mobile),
                    format!(
                        "a character's map, it stores {width} × {height} on mobile, over {MOBILE_MAP} a side: \
                         cap it in its sidecar ({})",
                        cap_field(&map.meta.importer, Cook::Mobile, MOBILE_MAP)
                    ),
                );
            }
        }
        Ok(count)
    }

    /// `sheet` and `atlas-budget`: each sheet's document, by field, and its painting's size; then each effects
    /// library's sheets, which must be the tree's, against its atlas's budget on each cook.
    fn sheets(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        let mut frames: HashMap<AssetId, u32> = HashMap::new();
        for asset in
            assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::EffectSheet(_)))
        {
            let document = match EffectSheetDocument::read(&read(asset, self.files)?) {
                Ok(document) => document,
                Err(error) => {
                    self.find(asset, Rule::Sheet, None, error.to_string());
                    continue;
                }
            };
            let image = document.image_path(&asset.path);
            let size = self
                .files
                .bytes(&image)
                .ok()
                .and_then(|bytes| header_size(&bytes, SourceFormat::from_path(&image)?));
            let grid = (document.columns * LAYER_SIZE, document.rows * LAYER_SIZE);
            match size {
                None => {
                    let message = format!("`image`: its painting, {}, doesn't read as a PNG", document.image);
                    self.find(asset, Rule::Sheet, None, message);
                }
                Some(size) if size != grid => {
                    let message = format!(
                        "`image`: its painting is {} × {}, and a grid of {} × {} frames of {LAYER_SIZE} needs {} × {}",
                        size.0, size.1, document.columns, document.rows, grid.0, grid.1
                    );
                    self.find(asset, Rule::Sheet, None, message);
                }
                Some(_) => {
                    frames.insert(asset.meta.id, document.frames);
                }
            }
        }
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Effects(_))) {
            let library = match effects::read(&read(asset, self.files)?) {
                Ok(library) => library,
                Err(error) => {
                    let message =
                        format!("the library doesn't read, so its sheets can't be checked: {error}");
                    self.find(asset, Rule::Sheet, None, message);
                    continue;
                }
            };
            let mut layers = 0;
            for effects::NamedSheet { emitter, field, sheet: id } in effects::named_sheets(&library) {
                let sheet = self
                    .by_id
                    .get(&id)
                    .filter(|sheet| matches!(sheet.meta.importer, ImportSettings::EffectSheet(_)));
                match sheet {
                    None => {
                        let message = format!(
                            "`{field}`: `{emitter}` names {id} as its sheet, and it's no sheet of the tree"
                        );
                        self.find(asset, Rule::Sheet, None, message);
                    }
                    Some(_) => layers += u64::from(frames.get(&id).copied().unwrap_or_default()),
                }
            }
            for (cook, budget) in [(Cook::Desktop, ATLAS_BUDGET_DESKTOP), (Cook::Mobile, ATLAS_BUDGET_MOBILE)]
            {
                let bytes = atlas_bytes(layers);
                if layers > u64::from(ATLAS_MAX_LAYERS) {
                    let message = format!(
                        "its sheets' {layers} frames are more layers than one atlas has on a device \
                         ({ATLAS_MAX_LAYERS}): name fewer sheets or frames, or split the library"
                    );
                    self.find(asset, Rule::AtlasBudget, Some(cook), message);
                } else if bytes > budget {
                    let message = format!(
                        "its sheets' {layers} frames take {:.1} MiB of atlas at {LAYER_SIZE}² with their chains, \
                         over the {} cook's {} MiB: name fewer sheets or frames, or split the library",
                        bytes as f64 / f64::from(1 << 20),
                        cook.name(),
                        budget >> 20
                    );
                    self.find(asset, Rule::AtlasBudget, Some(cook), message);
                }
            }
        }
        Ok(())
    }

    /// Only a merge reads material documents while measuring the mesh itself.
    fn invalid_merge(&self, settings: &crate::meta::MeshSettings) -> bool {
        settings
            .merge
            .iter()
            .flat_map(|group| &group.slots)
            .filter_map(|slot| settings.materials.get(slot))
            .any(|id| matches!(self.materials.get(id), Some(None)))
    }

    /// What the check reads of `asset`'s mesh as `cook` would cook it in this tree, kept beside a cook under
    /// its cook key and its merge groups' inputs on `cook`: the one input of `cook`'s mesh that another cook's
    /// key may not hold, since a group may merge on one cook alone.
    fn cook(&mut self, asset: &SourceAsset, cook: Cook) -> Result<MeshFacts, CheckError> {
        if let Some(facts) = self.facts.get(&(asset.meta.id, cook as u8)) {
            return Ok(facts.clone());
        }
        let facts = self.measure(asset, cook)?;
        self.facts.insert((asset.meta.id, cook as u8), facts.clone());
        Ok(facts)
    }

    /// [`Self::cook`] the first time a run asks for `asset` on `cook`.
    fn measure(&mut self, asset: &SourceAsset, cook: Cook) -> Result<MeshFacts, CheckError> {
        let by_id = self.by_id;
        let files = self.files;
        let lookup = |id| by_id.get(&id).map(|asset| HeldSource { asset, files });
        let cook_error = |source| CheckError::Cook { path: asset.path.clone(), source: Box::new(source) };
        let settings = asset.meta.importer.mesh().expect("the check cooks mesh sources alone");
        let mut merged = Vec::new();
        if self.kept.is_some() && merge::merges(settings, cook) {
            let merge_error =
                |source| cook_error(CookError::Merge { path: asset.path.clone(), source: Box::new(source) });
            for plan in merge::plan(settings, cook, &lookup).map_err(merge_error)? {
                merged.extend(plan.dependencies(&lookup).map_err(merge_error)?);
            }
        }
        let merged: Vec<Input<'_>> = merged.iter().map(Input::from).collect();
        // The mesh's key holds its owner's skeleton key for the cook we ran beside. The other
        // cook can have a different cut, even when only that cap changed.
        let cap = asset.meta.importer.shared_rig().and_then(|id| {
            let ImportSettings::Vrm(settings) = &by_id.get(&id)?.meta.importer else { return None };
            settings.joints.of(cook)
        });
        let key = self.key(asset, "mesh", &(cook.name(), cap, merged));
        kept(key, &mut self.work.meshes, || {
            let mesh = cook::cook_mesh_of(asset, &lookup, cook, files).map_err(cook_error)?;
            Ok(MeshFacts::of(&mesh))
        })
    }

    /// Every map the materials `materials` name, each once, in their order; an ID that's no material document of
    /// the tree names none.
    ///
    /// A material or map that isn't in the tree checked (a check of a subfolder, its bindings outside it) is
    /// judged by no rule: one `unchecked-map` warning on `asset` names them all, so a pass isn't taken for one.
    fn maps_of<'m>(
        &mut self,
        asset: &SourceAsset,
        materials: impl IntoIterator<Item = &'m AssetId>,
    ) -> Vec<AssetId> {
        let mut maps: Vec<AssetId> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        for id in materials {
            if !self.by_id.contains_key(id) {
                let entry = format!("material {id}");
                if !skipped.contains(&entry) {
                    skipped.push(entry);
                }
                continue;
            }
            let Some(Some(material)) = self.materials.get(id) else { continue };
            for &map in &material.maps {
                if !self.by_id.contains_key(&map) {
                    let entry = format!("map {map}");
                    if !skipped.contains(&entry) {
                        skipped.push(entry);
                    }
                } else if !maps.contains(&map) {
                    maps.push(map);
                }
            }
        }
        if !skipped.is_empty() {
            let message = format!(
                "{} aren't cooked sources of the tree checked (outside it, missing, or `cook: false`), so `map-size` \
                 judged none of them: check the content root, or bind a source that cooks",
                skipped.join(", ")
            );
            self.find(asset, Rule::UncheckedMap, None, message);
        }
        maps
    }

    /// `triangles`, `joints`, `slots` and `map-size`: the mesh against its role's row on each cook.
    fn judge(
        &mut self,
        asset: &SourceAsset,
        role: Role,
        bindings: &BTreeMap<String, AssetId>,
        meshes: [&MeshFacts; 2],
    ) -> Result<Judged, CheckError> {
        let maps = self.maps_of(asset, bindings.values());
        self.judge_counts(asset, role, &maps, meshes.map(|mesh| Counts::of(mesh, &[])))
    }

    /// [`Self::judge`], of what's drawn as `counts` says on each cook, with `maps`.
    fn judge_counts(
        &mut self,
        asset: &SourceAsset,
        role: Role,
        maps: &[AssetId],
        counts: [Counts; 2],
    ) -> Result<Judged, CheckError> {
        let mut cooks = Vec::with_capacity(2);
        for (cook, Counts { triangles, joints, slots }) in Cook::ALL.into_iter().zip(counts) {
            let limits = role.limits(cook);
            let role_name = role.name();
            let mut largest = 0;
            for &id in maps {
                let Some(shape) = self.shape(id)? else { continue };
                let (width, height) = shape.cooked(cook);
                largest = largest.max(width.max(height));
                if width.max(height) > limits.map {
                    let source = self.by_id[&id];
                    let map = self.name(&source.path);
                    let field = cap_field(&source.meta.importer, cook, limits.map);
                    self.find(
                        asset,
                        Rule::MapSize,
                        Some(cook),
                        format!(
                            "{map} stores {width} × {height}, over the {role_name} row's {} a side: cap it in \
                             {map}'s sidecar ({field}), or waive it in this model's",
                            limits.map
                        ),
                    );
                }
            }
            let vrm = matches!(asset.meta.importer, ImportSettings::Vrm(_));
            for (rule, found, limit) in [
                (Rule::Triangles, triangles, limits.triangles),
                (Rule::Joints, joints, limits.joints),
                (Rule::Slots, slots, limits.slots),
            ] {
                if found > limit {
                    let message = match rule {
                        Rule::Triangles => {
                            let fewer = match cook {
                                Cook::Desktop => "reduce the model's triangles",
                                Cook::Mobile => {
                                    "skip another level on the phones (its sidecar's `lods`' \
                                                 `mobile_skip`), reduce the model's triangles"
                                }
                            };
                            format!(
                                "{found} triangles at LOD0, over the {role_name} row's {limit}: {fewer}, or waive \
                                 it (its sidecar's `budget`, `waive: [(rule: Triangles, …)]`)"
                            )
                        }
                        Rule::Joints => {
                            let cut = format!("`joints: {}`", capped(cook, limit, "…"));
                            let fewer = if vrm {
                                format!(
                                    "cut its deepest spring-chain joints with {cut} in its sidecar's `Vrm((…))`"
                                )
                            } else {
                                format!("reduce the skin's joints (a VRM's sidecar cuts them with {cut})")
                            };
                            format!(
                                "{found} joints, over the {role_name} row's {limit}: {fewer}, or waive it"
                            )
                        }
                        _ => format!(
                            "{found} material slots after merges, over the {role_name} row's {limit}: merge slots \
                             in its sidecar's `merge`, or waive it"
                        ),
                    };
                    self.find(asset, rule, Some(cook), message);
                }
            }
            cooks.push(Measured { cook, triangles, joints, slots, map: largest, limits });
        }
        Ok(Judged { source: self.name(&asset.path), role, cooks })
    }

    /// `variant`, and the worn result of the variant `asset` against its base's role on each cook (see the
    /// [module docs](self#variants)): `None` for a variant whose base has no role, or that doesn't resolve.
    fn variant(
        &mut self,
        asset: &SourceAsset,
        role_meshes: &HashMap<AssetId, ([MeshFacts; 2], Judged)>,
    ) -> Result<Option<Judged>, CheckError> {
        let document = match variant::read(&read(asset, self.files)?) {
            Ok(document) => document,
            Err(error) => {
                self.find(asset, Rule::Variant, None, format!("the variant doesn't read: {error}"));
                return Ok(None);
            }
        };
        let by_id = self.by_id;
        let Some(base) = by_id.get(&document.base).filter(|base| base.meta.importer.mesh().is_some()) else {
            let message = format!("`base`: {} is no mesh source of this tree", document.base);
            self.find(asset, Rule::Variant, None, message);
            return Ok(None);
        };
        let (Some((meshes, base_judged)), Some(role)) =
            (role_meshes.get(&base.meta.id), base.meta.budget.as_ref().and_then(|budget| budget.role))
        else {
            return Ok(None);
        };
        let base_name =
            base.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let settings = base.meta.importer.mesh().expect("a mesh source");
        let (bindings, merge) = (&settings.materials, &settings.merge);
        let mut counts = Vec::with_capacity(2);
        let mut drawn: Vec<AssetId> = Vec::new();
        for (cook, mesh) in Cook::ALL.into_iter().zip(meshes) {
            let names = mesh.slots.iter().map(|(name, _)| name.as_str());
            let hidden = match variant::slots(&document, &base_name, names, merge) {
                Ok((_, hidden)) => hidden,
                Err(error) => {
                    self.find(asset, Rule::Variant, Some(cook), error.to_string());
                    return Ok(None);
                }
            };
            let mut worn = Counts::of(mesh, &hidden);
            for (index, (slot, _)) in mesh.slots.iter().enumerate() {
                if hidden.contains(&(index as u32)) {
                    continue;
                }
                if let Some(entry) = document.materials.iter().find(|entry| entry.slot == *slot) {
                    drawn.push(entry.material);
                    continue;
                }
                // A merge group's slot draws its members' maps in its atlas: the bindings the base is judged by.
                match merge.iter().find(|group| group.name == *slot && group.cooks.includes(cook)) {
                    Some(group) => drawn.extend(group.slots.iter().filter_map(|member| bindings.get(member))),
                    None => drawn.extend(bindings.get(slot)),
                }
            }
            for (index, part) in document.attached.iter().enumerate() {
                let Some(source) =
                    by_id.get(&part.mesh).filter(|source| source.meta.importer.mesh().is_some())
                else {
                    let message =
                        format!("`attached[{index}].mesh`: {} is no mesh source of this tree", part.mesh);
                    self.find(asset, Rule::Variant, Some(cook), message);
                    return Ok(None);
                };
                if self.invalid_merge(source.meta.importer.mesh().expect("a mesh source")) {
                    return Ok(None);
                }
                let attached = Counts::of(&self.cook(source, cook)?, &[]);
                worn.triangles += attached.triangles;
                worn.slots += attached.slots;
                drawn.extend(source.meta.importer.mesh().expect("a mesh source").materials.values().copied());
            }
            counts.push(worn);
        }
        let maps = self.maps_of(asset, &drawn);
        let counts: [Counts; 2] = counts.try_into().expect("a count a cook");
        let first = self.findings.len();
        let judged = self.judge_counts(asset, role, &maps, counts)?;
        // The base's waivers, for what the worn figure doesn't raise on that cook.
        let waivers = base.meta.budget.as_ref().map_or(&[][..], |budget| &budget.waive);
        for finding in &mut self.findings[first..] {
            let covers = |waiver: &&Waiver| waiver.rule == finding.rule && waiver.covers(finding.cook);
            let Some(waiver) = waivers.iter().find(covers) else { continue };
            let Some(cook) = finding.cook else { continue };
            let pick = |measured: &[Measured]| {
                let measured = measured.iter().find(|measured| measured.cook == cook)?;
                match finding.rule {
                    Rule::Triangles => Some(measured.triangles),
                    Rule::Joints => Some(measured.joints),
                    Rule::Slots => Some(measured.slots),
                    Rule::MapSize => Some(measured.map),
                    _ => None,
                }
            };
            if let (Some(worn), Some(base_figure)) = (pick(&judged.cooks), pick(&base_judged.cooks))
                && worn <= base_figure
            {
                finding.waived = Some(format!("the base's: {}", waiver.why));
                finding.inherited = true;
            }
        }
        Ok(Some(judged))
    }

    /// `unbound-slot`, on a role mesh's desktop cook.
    fn unbound_slots(&mut self, asset: &SourceAsset, mesh: &MeshFacts) {
        for slot in mesh.unbound() {
            self.find(
                asset,
                Rule::UnboundSlot,
                None,
                format!(
                    "slot \"{slot}\" draws the material its importer made: bind a material document to it in the \
                     sidecar's `materials`"
                ),
            );
        }
    }

    /// `unmarked-export`, on a glTF source, from its JSON document alone (a GLB's JSON chunk, not its
    /// buffers). A document that doesn't read is a finding of its own, by path: the cook refuses the file
    /// with the reason.
    fn addon_mark(&mut self, asset: &SourceAsset) {
        let export = gltf::read_json(&asset.path).and_then(|json| gltf::addon_export(&json));
        // Read in part, so held apart: a changed file is in the record, which the index asks before it's kept.
        let _ = self.files.hash(&asset.path);
        let message = match export {
            Ok(export) if export.outline_normals && export.version.is_none() => {
                "it authors `_OUTLINE_NORMAL` but carries no mark of the Sapphire Blender add-on (0.3.1 or later). \
                 If Blender's exporter wrote it without the add-on, or with the add-on before 0.3.1, its outline \
                 normals on a turned or scaled rig may be in another space than its normals: re-export it with \
                 the add-on"
                    .to_owned()
            }
            Ok(_) => return,
            Err(error) => format!("its mark can't be read: {}", crate::refusal::chain(&error).replace('\n', ": ")),
        };
        self.find(asset, Rule::UnmarkedExport, None, message);
    }

    /// `gltf-instancing`, on a glTF or VRM source, from its JSON document alone. A file that doesn't read, or that
    /// requires the extension, finds nothing here: the cook refuses it with the reason.
    fn gltf_instancing(&mut self, asset: &SourceAsset) {
        let dropped = gltf::read_json(&asset.path).and_then(|json| gltf::dropped_instances(&json));
        // Read in part, so held apart, as in `addon_mark`.
        let _ = self.files.hash(&asset.path);
        if let Ok(Some(message)) = dropped {
            self.find(asset, Rule::GltfInstancing, None, message);
        }
    }

    /// `texture-wrap`, on a glTF or VRM source. A file that doesn't read finds nothing here: the cook refuses it
    /// with the reason.
    fn texture_wraps(&mut self, asset: &SourceAsset) {
        let Ok(bytes) = self.files.bytes(&asset.path) else { return };
        let lost = match &asset.meta.importer {
            ImportSettings::Vrm(settings) => vrm::lost_wraps(&bytes, settings.version).ok(),
            _ => gltf::lost_wraps(&bytes, gltf::Beside::of(&asset.path, self.files)).ok(),
        };
        for message in lost.unwrap_or_default() {
            self.find(asset, Rule::TextureWrap, None, message);
        }
    }

    /// `fbx-set-name` and the other rules of [`fbx::warnings`], on an FBX source. A file that doesn't read is a
    /// finding of its own, by path: the cook refuses it with the reason.
    fn fbx_set_names(&mut self, asset: &SourceAsset) {
        let warnings = self
            .files
            .bytes(&asset.path)
            .map_err(|source| fbx::FbxImportError::Io { path: asset.path.clone(), source })
            .and_then(|bytes| fbx::warnings(&bytes));
        match warnings {
            Ok(fbx::FbxWarnings {
                set_names,
                material_properties,
                srgb_ids,
                transparency_textures,
                wraps,
            }) => {
                for (rule, messages) in [
                    (Rule::FbxSetName, set_names),
                    (Rule::FbxMaterialProperty, material_properties),
                    (Rule::FbxSrgbIds, srgb_ids),
                    (Rule::FbxTransparencyTexture, transparency_textures),
                    (Rule::TextureWrap, wraps),
                ] {
                    for message in messages {
                        self.find(asset, rule, None, message);
                    }
                }
            }
            Err(error) => {
                let message =
                    format!("its sets can't be read: {}", crate::refusal::chain(&error).replace('\n', ": "));
                self.find(asset, Rule::FbxSetName, None, message);
            }
        }
    }

    /// `lod-names`, on a glTF or FBX source: levels its sidecar doesn't ask for (LOD0 and a level after it, or an
    /// FBX whose level groups don't read), and, asked or not, node names near a level's (`_lod1`). A file that
    /// doesn't read finds nothing here: the cook refuses it with the reason, and `fbx-set-name` names an FBX's.
    fn lod_names(&mut self, asset: &SourceAsset, asked: bool) {
        let Ok(bytes) = self.files.bytes(&asset.path) else { return };
        let (levels, near_misses) = match &asset.meta.importer {
            ImportSettings::Gltf(_) => (
                gltf::mesh_levels(&bytes).map_err(|_| None),
                gltf::level_near_misses(&bytes).unwrap_or_default(),
            ),
            // Only an FBX's level groups fail to read while the file reads, and the cook then draws every node.
            ImportSettings::Fbx(_) => (
                fbx::mesh_levels(&bytes).map_err(|error| match error {
                    fbx::FbxImportError::LevelConflict { .. }
                    | fbx::FbxImportError::NestedLevelGroup { .. } => Some(error.to_string()),
                    _ => None,
                }),
                fbx::level_near_misses(&bytes).unwrap_or_default(),
            ),
            _ => return,
        };
        if let Some(name) = near_misses.first() {
            let mut message = format!(
                "node `{name}` is read as LOD0, not a level: a level's name ends in `_LOD<n>`, in capitals, so \
                 rename it"
            );
            if near_misses.len() > 1 {
                message.push_str(&format!(" (and {} more like it)", near_misses.len() - 1));
            }
            self.find(asset, Rule::LodNames, None, message);
        }
        if asked {
            return;
        }
        let levels = match levels {
            Ok(levels) => levels,
            Err(Some(error)) => {
                let message = format!(
                    "its level groups don't read ({error}), and its sidecar doesn't ask for authored LODs: every \
                     level imports into LOD0, drawn together"
                );
                self.find(asset, Rule::LodNames, None, message);
                return;
            }
            Err(None) => return,
        };
        // A lone far level (`Rock_LOD1` alone) draws alone, as LOD0: only LOD0 beside a level is drawn together.
        let both = levels.first() == Some(&0) && levels.iter().any(|&level| level > 0);
        if !both {
            return;
        }
        let message = format!(
            "its mesh nodes stand at levels {levels:?} (named `<mesh>_LOD<n>` or in a level group), but its sidecar \
             doesn't ask for authored LODs: every level imports into LOD0, drawn together, and the simplifier makes \
             the levels. Set `lods: (authored: true)` to cook them as its levels, or take the levels' nodes out"
        );
        self.find(asset, Rule::LodNames, None, message);
    }

    /// `vroid-eye-layer` and `vroid-region-light`, over a VRM's unbound slots: a bound one draws its document.
    fn vroid_names(&mut self, asset: &SourceAsset, mesh: &MeshFacts) {
        for name in mesh.unbound() {
            let parts: Vec<String> =
                name.split(|c: char| c == '_' || c.is_whitespace()).map(str::to_ascii_lowercase).collect();
            // VRoid Studio numbers a part (`<Part>_<nn>_<GROUP>`): a name without a number isn't its.
            let numbered =
                parts.iter().any(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
            if !numbered {
                continue;
            }
            let mentions =
                |words: &[&str]| parts.iter().any(|part| words.iter().any(|word| part.contains(word)));
            if mentions(&["eye", "brow", "lash"]) && vroid_eye_layer(name).is_none() {
                self.find(
                    asset,
                    Rule::VroidEyeLayer,
                    None,
                    format!(
                        "slot \"{name}\" is named as VRoid names an eye's part, but not one the importer knows \
                         (EyeWhite, EyeIris, EyeHighlight, FaceEyeline, FaceEyelash, FaceBrow), so it draws no \
                         eye layer: rename it, or bind a material document"
                    ),
                );
            }
            let RegionGi { sphere, skin } = vroid_region_gi(name);
            if mentions(&["hair", "skin"]) && sphere == 0.0 && skin == 0.0 {
                self.find(
                    asset,
                    Rule::VroidRegionLight,
                    None,
                    format!(
                        "slot \"{name}\" is named as VRoid names hair or skin, but not with its group (`_HAIR`, \
                         `_SKIN`), so it takes no region light: rename it, or bind a material document"
                    ),
                );
            }
        }
    }

    /// `duplicate-spring-name` and `unlit-emission`, over a VRM's rig.
    fn vrm_rig(&mut self, asset: &SourceAsset, settings: &vrm::VrmSettings) -> Result<(), CheckError> {
        let path = &asset.path;
        let files = self.files;
        let facts: RigFacts = kept(self.key(asset, "rig", &()), &mut self.work.rigs, || {
            let bytes = read(asset, files)?;
            let import = vrm::import_rig_with_slots(&bytes, settings.version)
                .map_err(|error| CheckError::Invalid { path: path.clone(), why: error.to_string() })?;
            let mut chains: BTreeMap<String, u32> = BTreeMap::new();
            for spring in &import.rig.springs {
                *chains.entry(spring.name.clone()).or_default() += 1;
            }
            Ok(RigFacts {
                shared_springs: chains.into_iter().filter(|&(_, count)| count > 1).collect(),
                // A sidecar's expression that doesn't read is the cook's to refuse, with the reason.
                emission: vrm::emission_binds(&bytes, settings, import).unwrap_or_default(),
            })
        })?;
        for vrm::EmissionBind { expression, slot, lit } in facts.emission {
            let (unlit, whose) = match settings.mesh.materials.get(&slot) {
                // One that's missing or doesn't read is judged by other rules.
                Some(id) => {
                    let document = self.materials.get(id).and_then(Option::as_ref);
                    (document.is_some_and(|material| material.unlit), "the document bound to it")
                }
                None => (!lit, "its material in the file"),
            };
            if unlit {
                let message = format!(
                    "expression \"{expression}\" sets the emission of slot \"{slot}\", but {whose} has none of its \
                     own, and such a material draws no emission: the expression shows nothing there. Give it a \
                     faint one, such as 0.001"
                );
                self.find(asset, Rule::UnlitEmission, None, message);
            }
        }
        for (name, count) in facts.shared_springs {
            self.find(
                asset,
                Rule::DuplicateSpringName,
                None,
                format!(
                    "{count} spring chains are named \"{name}\": a cloth sheet names its chains, so it can't \
                     name these; give each its own name"
                ),
            );
        }
        Ok(())
    }

    /// `duplicate-texture`: each texture source with the same bytes as one earlier in path order.
    fn duplicate_textures(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        let mut first: HashMap<blake3::Hash, PathBuf> = HashMap::new();
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Texture(_))) {
            let path = &asset.path;
            let bytes = read(asset, self.files)?;
            match first.entry(blake3::hash(&bytes)) {
                Entry::Occupied(original) => {
                    let original = self.name(original.get());
                    self.find(
                        asset,
                        Rule::DuplicateTexture,
                        None,
                        format!(
                            "the same bytes as {original}, under an ID of its own: bind that one, or waive this \
                             with the reason the copy is needed"
                        ),
                    );
                }
                Entry::Vacant(slot) => {
                    slot.insert(path.clone());
                }
            }
        }
        Ok(())
    }

    /// `foliage-document`: each foliage document read and checked as a cook would, and each kind's model held to a
    /// static mesh source of the tree. A cook refuses the same; this says so before one, by the field.
    fn foliage_documents(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        // Each tile of strokes, by the first document naming it: a second would share its strokes (M6 G7).
        let mut named: BTreeMap<AssetId, PathBuf> = BTreeMap::new();
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Foliage(_))) {
            let path = &asset.path;
            let bytes = read(asset, self.files)?;
            let document = match foliage::read(&bytes) {
                Ok(document) => document,
                Err(error) => {
                    self.find(asset, Rule::FoliageDocument, None, error.to_string());
                    continue;
                }
            };
            for (index, kind) in document.kinds.iter().enumerate() {
                let id = kind.model.mesh();
                // The cook's own test, so a skinned model is refused here as it is there.
                let is_static = match self.by_id.get(&id) {
                    Some(source) => cook::is_static_mesh_source(source, self.files).map_err(|source| {
                        CheckError::Cook { path: path.clone(), source: Box::new(source) }
                    })?,
                    None => false,
                };
                let mut foliage = false;
                if is_static
                    && let Some(settings) = self.by_id[&id].meta.importer.mesh()
                    && settings.foliage.is_some()
                {
                    // Without a readable material the field cannot be judged yet.
                    if settings.materials.values().any(|id| matches!(self.materials.get(id), Some(None))) {
                        continue;
                    }
                    foliage = settings
                        .materials
                        .values()
                        .filter_map(|id| self.materials.get(id)?.as_ref())
                        .any(|material| material.foliage);
                }
                if !foliage {
                    let message = format!(
                        "`kinds[{index}].model`: {id} must be a static mesh baked with `foliage` and bound to a foliage material"
                    );
                    self.find(asset, Rule::FoliageDocument, None, message);
                }
            }
            // Each tile of strokes it names (M6 G7): one of the tree's, which reads and is its entry's cell's.
            // Whether its side fits the zone's grid is the cook's to say, as only a zone has a grid.
            for (index, entry) in document.strokes.iter().enumerate() {
                let field = format!("strokes[{index}].tile");
                if let Some(first) = named.get(&entry.tile).filter(|first| **first != asset.path) {
                    let message = format!("`{field}`: {} is named by {} too", entry.tile, self.name(first));
                    self.find(asset, Rule::FoliageDocument, None, message);
                }
                named.entry(entry.tile).or_insert_with(|| asset.path.clone());
                let by_id = self.by_id;
                let tile = by_id
                    .get(&entry.tile)
                    .filter(|source| matches!(source.meta.importer, ImportSettings::FoliageTile(_)));
                let message = match tile {
                    None => {
                        Some(format!("`{field}`: {} isn't a foliage tile of this content tree", entry.tile))
                    }
                    Some(tile) => {
                        let bytes = read(tile, self.files)?;
                        match sapphire_zone::foliage::StrokeTile::read(&bytes) {
                            Err(error) => Some(format!("`{field}`: {}: {error}", self.name(&tile.path))),
                            Ok(read) if [read.cell().x, read.cell().z] != entry.cell => {
                                let [x, z] = entry.cell;
                                let (path, cell) = (self.name(&tile.path), read.cell());
                                Some(format!(
                                    "`{field}`: {path} is cell ({}, {})'s, not ({x}, {z})'s",
                                    cell.x, cell.z
                                ))
                            }
                            Ok(read) => {
                                if let Some(message) = idle_strokes(&document, &read, &field) {
                                    self.find(asset, Rule::IdleStrokes, None, message);
                                }
                                None
                            }
                        }
                    }
                };
                if let Some(message) = message {
                    self.find(asset, Rule::FoliageDocument, None, message);
                }
            }
        }
        Ok(())
    }

    /// `zone-document`: each zone document, its layers appended (M6 T8b), read and checked as a cook would, and each
    /// look its atmosphere volumes name (M6 V1) read from its directory as a day, as each kind its props name (M7 D3b)
    /// is as one. A cook refuses the same; this says so before one, by the field.
    fn zone_documents(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Zone(_))) {
            let path = &asset.path;
            let bytes = read(asset, self.files)?;
            // The zone whole, its layers read and appended as a cook does (M6 T8b).
            let read = zone::read_whole_as(path, &bytes, blake3::hash(&bytes), self.root, None, self.files)
                .map_err(|error| chain(&error).replace('\n', ": "));
            let named = read.and_then(|whole| {
                zone::volume_looks(path, whole.document(), self.files)
                    .and_then(|_| zone::props::kinds(path, whole.document(), self.files))
                    .map(drop)
                    .map_err(|error| error.to_string())
            });
            if let Err(message) = named {
                self.find(asset, Rule::ZoneDocument, None, message);
            }
        }
        Ok(())
    }

    /// `terrain-document`: each terrain document (M6 W12a) read and checked as a cook would, its layer table read and
    /// each tile's header; then each zone that names a terrain, its terrain read whole against the zone's grid as a
    /// cook would: every tile's size, samples and layers, and every shared edge. A cook refuses the same; this says
    /// so before one, by the field.
    fn terrain_documents(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        let is = |id: AssetId, importer: fn(&ImportSettings) -> bool| {
            self.by_id.get(&id).copied().filter(|source| importer(&source.meta.importer))
        };
        let mut found = Vec::new();
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Terrain(_))) {
            let document = match terrain::read_document(&read(asset, self.files)?) {
                Ok(document) => document,
                Err(error) => {
                    found.push((*asset, error.to_string()));
                    continue;
                }
            };
            match is(document.layers, |importer| matches!(importer, ImportSettings::TerrainLayers(_))) {
                None => found.push((
                    *asset,
                    format!("`layers`: {} isn't a terrain layer table of this content tree", document.layers),
                )),
                Some(layers) => {
                    if let Err(error) = terrain::read_layers(&read(layers, self.files)?) {
                        found.push((
                            *asset,
                            format!("`layers`: {}: {}", self.name(&layers.path), chain(&error)),
                        ));
                    }
                }
            }
            for (index, entry) in document.tiles.iter().enumerate() {
                let field = format!("tiles[{index}].tile");
                match is(entry.tile, |importer| matches!(importer, ImportSettings::TerrainTile(_))) {
                    None => found.push((
                        *asset,
                        format!("`{field}`: {} isn't a terrain tile of this content tree", entry.tile),
                    )),
                    Some(tile) => {
                        if let Err(error) = sapphire_zone::terrain::TileFile::read(&read(tile, self.files)?) {
                            found.push((*asset, format!("`{field}`: {}: {error}", self.name(&tile.path))));
                        }
                    }
                }
            }
        }
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Zone(_))) {
            // A zone that doesn't read is `zone-document`'s to say.
            let Ok(document) = std::str::from_utf8(&read(asset, self.files)?)
                .map_err(drop)
                .and_then(|text| sapphire_zone::ZoneDocument::from_ron(text).map_err(drop))
            else {
                continue;
            };
            let Some(id) = document.terrain else { continue };
            let checked = zone::terrain::TerrainPlan::read(id, &document, self.by_id, self.files)
                .and_then(|plan| plan.cook_halves(asset.meta.id, Cook::Desktop).map(drop));
            if let Err(error) = checked {
                found.push((*asset, chain(&error)));
            }
        }
        for (asset, message) in found {
            self.find(asset, Rule::TerrainDocument, None, message);
        }
        Ok(())
    }

    /// `vine-off-face`: each zone's foliage document's wall strokes (M6 G10) against the faces the zone has now. What
    /// doesn't read is the other rules' to say.
    fn wall_vines(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        let mut found = Vec::new();
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Zone(_))) {
            let bytes = read(asset, self.files)?;
            let Ok(whole) =
                zone::read_whole_as(&asset.path, &bytes, blake3::hash(&bytes), self.root, None, self.files)
            else {
                continue;
            };
            let document = whole.document();
            let Some(foliage) = document.foliage.and_then(|id| self.by_id.get(&id).copied()) else {
                continue;
            };
            let Ok(plants) = foliage::read(&read(foliage, self.files)?) else { continue };
            if plants.walls.is_empty() {
                continue;
            }
            let colliders = match document.colliders.and_then(|id| self.by_id.get(&id).copied()) {
                Some(source) => match crate::colliders::cook(&read(source, self.files)?) {
                    Ok(cooked) => Some(cooked),
                    Err(_) => continue,
                },
                None => None,
            };
            let terrain = match document.terrain {
                Some(id) => {
                    let plan = zone::terrain::TerrainPlan::read(id, document, self.by_id, self.files);
                    match plan.and_then(|plan| plan.field()) {
                        Ok(field) => Some(field),
                        Err(_) => continue,
                    }
                }
                None => None,
            };
            let Ok(faces) = zone::faces::Faces::new(colliders.as_deref(), terrain) else { continue };
            for (index, stroke) in plants.walls.iter().enumerate() {
                let off = stroke.vines.iter().filter(|vine| !wall::hangs_on(&faces, vine)).count();
                if off > 0 {
                    let message = format!(
                        "`walls[{index}]`: {off} of {:?}'s {} vines hang on no steep face of {}: paint it again",
                        stroke.name,
                        stroke.vines.len(),
                        self.name(&asset.path)
                    );
                    found.push((foliage, message));
                }
            }
        }
        for (asset, message) in found {
            self.find(asset, Rule::VineOffFace, None, message);
        }
        Ok(())
    }

    /// `cue-group`: each cue's voice group held to the groups the tree's mixes name, since a group no mix has limits
    /// nothing (the mixer counts such a start, `AudioStats::groups_unknown`). A cue or a mix that doesn't read is
    /// the cook's to refuse, by its field.
    fn cue_groups(&mut self, assets: &[&SourceAsset]) -> Result<(), CheckError> {
        let mut groups: Vec<String> = Vec::new();
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Mix(_))) {
            if let Ok(mix) = audio::read_mix(&read(asset, self.files)?) {
                groups.extend(mix.groups.into_iter().map(|group| group.name));
            }
        }
        for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Cue(_))) {
            let Ok(cue) = audio::read_cue(&read(asset, self.files)?) else { continue };
            if let Some(group) = cue.group.filter(|group| !groups.contains(group)) {
                let known = if groups.is_empty() { "none".to_owned() } else { groups.join(", ") };
                let message = format!(
                    "`group`: {group:?} is no voice group of a mix in this tree (they're {known}), so it would \
                     limit nothing"
                );
                self.find(asset, Rule::CueGroup, None, message);
            }
        }
        Ok(())
    }
}

/// An error and each of its sources, joined as a report reads them.
fn chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        message = format!("{message}: {next}");
        source = next.source();
    }
    message
}

/// A cap of `side` on `cook`, the other cook's `other`, as a sidecar's `max_size` or a VRM's `joints` writes it.
fn capped(cook: Cook, side: u32, other: &str) -> String {
    match cook {
        Cook::Desktop => format!("(desktop: Some({side}), mobile: {other})"),
        Cook::Mobile => format!("(desktop: {other}, mobile: Some({side}))"),
    }
}

/// How a sidecar caps a map at `side` on `cook`, for a message's remedy: a texture's `max_size` field, or a map
/// document's cap, which has no name and follows its map settings (`CharacterMap(Ilm(…), (desktop: …, …))`).
fn cap_field(importer: &ImportSettings, cook: Cook, side: u32) -> String {
    let cap = capped(cook, side, "…");
    match importer {
        ImportSettings::CharacterMap(..) => {
            format!("the cap after its map settings, `CharacterMap(…, {cap})`")
        }
        _ => format!("`max_size: {cap}`"),
    }
}

/// A source's bytes.
fn read(asset: &SourceAsset, files: &Sources) -> Result<Vec<u8>, CheckError> {
    files.bytes(&asset.path).map_err(|source| CheckError::Read { path: asset.path.clone(), source })
}

/// Marks each finding its source's sidecar waives on the finding's cook with the waiver's reason, and adds
/// `stale-waiver` for each waiver that waived nothing on its cooks and `unexplained-waiver` for each with no
/// reason.
fn waive(assets: &[&SourceAsset], root: &Path, findings: &mut Vec<Finding>) {
    let mut added = Vec::new();
    for asset in assets {
        let Some(budget) = &asset.meta.budget else { continue };
        let source = audit::relative(&asset.path, root);
        for waiver in &budget.waive {
            let mut used = false;
            let mut redundant = false;
            let mut on_no_cook = false;
            for finding in
                findings.iter_mut().filter(|finding| finding.source == source && finding.rule == waiver.rule)
            {
                // A finding the base's waiver covers (M6 C9) is no use of the variant's own.
                if waiver.covers(finding.cook) && !finding.inherited {
                    if finding.waived.is_some() {
                        redundant = true;
                    } else {
                        finding.waived = Some(waiver.why.clone());
                        used = true;
                    }
                }
                on_no_cook |= finding.cook.is_none();
            }
            let mut add = |rule: Rule, message: String| {
                added.push(Finding {
                    source: source.clone(),
                    rule,
                    severity: rule.severity(),
                    cook: waiver.cook,
                    message,
                    waived: None,
                    inherited: false,
                });
            };
            if !used {
                let rule = waiver.rule;
                let message = match waiver.cook {
                    _ if redundant => {
                        format!("an earlier waiver already covers `{rule}`: remove the duplicate")
                    }
                    None => format!("waives `{rule}`, which finds nothing here: remove the waiver"),
                    Some(cook) if on_no_cook => format!(
                        "waives `{rule}` on the {cook} cook, and `{rule}` finds this on no cook in particular: \
                         remove the waiver's `cook`"
                    ),
                    Some(cook) => {
                        format!(
                            "waives `{rule}` on the {cook} cook, which finds nothing there: remove the waiver"
                        )
                    }
                };
                add(Rule::StaleWaiver, message);
            }
            if waiver.why.trim().is_empty() {
                add(
                    Rule::UnexplainedWaiver,
                    format!("waives `{}` with no reason: say why in `why`", waiver.rule),
                );
            }
        }
    }
    findings.extend(added);
}

/// The text `sapphire_pipeline check` prints: each mesh at its role, each finding, then a summary.
impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for mesh in &self.meshes {
            writeln!(f, "{} at the {} row:", mesh.source, mesh.role.name())?;
            for measured in &mesh.cooks {
                let Measured { cook, triangles, joints, slots, map, limits } = measured;
                writeln!(
                    f,
                    "  {cook:<7} {triangles} / {} triangles, {joints} / {} joints, {slots} / {} slots, maps {map} / {}",
                    limits.triangles, limits.joints, limits.slots, limits.map
                )?;
            }
        }
        for finding in &self.findings {
            let level = match (finding.waived.is_some(), finding.severity) {
                (true, _) => "waived",
                (false, Severity::Error) => "error",
                (false, Severity::Warning) => "warning",
            };
            let cook = finding.cook.map(|cook| format!(" ({cook})")).unwrap_or_default();
            writeln!(f, "{level}[{}] {}{cook}: {}", finding.rule, finding.source, finding.message)?;
            if let Some(why) = &finding.waived {
                writeln!(f, "  waived: {why}")?;
            }
        }
        let count =
            |level: fn(&Finding) -> bool| self.findings.iter().filter(|finding| level(finding)).count();
        write!(
            f,
            "check: {} mesh(es) at their roles, {} character map(s); {} error(s), {} warning(s), {} waived",
            self.meshes.len(),
            self.character_maps,
            count(Finding::fails),
            count(|finding| finding.severity == Severity::Warning && finding.waived.is_none()),
            count(|finding| finding.waived.is_some()),
        )
    }
}

/// What `idle-strokes` says of the tile `tile`, named at `field` of `foliage` (M6 G8): the kinds it holds strokes of
/// that grass alone places. A tile thins what a cook places, and no cook places grass, so they do nothing.
fn idle_strokes(
    foliage: &sapphire_zone::FoliageDocument,
    tile: &sapphire_zone::foliage::StrokeTile<'_>,
    field: &str,
) -> Option<String> {
    use sapphire_zone::foliage::edit::{AS_PLACED, kind_key};
    let idle: Vec<&str> = (foliage.kinds.iter())
        .map(|kind| kind.name.as_str())
        .filter(|kind| foliage.grass.iter().any(|grass| grass.kind == *kind))
        .filter(|kind| foliage.rules.iter().all(|rule| rule.kind != *kind))
        .filter(|kind| {
            let slot = tile.slot_of(kind_key(kind));
            slot.is_some_and(|slot| tile.plane_of(slot).iter().any(|&byte| byte != AS_PLACED))
        })
        .collect();
    if idle.is_empty() {
        return None;
    }
    let idle = idle.join("`, `");
    Some(format!(
        "`{field}`: its strokes of `{idle}` do nothing: grass places it, and grass reads the terrain's cover, which a \
         stroke of it in the editor paints"
    ))
}

#[cfg(test)]
mod tests;
