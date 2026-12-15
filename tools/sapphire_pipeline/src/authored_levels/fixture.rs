//! The authored-level fixture (M6 C14): `fixtures/levels/levelled_limb.glb` and `.fbx`, one limb modelled three
//! times, written here by hand, never exported.
//!
//! The limb is an open tube 1 m long and 0.1 m across on a two-joint rig (`Root` at the origin, `Tip` half way
//! up), its lower half in slot `Skin` and its upper in `Cloth`, each half its own vertices, with a morph target
//! `bulge` that swells its middle. Its levels are the tube at [`LEVELS`] segments around and rings along: 16 × 8,
//! 8 × 4 and 4 × 2, each a shape the simplifier would never make (every ring kept evenly spaced). The glTF names
//! them `Limb`, `Limb_LOD1` and `Limb_LOD2`; the FBX puts them under a level group (`LodGroup`), as Maya's LOD
//! group does, named `Limb_high`, `Limb_mid` and `Limb_low`, so its levels come from the group alone. Both share
//! one skin and its inverse binds, so each level holds to LOD0. `nested_level_group.fbx` is the FBX with its level
//! group inside another, which the FBX importer's level reading refuses.
//!
//! The committed files are the generator's byte for byte (`the_committed_fixtures_are_the_generators`); after a
//! change here, write them again with
//! `SAPPHIRE_UPDATE_LEVEL_FIXTURES=1 cargo test -p sapphire_pipeline --lib authored_levels`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use sapphire_math::det;
use serde_json::json;

use crate::gltf_writer::{Geometry, GltfWriter, InfluenceSet, MorphGeometry};

/// Each level's segments around and rings along the tube, LOD0 first. Rings are even, so a level splits into
/// halves on a ring.
pub(super) const LEVELS: [(u32, u32); 3] = [(16, 8), (8, 4), (4, 2)];
const RADIUS: f32 = 0.1;
const LENGTH: f32 = 1.0;
/// How far `bulge` moves the tube's middle outward.
const BULGE: f32 = 0.02;
/// Where `Tip` rests, up the tube from `Root`.
const TIP: f32 = 0.5;
pub(super) const SLOTS: [&str; 2] = ["Skin", "Cloth"];
pub(super) const TARGET: &str = "bulge";

/// The fixtures' folder.
pub(super) fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/levels")
}

/// One half of one level, as authored: per vertex its position, normal, texture coordinates, `Tip`'s weight (the
/// rest is `Root`'s) and `bulge`'s offset; and its triangles over them.
#[derive(Clone, Debug, Default)]
pub(super) struct Half {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub tip: Vec<f32>,
    pub bulge: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

/// Level `level`'s halves, `Skin`'s then `Cloth`'s.
pub(super) fn halves(level: usize) -> [Half; 2] {
    let (segments, rings) = LEVELS[level];
    let rows = rings / 2;
    std::array::from_fn(|half| {
        let mut out = Half::default();
        for row in 0..=rows {
            let y = (half as u32 * rows + row) as f32 / rings as f32 * LENGTH;
            // Zero at both ends exactly: a sine's last bits there would be offsets the importers drop as noise.
            let end = row == 0 && half == 0 || row == rows && half == 1;
            let swell = if end { 0.0 } else { det::sin(std::f32::consts::PI * y / LENGTH) * BULGE };
            let t = ((y - 0.25) / 0.5).clamp(0.0, 1.0);
            for segment in 0..=segments {
                // The seam's last column is its first again, with u = 1.
                let (sin, cos) = if segment == segments {
                    (0.0, 1.0)
                } else {
                    det::sin_cos(std::f32::consts::TAU * segment as f32 / segments as f32)
                };
                out.positions.push([cos * RADIUS, y, sin * RADIUS]);
                out.normals.push([cos, 0.0, sin]);
                out.uvs.push([segment as f32 / segments as f32, 1.0 - y / LENGTH]);
                out.tip.push(t * t * (3.0 - 2.0 * t));
                out.bulge.push([cos * swell, 0.0, sin * swell]);
            }
        }
        let at = |row: u32, segment: u32| row * (segments + 1) + segment;
        for row in 0..rows {
            for segment in 0..segments {
                let (a, b, a_up, b_up) =
                    (at(row, segment), at(row, segment + 1), at(row + 1, segment), at(row + 1, segment + 1));
                out.indices.extend([a, a_up, b, b, a_up, b_up]);
            }
        }
        out
    })
}

/// The inverse bind matrices of `Root` and `Tip`, column-major: each joint's rest, undone.
fn inverse_binds() -> [[f32; 16]; 2] {
    let translate = |y: f32| [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, y, 0.0, 1.0];
    [translate(0.0), translate(-TIP)]
}

/// The glTF fixture: levels by name.
pub(super) fn write_gltf() -> Vec<u8> {
    gltf_with_region_ids([None; 3])
}

/// The glTF fixture with each level's vertices at region ID `ids[level]` (`_MATERIAL_ID`), where it's `Some`.
pub(crate) fn gltf_with_region_ids(ids: [Option<f32>; 3]) -> Vec<u8> {
    limb_gltf(ids, LEVELS.len()).to_glb()
}

/// The limb's clips file, as a levelled character's animations are kept beside it (M6 C14's recipe): the rig and
/// one clip, [`CLIP`], that bends `Tip` a quarter turn about X and back over a second; with the first `levels` of
/// the limb's levels too, as an export of the armature with its child meshes makes it (0: the rig alone).
pub(super) fn write_clips_gltf(levels: usize) -> Vec<u8> {
    let mut writer = limb_gltf([None; 3], levels);
    let quarter = det::sin(std::f32::consts::FRAC_PI_4);
    let rotations = [0.0, 0.0, 0.0, 1.0, quarter, 0.0, 0.0, quarter, 0.0, 0.0, 0.0, 1.0];
    let times = writer.add_floats("SCALAR", &[0.0, 0.5, 1.0]);
    let values = writer.add_floats("VEC4", &rotations);
    writer.add_animation(json!({
        "name": CLIP,
        "channels": [{ "sampler": 0, "target": { "node": TIP_NODE, "path": "rotation" } }],
        "samplers": [{ "input": times, "output": values, "interpolation": "LINEAR" }],
    }));
    writer.to_glb()
}

/// The clips file's one clip.
pub(super) const CLIP: &str = "Bend";
/// `Tip`'s node in the glTF: the first written.
const TIP_NODE: usize = 0;

/// The glTF's rig, and the first `levels` of the limb's levels on it, each named for its level; with none, no
/// material or skin either, as an export of an armature alone.
fn limb_gltf(ids: [Option<f32>; 3], levels: usize) -> GltfWriter {
    let mut writer = GltfWriter::default();
    let materials = (levels > 0).then(|| {
        SLOTS.map(|name| {
            writer.add_material(
                json!({ "name": name, "pbrMetallicRoughness": { "baseColorFactor": [0.8, 0.6, 0.5, 1.0] } }),
            )
        })
    });
    let tip = writer.add_node(json!({ "name": "Tip", "translation": [0.0, TIP, 0.0] }));
    assert_eq!(tip, TIP_NODE);
    let root = writer.add_node(json!({ "name": "Root", "children": [tip] }));
    let skin = (levels > 0).then(|| writer.add_skin(&[root, tip], Some(&inverse_binds())));
    writer.add_root(root);
    let (Some(materials), Some(skin)) = (materials, skin) else { return writer };
    for (level, name) in ["Limb", "Limb_LOD1", "Limb_LOD2"].into_iter().enumerate().take(levels) {
        let geometries = halves(level).map(|half| Geometry {
            normals: half.normals.clone(),
            uvs: half.uvs.clone(),
            influences: vec![InfluenceSet {
                joints: vec![[0, 1, 0, 0]; half.positions.len()],
                weights: half.tip.iter().map(|&t| [1.0 - t, t, 0.0, 0.0]).collect(),
            }],
            targets: vec![MorphGeometry { positions: half.bulge.clone(), normals: Vec::new() }],
            material_ids: ids[level].map_or_else(Vec::new, |id| vec![id; half.positions.len()]),
            indices: half.indices.clone(),
            positions: half.positions,
            ..Geometry::default()
        });
        let primitives: Vec<(&Geometry, Option<usize>)> =
            geometries.iter().zip(materials).map(|(geometry, material)| (geometry, Some(material))).collect();
        let mesh = writer.add_mesh(name, &primitives);
        writer.set_mesh_field(mesh, "extras", json!({ "targetNames": [TARGET] }));
        let node = writer.add_node(json!({ "name": name, "mesh": mesh, "skin": skin }));
        writer.add_root(node);
    }
    writer
}

/// An `f32` as the fewest digits that read back to it through `f64`, as ufbx reads it.
fn float(x: f32) -> String {
    let short = format!("{x}");
    if short.parse::<f64>().unwrap() as f32 == x { short } else { format!("{}", f64::from(x)) }
}

fn join(values: impl IntoIterator<Item = String>) -> String {
    values.into_iter().collect::<Vec<_>>().join(",")
}

/// The FBX fixture: levels by a level group, ASCII FBX 7.4.
pub(super) fn write_fbx() -> String {
    fbx_in_groups(false)
}

/// The nested-group fixture (`nested_level_group.fbx`): the same limb, its level group put inside another, as an
/// artist who groups a character's parts in a level group of their own would make it. A group's children are its
/// levels, so a group among them has no one level: the FBX importer's level reading refuses it, naming both groups.
pub(super) fn write_nested_fbx() -> String {
    fbx_in_groups(true)
}

/// The limb's levels in a level group at the scene's root, or, `nested`, in one inside `Character_LODGroup`.
fn fbx_in_groups(nested: bool) -> String {
    let mut next = 2_000_000u64;
    let mut id = || {
        next += 1;
        next
    };
    let mut objects = String::new();
    let mut connections = String::new();
    let translation = |y: f32| {
        format!(
            "\t\tProperties70:  {{\n\t\t\tP: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\",0,{},0\n\t\t}}\n",
            float(y)
        )
    };

    // The rig: `Root` at the scene's root, `Tip` under it.
    let mut bones = Vec::new();
    let mut parent = 0;
    for (name, y) in [("Root", 0.0), ("Tip", TIP)] {
        let (model, attribute) = (id(), id());
        let _ = write!(
            objects,
            "\tNodeAttribute: {attribute}, \"NodeAttribute::{name}\", \"LimbNode\" {{\n\t\tTypeFlags: \"Skeleton\"\n\t}}\n\
             \tModel: {model}, \"Model::{name}\", \"LimbNode\" {{\n\t\tVersion: 232\n{}\t}}\n",
            translation(y)
        );
        let _ = writeln!(connections, "\tC: \"OO\",{attribute},{model}");
        let _ = writeln!(connections, "\tC: \"OO\",{model},{parent}");
        bones.push((model, name, y));
        parent = model;
    }

    let materials: Vec<u64> = SLOTS
        .iter()
        .map(|name| {
            let material = id();
            let _ = write!(
                objects,
                "\tMaterial: {material}, \"Material::{name}\", \"\" {{\n\t\tVersion: 102\n\t\tShadingModel: \"phong\"\n\
                 \t\tProperties70:  {{\n\t\t\tP: \"DiffuseColor\", \"Color\", \"\", \"A\",0.8,0.6,0.5\n\
                 \t\t\tP: \"DiffuseFactor\", \"Number\", \"\", \"A\",1\n\t\t}}\n\t}}\n"
            );
            material
        })
        .collect();

    // The level group, at the scene's root or inside the outer one.
    let mut level_group = |name: &str, parent: u64| {
        let (group, attribute) = (id(), id());
        let _ = write!(
            objects,
            "\tNodeAttribute: {attribute}, \"NodeAttribute::{name}\", \"LodGroup\" {{\n\
             \t\tTypeFlags: \"LodGroup\"\n\t}}\n\
             \tModel: {group}, \"Model::{name}\", \"LodGroup\" {{\n\t\tVersion: 232\n\t}}\n"
        );
        let _ = writeln!(connections, "\tC: \"OO\",{attribute},{group}");
        let _ = writeln!(connections, "\tC: \"OO\",{group},{parent}");
        group
    };
    let outer = if nested { level_group("Character_LODGroup", 0) } else { 0 };
    let group = level_group("Limb_LODGroup", outer);

    for (level, name) in ["Limb_high", "Limb_mid", "Limb_low"].into_iter().enumerate() {
        // The halves' vertices are the control points, in order, each corner its own normal and UV.
        let halves = halves(level);
        let mut points: Vec<[f32; 3]> = Vec::new();
        let mut polygons: Vec<i64> = Vec::new();
        let (mut normals, mut uvs, mut slots) = (Vec::new(), Vec::new(), Vec::new());
        for (slot, half) in halves.iter().enumerate() {
            let base = points.len() as i64;
            points.extend(&half.positions);
            for triangle in half.indices.chunks(3) {
                for (k, &corner) in triangle.iter().enumerate() {
                    let point = base + i64::from(corner);
                    polygons.push(if k == 2 { -(point + 1) } else { point });
                    normals.push(join(half.normals[corner as usize].map(float)));
                    // FBX's V runs up the image.
                    let [u, v] = half.uvs[corner as usize];
                    uvs.push(join([float(u), float(1.0 - v)]));
                }
                slots.push(slot.to_string());
            }
        }
        let corners = polygons.len();
        let (geometry, model) = (id(), id());
        let _ = write!(
            objects,
            "\tGeometry: {geometry}, \"Geometry::{name}\", \"Mesh\" {{\n\
             \t\tVertices: *{} {{\n\t\t\ta: {}\n\t\t}}\n\
             \t\tPolygonVertexIndex: *{corners} {{\n\t\t\ta: {}\n\t\t}}\n\t\tGeometryVersion: 124\n\
             \t\tLayerElementNormal: 0 {{\n\t\t\tVersion: 101\n\t\t\tName: \"\"\n\
             \t\t\tMappingInformationType: \"ByPolygonVertex\"\n\t\t\tReferenceInformationType: \"Direct\"\n\
             \t\t\tNormals: *{} {{\n\t\t\t\ta: {}\n\t\t\t}}\n\t\t}}\n\
             \t\tLayerElementUV: 0 {{\n\t\t\tVersion: 101\n\t\t\tName: \"map1\"\n\
             \t\t\tMappingInformationType: \"ByPolygonVertex\"\n\t\t\tReferenceInformationType: \"Direct\"\n\
             \t\t\tUV: *{} {{\n\t\t\t\ta: {}\n\t\t\t}}\n\t\t}}\n\
             \t\tLayerElementMaterial: 0 {{\n\t\t\tVersion: 101\n\t\t\tName: \"\"\n\
             \t\t\tMappingInformationType: \"ByPolygon\"\n\t\t\tReferenceInformationType: \"IndexToDirect\"\n\
             \t\t\tMaterials: *{} {{\n\t\t\t\ta: {}\n\t\t\t}}\n\t\t}}\n\
             \t\tLayer: 0 {{\n\t\t\tVersion: 100\n\
             \t\t\tLayerElement:  {{\n\t\t\t\tType: \"LayerElementNormal\"\n\t\t\t\tTypedIndex: 0\n\t\t\t}}\n\
             \t\t\tLayerElement:  {{\n\t\t\t\tType: \"LayerElementUV\"\n\t\t\t\tTypedIndex: 0\n\t\t\t}}\n\
             \t\t\tLayerElement:  {{\n\t\t\t\tType: \"LayerElementMaterial\"\n\t\t\t\tTypedIndex: 0\n\t\t\t}}\n\
             \t\t}}\n\t}}\n\
             \tModel: {model}, \"Model::{name}\", \"Mesh\" {{\n\t\tVersion: 232\n\t\tShading: T\n\t}}\n",
            3 * points.len(),
            join(points.iter().flat_map(|p| p.map(float))),
            join(polygons.iter().map(i64::to_string)),
            3 * corners,
            normals.join(","),
            2 * corners,
            uvs.join(","),
            slots.len(),
            slots.join(","),
        );
        let _ = writeln!(connections, "\tC: \"OO\",{geometry},{model}");
        let _ = writeln!(connections, "\tC: \"OO\",{model},{group}");
        for &material in &materials {
            let _ = writeln!(connections, "\tC: \"OO\",{material},{model}");
        }

        // The skin: each joint's cluster over every point, with the shared inverse binds as `Transform` (the mesh
        // stands at the identity) and the bone's rest as `TransformLink`.
        let deformer = id();
        let _ = write!(
            objects,
            "\tDeformer: {deformer}, \"Deformer::{name}\", \"Skin\" {{\n\t\tVersion: 101\n\t\tLink_DeformAcuracy: 50\n\t}}\n"
        );
        let _ = writeln!(connections, "\tC: \"OO\",{deformer},{geometry}");
        let tip: Vec<f32> = halves.iter().flat_map(|half| half.tip.iter().copied()).collect();
        for (joint, &(bone, bone_name, y)) in bones.iter().enumerate() {
            let weights: Vec<f32> = tip.iter().map(|&t| if joint == 0 { 1.0 - t } else { t }).collect();
            let influenced: Vec<(usize, f32)> =
                weights.iter().copied().enumerate().filter(|&(_, weight)| weight > 0.0).collect();
            let cluster = id();
            let matrix = |y: f32| {
                join(
                    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, y, 0.0, 1.0].map(float),
                )
            };
            let _ = write!(
                objects,
                "\tDeformer: {cluster}, \"SubDeformer::{bone_name}_{name}\", \"Cluster\" {{\n\t\tVersion: 100\n\
                 \t\tIndexes: *{count} {{\n\t\t\ta: {}\n\t\t}}\n\
                 \t\tWeights: *{count} {{\n\t\t\ta: {}\n\t\t}}\n\
                 \t\tTransform: *16 {{\n\t\t\ta: {}\n\t\t}}\n\
                 \t\tTransformLink: *16 {{\n\t\t\ta: {}\n\t\t}}\n\t}}\n",
                join(influenced.iter().map(|(point, _)| point.to_string())),
                join(influenced.iter().map(|&(_, weight)| float(weight))),
                matrix(-y),
                matrix(y),
                count = influenced.len(),
            );
            let _ = writeln!(connections, "\tC: \"OO\",{cluster},{deformer}");
            let _ = writeln!(connections, "\tC: \"OO\",{bone},{cluster}");
        }

        // `bulge`: one channel of one shape over every point it moves.
        let (blend, channel, shape) = (id(), id(), id());
        let moved: Vec<(usize, [f32; 3])> = (halves.iter().flat_map(|half| half.bulge.iter().copied()))
            .enumerate()
            .filter(|(_, offset)| *offset != [0.0; 3])
            .collect();
        let _ = write!(
            objects,
            "\tDeformer: {blend}, \"Deformer::{name}\", \"BlendShape\" {{\n\t\tVersion: 100\n\t}}\n\
             \tDeformer: {channel}, \"SubDeformer::{TARGET}\", \"BlendShapeChannel\" {{\n\t\tVersion: 100\n\
             \t\tDeformPercent: 0\n\t\tFullWeights: *1 {{\n\t\t\ta: 100\n\t\t}}\n\t}}\n\
             \tGeometry: {shape}, \"Geometry::{TARGET}\", \"Shape\" {{\n\t\tVersion: 100\n\
             \t\tIndexes: *{count} {{\n\t\t\ta: {}\n\t\t}}\n\
             \t\tVertices: *{triples} {{\n\t\t\ta: {}\n\t\t}}\n\t}}\n",
            join(moved.iter().map(|(point, _)| point.to_string())),
            join(moved.iter().flat_map(|(_, offset)| offset.map(float))),
            count = moved.len(),
            triples = 3 * moved.len(),
        );
        let _ = writeln!(connections, "\tC: \"OO\",{blend},{geometry}");
        let _ = writeln!(connections, "\tC: \"OO\",{channel},{blend}");
        let _ = writeln!(connections, "\tC: \"OO\",{shape},{channel}");
    }

    let about = if nested { "a level group inside another" } else { "a level group" };
    format!(
        "; FBX 7.4.0 project file\n\
         ; A limb modelled at three levels in {about} (M6 C14), written by\n\
         ; tools/sapphire_pipeline/src/authored_levels/fixture.rs.\n\
         FBXHeaderExtension:  {{\n\tFBXHeaderVersion: 1003\n\tFBXVersion: 7400\n\
         \tCreator: \"Sapphire test fixture\"\n}}\n\
         GlobalSettings:  {{\n\tVersion: 1000\n\tProperties70:  {{\n\
         \t\tP: \"UpAxis\", \"int\", \"Integer\", \"\",1\n\
         \t\tP: \"UpAxisSign\", \"int\", \"Integer\", \"\",1\n\
         \t\tP: \"FrontAxis\", \"int\", \"Integer\", \"\",2\n\
         \t\tP: \"FrontAxisSign\", \"int\", \"Integer\", \"\",1\n\
         \t\tP: \"CoordAxis\", \"int\", \"Integer\", \"\",0\n\
         \t\tP: \"CoordAxisSign\", \"int\", \"Integer\", \"\",1\n\
         \t\tP: \"UnitScaleFactor\", \"double\", \"Number\", \"\",100\n\
         \t}}\n}}\n\
         Objects:  {{\n{objects}}}\n\
         Connections:  {{\n{connections}}}\n"
    )
}
