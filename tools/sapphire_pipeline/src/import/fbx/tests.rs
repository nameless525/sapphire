use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;

use glam::{Mat4, Quat, Vec2, Vec3};
use sapphire_assets::mesh::{Bounds, MeshError, PositionFormat};

use super::*;
use crate::cook::{Cook, CookError, cook_mesh};
use crate::import::gltf;
use crate::meta::MeshSettings;
use crate::test_util::TempDir;

mod character;

/// An FBX fixture by file name: one `tools/blender/fbx_fixtures.py` made, or the test character
/// `character`'s generator wrote.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/fbx").join(name)
}

/// VVayToyek's pavilion (CC0, `content/third_party/`), a real file from Blender 3.2.
fn pavilion() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../content/third_party/vvaytoyek_chinese_pavilion/chinese_four_corner_pavilion.fbx")
}

/// Packs and reads back `mesh`, so every structural invariant of the cooked format is checked.
fn assert_cooks(mesh: &ImportedMesh) {
    let bytes =
        mesh.pack(PositionFormat::Float32, &BTreeMap::new()).expect("pack").to_cooked().expect("cook");
    sapphire_assets::mesh::Mesh::read(&bytes).expect("a valid cooked mesh");
}

/// One triangle corner, with everything a vertex holds in world terms: joints by name, and the
/// position the skin puts it at in the rest pose.
#[derive(Clone, Debug)]
struct Corner {
    position: Vec3,
    normal: Vec3,
    uv: Vec2,
    color: [u8; 3],
    /// The outline normal, whether the source authored it, and the material ID (M6 C13).
    outline: Vec3,
    authored: bool,
    material_id: u8,
    /// Where the rest pose's skinning matrices put it; its position when unskinned.
    skinned: Vec3,
    /// (joint name, weight), by name.
    influences: Vec<(String, f32)>,
    /// Per morph target, by name: its position and normal deltas.
    morphs: Vec<(Vec3, Vec3)>,
    /// Whether every vertex at its position shares its normal: it lies on no hard edge.
    smooth: bool,
}

/// Each joint's model-space rest transform.
fn rest_world(skin: &ImportedSkin) -> Vec<Mat4> {
    let mut world: Vec<Mat4> = Vec::with_capacity(skin.joints.len());
    for joint in &skin.joints {
        let JointTransform { translation, rotation, scale } = joint.rest;
        let local = Mat4::from_scale_rotation_translation(
            Vec3::from(scale),
            Quat::from_array(rotation),
            Vec3::from(translation),
        );
        world.push(joint.parent.map_or(local, |parent| world[usize::from(parent)] * local));
    }
    world
}

/// Every triangle of every slot, by slot name, with its corners in file order.
fn triangles(mesh: &ImportedMesh) -> BTreeMap<String, Vec<[Corner; 3]>> {
    let skinning: Vec<Mat4> = mesh.skin.as_ref().map_or_else(Vec::new, |skin| {
        let world = rest_world(skin);
        skin.binds
            .iter()
            .map(|bind| world[usize::from(bind.joint)] * Mat4::from_cols_array_2d(&bind.inverse_bind_matrix))
            .collect()
    });
    let mut targets: Vec<&ImportedMorphTarget> = mesh.morph_targets.iter().collect();
    targets.sort_by(|a, b| a.name.cmp(&b.name));
    let deltas: Vec<HashMap<u32, (Vec3, Vec3)>> = targets
        .iter()
        .map(|target| {
            target.deltas.iter().map(|d| (d.vertex, (Vec3::from(d.position), Vec3::from(d.normal)))).collect()
        })
        .collect();
    let mut normals_at: HashMap<[u32; 3], Vec<Vec3>> = HashMap::new();
    for vertex in &mesh.vertices {
        normals_at.entry(vertex.position.map(f32::to_bits)).or_default().push(Vec3::from(vertex.normal));
    }
    let corner = |index: u32| {
        let vertex = &mesh.vertices[index as usize];
        let position = Vec3::from(vertex.position);
        let (skinned, influences) = match &mesh.skin {
            Some(skin) => {
                let weights = skin.weights[index as usize];
                let skinned = weights
                    .binds
                    .iter()
                    .zip(weights.weights)
                    .map(|(&bind, weight)| skinning[usize::from(bind)].transform_point3(position) * weight)
                    .sum();
                let mut influences: Vec<(String, f32)> = weights
                    .binds
                    .iter()
                    .zip(weights.weights)
                    .filter(|&(_, weight)| weight > 0.0)
                    .map(|(&bind, weight)| {
                        let joint = skin.binds[usize::from(bind)].joint;
                        (skin.joints[usize::from(joint)].name.clone(), weight)
                    })
                    .collect();
                influences.sort_by(|a, b| a.0.cmp(&b.0));
                (skinned, influences)
            }
            None => (position, Vec::new()),
        };
        Corner {
            position,
            normal: Vec3::from(vertex.normal),
            uv: Vec2::from(vertex.uv),
            color: vertex.color,
            outline: Vec3::from(vertex.outline_normal),
            authored: mesh.authored_outline[index as usize],
            material_id: vertex.flags.material_id().get(),
            skinned,
            influences,
            morphs: deltas.iter().map(|deltas| deltas.get(&index).copied().unwrap_or_default()).collect(),
            smooth: normals_at[&vertex.position.map(f32::to_bits)]
                .iter()
                .all(|normal| normal.abs_diff_eq(Vec3::from(vertex.normal), 1e-3)),
        }
    };
    let mut slots: BTreeMap<String, Vec<[Corner; 3]>> = BTreeMap::new();
    for submesh in &mesh.lods[0].submeshes {
        let name = mesh.materials[submesh.material as usize].name.clone();
        let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
        let list = slots.entry(name).or_default();
        for &[a, b, c] in mesh.indices[range].as_chunks::<3>().0 {
            list.push([corner(a), corner(b), corner(c)]);
        }
    }
    slots
}

/// How far apart two corners are, the worst of their attributes in units of each one's
/// tolerance; under 1 is a match.
///
/// Normals and outline normals get 1e-4 a component: Blender's glTF exporter rounds them to four
/// decimals (and its morph normals before subtracting), a hundredth of a degree, under the cooked
/// encoding's precision. Colors may differ by one step: glTF stores them in 16 bits. Material IDs
/// and whether the outline normal is authored must be equal. Morph normal deltas
/// are compared away from hard edges only: FBX blend shapes offset each vertex's normal, so
/// Blender writes the change of its vertex normal, which is the change of its corners' normals
/// only where they are all one.
fn distance(a: &Corner, b: &Corner) -> f32 {
    let finite = |corner: &Corner| {
        corner.position.is_finite()
            && corner.normal.is_finite()
            && corner.outline.is_finite()
            && corner.uv.is_finite()
            && corner.skinned.is_finite()
            && corner.influences.iter().all(|(_, weight)| weight.is_finite())
            && corner.morphs.iter().all(|(position, normal)| position.is_finite() && normal.is_finite())
    };
    if !finite(a) || !finite(b) {
        return f32::INFINITY;
    }
    let mut worst = (a.position - b.position).abs().max_element() / 2e-5;
    worst = worst.max((a.normal - b.normal).abs().max_element() / 1e-4);
    worst = worst.max((a.outline - b.outline).abs().max_element() / 1e-4);
    if a.authored != b.authored || a.material_id != b.material_id {
        return f32::INFINITY;
    }
    worst = worst.max((a.uv - b.uv).abs().max_element() / 1e-6);
    let color = a.color.iter().zip(b.color).map(|(&x, y)| x.abs_diff(y)).max().unwrap_or(0);
    worst = worst.max(f32::from(color) / 1.5);
    worst = worst.max((a.skinned - b.skinned).abs().max_element() / 2e-5);
    if a.influences.len() != b.influences.len()
        || a.influences.iter().zip(&b.influences).any(|(x, y)| x.0 != y.0)
    {
        return f32::INFINITY;
    }
    for (x, y) in a.influences.iter().zip(&b.influences) {
        worst = worst.max((x.1 - y.1).abs() / 1e-4);
    }
    for (x, y) in a.morphs.iter().zip(&b.morphs) {
        worst = worst.max((x.0 - y.0).abs().max_element() / 2e-5);
        if a.smooth && b.smooth {
            worst = worst.max((x.1 - y.1).abs().max_element() / 2e-4);
        }
    }
    worst
}

/// The corners of `b` matched to `a`'s, keeping the winding: `b` rotated so its corners pair
/// with `a`'s in order, or `None` when no rotation does.
fn triangle_distance(a: &[Corner; 3], b: &[Corner; 3]) -> f32 {
    (0..3)
        .map(|shift| (0..3).map(|k| distance(&a[k], &b[(k + shift) % 3])).fold(0.0, f32::max))
        .fold(f32::INFINITY, f32::min)
}

/// Asserts the two imports hold the same triangles in the same slots, in any order, each within
/// its attributes' tolerances.
fn assert_same_triangles(fbx: &ImportedMesh, gltf: &ImportedMesh) {
    let (fbx_slots, gltf_slots) = (triangles(fbx), triangles(gltf));
    assert_eq!(fbx_slots.keys().collect::<Vec<_>>(), gltf_slots.keys().collect::<Vec<_>>(), "slots");
    for (slot, fbx_triangles) in &fbx_slots {
        let mut unmatched = gltf_slots[slot].clone();
        assert_eq!(fbx_triangles.len(), unmatched.len(), "{slot}: triangle count");
        for triangle in fbx_triangles {
            let (best, gap) = unmatched
                .iter()
                .enumerate()
                .map(|(index, other)| (index, triangle_distance(triangle, other)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .expect("as many left as there are triangles to match");
            assert!(
                gap < 1.0,
                "{slot}: no glTF triangle matches {triangle:?}; the nearest is {:?}",
                unmatched[best]
            );
            unmatched.swap_remove(best);
        }
    }
}

fn import_both(name: &str) -> (ImportedMesh, ImportedMesh) {
    let fbx = import(&fixture(&format!("{name}.fbx"))).expect("import the FBX");
    let gltf = gltf::import(&fixture(&format!("{name}.glb"))).expect("import the glTF");
    assert_cooks(&fbx);
    (fbx, gltf)
}

#[test]
fn a_static_scene_imports_as_its_gltf_does() {
    let (fbx, gltf) = import_both("static_multi");
    assert_same_triangles(&fbx, &gltf);
    // Corners merge into the same vertices, so the same vertex count.
    assert_eq!(fbx.vertices.len(), gltf.vertices.len());
    assert_eq!(fbx.lods[0].submeshes.len(), gltf.lods[0].submeshes.len());
    let materials = |mesh: &ImportedMesh| -> BTreeMap<String, AnimeCharacterMaterial> {
        mesh.materials.iter().map(|m| (m.name.clone(), m.generated.clone())).collect()
    };
    let (fbx_materials, gltf_materials) = (materials(&fbx), materials(&gltf));
    assert_eq!(fbx_materials.len(), 3);
    for (name, material) in &fbx_materials {
        let other = &gltf_materials[name];
        for (a, b) in material.base_color.iter().zip(other.base_color) {
            assert!((a - b).abs() < 1e-6, "{name}: {:?} vs {:?}", material.base_color, other.base_color);
        }
        // Blender writes its materials' double-sidedness (backface culling off) into glTF's
        // `doubleSided` but into nothing FBX's importers read (M1 C8).
        assert!(other.double_sided && !material.double_sided, "{name}");
        let other =
            AnimeCharacterMaterial { base_color: material.base_color, double_sided: false, ..other.clone() };
        assert_eq!(*material, other, "{name}");
    }
    assert!(fbx.skin.is_none() && fbx.morph_targets.is_empty());
    assert_eq!(fbx.authored_outline, vec![false; fbx.vertices.len()]);
}

#[test]
fn a_skinned_scene_with_blend_shapes_imports_as_its_gltf_does() {
    let (fbx, gltf) = import_both("skinned_morph");
    assert_same_triangles(&fbx, &gltf);
    assert_eq!(fbx.vertices.len(), gltf.vertices.len());

    // The same joints, in the same order under the same parents, standing in the same places.
    let (fbx_skin, gltf_skin) = (fbx.skin.as_ref().unwrap(), gltf.skin.as_ref().unwrap());
    let joints = |skin: &ImportedSkin| -> Vec<(String, Option<u16>)> {
        skin.joints.iter().map(|joint| (joint.name.clone(), joint.parent)).collect()
    };
    assert_eq!(joints(fbx_skin), joints(gltf_skin));
    for ((joint, a), b) in fbx_skin.joints.iter().zip(rest_world(fbx_skin)).zip(rest_world(gltf_skin)) {
        let (a, b) = (a.w_axis.truncate(), b.w_axis.truncate());
        assert!(a.abs_diff_eq(b, 1e-5), "{}: {a} vs {b}", joint.name);
    }
    let targets = |mesh: &ImportedMesh| -> Vec<(String, f32)> {
        let mut targets: Vec<_> =
            mesh.morph_targets.iter().map(|t| (t.name.clone(), t.default_weight)).collect();
        targets.sort_by(|a, b| a.0.cmp(&b.0));
        targets
    };
    assert_eq!(
        targets(&fbx),
        [("Bulge".to_owned(), 0.0), ("Lean".to_owned(), 0.0), ("Rise".to_owned(), 0.25)]
    );
    assert_eq!(targets(&fbx), targets(&gltf));
    // The bulge turns the normals of corners away from the hard edges, which were compared.
    let turned = triangles(&fbx)
        .values()
        .flatten()
        .flatten()
        .filter(|corner| corner.smooth && corner.morphs[0].1.length() > 0.01)
        .count();
    assert!(turned > 0);
}

#[test]
fn the_pavilion_imports_in_meters_standing_on_its_origin() {
    let mesh = import(&pavilion()).expect("import");
    assert_cooks(&mesh);
    let triangles = mesh.indices.len() / 3;
    assert_eq!(triangles, 76_926);
    assert_eq!(mesh.materials.len(), 22);
    assert!(mesh.materials.iter().any(|slot| slot.name == "瓦面"), "the tile surface's slot");
    let bounds = Bounds::enclosing(mesh.vertices.iter().map(|v| v.position));
    // 35.7 m to the finial in the file's own units, 38.9 m square, on the ground at its origin.
    assert!(bounds.min[1].abs() < 1e-4 && (bounds.max[1] - 35.69).abs() < 0.01, "{bounds:?}");
    assert!((bounds.max[0] - 19.433).abs() < 0.01 && (bounds.min[2] + 19.433).abs() < 0.01, "{bounds:?}");
    // Triangles face the way their corners' normals do: the winding survived triangulation and
    // the conversion. All but 40 do; those are slivers folded over in the source.
    let facing = (0..triangles)
        .filter(|&t| {
            let [a, b, c] = [0, 1, 2].map(|k| &mesh.vertices[mesh.indices[3 * t + k] as usize]);
            let face = (Vec3::from(b.position) - Vec3::from(a.position))
                .cross(Vec3::from(c.position) - Vec3::from(a.position));
            let normals = Vec3::from(a.normal) + Vec3::from(b.normal) + Vec3::from(c.normal);
            face.dot(normals) > 0.0
        })
        .count();
    assert!(facing as f64 > 0.999 * triangles as f64, "{facing} of {triangles}");
}

#[test]
fn the_importer_names_the_locked_ufbx_version() {
    let lock = include_str!("../../../../../Cargo.lock");
    let version = lock
        .split("[[package]]")
        .find(|package| package.contains("\nname = \"ufbx\"\n"))
        .and_then(|package| package.split("\nversion = \"").nth(1))
        .and_then(|rest| rest.split('"').next())
        .expect("ufbx in Cargo.lock");
    assert_eq!(
        IMPORTER.name,
        format!("fbx (ufbx {version})"),
        "a ufbx upgrade can change imports: rename the importer"
    );
}

/// A minimal ASCII FBX 7.4 document: `axes` are `GlobalSettings`' up, front and coord axes, each
/// with its sign, `unit_cm` its centimeters a unit, `objects` and `connections` the scene.
pub(crate) fn ascii_fbx(axes: [i32; 6], unit_cm: f64, objects: &str, connections: &str) -> Vec<u8> {
    let names = ["UpAxis", "UpAxisSign", "FrontAxis", "FrontAxisSign", "CoordAxis", "CoordAxisSign"];
    let mut properties: String = names
        .iter()
        .zip(axes)
        .map(|(name, value)| format!("\t\tP: \"{name}\", \"int\", \"Integer\", \"\",{value}\n"))
        .collect();
    properties += &format!("\t\tP: \"UnitScaleFactor\", \"double\", \"Number\", \"\",{unit_cm}\n");
    format!(
        "; FBX 7.4.0 project file\n\
         FBXHeaderExtension:  {{\n\tFBXHeaderVersion: 1003\n\tFBXVersion: 7400\n}}\n\
         GlobalSettings:  {{\n\tVersion: 1000\n\tProperties70:  {{\n{properties}\t}}\n}}\n\
         Objects:  {{\n{objects}}}\n\
         Connections:  {{\n{connections}}}\n"
    )
    .into_bytes()
}

/// Y up, Z toward the viewer, X right: the engine's own axes.
pub(crate) const Y_UP: [i32; 6] = [1, 1, 2, 1, 0, 1];

/// A mesh node `name` (ID `id`, its geometry `id + 1`) at the scene's root, with `vertices` and
/// `polygons` (FBX's indices: each polygon's last as `-(index + 1)`): its objects and
/// connections.
fn mesh_object(id: u64, name: &str, vertices: &[f64], polygons: &[i32]) -> (String, String) {
    let join = |values: Vec<String>| values.join(",");
    let objects = format!(
        "\tGeometry: {}, \"Geometry::{name}\", \"Mesh\" {{\n\
         \t\tVertices: *{} {{ a: {} }}\n\
         \t\tPolygonVertexIndex: *{} {{ a: {} }}\n\
         \t}}\n\
         \tModel: {id}, \"Model::{name}\", \"Mesh\" {{\n\t\tVersion: 232\n\t}}\n",
        id + 1,
        vertices.len(),
        join(vertices.iter().map(f64::to_string).collect()),
        polygons.len(),
        join(polygons.iter().map(i32::to_string).collect()),
    );
    let connections = format!("\tC: \"OO\",{},{id}\n\tC: \"OO\",{id},0\n", id + 1);
    (objects, connections)
}

#[test]
fn polygons_are_triangulated_and_faces_without_normals_or_materials_get_defaults() {
    // A concave pentagon (an arrow notched at (1, 1)) and a quad in the XY plane, facing +Z, in
    // meters, with no normals, texture coordinates, colors or materials.
    #[rustfmt::skip]
    let vertices = [
        0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 2.0, 2.0, 0.0, 1.0, 1.0, 0.0, 0.0, 2.0, 0.0,
        3.0, 0.0, 0.0, 4.0, 0.0, 0.0, 4.0, 1.0, 0.0, 3.0, 1.0, 0.0,
    ];
    let (objects, connections) = mesh_object(100, "Plate", &vertices, &[0, 1, 2, 3, -5, 5, 6, 7, -9]);
    let mesh = import_slice(&ascii_fbx(Y_UP, 100.0, &objects, &connections)).expect("import");
    assert_cooks(&mesh);
    assert_eq!(mesh.indices.len(), 3 * (3 + 2));
    let mut area = 0.0;
    for t in 0..5 {
        let [a, b, c] =
            [0, 1, 2].map(|k| Vec3::from(mesh.vertices[mesh.indices[3 * t + k] as usize].position));
        let normal = (b - a).cross(c - a);
        assert!(normal.z > 0.0 && normal.x.abs() + normal.y.abs() < 1e-6, "triangle {t} faces {normal}");
        area += normal.length() / 2.0;
    }
    // The pentagon's 3 m² and the quad's 1 m²: no triangle crosses the notch.
    assert!((area - 4.0).abs() < 1e-5, "{area}");
    for vertex in &mesh.vertices {
        assert_eq!(
            (vertex.normal, vertex.uv, vertex.color),
            ([0.0, 0.0, 1.0], [0.0, 0.0], VERTEX_COLOR_NEUTRAL)
        );
    }
    assert_eq!(mesh.materials.len(), 1);
    assert_eq!(mesh.materials[0].name, DEFAULT_SLOT);
    let default = &mesh.materials[0].generated;
    assert_eq!((default.base_color, default.alpha), ([1.0; 4], AlphaMode::Opaque));
}

#[test]
fn z_up_centimeter_files_convert_to_y_up_meters() {
    // 3ds Max's and Blender's axes: Z up, -Y toward the viewer, X right; a unit a centimeter.
    let z_up = [2, 1, 1, -1, 0, 1];
    let (objects, connections) =
        mesh_object(100, "Corner", &[100.0, 0.0, 0.0, 0.0, -100.0, 0.0, 0.0, 0.0, 100.0], &[0, 1, -3]);
    let mesh = import_slice(&ascii_fbx(z_up, 1.0, &objects, &connections)).expect("import");
    let positions: Vec<Vec3> = mesh.vertices.iter().map(|v| Vec3::from(v.position)).collect();
    // Right stays +X, the viewer's side becomes +Z and up +Y, in meters.
    for (position, expected) in positions.iter().zip([Vec3::X, Vec3::Z, Vec3::Y]) {
        assert!(position.abs_diff_eq(expected, 1e-6), "{positions:?}");
    }
}

#[test]
fn files_that_are_not_fbx_or_hold_no_triangles_are_errors() {
    assert!(matches!(import_slice(b"not an FBX file"), Err(FbxImportError::Parse(_))));
    let empty = ascii_fbx(Y_UP, 100.0, "", "");
    assert!(matches!(import_slice(&empty), Err(FbxImportError::NoGeometry)));
    // A point and a line.
    let (objects, connections) =
        mesh_object(100, "Wire", &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], &[-1, 1, -3]);
    let wire = ascii_fbx(Y_UP, 100.0, &objects, &connections);
    assert!(matches!(import_slice(&wire), Err(FbxImportError::NoGeometry)));
}

/// A position that isn't a number would quantize to a corner of the bounds: the cook refuses it,
/// on every cook, for FBX as for glTF.
#[test]
fn a_cook_refuses_non_finite_positions() {
    let dir = TempDir::new("fbx_non_finite");
    let vertices = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, f64::NAN, 1.0, 0.0];
    let (objects, connections) = mesh_object(100, "Plate", &vertices, &[0, 1, -3]);
    let path = dir.path().join("plate.fbx");
    fs::write(&path, ascii_fbx(Y_UP, 100.0, &objects, &connections)).unwrap();
    for cook in [Cook::Desktop, Cook::Mobile] {
        let error = cook_mesh(&path, &MeshSettings::default(), cook).map(|_| ()).unwrap_err();
        assert!(
            matches!(&error, CookError::Invalid { source: MeshError::NonFinitePosition { vertex: 2 }, .. }),
            "{cook:?}: {error:?}"
        );
        assert!(error.to_string().contains("plate.fbx"), "{cook:?}: {error}");
    }
}

/// A triangle in the XY plane with `layers` (layer elements, by polygon vertex) in its geometry: one
/// mesh named `Plate`, its corners at the origin, +X and +Y.
pub(crate) fn layered_triangle(layers: &str) -> Vec<u8> {
    let objects = format!(
        "\tGeometry: 101, \"Geometry::Plate\", \"Mesh\" {{\n\
         \t\tVertices: *9 {{ a: 0,0,0,1,0,0,0,1,0 }}\n\
         \t\tPolygonVertexIndex: *3 {{ a: 0,1,-3 }}\n{layers}\t}}\n\
         \tModel: 100, \"Model::Plate\", \"Mesh\" {{\n\t\tVersion: 232\n\t}}\n"
    );
    ascii_fbx(Y_UP, 100.0, &objects, "\tC: \"OO\",100,0\n\tC: \"OO\",101,100\n")
}

/// A layer element `kind` (`LayerElementUV`, `LayerElementColor`) at `index`, named `name`, holding
/// `values` (`UV` or `Colors`) at the triangle's three corners in order.
pub(crate) fn layer(kind: &str, index: usize, name: &str, values: &str, per_corner: &[f64]) -> String {
    let count = per_corner.len();
    let list: Vec<String> = per_corner.iter().map(f64::to_string).collect();
    format!(
        "\t\t{kind}: {index} {{\n\t\t\tVersion: 101\n\t\t\tName: \"{name}\"\n\
         \t\t\tMappingInformationType: \"ByPolygonVertex\"\n\t\t\tReferenceInformationType: \"Direct\"\n\
         \t\t\t{values}: *{count} {{ a: {} }}\n\t\t}}\n",
        list.join(",")
    )
}

/// Material IDs in sevenths, outline normals octahedral, the data color by its name and texture
/// coordinates past the outline set: each read by its set's name, not its place in the list.
#[test]
fn the_anime_data_is_read_from_its_sets_by_name() {
    let ids = layer("LayerElementColor", 0, "_MATERIAL_ID", "Colors", &[3.0 / 7.0, 0.0, 0.0, 1.0].repeat(3));
    let data = layer("LayerElementColor", 1, "sapphire_data", "Colors", &[1.0, 0.5, 0.25, 0.0].repeat(3));
    // Straight down -Z: (0, 0, -1) folds to the corner (1, 1).
    let outline = layer("LayerElementUV", 0, "_OUTLINE_NORMAL", "UV", &[1.0, 1.0].repeat(3));
    let uv = layer("LayerElementUV", 1, "map1", "UV", &[0.0, 1.0, 1.0, 1.0, 0.0, 0.0]);
    let mesh = import_slice(&layered_triangle(&format!("{ids}{data}{outline}{uv}"))).expect("import");
    assert_eq!(mesh.authored_outline, [true; 3]);
    for vertex in &mesh.vertices {
        assert_eq!(vertex.flags.material_id().get(), 3);
        assert_eq!(vertex.color, [255, 128, 64]);
        assert!(
            Vec3::from(vertex.outline_normal).abs_diff_eq(Vec3::NEG_Z, 1e-6),
            "{:?}",
            vertex.outline_normal
        );
    }
    let uvs: Vec<[f32; 2]> = mesh.vertices.iter().map(|vertex| vertex.uv).collect();
    assert_eq!(uvs, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], "map1's, V flipped");

    // Without the named data set, the first color set that isn't the IDs' is the data color, as before.
    let other = layer("LayerElementColor", 1, "Col", "Colors", &[0.0, 1.0, 1.0, 1.0].repeat(3));
    let mesh = import_slice(&layered_triangle(&format!("{ids}{other}"))).expect("import");
    assert!(mesh.vertices.iter().all(|vertex| vertex.color == [0, 255, 255]));
    assert!(mesh.authored_outline.iter().all(|&authored| !authored));
}

/// Each way the anime data's sets can be wrong is an error naming the mesh and the fix.
#[test]
fn wrong_anime_data_is_an_error_naming_the_fix() {
    let off_level = layer("LayerElementColor", 0, "_MATERIAL_ID", "Colors", &[0.3, 0.0, 0.0, 1.0].repeat(3));
    let error = import_slice(&layered_triangle(&off_level)).unwrap_err();
    assert!(
        matches!(&error, FbxImportError::MaterialId { mesh, value } if mesh == "Plate" && *value == 0.3),
        "{error:?}"
    );
    assert!(error.to_string().contains("in sevenths") && error.to_string().contains("linear"), "{error}");

    let eight =
        layer("LayerElementColor", 0, "_MATERIAL_ID", "Colors", &[8.0 / 7.0, 0.0, 0.0, 1.0].repeat(3));
    assert!(matches!(import_slice(&layered_triangle(&eight)), Err(FbxImportError::MaterialId { .. })));

    #[rustfmt::skip]
    let mixed = layer("LayerElementColor", 0, "_MATERIAL_ID", "Colors", &[
        1.0 / 7.0, 0.0, 0.0, 1.0, 1.0 / 7.0, 0.0, 0.0, 1.0, 2.0 / 7.0, 0.0, 0.0, 1.0,
    ]);
    let error = import_slice(&layered_triangle(&mixed)).unwrap_err();
    assert!(matches!(&error, FbxImportError::MixedMaterialIds { ids: [1, 1, 2], .. }), "{error:?}");
    assert!(error.to_string().contains("per face"), "{error}");

    let outside = layer("LayerElementUV", 0, "_OUTLINE_NORMAL", "UV", &[0.5, 0.5, 1.5, 0.0, 0.0, 0.5]);
    let error = import_slice(&layered_triangle(&outside)).unwrap_err();
    assert!(matches!(&error, FbxImportError::OutlineNormal { u: 1.5, v: 0.0, .. }), "{error:?}");
    assert!(error.to_string().contains("octahedrally"), "{error}");
}

/// A material's user properties named as extras are its glTF extras: the rim's settings flattened, an array in
/// a string, a colour as three numbers. Properties that aren't user-defined, or aren't named as extras, are
/// left unread, however they read.
#[test]
fn a_materials_user_properties_are_its_extras() {
    let material = |properties: &str| {
        let objects = format!(
            "\tGeometry: 101, \"Geometry::Plate\", \"Mesh\" {{\n\
             \t\tVertices: *9 {{ a: 0,0,0,1,0,0,0,1,0 }}\n\
             \t\tPolygonVertexIndex: *3 {{ a: 0,1,-3 }}\n\t}}\n\
             \tModel: 100, \"Model::Plate\", \"Mesh\" {{\n\t\tVersion: 232\n\t}}\n\
             \tMaterial: 200, \"Material::Cloth\", \"\" {{\n\t\tVersion: 102\n\t\tShadingModel: \"phong\"\n\
             \t\tProperties70:  {{\n{properties}\t\t}}\n\t}}\n"
        );
        ascii_fbx(Y_UP, 100.0, &objects, "\tC: \"OO\",100,0\n\tC: \"OO\",101,100\n\tC: \"OO\",200,100\n")
    };
    let mesh = import_slice(&material(
        "\t\t\tP: \"shade_color\", \"ColorRGB\", \"Color\", \"A+U\",0.4,0.42,0.6\n\
         \t\t\tP: \"rim_width\", \"double\", \"Number\", \"A+U\",3\n\
         \t\t\tP: \"rim_regions\", \"KString\", \"\", \"U\", \"[[1,1,1],[1.5,0.8,0.5]]\"\n\
         \t\t\tP: \"character_shading\", \"KString\", \"\", \"U\", \"[0.1, 0.02, 0.3, 3.5]\"\n\
         \t\t\tP: \"note\", \"KString\", \"\", \"U\", \"painted by hand\"\n\
         \t\t\tP: \"outline_color\", \"ColorRGB\", \"Color\", \"A\",0.9,0.9,0.9\n",
    ))
    .expect("import");
    let generated = &mesh.materials[0].generated;
    let default = AnimeCharacterMaterial::default();
    assert_eq!(generated.regions.len(), 2);
    assert_eq!(generated.regions[0].shade_color, [0.4, 0.42, 0.6]);
    assert_eq!(generated.regions[0].outline_color, default.regions[0].outline_color, "not a user property");
    assert_eq!([generated.regions[1].rim_strength, generated.regions[1].rim_width], [1.5, 0.8]);
    assert_eq!(generated.rim.width, 3.0);
    assert_eq!([generated.light_split.threshold, generated.outline.width], [0.1, 3.5]);

    assert_eq!(warnings(&material("")).unwrap(), FbxWarnings::default());
}

/// A triangle whose one material, `Cloth`, holds `properties`, with `objects` and `connections` beside it (the
/// material is 200).
pub(crate) fn material_triangle(properties: &str, objects: &str, connections: &str) -> Vec<u8> {
    let objects = format!(
        "\tGeometry: 101, \"Geometry::Plate\", \"Mesh\" {{\n\
         \t\tVertices: *9 {{ a: 0,0,0,1,0,0,0,1,0 }}\n\
         \t\tPolygonVertexIndex: *3 {{ a: 0,1,-3 }}\n\t}}\n\
         \tModel: 100, \"Model::Plate\", \"Mesh\" {{\n\t\tVersion: 232\n\t}}\n\
         \tMaterial: 200, \"Material::Cloth\", \"\" {{\n\t\tVersion: 102\n\t\tShadingModel: \"phong\"\n\
         \t\tProperties70:  {{\n{properties}\t\t}}\n\t}}\n{objects}"
    );
    let connections = format!("\tC: \"OO\",100,0\n\tC: \"OO\",101,100\n\tC: \"OO\",200,100\n{connections}");
    ascii_fbx(Y_UP, 100.0, &objects, &connections)
}

/// A texture connected to a material's diffuse color takes the color's place, and what the color held before
/// stays in the file: Blender writes its socket's, 0.8 unless set. Only the factor still tints the texture.
#[test]
fn a_texture_takes_the_place_of_the_color_it_is_connected_to() {
    let base_color = |bytes: &[u8]| import_slice(bytes).expect("import").materials[0].generated.base_color;

    let blender = fs::read(fixture("textured_external.fbx")).unwrap();
    assert_eq!(base_color(&blender), [1.0; 4], "over Blender's 0.42, 0.4, 0.37");

    let properties = "\t\t\tP: \"DiffuseColor\", \"Color\", \"\", \"A\",0.5,0.25,0.125\n\
                      \t\t\tP: \"DiffuseFactor\", \"Number\", \"\", \"A\",0.5\n";
    let texture = "\tTexture: 300, \"Texture::Cloth\", \"\" {\n\t\tType: \"TextureVideoClip\"\n\
                   \t\tVersion: 202\n\t\tFileName: \"cloth.png\"\n\t\tRelativeFilename: \"cloth.png\"\n\t}\n";
    let connected = "\tC: \"OP\",300,200, \"DiffuseColor\"\n";
    assert_eq!(base_color(&material_triangle(properties, texture, connected)), [0.5, 0.5, 0.5, 1.0]);
    assert_eq!(base_color(&material_triangle(properties, "", "")), [0.25, 0.125, 0.0625, 1.0], "no texture");
}

/// FBX's own Lambert and Phong hold their opacity as `Opacity`, beside a transparency color and factor that
/// programs disagree on. A texture on the transparency takes the value's place, so it isn't read then.
#[test]
fn a_material_is_as_opaque_as_its_opacity_says() {
    let generated = |properties: &str, objects: &str, connections: &str| {
        let mesh = import_slice(&material_triangle(properties, objects, connections)).expect("import");
        let material = &mesh.materials[0].generated;
        (material.base_color[3], material.alpha)
    };
    let glass = "\t\t\tP: \"TransparentColor\", \"Color\", \"\", \"A\",0.5,0.5,0.5\n\
                 \t\t\tP: \"TransparencyFactor\", \"Number\", \"\", \"A\",1\n\
                 \t\t\tP: \"Opacity\", \"double\", \"Number\", \"\",0.5\n";
    assert_eq!(generated(glass, "", ""), (0.5, AlphaMode::Blend));
    let solid = "\t\t\tP: \"Opacity\", \"double\", \"Number\", \"\",1\n";
    assert_eq!(generated(solid, "", ""), (1.0, AlphaMode::Opaque));
    assert_eq!(generated("", "", ""), (1.0, AlphaMode::Opaque));

    let texture = "\tTexture: 300, \"Texture::Cutout\", \"\" {\n\t\tType: \"TextureVideoClip\"\n\
                   \t\tVersion: 202\n\t\tFileName: \"cutout.png\"\n\t\tRelativeFilename: \"cutout.png\"\n\t}\n";
    for property in ["TransparentColor", "TransparencyFactor"] {
        let connected = format!("\tC: \"OP\",300,200, \"{property}\"\n");
        assert_eq!(generated(glass, texture, &connected), (1.0, AlphaMode::Opaque), "{property}");
    }
}

/// A texture linked to a Blender material's alpha takes its place too, and the file still holds what the alpha
/// was before: 0 there doesn't hide the mesh.
#[test]
fn a_texture_takes_the_place_of_a_blender_alpha() {
    let generated = |transparency: f64, objects: &str, connections: &str| {
        let properties = format!("\t\t\tP: \"TransparencyFactor\", \"Number\", \"\", \"A\",{transparency}\n");
        let bytes = material_triangle(&properties, objects, connections);
        let text = String::from_utf8(bytes).unwrap();
        // The header's `Creator` has ufbx read the material as Blender's.
        let version = "\tFBXVersion: 7400\n";
        let creator = format!("{version}\tCreator: \"Blender (stable FBX IO) - 5.2.5 - 5.15.0\"\n");
        let mesh = import_slice(text.replacen(version, &creator, 1).as_bytes()).expect("import");
        let material = &mesh.materials[0].generated;
        (material.base_color[3], material.alpha)
    };
    assert_eq!(generated(0.75, "", ""), (0.25, AlphaMode::Blend), "no texture");
    let texture = "\tTexture: 300, \"Texture::Cutout\", \"\" {\n\t\tType: \"TextureVideoClip\"\n\
                   \t\tVersion: 202\n\t\tFileName: \"cutout.png\"\n\t\tRelativeFilename: \"cutout.png\"\n\t}\n";
    let connected = "\tC: \"OP\",300,200, \"TransparencyFactor\"\n";
    assert_eq!(generated(1.0, texture, connected), (1.0, AlphaMode::Opaque));
}

/// A user property named as an extra that can't be read as it, such as Blender's FBX export of a property
/// group or an array of arrays (Python's text for them), keeps the setting's default and is a `check` warning
/// naming the material, the property and the fix; one not named as an extra is never read, so a string that
/// looks like JSON but isn't fails nothing.
#[test]
fn an_unreadable_user_property_keeps_its_default_and_is_named() {
    let material = |properties: &str| {
        let objects = format!(
            "\tGeometry: 101, \"Geometry::Plate\", \"Mesh\" {{\n\
             \t\tVertices: *9 {{ a: 0,0,0,1,0,0,0,1,0 }}\n\
             \t\tPolygonVertexIndex: *3 {{ a: 0,1,-3 }}\n\t}}\n\
             \tModel: 100, \"Model::Plate\", \"Mesh\" {{\n\t\tVersion: 232\n\t}}\n\
             \tMaterial: 200, \"Material::Hair\", \"\" {{\n\t\tVersion: 102\n\t\tShadingModel: \"phong\"\n\
             \t\tProperties70:  {{\n{properties}\t\t}}\n\t}}\n"
        );
        ascii_fbx(Y_UP, 100.0, &objects, "\tC: \"OO\",100,0\n\tC: \"OO\",101,100\n\tC: \"OO\",200,100\n")
    };
    // Blender's text for a group holds quotes (`owner="MAHair"`), which an ASCII FBX string can't; the rest is
    // its shape.
    let bytes = material(
        "\t\t\tP: \"note\", \"KString\", \"\", \"U\", \"[WIP] fix later\"\n\
         \t\t\tP: \"rim_regions\", \"KString\", \"\", \"U\", \"[<bpy id property array [3]>, <bpy id property array [3]>]\"\n\
         \t\t\tP: \"rim\", \"KString\", \"\", \"U\", \"<bpy id prop: owner=MAHair, name=rim, address=0x1>\"\n\
         \t\t\tP: \"shade_color\", \"double\", \"Number\", \"A+U\",0.5\n\
         \t\t\tP: \"rim_width\", \"double\", \"Number\", \"A+U\",3\n",
    );
    let mesh = import_slice(&bytes).expect("no property fails an import");
    let (generated, default) = (&mesh.materials[0].generated, AnimeCharacterMaterial::default());
    assert_eq!(generated.regions, default.regions, "rim_regions and shade_color keep their defaults");
    assert_eq!(generated.rim.width, 3.0, "a readable setting beside them is read");
    assert_eq!(generated.rim.strength, default.rim.strength);

    let found = warnings(&bytes).unwrap();
    assert!(found.set_names.is_empty() && found.srgb_ids.is_empty(), "{found:?}");
    let named: Vec<&str> = found
        .material_properties
        .iter()
        .map(|message| {
            ["`rim_regions`", "`rim`", "`shade_color`"].into_iter().find(|n| message.contains(n)).unwrap()
        })
        .collect();
    assert_eq!(named, ["`shade_color`", "`rim_regions`", "`rim`"], "{found:?}");
    for message in &found.material_properties {
        assert!(message.starts_with("material Hair: ") && message.contains("keeps its default"), "{message}");
    }
    assert!(found.material_properties[1].contains("export glTF for this setting, or write it as JSON"));
    assert!(found.material_properties[2].contains("`rim_width`"), "{}", found.material_properties[2]);
    assert!(!found.material_properties.iter().any(|m| m.contains("note")));
}

/// IDs 2 and 5 exported as sRGB read as 4 and 6, on the sevenths: a mesh whose IDs are only among 0, 4, 6 and
/// 7, with a 4 or a 6, is warned of, and one with any other ID isn't.
#[test]
fn ids_that_srgb_could_have_made_are_warned_of() {
    let srgb = |linear: f64| {
        if linear <= 0.0031308 { linear * 12.92 } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 }
    };
    let ids = |id: f64| {
        let corner = [id, 0.0, 0.0, 1.0];
        layered_triangle(&layer("LayerElementColor", 0, "_MATERIAL_ID", "Colors", &corner.repeat(3)))
    };
    for (painted, warned) in [(2.0, true), (5.0, true), (4.0, true), (3.0, false), (0.0, false), (7.0, false)]
    {
        let value = if [2.0, 5.0].contains(&painted) { srgb(painted / 7.0) } else { painted / 7.0 };
        let bytes = ids(value);
        import_slice(&bytes).expect("on a seventh");
        let found = warnings(&bytes).unwrap().srgb_ids;
        assert_eq!(found.len(), usize::from(warned), "{painted}: {found:?}");
    }
    let message = &warnings(&ids(srgb(2.0 / 7.0))).unwrap().srgb_ids[0];
    assert!(
        message.starts_with("mesh Plate: its material IDs are 4,")
            && message.contains("export the set linear")
    );
}

#[test]
fn a_cluster_cannot_bind_the_implicit_root_as_a_joint() {
    let scene = load(&fs::read(fixture("skinned_morph.fbx")).unwrap(), false, false).unwrap();
    let visits: HashMap<_, _> = flatten(&scene)
        .iter()
        .enumerate()
        .map(|(index, visit)| (visit.node.element.typed_id, index))
        .collect();
    let child = &scene.root_node.children[0];
    assert!(mapped_bone(&visits, child, || "body".into()).is_ok());
    let missing = mapped_bone(&visits, &scene.root_node, || "body".into());
    assert!(
        matches!(missing, Err(FbxImportError::MissingBone { mesh, bone }) if mesh == "body" && !bone.is_empty())
    );
}
