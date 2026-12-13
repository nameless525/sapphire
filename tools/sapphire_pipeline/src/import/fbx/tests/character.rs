//! The test character as an FBX (M6 C13): the Blender add-on's test character
//! (`fixtures/character/test_character.glb`, M6 C3) written out as a hand-made ASCII FBX 7.4 in the FBX names
//! for anime data ([the module docs](crate::import::fbx)), which must import to the glTF's mesh within the
//! importers' parity tolerances ([`super::assert_same_triangles`]).
//!
//! [`write_character`] writes the FBX from the GLB's raw accessors, read here byte by byte rather than through
//! the glTF importer, so the importers meet only in the comparison. It writes what a Maya or 3ds Max export of
//! the same character holds, in their layouts: control points welded where every per-point value agrees, and
//! per-corner layers indexed into tables of distinct values. The colour sets are `_MATERIAL_ID` then
//! `sapphire_data`, and the UV sets `_OUTLINE_NORMAL`, `map1` and `map2`, each list in an order no other
//! reading than by name gets right. The face's `smile` gains an in-between shape, `smile_half` at 50%, which
//! the glTF can't hold. The rig is the GLB's: an `Armature` null, turned and scaled by 0.01 as an FBX's
//! arrives, over 17 limb nodes, and each mesh's skin clusters carry the GLB's inverse bind matrices.
//!
//! The committed file is the generator's byte for byte (`the_committed_fbx_is_the_generators`). After a
//! change to the generator or the GLB, write it again with
//! `SAPPHIRE_UPDATE_FBX_CHARACTER=1 cargo test -p sapphire_pipeline --lib fbx::tests::character`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use sapphire_assets::material::AnimeCharacterMaterial;
use serde_json::Value;

use super::*;
use crate::import::gltf;

/// An accessor's elements, each its components.
type Rows = Vec<Vec<f32>>;

/// The test character's GLB's folder; the FBX is a [`fixture`] beside the other FBX fixtures.
fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/character")
}

/// The in-between `smile_half` stands at this percentage of the channel's weight, and holds this share of the
/// full shape's offsets there: more than half, so the mouth rises faster first.
const IN_BETWEEN_PERCENT: f64 = 50.0;
const IN_BETWEEN_SHARE: f64 = 0.6;

/// A GLB's JSON and its binary chunk.
struct Glb {
    json: Value,
    bin: Vec<u8>,
}

impl Glb {
    fn read(bytes: &[u8]) -> Self {
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let json_length = word(12);
        let json = serde_json::from_slice(&bytes[20..20 + json_length]).unwrap();
        let bin_at = 20 + json_length;
        let bin_length = word(bin_at);
        assert_eq!(&bytes[bin_at + 4..bin_at + 8], b"BIN\0");
        Self { json, bin: bytes[bin_at + 8..bin_at + 8 + bin_length].to_vec() }
    }

    /// Accessor `index`'s elements, each its components as `f32`: normalized integers divided as glTF does
    /// (`gltf`'s readers do the same), others as they are; a sparse accessor's values over its base, or
    /// over zeros.
    fn accessor(&self, index: u64) -> Rows {
        let accessor = &self.json["accessors"][index as usize];
        let components = match accessor["type"].as_str().unwrap() {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            other => panic!("accessor type {other}"),
        };
        let kind = accessor["componentType"].as_u64().unwrap();
        let normalized = accessor.get("normalized").and_then(Value::as_bool).unwrap_or(false);
        let count = accessor["count"].as_u64().unwrap() as usize;
        let mut elements = match accessor.get("bufferView") {
            Some(view) => self.view(view.as_u64().unwrap(), accessor, kind, normalized, components, count),
            None => vec![vec![0.0; components]; count],
        };
        if let Some(sparse) = accessor.get("sparse") {
            let sparse_count = sparse["count"].as_u64().unwrap() as usize;
            let indices = &sparse["indices"];
            let at = self.view(
                indices["bufferView"].as_u64().unwrap(),
                indices,
                indices["componentType"].as_u64().unwrap(),
                false,
                1,
                sparse_count,
            );
            let values = &sparse["values"];
            let values = self.view(
                values["bufferView"].as_u64().unwrap(),
                values,
                kind,
                normalized,
                components,
                sparse_count,
            );
            for (at, value) in at.into_iter().zip(values) {
                elements[at[0] as usize] = value;
            }
        }
        elements
    }

    /// `count` elements of `components` components of type `kind` from buffer view `view`, at the byte
    /// offset `at` names.
    fn view(
        &self,
        view: u64,
        at: &Value,
        kind: u64,
        normalized: bool,
        components: usize,
        count: usize,
    ) -> Rows {
        let view = &self.json["bufferViews"][view as usize];
        let size = match kind {
            5121 => 1,
            5123 => 2,
            5125 | 5126 => 4,
            other => panic!("component type {other}"),
        };
        let stride = view.get("byteStride").and_then(Value::as_u64).map_or(components * size, |s| s as usize);
        let start = view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize
            + at.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
        (0..count)
            .map(|element| {
                (0..components)
                    .map(|component| {
                        let at = start + element * stride + component * size;
                        let bytes = &self.bin[at..at + size];
                        match (kind, normalized) {
                            (5126, _) => f32::from_le_bytes(bytes.try_into().unwrap()),
                            (5121, false) => f32::from(bytes[0]),
                            (5121, true) => f32::from(bytes[0]) / 255.0,
                            (5123, false) => f32::from(u16::from_le_bytes(bytes.try_into().unwrap())),
                            (5123, true) => {
                                f32::from(u16::from_le_bytes(bytes.try_into().unwrap())) / 65535.0
                            }
                            (5125, _) => u32::from_le_bytes(bytes.try_into().unwrap()) as f32,
                            (other, _) => panic!("component type {other}"),
                        }
                    })
                    .collect()
            })
            .collect()
    }
}

/// An `f32` as the fewest digits that read back to it through `f64`, as ufbx reads it.
fn float(x: f32) -> String {
    let short = format!("{x}");
    if short.parse::<f64>().unwrap() as f32 == x { short } else { format!("{}", f64::from(x)) }
}

/// An `f64`, in the fewest digits that read back to it.
fn double(x: f64) -> String {
    format!("{x}")
}

fn join(values: impl IntoIterator<Item = String>) -> String {
    values.into_iter().collect::<Vec<_>>().join(",")
}

/// A glTF unit quaternion's rotation as FBX's XYZ Euler angles in degrees: the matrix `Rz · Ry · Rx`.
fn euler_degrees([x, y, z, w]: [f64; 4]) -> [f64; 3] {
    let m20 = 2.0 * (x * z - w * y);
    let m21 = 2.0 * (y * z + w * x);
    let m22 = 1.0 - 2.0 * (x * x + y * y);
    let m10 = 2.0 * (x * y + w * z);
    let m00 = 1.0 - 2.0 * (y * y + z * z);
    let degrees = 180.0 / std::f64::consts::PI;
    let b = libm::asin((-m20).clamp(-1.0, 1.0));
    [libm::atan2(m21, m22) * degrees, b * degrees, libm::atan2(m10, m00) * degrees]
}

/// The octahedral encoding of a direction, in -1 to 1: its projection onto `|x| + |y| + |z| = 1`, the half
/// below `z = 0` folded over the diagonals.
fn octahedral(n: [f32; 3]) -> [f64; 2] {
    let n = n.map(f64::from);
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    let (x, y) = (n[0] / l1, n[1] / l1);
    if n[2] >= 0.0 {
        [x, y]
    } else {
        let sign = |v: f64| if v >= 0.0 { 1.0 } else { -1.0 };
        [(1.0 - y.abs()) * sign(x), (1.0 - x.abs()) * sign(y)]
    }
}

/// A 4 × 4 column-major matrix's inverse, by cofactors.
fn inverse(m: [f64; 16]) -> [f64; 16] {
    let at = |column: usize, row: usize| m[4 * column + row];
    let minor = |column: usize, row: usize| {
        let columns: Vec<usize> = (0..4).filter(|&c| c != column).collect();
        let rows: Vec<usize> = (0..4).filter(|&r| r != row).collect();
        let e = |i: usize, j: usize| at(columns[i], rows[j]);
        e(0, 0) * (e(1, 1) * e(2, 2) - e(2, 1) * e(1, 2)) - e(1, 0) * (e(0, 1) * e(2, 2) - e(2, 1) * e(0, 2))
            + e(2, 0) * (e(0, 1) * e(1, 2) - e(1, 1) * e(0, 2))
    };
    let sign = |column: usize, row: usize| if (column + row).is_multiple_of(2) { 1.0 } else { -1.0 };
    let determinant: f64 = (0..4).map(|column| at(column, 0) * sign(column, 0) * minor(column, 0)).sum();
    // The inverse's (column c, row r) is the cofactor of (column r, row c) over the determinant.
    std::array::from_fn(|i| {
        let (column, row) = (i / 4, i % 4);
        sign(row, column) * minor(row, column) / determinant
    })
}

/// One glTF vertex of a mesh, everything the FBX writes of it.
struct GltfVertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: Option<[f32; 2]>,
    color: [f32; 4],
    material_id: f32,
    outline: [f32; 3],
    /// (skin joint, weight), positive weights.
    weights: Vec<(usize, f32)>,
    /// Per morph target: position and normal deltas.
    morphs: Vec<([f32; 3], [f32; 3])>,
}

/// Distinct values in first-use order, and each use's index into them: an FBX `IndexToDirect` layer.
#[derive(Default)]
struct Indexed {
    values: Vec<String>,
    of: HashMap<String, usize>,
    indices: Vec<usize>,
}

impl Indexed {
    fn push(&mut self, value: String) {
        let next = self.values.len();
        let index = *self.of.entry(value.clone()).or_insert_with(|| {
            self.values.push(value);
            next
        });
        self.indices.push(index);
    }

    /// The layer element's two arrays, named `values` and `indices`, with their counts in components.
    fn write(&self, out: &mut String, values: &str, components: usize, indices: &str) {
        let _ = writeln!(
            out,
            "\t\t\t{values}: *{} {{\n\t\t\t\ta: {}\n\t\t\t}}",
            self.values.len() * components,
            self.values.join(",")
        );
        let _ = writeln!(
            out,
            "\t\t\t{indices}: *{} {{\n\t\t\t\ta: {}\n\t\t\t}}",
            self.indices.len(),
            join(self.indices.iter().map(usize::to_string))
        );
    }
}

/// FBX object IDs, in the order they're made.
struct Ids(u64);

impl Ids {
    fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}

/// A node's `Properties70` with its local transform.
fn transform_properties(translation: [f64; 3], rotation: [f64; 4], scale: [f64; 3]) -> String {
    let euler = euler_degrees(rotation);
    let triple = |v: [f64; 3]| join(v.map(double));
    format!(
        "\t\tProperties70:  {{\n\
         \t\t\tP: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\",{}\n\
         \t\t\tP: \"Lcl Rotation\", \"Lcl Rotation\", \"\", \"A\",{}\n\
         \t\t\tP: \"Lcl Scaling\", \"Lcl Scaling\", \"\", \"A\",{}\n\
         \t\t}}\n",
        triple(translation),
        triple(euler),
        triple(scale)
    )
}

/// The material's glTF extras as FBX user properties: a colour as a colour, three numbers as a vector, a
/// number as a number, the `rim` object's settings flattened to `rim_<setting>` (FBX properties don't nest)
/// and any other array as a string holding its JSON.
fn user_properties(extras: &serde_json::Map<String, Value>) -> String {
    let mut out = String::new();
    let mut property = |name: &str, value: &Value| match value {
        Value::Number(number) => {
            let _ = writeln!(out, "\t\t\tP: \"{name}\", \"double\", \"Number\", \"A+U\",{number}");
        }
        Value::Array(items) if items.len() == 3 && items.iter().all(Value::is_number) => {
            let (kind, flavor) =
                if name.ends_with("_color") { ("ColorRGB", "Color") } else { ("Vector", "") };
            let values = join(items.iter().map(Value::to_string));
            let _ = writeln!(out, "\t\t\tP: \"{name}\", \"{kind}\", \"{flavor}\", \"A+U\",{values}");
        }
        Value::Array(_) => {
            let json = serde_json::to_string(value).unwrap();
            let _ = writeln!(out, "\t\t\tP: \"{name}\", \"KString\", \"\", \"U\", \"{json}\"");
        }
        other => panic!("extra {name}: {other}"),
    };
    for (name, value) in extras {
        match value {
            Value::Object(settings) => {
                for (setting, value) in settings {
                    property(&format!("{name}_{setting}"), value);
                }
            }
            value => property(name, value),
        }
    }
    out
}

/// The test character as an ASCII FBX (see the [module docs](self)).
pub(crate) fn write_character(glb: &[u8]) -> String {
    let glb = Glb::read(glb);
    let json = &glb.json;
    let nodes = json["nodes"].as_array().unwrap();
    let skin = &json["skins"][0];
    let skin_joints: Vec<usize> =
        skin["joints"].as_array().unwrap().iter().map(|j| j.as_u64().unwrap() as usize).collect();
    let inverse_binds = glb.accessor(skin["inverseBindMatrices"].as_u64().unwrap());

    let mut ids = Ids(1_000_000);
    let mut objects = String::new();
    let mut connections = String::new();

    // The rig: the scene's root node and every node under it that isn't a mesh's, in glTF's order.
    let root = json["scenes"][0]["nodes"][0].as_u64().unwrap() as usize;
    let mut model_of: HashMap<usize, u64> = HashMap::new();
    let mut stack = vec![(root, 0u64)];
    while let Some((node, parent)) = stack.pop() {
        let entry = &nodes[node];
        if entry.get("mesh").is_some() {
            continue;
        }
        let name = entry["name"].as_str().unwrap();
        let triple = |key: &str, default: f64| -> [f64; 3] {
            entry.get(key).map_or([default; 3], |v| std::array::from_fn(|i| v[i].as_f64().unwrap()))
        };
        let rotation: [f64; 4] = entry
            .get("rotation")
            .map_or([0.0, 0.0, 0.0, 1.0], |v| std::array::from_fn(|i| v[i].as_f64().unwrap()));
        let (model, attribute) = (ids.next(), ids.next());
        let kind = if skin_joints.contains(&node) { "LimbNode" } else { "Null" };
        let flags =
            if kind == "LimbNode" { "\t\tTypeFlags: \"Skeleton\"\n" } else { "\t\tTypeFlags: \"Null\"\n" };
        let _ = write!(
            objects,
            "\tNodeAttribute: {attribute}, \"NodeAttribute::{name}\", \"{kind}\" {{\n{flags}\t}}\n\
             \tModel: {model}, \"Model::{name}\", \"{kind}\" {{\n\t\tVersion: 232\n{}\t\tShading: Y\n\t}}\n",
            transform_properties(triple("translation", 0.0), rotation, triple("scale", 1.0))
        );
        let _ = writeln!(connections, "\tC: \"OO\",{attribute},{model}");
        let _ = writeln!(connections, "\tC: \"OO\",{model},{parent}");
        model_of.insert(node, model);
        if let Some(children) = entry.get("children").and_then(Value::as_array) {
            stack.extend(children.iter().rev().map(|child| (child.as_u64().unwrap() as usize, model)));
        }
    }

    // The materials, each with its extras as user properties.
    let mut material_ids = Vec::new();
    for material in json["materials"].as_array().unwrap() {
        let id = ids.next();
        let name = material["name"].as_str().unwrap();
        let base: Vec<String> = material["pbrMetallicRoughness"]["baseColorFactor"].as_array().unwrap()[..3]
            .iter()
            .map(|c| float(c.as_f64().unwrap() as f32))
            .collect();
        let extras =
            material.get("extras").and_then(Value::as_object).map(user_properties).unwrap_or_default();
        let _ = write!(
            objects,
            "\tMaterial: {id}, \"Material::{name}\", \"\" {{\n\t\tVersion: 102\n\t\tShadingModel: \"phong\"\n\
             \t\tMultiLayer: 0\n\t\tProperties70:  {{\n\
             \t\t\tP: \"DiffuseColor\", \"Color\", \"\", \"A\",{}\n\
             \t\t\tP: \"DiffuseFactor\", \"Number\", \"\", \"A\",1\n{extras}\t\t}}\n\t}}\n",
            base.join(",")
        );
        material_ids.push(id);
    }

    // The meshes, at the scene's root under the identity: a skinned glTF mesh's own node is ignored, so its
    // vertices are already where the skin binds them.
    for node in nodes.iter().filter(|node| node.get("mesh").is_some()) {
        let name = node["name"].as_str().unwrap();
        let mesh = &json["meshes"][node["mesh"].as_u64().unwrap() as usize];
        let target_names: Vec<&str> = mesh
            .get("extras")
            .and_then(|extras| extras.get("targetNames"))
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |names| names.iter().map(|n| n.as_str().unwrap()).collect());

        // Every primitive's vertices, and its triangles over them, with its material.
        let mut vertices: Vec<GltfVertex> = Vec::new();
        let mut triangles: Vec<([usize; 3], usize)> = Vec::new();
        let mut materials: Vec<usize> = Vec::new();
        for primitive in mesh["primitives"].as_array().unwrap() {
            let attributes = &primitive["attributes"];
            let read = |semantic: &str| attributes.get(semantic).map(|a| glb.accessor(a.as_u64().unwrap()));
            let positions = read("POSITION").unwrap();
            let count = positions.len();
            let column = |values: Option<Rows>, default: &[f32]| -> Rows {
                values.unwrap_or_else(|| vec![default.to_vec(); count])
            };
            let normals = read("NORMAL").unwrap();
            let uvs = read("TEXCOORD_0");
            let colors = column(read("COLOR_0"), &[1.0; 4]);
            let ids = column(read("_MATERIAL_ID"), &[0.0]);
            let outlines = read("_OUTLINE_NORMAL").unwrap();
            let (joints, weights) = (read("JOINTS_0").unwrap(), read("WEIGHTS_0").unwrap());
            let targets: Vec<(Rows, Rows)> =
                primitive.get("targets").and_then(Value::as_array).map_or_else(Vec::new, |targets| {
                    targets
                        .iter()
                        .map(|t| {
                            (
                                glb.accessor(t["POSITION"].as_u64().unwrap()),
                                glb.accessor(t["NORMAL"].as_u64().unwrap()),
                            )
                        })
                        .collect()
                });
            let base = vertices.len();
            for v in 0..count {
                let three = |values: &[Vec<f32>]| [values[v][0], values[v][1], values[v][2]];
                vertices.push(GltfVertex {
                    position: three(&positions),
                    normal: three(&normals),
                    uv: uvs.as_ref().map(|uvs| [uvs[v][0], uvs[v][1]]),
                    color: [colors[v][0], colors[v][1], colors[v][2], colors[v][3]],
                    material_id: ids[v][0],
                    outline: three(&outlines),
                    weights: (0..4)
                        .filter(|&k| weights[v][k] > 0.0)
                        .map(|k| (joints[v][k] as usize, weights[v][k]))
                        .collect(),
                    morphs: targets.iter().map(|(p, n)| (three(p), three(n))).collect(),
                });
            }
            let material = primitive["material"].as_u64().unwrap() as usize;
            let slot = materials.iter().position(|&m| m == material).unwrap_or_else(|| {
                materials.push(material);
                materials.len() - 1
            });
            let indices = glb.accessor(primitive["indices"].as_u64().unwrap());
            for triangle in indices.chunks(3) {
                triangles.push((std::array::from_fn(|k| base + triangle[k][0] as usize), slot));
            }
        }

        // Control points: glTF vertices welded where everything an FBX keeps per point agrees.
        let mut points: Vec<usize> = Vec::new();
        let mut point_of_key: HashMap<String, usize> = HashMap::new();
        let point_of: Vec<usize> = vertices
            .iter()
            .enumerate()
            .map(|(index, vertex)| {
                let key =
                    format!("{:?}", (vertex.position.map(f32::to_bits), &vertex.weights, &vertex.morphs));
                *point_of_key.entry(key).or_insert_with(|| {
                    points.push(index);
                    points.len() - 1
                })
            })
            .collect();

        let (geometry, model) = (ids.next(), ids.next());
        let mut polygons = Vec::new();
        let [mut normals, mut outline, mut map1, mut map2, mut material_id, mut data] =
            std::array::from_fn(|_| Indexed::default());
        let textured = vertices.iter().all(|v| v.uv.is_some());
        for &(corners, _) in &triangles {
            for (k, &corner) in corners.iter().enumerate() {
                let point = point_of[corner] as i64;
                polygons.push(if k == 2 { -(point + 1) } else { point });
                let vertex = &vertices[corner];
                normals.push(join(vertex.normal.map(float)));
                outline.push(join(octahedral(vertex.outline).map(double)));
                if let Some([u, v]) = vertex.uv {
                    // FBX's V runs up the image.
                    map1.push(join([float(u), double(1.0 - f64::from(v))]));
                    map2.push(join([double(f64::from(u) * 0.5), double(0.5 + f64::from(v) * 0.5)]));
                }
                material_id.push(join([
                    double(f64::from(vertex.material_id) / 7.0),
                    "0".into(),
                    "0".into(),
                    "1".into(),
                ]));
                data.push(join(vertex.color.map(float)));
            }
        }
        let _ = write!(
            objects,
            "\tGeometry: {geometry}, \"Geometry::{name}\", \"Mesh\" {{\n\
             \t\tVertices: *{} {{\n\t\t\ta: {}\n\t\t}}\n\
             \t\tPolygonVertexIndex: *{} {{\n\t\t\ta: {}\n\t\t}}\n\
             \t\tGeometryVersion: 124\n",
            3 * points.len(),
            join(points.iter().flat_map(|&v| vertices[v].position.map(float))),
            polygons.len(),
            join(polygons.iter().map(i64::to_string)),
        );
        let layer = |out: &mut String, kind: &str, index: usize, name: &str, mapping: &str| {
            let _ = write!(
                out,
                "\t\t{kind}: {index} {{\n\t\t\tVersion: 101\n\t\t\tName: \"{name}\"\n\
                 \t\t\tMappingInformationType: \"{mapping}\"\n\t\t\tReferenceInformationType: \"IndexToDirect\"\n"
            );
        };
        layer(&mut objects, "LayerElementNormal", 0, "", "ByPolygonVertex");
        normals.write(&mut objects, "Normals", 3, "NormalsIndex");
        objects += "\t\t}\n";
        let mut uv_sets = vec![("_OUTLINE_NORMAL", &outline)];
        if textured {
            uv_sets.extend([("map1", &map1), ("map2", &map2)]);
        }
        for (index, (set, values)) in uv_sets.iter().enumerate() {
            layer(&mut objects, "LayerElementUV", index, set, "ByPolygonVertex");
            values.write(&mut objects, "UV", 2, "UVIndex");
            objects += "\t\t}\n";
        }
        let color_sets = [("_MATERIAL_ID", &material_id), ("sapphire_data", &data)];
        for (index, (set, values)) in color_sets.iter().enumerate() {
            layer(&mut objects, "LayerElementColor", index, set, "ByPolygonVertex");
            values.write(&mut objects, "Colors", 4, "ColorIndex");
            objects += "\t\t}\n";
        }
        let _ = write!(
            objects,
            "\t\tLayerElementMaterial: 0 {{\n\t\t\tVersion: 101\n\t\t\tName: \"\"\n\
             \t\t\tMappingInformationType: \"ByPolygon\"\n\t\t\tReferenceInformationType: \"IndexToDirect\"\n\
             \t\t\tMaterials: *{} {{\n\t\t\t\ta: {}\n\t\t\t}}\n\t\t}}\n",
            triangles.len(),
            join(triangles.iter().map(|(_, slot)| slot.to_string()))
        );
        let layers = uv_sets.len().max(color_sets.len());
        for index in 0..layers {
            let mut elements = String::new();
            let mut element = |kind: &str| {
                let _ = write!(
                    elements,
                    "\t\t\tLayerElement:  {{\n\t\t\t\tType: \"{kind}\"\n\t\t\t\tTypedIndex: {index}\n\t\t\t}}\n"
                );
            };
            if index == 0 {
                element("LayerElementNormal");
                element("LayerElementMaterial");
            }
            if index < uv_sets.len() {
                element("LayerElementUV");
            }
            if index < color_sets.len() {
                element("LayerElementColor");
            }
            let _ = write!(objects, "\t\tLayer: {index} {{\n\t\t\tVersion: 100\n{elements}\t\t}}\n");
        }
        objects += "\t}\n";
        let _ = write!(
            objects,
            "\tModel: {model}, \"Model::{name}\", \"Mesh\" {{\n\t\tVersion: 232\n\t\tShading: T\n\
             \t\tCulling: \"CullingOff\"\n\t}}\n"
        );
        let _ = writeln!(connections, "\tC: \"OO\",{geometry},{model}");
        let _ = writeln!(connections, "\tC: \"OO\",{model},0");
        for &material in &materials {
            let _ = writeln!(connections, "\tC: \"OO\",{},{model}", material_ids[material]);
        }

        // The skin: a cluster for each joint the mesh's points lean on, with the GLB's inverse bind matrix as
        // its mesh-to-bone `Transform` (the mesh stands at the identity) and the bone's bind as `TransformLink`.
        let deformer = ids.next();
        let _ = write!(
            objects,
            "\tDeformer: {deformer}, \"Deformer::{name}\", \"Skin\" {{\n\t\tVersion: 101\n\
             \t\tLink_DeformAcuracy: 50\n\t}}\n"
        );
        let _ = writeln!(connections, "\tC: \"OO\",{deformer},{geometry}");
        for (joint, &joint_node) in skin_joints.iter().enumerate() {
            let influences: Vec<(usize, f32)> = points
                .iter()
                .enumerate()
                .filter_map(|(point, &vertex)| {
                    let weight: f32 =
                        vertices[vertex].weights.iter().filter(|(j, _)| *j == joint).map(|(_, w)| w).sum();
                    (weight > 0.0).then_some((point, weight))
                })
                .collect();
            if influences.is_empty() {
                continue;
            }
            let cluster = ids.next();
            let bone = nodes[joint_node]["name"].as_str().unwrap();
            let transform: [f64; 16] = std::array::from_fn(|i| f64::from(inverse_binds[joint][i]));
            let _ = write!(
                objects,
                "\tDeformer: {cluster}, \"SubDeformer::{bone}\", \"Cluster\" {{\n\t\tVersion: 100\n\
                 \t\tUserData: \"\", \"\"\n\
                 \t\tIndexes: *{count} {{\n\t\t\ta: {}\n\t\t}}\n\
                 \t\tWeights: *{count} {{\n\t\t\ta: {}\n\t\t}}\n\
                 \t\tTransform: *16 {{\n\t\t\ta: {}\n\t\t}}\n\
                 \t\tTransformLink: *16 {{\n\t\t\ta: {}\n\t\t}}\n\t}}\n",
                join(influences.iter().map(|(point, _)| point.to_string())),
                join(influences.iter().map(|&(_, weight)| float(weight))),
                join(transform.map(double)),
                join(inverse(transform).map(double)),
                count = influences.len(),
            );
            let _ = writeln!(connections, "\tC: \"OO\",{cluster},{deformer}");
            let _ = writeln!(connections, "\tC: \"OO\",{},{cluster}", model_of[&joint_node]);
        }

        // Blend shapes: each target a channel of its full shape, and `smile` an in-between too.
        if target_names.is_empty() {
            continue;
        }
        let blend = ids.next();
        let _ = writeln!(
            objects,
            "\tDeformer: {blend}, \"Deformer::{name}\", \"BlendShape\" {{\n\t\tVersion: 100\n\t}}"
        );
        let _ = writeln!(connections, "\tC: \"OO\",{blend},{geometry}");
        for (target, &channel_name) in target_names.iter().enumerate() {
            let moved: Vec<(usize, [f64; 3], [f64; 3])> = points
                .iter()
                .enumerate()
                .filter_map(|(point, &vertex)| {
                    let (position, normal) = vertices[vertex].morphs[target];
                    (position != [0.0; 3] || normal != [0.0; 3])
                        .then(|| (point, position.map(f64::from), normal.map(f64::from)))
                })
                .collect();
            let mut shape = |shape_name: &str, share: f64| {
                let id = ids.next();
                let scaled = |v: [f64; 3]| join(v.map(|c| double(c * share)));
                let _ = write!(
                    objects,
                    "\tGeometry: {id}, \"Geometry::{shape_name}\", \"Shape\" {{\n\t\tVersion: 100\n\
                     \t\tIndexes: *{count} {{\n\t\t\ta: {}\n\t\t}}\n\
                     \t\tVertices: *{triples} {{\n\t\t\ta: {}\n\t\t}}\n\
                     \t\tNormals: *{triples} {{\n\t\t\ta: {}\n\t\t}}\n\t}}\n",
                    join(moved.iter().map(|(point, _, _)| point.to_string())),
                    join(moved.iter().map(|&(_, position, _)| scaled(position))),
                    join(moved.iter().map(|&(_, _, normal)| scaled(normal))),
                    count = moved.len(),
                    triples = 3 * moved.len(),
                );
                id
            };
            let in_between = (channel_name == "smile").then(|| shape("smile_half", IN_BETWEEN_SHARE));
            let full = shape(channel_name, 1.0);
            let channel = ids.next();
            let weights = match in_between {
                Some(_) => format!("*2 {{\n\t\t\ta: {},100\n\t\t}}", double(IN_BETWEEN_PERCENT)),
                None => "*1 {\n\t\t\ta: 100\n\t\t}".to_owned(),
            };
            let _ = write!(
                objects,
                "\tDeformer: {channel}, \"SubDeformer::{channel_name}\", \"BlendShapeChannel\" {{\n\
                 \t\tVersion: 100\n\t\tDeformPercent: 0\n\t\tFullWeights: {weights}\n\t}}\n"
            );
            let _ = writeln!(connections, "\tC: \"OO\",{channel},{blend}");
            for shape in in_between.into_iter().chain([full]) {
                let _ = writeln!(connections, "\tC: \"OO\",{shape},{channel}");
            }
        }
    }

    format!(
        "; FBX 7.4.0 project file\n\
         ; The Blender add-on's test character in the FBX names for anime data (M6 C13), written by\n\
         ; tools/sapphire_pipeline/src/import/fbx/tests/character.rs from test_character.glb.\n\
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

fn glb_bytes() -> Vec<u8> {
    fs::read(folder().join("test_character.glb")).unwrap()
}

fn fbx_character() -> ImportedMesh {
    import(&fixture("test_character.fbx")).expect("import the FBX")
}

fn gltf_character() -> ImportedMesh {
    gltf::import(&folder().join("test_character.glb")).expect("import the glTF")
}

#[test]
fn the_committed_fbx_is_the_generators() {
    let written = write_character(&glb_bytes());
    let path = fixture("test_character.fbx");
    if std::env::var_os("SAPPHIRE_UPDATE_FBX_CHARACTER").is_some() {
        fs::write(&path, &written).unwrap();
    }
    let committed = fs::read_to_string(&path).unwrap();
    assert!(
        committed == written,
        "the committed FBX isn't the generator's: write it again (the module docs say how)"
    );
}

/// The parity test (M6 C13's done-when): the FBX imports to the glTF's mesh, every triangle in its slot within
/// the importers' tolerances ([`super::distance`]), data colour, material IDs and outline normals included;
/// the same slots and generated materials, extras and all; the same joints standing in the same places; and
/// the same morph target, besides the FBX's in-between.
#[test]
fn the_test_character_imports_from_fbx_as_from_its_gltf() {
    let (mut fbx, gltf) = (fbx_character(), gltf_character());
    assert_cooks(&fbx);
    let half =
        fbx.morph_targets.iter().position(|target| target.name == "smile_half").expect("the in-between");
    fbx.morph_targets.remove(half);
    assert_same_triangles(&fbx, &gltf);
    assert_eq!(fbx.vertices.len(), gltf.vertices.len(), "corners merge into the same vertices");
    // The worst of each attribute over the matched corners, for the record (`--nocapture`).
    let gaps = worst_gaps(&fbx, &gltf);
    eprintln!("worst gaps, FBX against glTF: {gaps:#?}");
    eprintln!(
        "{} vertices, {} triangles, {} joints",
        fbx.vertices.len(),
        fbx.indices.len() / 3,
        fbx.skin.as_ref().map_or(0, |skin| skin.joints.len())
    );
    assert_eq!((gaps["material ID"], gaps["outline authored"]), (0.0, 0.0));

    // What the comparison held isn't trivial: the anime data is there to compare.
    let ids: BTreeMap<u8, usize> = fbx.vertices.iter().fold(BTreeMap::new(), |mut ids, vertex| {
        *ids.entry(vertex.flags.material_id().get()).or_default() += 1;
        ids
    });
    assert_eq!(ids.keys().copied().collect::<Vec<_>>(), [0, 1, 2], "{ids:?}");
    assert!(fbx.authored_outline.iter().all(|&authored| authored), "every mesh has `_OUTLINE_NORMAL`");
    assert!(fbx.vertices.iter().any(|v| Vec3::from(v.outline_normal).dot(Vec3::from(v.normal)) < 0.99));
    assert!(fbx.vertices.iter().any(|v| v.color == [255, 128, 64]), "the face's data colour");

    let materials = |mesh: &ImportedMesh| -> BTreeMap<String, AnimeCharacterMaterial> {
        mesh.materials.iter().map(|m| (m.name.clone(), m.generated.clone())).collect()
    };
    let (fbx_materials, gltf_materials) = (materials(&fbx), materials(&gltf));
    assert_eq!(fbx_materials.keys().collect::<Vec<_>>(), ["Cloth", "Face", "Hair", "Skin"]);
    assert_eq!(fbx_materials, gltf_materials, "the extras, as user properties");
    assert_ne!(
        fbx_materials["Hair"],
        AnimeCharacterMaterial { base_color: fbx_materials["Hair"].base_color, ..Default::default() }
    );

    let (fbx_skin, gltf_skin) = (fbx.skin.as_ref().unwrap(), gltf.skin.as_ref().unwrap());
    let joints = |skin: &ImportedSkin| -> Vec<(String, Option<u16>)> {
        skin.joints.iter().map(|joint| (joint.name.clone(), joint.parent)).collect()
    };
    assert_eq!(joints(fbx_skin), joints(gltf_skin));
    for ((joint, a), b) in fbx_skin.joints.iter().zip(rest_world(fbx_skin)).zip(rest_world(gltf_skin)) {
        assert!(a.abs_diff_eq(b, 1e-5), "{}: {a} vs {b}", joint.name);
    }
    let targets = |mesh: &ImportedMesh| -> Vec<(String, f32)> {
        mesh.morph_targets.iter().map(|t| (t.name.clone(), t.default_weight)).collect()
    };
    assert_eq!(targets(&fbx), [("smile".to_owned(), 0.0)]);
    assert_eq!(targets(&fbx), targets(&gltf));
}

/// The worst difference of each corner attribute between the FBX's triangles and the glTF's each is matched
/// to, as [`assert_same_triangles`] matches them.
fn worst_gaps(fbx: &ImportedMesh, gltf: &ImportedMesh) -> BTreeMap<&'static str, f32> {
    let (fbx_slots, gltf_slots) = (triangles(fbx), triangles(gltf));
    let mut worst: BTreeMap<&'static str, f32> = BTreeMap::new();
    let mut note = |name: &'static str, gap: f32| {
        let entry = worst.entry(name).or_insert(0.0);
        *entry = entry.max(gap);
    };
    for (slot, fbx_triangles) in &fbx_slots {
        let mut unmatched = gltf_slots[slot].clone();
        for triangle in fbx_triangles {
            let (best, _) = unmatched
                .iter()
                .enumerate()
                .map(|(index, other)| (index, triangle_distance(triangle, other)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            let other = unmatched.swap_remove(best);
            let shift = (0..3)
                .min_by(|&x, &y| {
                    let gap = |shift: usize| {
                        (0..3).map(|k| distance(&triangle[k], &other[(k + shift) % 3])).fold(0.0, f32::max)
                    };
                    gap(x).total_cmp(&gap(y))
                })
                .unwrap();
            for k in 0..3 {
                let (a, b) = (&triangle[k], &other[(k + shift) % 3]);
                note("position (m)", (a.position - b.position).abs().max_element());
                note("normal", (a.normal - b.normal).abs().max_element());
                note("outline normal", (a.outline - b.outline).abs().max_element());
                note("uv", (a.uv - b.uv).abs().max_element());
                let color = a.color.iter().zip(b.color).map(|(&x, y)| x.abs_diff(y)).max().unwrap_or(0);
                note("data colour (steps)", f32::from(color));
                note("material ID", f32::from(a.material_id.abs_diff(b.material_id)));
                note("outline authored", f32::from(u8::from(a.authored != b.authored)));
                note("skinned position (m)", (a.skinned - b.skinned).abs().max_element());
                for (x, y) in a.influences.iter().zip(&b.influences) {
                    note("weight", (x.1 - y.1).abs());
                }
                for (x, y) in a.morphs.iter().zip(&b.morphs) {
                    note("morph position (m)", (x.0 - y.0).abs().max_element());
                    note("morph normal", (x.1 - y.1).abs().max_element());
                }
            }
        }
    }
    worst
}

/// The in-between is a target of its own, named after its shape, holding its shape's offsets; at rest each of
/// a channel's targets takes the weight FBX gives its shape at the channel's weight.
#[test]
fn an_in_between_shape_is_a_target_resting_at_its_share_of_the_channel() {
    let fbx = fbx_character();
    let target = |mesh: &ImportedMesh, name: &str| {
        mesh.morph_targets.iter().find(|t| t.name == name).cloned().unwrap()
    };
    let (full, half) = (target(&fbx, "smile"), target(&fbx, "smile_half"));
    assert!(!full.deltas.is_empty());
    let half_of: HashMap<u32, Vec3> =
        half.deltas.iter().map(|d| (d.vertex, Vec3::from(d.position))).collect();
    for delta in &full.deltas {
        let expected = Vec3::from(delta.position) * IN_BETWEEN_SHARE as f32;
        let found = half_of.get(&delta.vertex).copied().unwrap_or(Vec3::ZERO);
        assert!(found.abs_diff_eq(expected, 2e-5), "vertex {}: {found} vs {expected}", delta.vertex);
    }

    // At a channel weight w the in-between at 0.5 and the full shape at 1 split it: below 0.5 the in-between
    // alone, between them a blend, and past 1 and under 0 the nearest two extrapolated.
    for (percent, expected_half, expected_full) in
        [(25.0, 0.5, 0.0), (75.0, 0.5, 0.5), (100.0, 0.0, 1.0), (120.0, -0.4, 1.4), (-10.0, -0.2, 0.0)]
    {
        let text = write_character(&glb_bytes()).replace(
            "DeformPercent: 0\n\t\tFullWeights: *2",
            &format!("DeformPercent: {percent}\n\t\tFullWeights: *2"),
        );
        let mesh = import_slice(text.as_bytes()).unwrap();
        // The split is ufbx's own, to the bit.
        let scene = load(text.as_bytes(), false, false).unwrap();
        let channel = scene.blend_channels.iter().find(|c| &*c.element.name == "smile").unwrap();
        let effective: Vec<f64> = channel.keyframes.iter().map(|key| key.effective_weight).collect();
        assert_eq!(channel_split(&channel_keys(channel), channel.weight), effective, "at {percent}%");
        let weights = (target(&mesh, "smile_half").default_weight, target(&mesh, "smile").default_weight);
        assert!(
            (weights.0 - expected_half).abs() < 1e-6 && (weights.1 - expected_full).abs() < 1e-6,
            "at {percent}%: {weights:?}"
        );
    }
    // An unnamed in-between is named after its channel and its percentage, rounded to two decimals.
    let text = write_character(&glb_bytes())
        .replace("\"Geometry::smile_half\"", "\"Geometry::\"")
        .replace("a: 50,100", "a: 33.3,100");
    let names: Vec<String> =
        import_slice(text.as_bytes()).unwrap().morph_targets.into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["smile@33.3", "smile"]);
}

/// The committed FBX with its axes (`UpAxis`, `UpAxisSign`, `FrontAxis`, `FrontAxisSign`, `CoordAxis`,
/// `CoordAxisSign`) and `UnitScaleFactor` replaced.
fn with_axes(text: &str, axes: [i32; 6], unit: f64) -> String {
    let names = ["UpAxis", "UpAxisSign", "FrontAxis", "FrontAxisSign", "CoordAxis", "CoordAxisSign"];
    let mut out = text.to_owned();
    for ((name, value), default) in names.iter().zip(axes).zip([1, 1, 2, 1, 0, 1]) {
        let from = format!("P: \"{name}\", \"int\", \"Integer\", \"\",{default}\n");
        assert!(out.contains(&from), "{name}");
        out = out.replacen(&from, &format!("P: \"{name}\", \"int\", \"Integer\", \"\",{value}\n"), 1);
    }
    let from = "P: \"UnitScaleFactor\", \"double\", \"Number\", \"\",100\n";
    assert!(out.contains(from));
    out.replacen(from, &format!("P: \"UnitScaleFactor\", \"double\", \"Number\", \"\",{unit}\n"), 1)
}

/// Outline normals turn with the normals through every conversion the load makes: a left-handed file's
/// mirror (which ufbx applies to geometry, not UV sets), a Z-up file's turn and a centimetre file's scale. Each
/// triangle's corners keep the angle between their normal and outline normal, within 1e-4 in its cosine.
#[test]
fn outline_normals_follow_the_files_axes_handedness_and_units() {
    let text = String::from_utf8(fs::read(fixture("test_character.fbx")).unwrap()).unwrap();
    let cosines = |mesh: &ImportedMesh| -> Vec<[f32; 3]> {
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| {
                let mut corner = triangle.map(|index| {
                    let vertex = &mesh.vertices[index as usize];
                    Vec3::from(vertex.normal).dot(Vec3::from(vertex.outline_normal))
                });
                corner.sort_by(f32::total_cmp);
                corner
            })
            .collect()
    };
    let right = cosines(&import_slice(text.as_bytes()).unwrap());
    for (label, axes, unit) in [
        ("left-handed, Y up, metres", [1, 1, 2, 1, 0, -1], 100.0),
        ("right-handed, Z up, centimetres", [2, 1, 1, -1, 0, 1], 1.0),
        ("left-handed, Z up, centimetres", [2, 1, 1, -1, 0, -1], 1.0),
    ] {
        let mesh = import_slice(with_axes(&text, axes, unit).as_bytes()).unwrap();
        let other = cosines(&mesh);
        assert_eq!(other.len(), right.len(), "{label}");
        let worst = right
            .iter()
            .flatten()
            .zip(other.iter().flatten())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 1e-4, "{label}: a corner's cosine moved by {worst}");
    }
}
