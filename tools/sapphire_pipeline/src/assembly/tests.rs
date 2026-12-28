use std::collections::BTreeMap;

use glam::Vec3;
use sapphire_assets::mesh::{Lod, PositionFormat, Submesh, Vertex, VertexFlags};

use super::*;
use crate::mesh::{ImportedMaterial, ImportedMesh};

/// A piece: one upright unit square in the XY plane facing +Z (`0..1` across, `0..1` up), its
/// left triangle in palette cell `[0, 0]` (glTF material `paint`) and its right one in cell
/// `[1, 0]`, the right one's top corner at the cell's top and its bottom ones at its bottom.
fn wall_piece() -> ImportedMesh {
    let vertex = |position: [f32; 3], uv: [f32; 2]| Vertex {
        position,
        normal: [0.0, 0.0, 1.0],
        outline_normal: [0.0, 0.0, 1.0],
        uv,
        color: [255; 3],
        flags: VertexFlags::NONE,
    };
    // Palette 2 × 1: cell 0 is u in 0..0.5, cell 1 u in 0.5..1.
    let vertices = vec![
        vertex([0.0, 0.0, 0.0], [0.25, 0.5]),
        vertex([1.0, 0.0, 0.0], [0.25, 0.5]),
        vertex([0.0, 1.0, 0.0], [0.25, 0.5]),
        vertex([1.0, 0.0, 0.0], [0.75, 1.0]),
        vertex([1.0, 1.0, 0.0], [0.75, 0.0]),
        vertex([0.0, 1.0, 0.0], [0.75, 0.0]),
    ];
    ImportedMesh {
        authored_outline: vec![false; vertices.len()],
        vertices,
        indices: vec![0, 1, 2, 3, 4, 5],
        lods: vec![Lod {
            vertex_count: 6,
            error: 0.0,
            submeshes: vec![Submesh { first_index: 0, index_count: 6, material: 0 }],
        }],
        materials: vec![ImportedMaterial { name: "paint".to_owned(), generated: Default::default() }],
        ..ImportedMesh::default()
    }
}

/// An assembly over [`wall_piece`] (`kit/wall`), with slots `Plaster`, `Timber` and `Stone`.
fn assembly(text: &str) -> Result<Assembly, AssemblyError> {
    let document = format!(
        r#"(
            type: "sapphire::pipeline::Assembly",
            version: 1,
            data: (
                kits: {{ "kit": "pieces" }},
                palette: (columns: 2, rows: 1, gradient_columns: [1]),
                slots: [
                    (name: "Plaster", tile: (2.0, 4.0)),
                    (name: "Timber"),
                    (name: "Stone", projection: Box),
                ],
                {text}
            ),
        )"#
    );
    read(document.as_bytes())
}

const RULES: &str = r#"surfaces: [
    (cell: Some((0, 0)), slot: "Plaster"),
    (cell: Some((1, 0)), slot: "Timber"),
    (pieces: ["wa*"], cell: Some((0, 0)), variant: Some("ground"), slot: "Stone"),
],"#;

fn assemble_text(text: &str) -> Result<ImportedMesh, AssemblyError> {
    let assembly = assembly(text)?;
    let mut imported = Vec::new();
    let mesh = assemble(&assembly, Detail::Full, &mut |file: &str| {
        imported.push(file.to_owned());
        Ok(wall_piece())
    })?;
    assert_eq!(imported, ["pieces/wall.glb"], "each piece file is imported once");
    Ok(mesh)
}

/// Each slot's triangles: their three positions, in submesh order.
fn triangles(mesh: &ImportedMesh) -> BTreeMap<String, Vec<[Vec3; 3]>> {
    let mut by_slot = BTreeMap::new();
    for submesh in &mesh.lods[0].submeshes {
        let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
        let list: &mut Vec<_> =
            by_slot.entry(mesh.materials[submesh.material as usize].name.clone()).or_default();
        for corners in mesh.indices[range].as_chunks::<3>().0 {
            list.push(corners.map(|index| Vec3::from(mesh.vertices[index as usize].position)));
        }
    }
    by_slot
}

#[test]
fn sources_are_known_by_their_suffix_and_cook_beside_themselves() {
    assert!(is_source(Path::new("lookdev/town/Town.Assembly.RON")));
    assert!(!is_source(Path::new(".assembly.ron")), "a bare suffix names nothing");
    assert!(!is_source(Path::new("town.ron")));
    assert_eq!(
        output_path(Path::new("lookdev/town/town.assembly.ron"), "smesh"),
        Path::new("lookdev/town/town.smesh")
    );
}

#[test]
fn rules_pick_slots_by_cell_and_variant_and_later_rules_win() {
    let mesh = assemble_text(&format!(
        r#"{RULES}
        place: [
            (piece: "kit/wall"),
            (piece: "kit/wall", at: (0.0, 1.0, 0.0), variant: Some("ground")),
        ],"#
    ))
    .unwrap();
    let names: Vec<&str> = mesh.materials.iter().map(|material| material.name.as_str()).collect();
    assert_eq!(names, ["Plaster", "Timber", "Stone"], "every declared slot, in order");
    let slots = triangles(&mesh);
    assert_eq!(slots["Plaster"].len(), 1);
    assert_eq!(slots["Timber"].len(), 2, "the variant changes only the cell its rule names");
    assert_eq!(slots["Stone"].len(), 1);
    assert!(slots["Stone"][0].iter().all(|p| p.y >= 1.0), "the raised placement's");
    sapphire_assets::mesh::Mesh::read(
        &mesh.pack(PositionFormat::Float32, &BTreeMap::new()).unwrap().to_cooked().unwrap(),
    )
    .expect("a valid mesh");
}

#[test]
fn placements_turn_scale_and_nest() {
    let mesh = assemble_text(&format!(
        r#"{RULES}
        groups: {{ "bay": [(piece: "kit/wall", at: (1.0, 0.0, 0.0))] }},
        place: [(piece: "@bay", at: (10.0, 0.0, 0.0), turn: 90.0, scale: 2.0)],"#
    ))
    .unwrap();
    let slots = triangles(&mesh);
    // The wall's corners at x 1..2 in the group, scaled by 2 and turned a quarter about +Y:
    // +X goes to −Z.
    let all: Vec<Vec3> = slots.values().flatten().flatten().copied().collect();
    for p in &all {
        assert!((p.x - 10.0).abs() < 1e-5, "{p}");
        assert!((-4.0 - 1e-5..=-2.0 + 1e-5).contains(&p.z), "{p}");
        assert!((0.0..=2.0 + 1e-5).contains(&p.y), "{p}");
    }
    // Facing +Z turned to face +X, and still wound counter-clockwise from the front.
    for [a, b, c] in slots.values().flatten() {
        assert!((*b - *a).cross(*c - *a).normalize().abs_diff_eq(Vec3::X, 1e-5));
    }
    for vertex in &mesh.vertices {
        assert!(Vec3::from(vertex.normal).abs_diff_eq(Vec3::X, 1e-5));
    }
}

#[test]
fn mirrored_placements_keep_triangles_facing_out() {
    let mesh =
        assemble_text(&format!(r#"{RULES} place: [(piece: "kit/wall", scale: (-1.0, 1.0, 1.0))],"#)).unwrap();
    for [a, b, c] in triangles(&mesh).values().flatten() {
        assert!((*b - *a).cross(*c - *a).normalize().abs_diff_eq(Vec3::Z, 1e-5), "wound toward its normal");
    }
}

#[test]
fn identical_triangles_are_kept_once() {
    let mesh =
        assemble_text(&format!(r#"{RULES} place: [(piece: "kit/wall"), (piece: "kit/wall", turn: 360.0)],"#))
            .unwrap();
    assert_eq!(triangles(&mesh).values().flatten().count(), 2, "the second wall coincides with the first");
}

#[test]
fn texture_coordinates_measure_meters_on_each_face() {
    // Plaster tiles 2 m across and 4 m down. The wall, scaled 4×, faces +Z: U runs along +X,
    // V down.
    let mesh =
        assemble_text(&format!(r#"{RULES} place: [(piece: "kit/wall", at: (1.0, 0.0, 0.0), scale: 4.0)],"#))
            .unwrap();
    let plaster = mesh.lods[0].submeshes.iter().find(|submesh| submesh.material == 0).unwrap();
    for &index in
        &mesh.indices[plaster.first_index as usize..(plaster.first_index + plaster.index_count) as usize]
    {
        let vertex = &mesh.vertices[index as usize];
        assert_eq!(vertex.uv, [vertex.position[0] / 2.0, -vertex.position[1] / 4.0]);
    }
    // Boxed: a wall turned 30° maps onto the nearest axis plane, X up the side seen from +Z.
    let (u, v) = projection_axes(Projection::Box, Vec3::new(0.5, 0.0, 0.866));
    assert_eq!((u, v), (Vec3::X, -Vec3::Y));
    // A roof facing +Z and up: U level, V down the slope; a floor from above.
    let slope = std::f32::consts::FRAC_1_SQRT_2;
    let (u, v) = projection_axes(Projection::Planar, Vec3::new(0.0, slope, slope));
    assert!(u.abs_diff_eq(Vec3::X, 1e-5) && v.abs_diff_eq(Vec3::new(0.0, -slope, slope), 1e-4), "{u} {v}");
    assert_eq!(projection_axes(Projection::Planar, Vec3::Y), (Vec3::X, Vec3::Z));
}

#[test]
fn occlusion_darkens_walls_toward_the_ground_and_follows_the_kits_gradients() {
    let mesh = assemble_text(&format!(
        r#"{RULES}
        occlusion: (ground: 0.5, ground_height: 1.0, gradient: 0.2),
        place: [(piece: "kit/wall")],"#
    ))
    .unwrap();
    let mut colors: Vec<([f32; 3], u8)> =
        mesh.vertices.iter().map(|vertex| (vertex.position, vertex.color[0])).collect();
    colors.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (on_ground, top) = (unorm8(0.5), 255);
    assert_eq!(
        colors,
        [
            ([0.0, 0.0, 0.0], on_ground),
            ([0.0, 1.0, 0.0], top),
            ([0.0, 1.0, 0.0], top),
            // The right triangle's bottom corner is at its gradient's dark end; the left one's
            // flat cell takes the ground's alone.
            ([1.0, 0.0, 0.0], unorm8(0.5 * 0.8)),
            ([1.0, 0.0, 0.0], on_ground),
            ([1.0, 1.0, 0.0], top),
        ]
    );
    let darkest = mesh.vertices.iter().map(|vertex| vertex.color[0]).min().unwrap();
    assert_eq!(darkest, unorm8(0.5 * 0.8), "the gradient's dark end on the ground");
}

#[test]
fn placement_slots_override_the_rules_and_builtins_take_them() {
    let mesh = assemble_text(&format!(
        r##"{RULES}
        place: [
            (piece: "kit/wall", slot: Some("Stone")),
            (piece: "#box", at: (5.0, 0.5, 0.0), slot: Some("Timber")),
            (piece: "#quad", at: (0.0, -1.0, 0.0), scale: (8.0, 1.0, 8.0), slot: Some("Plaster")),
        ],"##
    ))
    .unwrap();
    let slots = triangles(&mesh);
    // The 8 m quad in 2 m cells: 4 × 4 of them, two triangles each.
    assert_eq!((slots["Stone"].len(), slots["Timber"].len(), slots["Plaster"].len()), (2, 12, 32));
    for [a, b, c] in &slots["Timber"] {
        let center = (*a + *b + *c) / 3.0 - Vec3::new(5.0, 0.5, 0.0);
        assert!((*b - *a).cross(*c - *a).dot(center) > 0.0, "the box's faces point out");
    }
    for [a, b, c] in &slots["Plaster"] {
        assert!((*b - *a).cross(*c - *a).normalize().abs_diff_eq(Vec3::Y, 1e-6), "the quad faces up");
    }
}

/// A box standing on the ground projects some side corners' V to 0 and others' to −0. Wrapping by
/// blocks takes the least of each triangle's, and `f32::min` picks between 0 and −0 by architecture
/// (M4 C6): with a −0 left in, x86-64 welded fewer corners than AArch64, so the cooks differed.
#[test]
fn texture_coordinates_hold_no_negative_zero_so_welds_are_the_same_everywhere() {
    let mesh = assemble_text(&format!(
        r##"{RULES}
        place: [
            (piece: "kit/wall", slot: Some("Stone")),
            (piece: "#box", at: (5.0, 0.5, 0.0), slot: Some("Stone")),
            (piece: "#box", at: (0.0, 0.5, -3.0), turn: 90.0, slot: Some("Stone")),
        ],"##
    ))
    .unwrap();
    // The boxes' corners: the wall, a piece, isn't wrapped.
    let boxes: Vec<_> =
        mesh.vertices.iter().filter(|vertex| vertex.position[0] > 4.0 || vertex.position[2] < -2.0).collect();
    for vertex in &boxes {
        assert!(vertex.uv.iter().all(|&uv| uv.to_bits() != (-0.0f32).to_bits()), "{vertex:?}");
    }
    // Each box's six faces, four corners each.
    assert_eq!(boxes.len(), 2 * 6 * 4);
}

#[test]
fn ground_occlusion_needs_a_finite_falloff() {
    let mut document = assembly(&format!("{RULES} place: [],")).unwrap();
    for height in [0.0, f32::INFINITY] {
        document.occlusion.ground_height = height;
        let error = document.validate().unwrap_err().to_string();
        assert!(error.contains("ground_height"), "{error}");
    }
    document.occlusion.ground_height = 1.0;
    document.validate().unwrap();
}

#[test]
fn an_oval_ground_has_a_discs_small_cells_out_to_its_rim() {
    // Without its degenerate triangles, as placing drops them.
    let placed = |x: f32, z: f32| -> Vec<[Vec3; 3]> {
        let transform = Mat4::from_scale(Vec3::new(x, 1.0, z));
        let corners = |triangle: &PieceTriangle| triangle.positions.map(|p| transform.transform_point3(p));
        let triangles = builtin(GROUND, transform).unwrap().triangles;
        triangles.iter().map(corners).filter(|[a, b, c]| (*b - *a).cross(*c - *a).length() > 1e-6).collect()
    };
    for (x, z) in [(400.0, 60.0), (60.0, 400.0), (30.0, 20.0)] {
        let ground = placed(x, z);
        let near = ground.iter().filter(|t| t.iter().all(|p| p.length() <= GROUND_FINE));
        let longest = near.map(|[a, b, c]| a.distance(*b).max(b.distance(*c)).max(c.distance(*a)));
        let longest = longest.fold(0.0, f32::max);
        assert!(longest <= GROUND_CELL * 1.5, "{x} x {z}: {longest} m");
        let corners = || ground.iter().flatten();
        let (width, depth) =
            corners().fold((0.0f32, 0.0f32), |(x, z), p| (x.max(p.x.abs()), z.max(p.z.abs())));
        assert!((width - 0.5 * x).abs() < 0.01 && (depth - 0.5 * z).abs() < 0.01, "{width} x {depth}");
        assert!(corners().all(|p| (2.0 * p.x / x).hypot(2.0 * p.z / z) < 1.0 + 1e-5), "inside its rim");
        assert!(ground.iter().all(|[a, b, c]| (*b - *a).cross(*c - *a).y > 0.0), "faces up");
    }
}

#[test]
fn ground_builtins_come_in_small_cells_near_their_center_without_t_junctions() {
    let builtins = |place: &str| {
        let assembly = assembly(&format!("{RULES} place: [{place}],"))?;
        assemble(&assembly, Detail::Full, &mut |file: &str| unreachable!("no pieces, not {file}"))
    };
    let mesh = builtins(
        r##"(piece: "#quad", at: (0.0, 0.0, 0.0), scale: (37.2, 1.0, 5.0), slot: Some("Stone")),
            (piece: "#ground", at: (0.0, -0.03, 0.0), scale: (4000.0, 1.0, 4000.0), slot: Some("Plaster"))"##,
    )
    .unwrap();
    let slots = triangles(&mesh);
    // 19 columns (37.2 m) by 3 rows (5 m), two triangles each.
    assert_eq!(slots["Stone"].len(), 19 * 3 * 2);
    let extent = |[a, b, c]: &[Vec3; 3]| a.distance(*b).max(b.distance(*c)).max(c.distance(*a));
    for triangle in slots["Stone"].iter().chain(&slots["Plaster"]) {
        let [a, b, c] = *triangle;
        assert!((b - a).cross(c - a).normalize().abs_diff_eq(Vec3::Y, 1e-5), "faces up: {triangle:?}");
    }
    assert!(slots["Stone"].iter().all(|triangle| extent(triangle) <= GROUND_CELL * 1.5));

    let ground = &slots["Plaster"];
    let reach =
        |triangle: &[Vec3; 3]| triangle.iter().map(|p| Vec3::new(p.x, 0.0, p.z).length()).fold(0.0, f32::max);
    assert!(
        ground.iter().filter(|t| reach(t) <= GROUND_FINE).all(|t| extent(t) <= GROUND_CELL * 1.5),
        "cells near the center are small"
    );
    // Texture coordinates wrapped by blocks: a 2 km radius in 2 m tiles would reach ±1000, where
    // a block and the widest far cell (355 m, 178 tiles) stay under 256.
    assert!(
        mesh.vertices.iter().flat_map(|vertex| vertex.uv).all(|c| (0.0..4.0 * WRAP_TILES).contains(&c)),
        "wrapped texture coordinates"
    );
    let rim = ground.iter().map(reach).fold(0.0, f32::max);
    assert!((rim - 2000.0).abs() < 0.5, "out to its rim: {rim}");
    // No T-junctions: every edge inside the disc is shared by exactly two triangles, and the rim's
    // by one.
    let mut edges: HashMap<[[i32; 3]; 2], u32> = HashMap::new();
    let key = |p: Vec3| (p * 1000.0).round().as_ivec3().to_array();
    for [a, b, c] in ground {
        for (p, q) in [(a, b), (b, c), (c, a)] {
            let mut edge = [key(*p), key(*q)];
            edge.sort_unstable();
            *edges.entry(edge).or_default() += 1;
        }
    }
    let on_rim = |edge: &[[i32; 3]; 2]| {
        edge.iter().all(|p| (Vec3::new(p[0] as f32, 0.0, p[2] as f32).length() / 1000.0 - 2000.0).abs() < 0.5)
    };
    for (edge, count) in &edges {
        assert_eq!(*count, if on_rim(edge) { 1 } else { 2 }, "{edge:?}");
    }

    assert!(PreparedTransform::new(Mat4::from_scale(Vec3::splat(1e20))).is_none());
    let huge = builtins(r##"(piece: "#ground", scale: (1e20, 1.0, 1e20), slot: Some("Stone"))"##);
    assert!(matches!(&huge, Err(AssemblyError::Invalid(message)) if message.contains("#ground")));
    for x in [1e20, 1e-30] {
        let transform = Mat4::from_scale(Vec3::new(x, 1.0, 1.0));
        assert!(matches!(builtin(GROUND, transform), Err(AssemblyError::Invalid(_))));
    }
    let open_land = builtins(r##"(piece: "#quad", scale: (600.0, 1.0, 10.0), slot: Some("Stone"))"##);
    assert!(
        matches!(&open_land, Err(AssemblyError::Invalid(message)) if message.contains("#ground")),
        "{open_land:?}"
    );
}

#[test]
fn documents_that_cant_assemble_fail_naming_why() {
    let unclaimed =
        assemble_text(r#"surfaces: [(cell: Some((0, 0)), slot: "Plaster")], place: [(piece: "kit/wall")],"#);
    assert!(
        matches!(&unclaimed, Err(AssemblyError::Unclaimed { piece, cell: [1, 0], .. }) if piece == "kit/wall"),
        "{unclaimed:?}"
    );
    let errors = [
        (r#"surfaces: [(slot: "Brick")], place: []"#, "Brick"),
        (r#"surfaces: [], place: [(piece: "@nowhere")]"#, "nowhere"),
        (r#"surfaces: [], place: [(piece: "other/wall")]"#, "other/wall"),
        (r#"surfaces: [], place: [(piece: "kit/wall", scale: 0.0)]"#, "nonzero"),
        (r#"surfaces: [(cell: Some((2, 0)), slot: "Stone")], place: []"#, "outside"),
        (r#"surfaces: [], place: [], allow_coplanar: [(within: Some("g"), why: " ")]"#, "say why"),
        (
            r#"surfaces: [], place: [], allow_coplanar: [(facing: Some((0.0, 1.0, 0.0)), why: "Up.")]"#,
            "name pieces",
        ),
        (
            r#"surfaces: [], place: [], allow_coplanar: [(within: Some("g"), facing: Some((0.0, 0.0, 0.0)), why: "Up.")]"#,
            "direction",
        ),
        (
            r#"surfaces: [], place: [], allow_coplanar: [(region: Some(((0.0, 1.0, 0.0), (1.0, 0.0, 1.0))), why: "In.")]"#,
            "least corner",
        ),
    ];
    for (text, needle) in errors {
        let error = assembly(text).expect_err(text).to_string();
        assert!(error.contains(needle), "{text}: {error}");
    }
    let unslotted = assemble_text(r##"surfaces: [], place: [(piece: "#box")]"##);
    assert!(
        matches!(&unslotted, Err(AssemblyError::BuiltinWithoutSlot(piece)) if piece == "#box"),
        "{unslotted:?}"
    );
    let cycle = assemble_text(r#"surfaces: [], groups: { "a": [(piece: "@a")] }, place: [(piece: "@a")],"#);
    assert!(matches!(cycle, Err(AssemblyError::Cycle(_))), "{cycle:?}");
    assert!(matches!(assemble_text(r#"surfaces: [], place: [],"#), Err(AssemblyError::Empty)));
}

/// Two walls in `slots`, the first at `first` and the second at `second` turned `turn`, as
/// placements' text.
fn two_walls(first: [f32; 3], second: [f32; 3], turn: f32, slots: [&str; 2]) -> String {
    let [a, b] = [first, second].map(|[x, y, z]| format!("({x:?}, {y:?}, {z:?})"));
    format!(
        r#"(piece: "kit/wall", at: {a}, slot: Some("{}")),
        (piece: "kit/wall", at: {b}, turn: {turn:?}, slot: Some("{}")),"#,
        slots[0], slots[1]
    )
}

#[test]
fn placements_overlapping_in_one_plane_fail_naming_both() {
    // The second wall, in a group, half across the first.
    let fight = assemble_text(&format!(
        r#"{RULES}
        groups: {{ "hung": [(piece: "kit/wall", at: (0.5, 0.0, 0.0), slot: Some("Stone"))] }},
        place: [(piece: "kit/wall"), (piece: "@hung")],"#
    ));
    let Err(AssemblyError::Coplanar(found)) = &fight else {
        panic!("{fight:?}");
    };
    let CoplanarFight { pieces, paths, slots, at, more } = found.as_ref();
    assert_eq!(pieces, &["kit/wall", "kit/wall"]);
    assert_eq!(paths, &["place[0]", "place[1] > hung[0]"]);
    // The first wall's lower-left triangle against the second's, in the corner they share.
    assert_eq!(slots, &["Plaster", "Stone"]);
    assert!(Vec3::from(*at).abs_diff_eq(Vec3::new(2.0 / 3.0, 1.0 / 6.0, 0.0), 1e-4), "{at:?}");
    assert_eq!(*more, 0, "one pair of placements");
    let message = fight.unwrap_err().to_string();
    for needle in ["place[1] > hung[0]", "(0.67, 0.17, 0.00) m", "allow_coplanar"] {
        assert!(message.contains(needle), "{message}");
    }
}

#[test]
fn faces_of_one_placement_never_fight() {
    // A wall with a painted panel in the second cell over its left triangle, in its own plane.
    let mut panel = wall_piece();
    let base = panel.vertices.len() as u32;
    for position in [[0.1, 0.1, 0.0], [0.5, 0.1, 0.0], [0.1, 0.5, 0.0]] {
        panel.vertices.push(Vertex { position, uv: [0.75, 0.5], ..panel.vertices[0] });
    }
    panel.indices.extend([base, base + 1, base + 2]);
    panel.lods[0].submeshes[0].index_count += 3;
    panel.authored_outline.resize(panel.vertices.len(), false);
    let assembly = assembly(&format!(
        r#"{RULES} place: [(piece: "kit/wall"), (piece: "kit/wall", at: (3.0, 0.0, 0.0))],"#
    ))
    .unwrap();
    let mesh = assemble(&assembly, Detail::Full, &mut |_: &str| Ok(panel.clone())).unwrap();
    assert_eq!(triangles(&mesh)["Timber"].len(), 4, "each wall's right half and its panel");
}

#[test]
fn gaps_offsets_turns_and_backs_dont_fight() {
    for (at, turn, why) in [
        ([1.0, 0.0, 0.0], 0.0, "edge to edge"),
        ([0.999, 0.0, 0.0], 0.0, "overlapping by a millimeter, under the width that counts"),
        ([1.5, 0.0, 0.0], 0.0, "apart"),
        ([0.0, 0.0, 0.003], 0.0, "3 mm in front"),
        ([0.0, 0.0, -0.002], 0.0, "2 mm behind"),
        ([0.0, 0.0, 0.0], 5.0, "turned 5°, crossing it"),
        ([1.0, 0.0, 0.0], 180.0, "back to back"),
    ] {
        let mesh = assemble_text(&format!(
            "{RULES} place: [{}],",
            two_walls([0.0; 3], at, turn, ["Plaster", "Stone"])
        ));
        assert!(mesh.is_ok(), "{why}: {mesh:?}");
    }
    for (at, turn, why) in [
        ([0.0, 0.0, 0.0005], 0.0, "half a millimeter in front"),
        ([0.0, 0.0, 0.0], 1.0, "turned 1°, crossing it: they meet over 6 cm"),
        ([0.9, 0.0, 0.0], 0.0, "overlapping by 10 cm"),
    ] {
        let mesh = assemble_text(&format!(
            "{RULES} place: [{}],",
            two_walls([0.0; 3], at, turn, ["Plaster", "Stone"])
        ));
        assert!(matches!(mesh, Err(AssemblyError::Coplanar(_))), "{why}: {mesh:?}");
    }
}

#[test]
fn faces_in_one_slot_fight_only_where_they_shade_differently() {
    let walls = two_walls([0.0; 3], [0.5, 0.0, 0.0], 0.0, ["Plaster", "Plaster"]);
    let alike = assemble_text(&format!("{RULES} place: [{walls}],"));
    assert!(alike.is_ok(), "one material, one texture space, no occlusion: {alike:?}");
    // The kit's gradient darkens the right triangle toward its foot, over the other's left one.
    let shaded = assemble_text(&format!("{RULES} occlusion: (gradient: 0.5), place: [{walls}],"));
    assert!(
        matches!(&shaded, Err(AssemblyError::Coplanar(found)) if found.slots == ["Plaster", "Plaster"]),
        "{shaded:?}"
    );
}

#[test]
fn allowances_let_through_exactly_what_they_name() {
    // Two fights: a wall hung on a wall in the porch, and two walls in the open further on.
    let document = |allow: &str| {
        assemble_text(&format!(
            r#"{RULES}
            groups: {{ "porch": [{}] }},
            place: [(piece: "@porch"), {}],
            allow_coplanar: [{allow}],"#,
            two_walls([0.0; 3], [0.5, 0.0, 0.0], 0.0, ["Plaster", "Stone"]),
            two_walls([10.0, 0.0, 0.0], [10.5, 0.0, 0.0], 0.0, ["Plaster", "Stone"]),
        ))
    };
    let paths = |result: &Result<ImportedMesh, AssemblyError>| match result {
        Err(AssemblyError::Coplanar(found)) => Some((found.paths.clone(), found.more)),
        _ => None,
    };
    let porch = ["place[0] > porch[0]".to_owned(), "place[0] > porch[1]".to_owned()];
    let open = ["place[1]".to_owned(), "place[2]".to_owned()];
    assert_eq!(paths(&document("")), Some((porch.clone(), 1)), "the first of two pairs");
    let message = document("").unwrap_err().to_string();
    assert!(message.contains("one more pair of placements"), "{message}");

    let in_porch =
        r#"(pieces: Some(("kit/wall", "kit/w*")), within: Some("porch"), why: "Behind the porch's bench.")"#;
    assert_eq!(paths(&document(in_porch)), Some((open.clone(), 0)), "the porch's pair let through");
    let in_box = r#"(region: Some(((9.0, 0.0, -1.0), (12.0, 1.0, 1.0))), why: "In the box.")"#;
    assert!(document(&format!("{in_porch}, {in_box}")).is_ok());
    let facing_away = r#"(within: Some("porch"), facing: Some((0.0, 0.0, -1.0)), why: "Facing back.")"#;
    assert_eq!(paths(&document(&format!("{facing_away}, {in_box}"))), Some((porch, 0)), "they face +Z");
    let elsewhere = r#"(pieces: Some(("kit/door", "kit/wall")), why: "Never placed.")"#;
    let stale = document(&format!("{in_porch}, {in_box}, {elsewhere}"));
    assert!(
        matches!(&stale, Err(AssemblyError::StaleAllowance { index: 2, why }) if why == "Never placed."),
        "{stale:?}"
    );
}

#[test]
fn patterns_match_runs_of_characters() {
    for (pattern, name, expected) in [
        ("wall-*", "wall-door", true),
        ("wall-*", "wall", false),
        ("*-door", "wall-wood-door", true),
        ("wall*door", "wall-wood-door", true),
        ("wall*wood*", "wall-door", false),
        ("roof", "roof", true),
        ("roof", "roof-high", false),
        ("*", "anything", true),
    ] {
        assert_eq!(matches_pattern(pattern, name), expected, "{pattern} {name}");
    }
}

#[test]
fn files_are_the_pieces_placed_anywhere() {
    let assembly = assembly(
        r##"surfaces: [], groups: { "g": [(piece: "kit/b"), (piece: "kit/a")] }, place: [(piece: "kit/b"), (piece: "@g"), (piece: "#box", slot: Some("Stone"))],"##,
    )
    .unwrap();
    assert_eq!(assembly.files().unwrap(), ["pieces/a.glb", "pieces/b.glb"]);
}

#[test]
fn wildcard_iterator_matches_the_original_algorithm_exhaustively() {
    fn original(pattern: &str, name: &str) -> bool {
        let mut parts = pattern.split('*');
        let first = parts.next().unwrap_or_default();
        let Some(mut rest) = name.strip_prefix(first) else { return false };
        let mut parts: Vec<_> = parts.collect();
        let Some(last) = parts.pop() else { return rest.is_empty() };
        for part in parts {
            let Some(at) = rest.find(part) else { return false };
            rest = &rest[at + part.len()..];
        }
        rest.len() >= last.len() && rest.ends_with(last)
    }
    fn strings(alphabet: &[char], depth: usize) -> Vec<String> {
        let mut all = vec![String::new()];
        let mut previous = vec![String::new()];
        for _ in 0..depth {
            let next: Vec<String> = previous
                .iter()
                .flat_map(|prefix| alphabet.iter().map(move |c| format!("{prefix}{c}")))
                .collect();
            all.extend(next.iter().cloned());
            previous = next;
        }
        all
    }
    for pattern in strings(&['a', 'é', '*'], 5) {
        for name in strings(&['a', 'é'], 5) {
            assert_eq!(matches_pattern(&pattern, &name), original(&pattern, &name), "{pattern:?} {name:?}");
        }
    }
}

#[test]
fn earlier_assembly_successes_do_not_bypass_new_validation() {
    use crate::cache::{Cache, CacheKey, KeyInputs};
    use crate::cook::{Cook, MESH_COOKER, Recipe};
    use crate::meta::{ImportSettings, MeshSettings};
    let dir = crate::test_util::TempDir::new("assembly_validation_version");
    let cache = Cache::new(dir.path().join("cache"));
    let recipe = Recipe { importer: IMPORTER, cooker: MESH_COOKER, format: 1, extension: "smesh" };
    let old =
        Recipe { importer: Stage { version: (3 << 16) | gltf::IMPORTER.version, ..IMPORTER }, ..recipe };
    let settings = ImportSettings::Assembly(MeshSettings::default());
    let inputs = KeyInputs {
        source: blake3::hash(b"same assembly"),
        recipe: &recipe,
        settings: &settings,
        cook: Cook::Desktop,
        dependencies: &[],
    };
    let new_key = CacheKey::new(&inputs);
    let old_key = CacheKey::new(&KeyInputs { recipe: &old, ..inputs });
    cache.put(&old_key, b"earlier unchecked success").unwrap();
    assert!(cache.get(&new_key).unwrap().is_none());
    cache.put(&new_key, b"validated output").unwrap();
    assert_eq!(cache.get(&new_key).unwrap().unwrap(), b"validated output");
}

#[test]
fn assembly_rejects_a_textured_overlap_that_only_agrees_at_integer_uv_corners() {
    let assembly = assembly(
        r##"surfaces: [], place: [
        (piece: "#box", slot: Some("Plaster")),
        (piece: "#box", slot: Some("Plaster")),
    ]"##,
    )
    .unwrap();
    let mut builder = Builder::new(&assembly, Detail::Full);
    for (index, placement) in assembly.place.iter().enumerate() {
        builder.placements.push(Placed { placement, path: vec![(PLACE, index)] });
    }
    let outer = PieceTriangle {
        positions: [Vec3::ZERO, Vec3::Z * 2.0, Vec3::X * 2.0],
        normals: [Vec3::Y; 3],
        cell: [0; 2],
        down: [0.0; 3],
        material: 0,
        uv: ShapeUv::Tiles([Vec2::ZERO; 3]),
        occlusion: [1.0; 3],
    };
    let inner = PieceTriangle {
        positions: [Vec3::ZERO, Vec3::Z, Vec3::X],
        uv: ShapeUv::Tiles([Vec2::ZERO, Vec2::X, Vec2::ZERO]),
        ..outer
    };
    let transform = PreparedTransform::new(Mat4::IDENTITY).unwrap();
    builder.emit(&outer, &transform, 0, Emit { gradient: false, wrap: true, placed: 0 });
    builder.emit(&inner, &transform, 0, Emit { gradient: false, wrap: true, placed: 1 });
    assert!(matches!(builder.finish(), Err(AssemblyError::Coplanar(_))));
}
