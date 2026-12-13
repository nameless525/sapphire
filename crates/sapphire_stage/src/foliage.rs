//! The foliage scene (`--foliage`, M1 W6): the pipeline's foliage samples planted in the
//! courtyard around the character, drawn by the foliage shader beside the environment's and the
//! character's, under the same time of day and a breeze.
//!
//! - **The plants** are content: a tree, a bush and a patch of grass, each one mesh with its
//!   origin at its root and its slots bound to foliage materials, loaded by ID through the asset
//!   server ([`Content::foliage`]). [`placements`] plants two trees, three bushes and grass
//!   patches on the courtyard's flat middle, behind and beside the character, clear of its
//!   rocks, pillars and lantern posts. They never move but for the wind, which the shader adds,
//!   so their instances are extracted once.
//! - **The wind** is the scene's (`--wind`, a breeze by default): plain data in every frame's
//!   packet ([`DEFAULT_WIND`]). `--wind-volumes <n>` adds the first `n` of [`wind_volumes`]'s
//!   local air (M6 Y1): draughts, vortices and bursts over the grove, so a bench prices the field's
//!   volumes against none.
//! - **The camera** depends on the view [`FoliageView`] names: the grove from in front, with the
//!   character in it; the big tree against the key light, for light through its leaves; or low
//!   over the grass and a bush.
//! - **The field's stand** (`--foliage field`, M6 G2a) is the grove's plants and a bed of grass
//!   round them ([`stand`]), seen as the grove is, placed in the renderer's foliage field
//!   ([`place_stand`]) where the tier's `foliage_field` is on, and as entities where it's off
//!   (`--foliage-field off`): the same plants by either path, for the bench's two arms. Each
//!   stands at its field instance's packed yaw and scale, so both arms place them alike; grass's
//!   kind casts no shadow in the field.
//! - **The proxies' stand** (`--foliage proxies`, M6 G3) is the field's stand with its trees cooked
//!   with levels and a canopy proxy (`tree_levels.glb`, the same tree), seen from 30 m off the big
//!   tree, a little from above, so the courtyard shows their shadows as the cascades draw them:
//!   proxies where the tier casts them, cards with `--tree-proxies off`.
//!
//! [`Content::foliage`]: crate::content::Content::foliage

use sapphire_assets::AssetId;
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_render::{
    FieldChunk, FieldError, FieldInstance, FieldKind, MeshHandle, Renderer, Wind, WindVolume,
};

use crate::orbit::OrbitCamera;

/// The plants, by their sidecars' IDs (`content/samples/foliage/*.glb.meta`, the pipeline's
/// `samples::foliage` IDs).
pub(crate) const TREE: AssetId = AssetId::from_text("2feef8a7-6b16-4c41-ae6d-44b73cdabb44");
pub(crate) const BUSH: AssetId = AssetId::from_text("a24406d9-3d40-4468-b165-d8eaa06d10bf");
pub(crate) const GRASS: AssetId = AssetId::from_text("14d8adcb-6683-4cdd-babd-a3433d3dac33");
/// The tree cooked with levels and a canopy proxy (M6 G3).
pub(crate) const TREE_LEVELS: AssetId = AssetId::from_text("b06d6054-811b-4bcb-b585-028c1b892d11");

/// The breeze `--foliage` blows unless `--wind` says otherwise: the town's ([`crate::lookdev`]), across
/// the courtyard, slightly toward the camera, at the strength the materials are authored at, gusting a little.
pub const DEFAULT_WIND: Wind = crate::lookdev::WIND;

/// How the camera shows the plants (`--foliage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoliageView {
    /// The grove from in front of the character, the trees whole.
    Grove,
    /// The big tree from its far side, against the key light: light through its leaves.
    Backlit,
    /// Low over the grass in front of a bush.
    Ground,
    /// The grove's plants and a bed of grass, through the foliage field (M6 G2a), seen as the
    /// grove is.
    Field,
    /// The field's stand with its trees' levels and canopy proxies (M6 G3), from 30 m off.
    Proxies,
}

impl FoliageView {
    /// Whether the view stands the field's stand (in the field where the tier draws one).
    pub fn is_stand(self) -> bool {
        matches!(self, Self::Field | Self::Proxies)
    }
}

impl FoliageView {
    /// The view `--foliage` names.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "grove" => Some(Self::Grove),
            "backlit" => Some(Self::Backlit),
            "ground" => Some(Self::Ground),
            "field" => Some(Self::Field),
            "proxies" => Some(Self::Proxies),
            _ => None,
        }
    }
}

/// A plant's mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Plant {
    Tree,
    Bush,
    Grass,
}

/// The plants' meshes on a renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoliageMeshes {
    pub(crate) tree: MeshHandle,
    pub(crate) bush: MeshHandle,
    pub(crate) grass: MeshHandle,
    /// The renderer's foliage field holds [`stand`] ([`place_stand`]), so the scene spawns none of
    /// it as entities.
    pub(crate) in_field: bool,
}

impl FoliageMeshes {
    pub(crate) fn get(&self, plant: Plant) -> MeshHandle {
        match plant {
            Plant::Tree => self.tree,
            Plant::Bush => self.bush,
            Plant::Grass => self.grass,
        }
    }
}

/// The big tree's root, behind the character to its right.
const BIG_TREE: Vec3 = Vec3::new(4.9, 0.0, -3.9);
/// Its crown's middle, above its root: what the backlit view looks at.
const CROWN: Vec3 = Vec3::new(0.0, 3.4, 0.0);

/// Every plant with its placement: `(plant, x, z, scale, turn in radians)`. All stand on the
/// courtyard's flat middle (7 m around the character), clear of its rocks, colonnade and lantern
/// posts.
const PLANTS: [(Plant, f32, f32, f32, f32); 14] = [
    (Plant::Tree, BIG_TREE.x, BIG_TREE.z, 1.0, 0.4),
    (Plant::Tree, -3.8, 0.6, 0.72, 2.1),
    (Plant::Bush, 1.7, -2.3, 1.0, 0.0),
    (Plant::Bush, -1.6, -3.4, 1.2, 1.3),
    (Plant::Bush, 3.1, -0.2, 0.85, 2.6),
    (Plant::Grass, 0.4, -3.6, 1.0, 0.3),
    (Plant::Grass, 3.4, -4.6, 1.0, 1.1),
    (Plant::Grass, 5.4, -2.6, 0.9, 2.0),
    (Plant::Grass, -1.6, -5.2, 1.0, 0.7),
    (Plant::Grass, 2.4, -0.6, 0.9, 1.6),
    (Plant::Grass, 2.6, 2.0, 1.0, 0.2),
    (Plant::Grass, 4.8, 0.6, 1.0, 2.4),
    (Plant::Grass, -2.4, -1.0, 0.85, 1.9),
    (Plant::Grass, 0.2, 2.6, 0.8, 0.9),
];

/// The most volumes [`wind_volumes`] lays out: the wind field's most (`MAX_WIND_VOLUMES`).
pub const MAX_WIND_VOLUMES: usize = 8;

/// The first `count` (at most [`MAX_WIND_VOLUMES`]) of a fixed layout of local air over the grove
/// (M6 Y1): a draught down the courtyard, a vortex at the big tree, a burst among the bushes, and
/// on round the plants in that order of kinds, each reaching some of them. Every volume is one
/// iteration of the GPU's loop wherever it stands, so a bench reads the volumes' cost from the
/// count, here or on any other walk.
pub fn wind_volumes(count: usize) -> Vec<WindVolume> {
    (0..count.min(MAX_WIND_VOLUMES))
        .map(|index| {
            let turn = index as f32 * 0.8;
            let center =
                Vec3::new(1.5 + 3.5 * turn.cos(), 0.5 + 0.25 * index as f32, -2.0 + 3.5 * turn.sin());
            let radius = 3.0 + 0.5 * index as f32;
            match index % 3 {
                0 => WindVolume::directional(center, radius, Vec3::new(-turn.sin(), 0.0, turn.cos()) * 1.5),
                1 => WindVolume::vortex(center, radius, Vec3::Y, 2.0, 0.3),
                _ => WindVolume::burst(center, radius, 1.5),
            }
        })
        .collect()
}

/// The field's kinds, in [`stand`]'s order: the tree, the bush and the grass, which casts no shadow.
const KINDS: [(Plant, bool); 3] = [(Plant::Tree, true), (Plant::Bush, true), (Plant::Grass, false)];

/// The grass bed's lattice: a clump every this many metres, jittered, within [`BED_RADIUS`].
const BED_SPACING: f32 = 0.9;
const BED_RADIUS: f32 = 6.6;

/// A field instance's scale byte for `scale`: `0.5 · 4^(byte / 255)` nearest it.
fn scale_byte(scale: f32) -> u8 {
    ((scale / 0.5).log(4.0) * 255.0).round().clamp(0.0, 255.0) as u8
}

/// A field instance's yaw byte for `turn` radians: `byte · 2π / 256` nearest it.
fn yaw_byte(turn: f32) -> u8 {
    (turn / std::f32::consts::TAU * 256.0).round().rem_euclid(256.0) as u8
}

/// A hash of a lattice point to 0..1, the same on every machine (integer arithmetic only).
fn hash(x: i32, z: i32, salt: u32) -> f32 {
    let mut value = (x as u32).wrapping_mul(0x9E37_79B1) ^ (z as u32).wrapping_mul(0x85EB_CA77) ^ salt;
    value ^= value >> 15;
    value = value.wrapping_mul(0x2C1B_3C6D);
    value ^= value >> 12;
    value = value.wrapping_mul(0x297A_2D39);
    value ^= value >> 15;
    (value >> 8) as f32 / (1u32 << 24) as f32
}

/// The field's stand (`--foliage field`): the grove's plants at their places, and a clump of grass
/// at each jittered lattice point of the courtyard's flat middle clear of the character, the trees
/// and the bushes, each a field instance, by kind.
pub(crate) fn stand() -> Vec<(Plant, FieldInstance)> {
    let mut plants: Vec<(Plant, FieldInstance)> = PLANTS
        .into_iter()
        .map(|(plant, x, z, scale, turn)| {
            (plant, FieldInstance::new(Vec3::new(x, 0.0, z), yaw_byte(turn), scale_byte(scale), 0, 0))
        })
        .collect();
    let steps = (BED_RADIUS / BED_SPACING) as i32;
    for z in -steps..=steps {
        for x in -steps..=steps {
            let jitter = Vec3::new(hash(x, z, 1) - 0.5, 0.0, hash(x, z, 2) - 0.5) * (0.6 * BED_SPACING);
            let root = Vec3::new(x as f32, 0.0, z as f32) * BED_SPACING + jitter;
            let clear = |&(plant, _, _, _, _): &(Plant, f32, f32, f32, f32)| plant == Plant::Grass;
            let crowds = PLANTS
                .iter()
                .filter(|entry| !clear(entry))
                .any(|&(_, px, pz, scale, _)| root.distance(Vec3::new(px, 0.0, pz)) < 0.9 * scale);
            if root.length() > BED_RADIUS || root.length() < 1.2 || crowds {
                continue;
            }
            let look = FieldInstance::new(
                root,
                (hash(x, z, 3) * 256.0) as u8,
                64 + (hash(x, z, 4) * 96.0) as u8,
                0,
                0,
            );
            plants.push((Plant::Grass, look));
        }
    }
    plants.sort_by_key(|(plant, _)| KINDS.iter().position(|(kind, _)| kind == plant));
    plants
}

/// Places [`stand`] in `renderer`'s foliage field, one chunk a kind in one cell, and marks
/// `meshes` as held there.
///
/// # Errors
///
/// When the field refuses the kinds' meshes (one not of the foliage family) or the cell.
pub fn place_stand(renderer: &mut Renderer, meshes: &mut FoliageMeshes) -> Result<(), FieldError> {
    let kinds = KINDS.map(|(plant, casts_shadows)| FieldKind {
        mesh: meshes.get(plant),
        casts_shadows,
        ring_grass: false,
        impostor: None,
        vine: false,
        palettes: 0,
    });
    renderer.set_field_kinds(&kinds)?;
    let stand = stand();
    let by_kind: Vec<Vec<FieldInstance>> = KINDS
        .iter()
        .map(|(kind, _)| stand.iter().filter(|(plant, _)| plant == kind).map(|&(_, look)| look).collect())
        .collect();
    let chunks: Vec<FieldChunk<'_>> = by_kind
        .iter()
        .enumerate()
        .map(|(kind, instances)| {
            let (roots_min, roots_max) =
                instances.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(min, max), plant| {
                    (min.min(plant.position.into()), max.max(plant.position.into()))
                });
            FieldChunk { kind: kind as u32, roots_min, roots_max, instances, far: false }
        })
        .collect();
    renderer.place_field_cell([0, 0], &chunks)?;
    meshes.in_field = true;
    Ok(())
}

/// Where the plants stand: each plant with its world transform, about its root.
pub(crate) fn placements() -> impl Iterator<Item = (Plant, Mat4)> {
    PLANTS.into_iter().map(|(plant, x, z, scale, turn)| {
        let place = Mat4::from_scale_rotation_translation(
            Vec3::splat(scale),
            Quat::from_rotation_y(turn),
            Vec3::new(x, 0.0, z),
        );
        (plant, place)
    })
}

/// The camera for `view`, with the key light shining toward `-toward_light` (the backlit view
/// faces it).
pub(crate) fn camera(view: FoliageView, toward_light: Vec3) -> OrbitCamera {
    match view {
        FoliageView::Grove | FoliageView::Field => {
            let mut camera = OrbitCamera::fitting(Vec3::new(1.0, 2.6, -2.4), (7.6, 3.5));
            camera.look_from(0.25, 0.1);
            camera
        }
        FoliageView::Backlit => {
            // From the tree's far side, looking a little up through its crown toward the light.
            let toward =
                Vec3::new(toward_light.x, 0.0, toward_light.z).try_normalize().unwrap_or(Vec3::NEG_Z);
            let mut camera = OrbitCamera::fitting(BIG_TREE + CROWN, (3.6, 2.6));
            camera.look_from((-toward.x).atan2(-toward.z), -0.12);
            camera
        }
        FoliageView::Ground => {
            let mut camera = OrbitCamera::fitting(Vec3::new(2.9, 0.5, -0.6), (1.9, 1.05));
            camera.look_from(0.6, 0.18);
            camera
        }
        // 30 m from the big tree's crown, from the grove's side and a little above, the courtyard
        // and its shadows in view.
        FoliageView::Proxies => OrbitCamera::shot(BIG_TREE + CROWN, 0.25, 0.32, PROXIES_DISTANCE, 0.75),
    }
}

/// How far the proxies' view stands from the big tree's crown: where the row's FLIP bound is read.
pub const PROXIES_DISTANCE: f32 = 30.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_have_names() {
        for (name, view) in [
            ("grove", FoliageView::Grove),
            ("backlit", FoliageView::Backlit),
            ("ground", FoliageView::Ground),
            ("field", FoliageView::Field),
            ("proxies", FoliageView::Proxies),
        ] {
            assert_eq!(FoliageView::from_name(name), Some(view));
        }
        assert_eq!(FoliageView::from_name("forest"), None);
    }

    #[test]
    fn plants_stand_on_the_flat_ground_clear_of_the_character() {
        for (plant, place) in placements() {
            let root = place.transform_point3(Vec3::ZERO);
            assert_eq!(root.y, 0.0);
            let distance = root.length();
            assert!(distance < 7.0, "{plant:?} at {root} is past the courtyard's flat middle");
            if plant != Plant::Grass {
                assert!(distance > 2.0, "{plant:?} at {root} crowds the character");
            }
        }
    }

    #[test]
    fn the_volumes_are_a_fixed_layout_of_every_kind_over_the_grove() {
        assert!(wind_volumes(0).is_empty());
        let all = wind_volumes(MAX_WIND_VOLUMES + 3);
        assert_eq!(all.len(), MAX_WIND_VOLUMES, "never more than the field holds");
        assert_eq!(wind_volumes(4), all[..4], "a smaller count takes the first of the same layout");
        let kinds = (all[0].velocity != Vec3::ZERO, all[1].swirl != Vec3::ZERO, all[2].radial > 0.0);
        assert_eq!(kinds, (true, true, true), "a draught, a vortex and a burst");
        for volume in &all {
            let reaches = placements().any(|(_, place)| {
                place.transform_point3(Vec3::ZERO).distance(volume.center) < volume.radius + 1.0
            });
            assert!(reaches, "{volume:?} reaches a plant");
        }
    }

    #[test]
    fn the_stand_is_the_grove_and_a_bed_of_grass_by_kind() {
        let stand = stand();
        let count = |kind| stand.iter().filter(|(plant, _)| *plant == kind).count();
        assert_eq!((count(Plant::Tree), count(Plant::Bush)), (2, 3));
        assert_eq!(count(Plant::Grass), 161, "the grove's 9 patches and the bed's clumps");
        let order: Vec<usize> = stand
            .iter()
            .map(|(plant, _)| KINDS.iter().position(|(kind, _)| kind == plant).unwrap())
            .collect();
        assert!(order.is_sorted(), "by kind");
        // The grove's trees and bushes at their places, within a byte's turn and scale.
        let grove = PLANTS.iter().filter(|entry| entry.0 != Plant::Grass);
        for (&(plant, x, z, scale, turn), &(stood, look)) in grove.zip(&stand) {
            assert_eq!((stood, Vec3::from(look.position)), (plant, Vec3::new(x, 0.0, z)));
            assert!((look.scale() - scale).abs() < 0.01, "{} against {scale}", look.scale());
            let turned = (look.yaw() - turn.rem_euclid(std::f32::consts::TAU)).abs();
            assert!(turned < 0.02, "{} against {turn}", look.yaw());
        }

        for (_, look) in &stand {
            let root = Vec3::from(look.position);
            assert!(root.y == 0.0 && root.length() < 7.0, "{root} on the courtyard's flat middle");
        }
        assert_eq!(stand, super::stand(), "the same every time");
    }

    #[test]
    fn the_backlit_view_faces_the_light_through_the_crown() {
        let toward_light = Vec3::new(-0.6, 0.2, -0.8);
        let camera = camera(FoliageView::Backlit, toward_light);
        let crown = BIG_TREE + CROWN;
        let looking = (crown - camera.eye()).normalize();
        let horizontal = Vec3::new(toward_light.x, 0.0, toward_light.z).normalize();
        assert!(looking.dot(horizontal) > 0.95, "toward the light: {looking}");
        assert!(looking.y > 0.0, "a little up into the crown");
    }
}
