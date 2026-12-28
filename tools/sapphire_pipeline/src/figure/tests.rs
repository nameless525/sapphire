use std::path::PathBuf;

use glam::Vec3;

use super::build::build;
use super::*;
use crate::import::gltf;
use crate::test_util::{TempDir, assert_glb_matches, assert_png_matches};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn specs_dir() -> PathBuf {
    repo().join("tools/figures")
}

/// A figure small enough to read: a spine of three joints and two arms, an upright body, a left arm
/// mirrored to the right, a hollow skirt's front and a plate.
fn small() -> Figure {
    sapphire_serialize::from_ron(
        r##"(type: "sapphire::pipeline::Figure", version: 1, data: (
            dir: "test", name: "small", max_triangles: 2000,
            joints: [
                (name: "root", at: (0.0, 0.0, 0.0), aim: Some((0.0, 1.0, 0.0))),
                (name: "hips", parent: Some("root"), at: (0.0, 1.0, 0.0)),
                (name: "chest", parent: Some("hips"), at: (0.0, 1.4, 0.0)),
                (name: "head", parent: Some("chest"), at: (0.0, 1.7, 0.0), aim: Some((0.0, 2.0, 0.0))),
                (name: "upperarm.l", parent: Some("chest"), at: (0.2, 1.6, 0.0)),
                (name: "lowerarm.l", parent: Some("upperarm.l"), at: (0.5, 1.6, 0.0), aim: Some((0.8, 1.6, 0.0))),
                (name: "upperarm.r", parent: Some("chest"), at: (-0.2, 1.6, 0.0)),
                (name: "lowerarm.r", parent: Some("upperarm.r"), at: (-0.5, 1.6, 0.0), aim: Some((-0.8, 1.6, 0.0))),
                (name: "upperleg.l", parent: Some("hips"), at: (0.1, 1.0, 0.0), aim: Some((0.1, 0.0, 0.0))),
            ],
            regions: [
                (name: "cloth", albedo: [(0.0, "#203040"), (1.0, "#101820")]),
                (name: "glow", albedo: [(0.0, "#80ffe0")], emission: [(0.0, 0.0), (0.5, 1.0)]),
            ],
            shapes: [
                Loft((region: "cloth", bones: ["hips", "chest"], from: (0.0, 1.0, 0.0), to: (0.0, 1.6, 0.0),
                      rings: [(at: 0.0, radius: (0.15, 0.1)), (at: 0.5, radius: (0.12, 0.08)), (at: 1.0, radius: (0.16, 0.1))])),
                Loft((region: "cloth", bones: ["upperarm.l", "lowerarm.l"], from: (0.2, 1.6, 0.0), to: (0.8, 1.6, 0.0),
                      rings: [(at: 0.0, radius: (0.05, 0.05)), (at: 0.25, radius: (0.05, 0.05)), (at: 1.0, radius: (0.04, 0.04))], sides: 8, mirror: true)),
                Loft((region: "glow", bones: ["hips", "upperleg.l"], from: (0.0, 1.0, 0.0), to: (0.0, 0.5, 0.0),
                      rings: [(at: 0.0, radius: (0.15, 0.11)), (at: 1.0, radius: (0.25, 0.2))],
                      arc: Some((30.0, 150.0)), thickness: Some(0.01), sides: 6)),
                Slab((region: "cloth", bones: ["head"], origin: (0.0, 1.85, 0.1), u: (1.0, 0.0, 0.0), w: (0.0, 1.0, 0.0),
                      outline: [(-0.08, -0.1), (0.08, -0.1), (0.1, 0.08), (0.0, 0.12), (-0.1, 0.08)], thickness: 0.02)),
            ],
        ))"##,
    )
    .expect("the test spec reads")
}

/// The maps repeat, so a face unwrapped outside their first tile is shaded by the texels it wraps to.
#[test]
fn a_face_unwrapped_in_another_tile_bakes_the_same_masks() {
    let masks = |[u, v]: [f32; 2]| {
        let corner =
            |x: f32, y: f32| ([0.25 + 0.5 * x + u, 0.25 + 0.5 * y + v], Vec3::new(x - 0.5, 0.0, 0.5));
        let quad = [
            [corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0)],
            [corner(0.0, 0.0), corner(1.0, 1.0), corner(0.0, 1.0)],
        ];
        let masks = face::bake(quad.into_iter(), 16).unwrap();
        masks
            .into_iter()
            .map(|(_, png)| image::load_from_memory(&png).unwrap().into_luma8())
            .collect::<Vec<_>>()
    };
    let first = masks([0.0, 0.0]);
    let lit = |mask: &image::GrayImage| mask.pixels().filter(|pixel| pixel.0[0] > 0).count();
    assert_eq!(lit(&first[0]), 64, "half the map a side");
    assert_eq!(masks([1.0, 0.0]), first);
    assert_eq!(masks([3.0, -1.0]), first);
    // Over an edge, each texel moves half the map along and wraps.
    let over = masks([0.5, 0.0]);
    for (over, first) in over.iter().zip(&first) {
        for (x, y, pixel) in first.enumerate_pixels() {
            assert_eq!(over.get_pixel((x + 8) % 16, y), pixel, "({x}, {y})");
        }
    }
}

#[test]
fn an_arc_that_ends_before_it_starts_is_refused() {
    let arc = |arc: (f32, f32)| {
        let mut figure = small();
        let Shape::Loft(skirt) = &mut figure.shapes[2] else { panic!("the skirt is a loft") };
        skirt.arc = Some(arc);
        build(&figure).map(|_| ()).map_err(|error| error.to_string())
    };
    // Across 0°, written on past 360°. Wrapped back to 30° it would run the other way round, inside out.
    assert_eq!(arc((330.0, 390.0)), Ok(()));
    let error = arc((330.0, 30.0)).unwrap_err();
    assert!(error.contains("past its start"), "{error}");
}

#[test]
fn a_loft_faces_outward_and_its_mirror_across_x() {
    let built = build(&small()).unwrap();
    let geometry = &built.primitives[0].geometry;
    let set = &geometry.influences[0];
    let (upper_left, upper_right) =
        (built.rig.find("upperarm.l").unwrap(), built.rig.find("upperarm.r").unwrap());
    let (mut left, mut right) = (0, 0);
    for (index, (&position, &normal)) in geometry.positions.iter().zip(&geometry.normals).enumerate() {
        let (position, normal) = (Vec3::from(position), Vec3::from(normal));
        assert!((normal.length() - 1.0).abs() < 1e-4, "vertex {index}'s normal isn't unit");
        let weights: f32 = set.weights[index].iter().sum();
        assert!((weights - 1.0).abs() < 1e-5, "vertex {index}'s weights sum to {weights}");
        // The arms' lofts run along X at y 1.6: their sides face away from that line.
        if (0.25..0.75).contains(&position.x.abs()) && (position.y - 1.6).abs() < 0.06 {
            let off = Vec3::new(0.0, position.y - 1.6, position.z);
            if off.length() > 0.03 && normal.x.abs() < 0.5 {
                assert!(normal.dot(off) > 0.0, "vertex {index} at {position} faces in");
            }
            let joint = set.joints[index][0] as usize;
            if position.x > 0.0 && position.x < 0.4 {
                assert_eq!(joint, upper_left, "vertex {index} at {position}");
                left += 1;
            }
            if position.x < 0.0 && position.x > -0.4 {
                assert_eq!(joint, upper_right, "vertex {index} at {position}");
                right += 1;
            }
        }
    }
    assert!(left > 0 && left == right, "{left} on the left, {right} on the right");
    // Every face winds as its normals point.
    for triangle in geometry.indices.as_chunks::<3>().0 {
        let [a, b, c] = triangle.map(|corner| Vec3::from(geometry.positions[corner as usize]));
        let face = (b - a).cross(c - a);
        if face.length() < 1e-9 {
            continue;
        }
        let normals: Vec3 = triangle.iter().map(|&index| Vec3::from(geometry.normals[index as usize])).sum();
        assert!(face.dot(normals) > 0.0, "a face winds against its normals at {a}");
    }
}

#[test]
fn mirrored_prefixes_bind_the_same_joints_as_the_exact_names() {
    for side in ["l", "r"] {
        let mut figure = small();
        let selectors = [format!("upperarm.{side}"), format!("lowerarm.{side}")];
        let Shape::Loft(arm) = &mut figure.shapes[1] else { unreachable!() };
        arm.bones = selectors.to_vec();
        let exact = build(&figure).unwrap().to_glb();
        let Shape::Loft(arm) = &mut figure.shapes[1] else { unreachable!() };
        arm.bones = selectors.map(|name| format!("{name}*")).to_vec();
        assert!(build(&figure).unwrap().to_glb() == exact, "side {side}");
    }
    let mut figure = small();
    let Shape::Loft(arm) = &mut figure.shapes[1] else { unreachable!() };
    arm.bones = vec!["upperleg.l*".into()];
    let Err(error) = build(&figure) else { panic!("the right leg is missing") };
    assert!(error.to_string().contains("upperleg.r*"), "{error}");
}

#[test]
fn overlapping_bone_selectors_have_no_extra_influence_on_either_arm() {
    let mut figure = small();
    let Shape::Loft(arm) = &mut figure.shapes[1] else { unreachable!() };
    arm.bones = vec!["*".into()];
    let baseline = build(&figure).unwrap().to_glb();
    let Shape::Loft(arm) = &mut figure.shapes[1] else { unreachable!() };
    arm.bones.push("upperarm.l".into());
    let built = build(&figure).unwrap();
    assert!(built.to_glb() == baseline);
    let set = &built.primitives[0].geometry.influences[0];
    for (joints, weights) in set.joints.iter().zip(&set.weights) {
        for (i, &weight) in weights.iter().enumerate() {
            if weight > 0.0 {
                assert!(!joints[..i].contains(&joints[i]));
            }
        }
    }
}

#[test]
fn its_uvs_lie_in_their_regions_cells() {
    let figure = small();
    let built = build(&figure).unwrap();
    for uv in &built.primitives[0].geometry.uvs {
        let cell = (uv[0] * figure.regions.len() as f32).floor();
        assert!(cell == 0.0 || cell == 1.0, "{uv:?}");
        assert!((uv[0] * 2.0).fract() == 0.5, "{uv:?} isn't at a cell's middle");
        assert!((0.0..=1.0).contains(&uv[1]), "{uv:?}");
    }
}

/// What the importer reads back is the figure's skeleton at the spec's places, every vertex skinned.
#[test]
fn the_model_imports_with_its_skeleton_at_rest() {
    let figure = small();
    let built = build(&figure).unwrap();
    let dir = TempDir::new("figure_import");
    let path = dir.path().join("small.glb");
    fs::write(&path, built.to_glb()).unwrap();
    let mesh = gltf::import(&path).expect("it imports");
    let skin = mesh.skin.as_ref().expect("skinned");
    // The importer takes the joints' ancestors too: the model's top node, as KayKit's `Rig_Medium`.
    let names: Vec<&str> = skin.joints.iter().map(|joint| joint.name.as_str()).collect();
    let spec: Vec<&str> = figure.joints.iter().map(|joint| joint.name.as_str()).collect();
    assert_eq!(names[0], "rig");
    assert_eq!(names[1..], spec);
    assert_eq!(skin.weights.len(), mesh.vertices.len());
    assert_eq!(mesh.indices.len(), built.primitives[0].geometry.indices.len());
    // A joint's inverse bind takes its rest place to the origin.
    assert_eq!(skin.binds.len(), figure.joints.len());
    for bind in &skin.binds {
        let name = &skin.joints[usize::from(bind.joint)].name;
        let joint = figure.joints.iter().find(|joint| &joint.name == name).expect("a spec joint");
        let inverse = glam::Mat4::from_cols_array_2d(&bind.inverse_bind_matrix);
        let origin = inverse.transform_point3(Vec3::from(joint.at));
        assert!(origin.length() < 1e-5, "{name}: {origin}");
    }
    let names: Vec<&str> = mesh.materials.iter().map(|slot| slot.name.as_str()).collect();
    assert_eq!(names, ["small"]);
    // Each vertex's material ID is its region's cell, the ID the control map paints under its UV (M6 K4).
    for vertex in &mesh.vertices {
        let cell = (vertex.uv[0] * figure.regions.len() as f32) as u8;
        assert_eq!(vertex.flags.material_id().get(), cell, "{:?}", vertex.uv);
    }
}

#[test]
fn a_face_only_figure_has_one_skinned_mesh_even_with_expressions() {
    let mut figure = small();
    figure.materials =
        vec![MaterialSpec { name: "face".into(), surface: Surface::Face, double_sided: false }];
    for region in &mut figure.regions {
        region.material = Some("face".into());
    }
    figure.expressions.push(ExpressionSpec {
        preset: "happy".into(),
        binary: false,
        override_blink: None,
        override_look_at: None,
        override_mouth: None,
        moves: vec![Move::Pull { at: [0., 1.8, 0.], radius: 0.5, by: [0., 0.01, 0.], mirror: false }],
    });
    let bytes = build(&figure).unwrap().to_glb();
    let document = ::gltf::Gltf::from_slice(&bytes).unwrap();
    assert_eq!(document.meshes().count(), 1);
    let face = document.nodes().find(|node| node.mesh().is_some()).unwrap();
    assert!(face.skin().is_some());
    let mesh = face.mesh().unwrap();
    assert_eq!(mesh.primitives().count(), 1);
    assert_eq!(mesh.primitives().next().unwrap().morph_targets().count(), 1);
}

#[test]
fn nonfinite_aims_and_duplicate_humanoid_joints_name_the_bad_joint() {
    let mut figure = small();
    for aim in [f32::NAN, f32::INFINITY, f32::MAX] {
        figure.joints[3].aim = Some([aim, 2.0, 0.0]);
        let error = build(&figure).unwrap_err().to_string();
        assert!(error.contains("head") && error.contains("aim"), "{error}");
    }
    figure.joints[3].aim = Some([0.0, 2.0, 0.0]);
    assert!(build(&figure).unwrap().rig.frames[3].is_finite());

    let hero = read(&specs_dir().join("hero.figure.ron")).unwrap();
    let built = build(&hero).unwrap();
    let mut character = hero.character.clone().unwrap();
    vrm::to_vrm(&built, &hero, &character).unwrap();
    character.humanoid.insert("rightHand".into(), character.humanoid["leftHand"].clone());
    let error = vrm::to_vrm(&built, &hero, &character).unwrap_err().to_string();
    assert!(error.contains("leftHand") && error.contains("rightHand"), "{error}");
}

#[test]
fn a_bad_spec_says_what_is_wrong() {
    let mut figure = small();
    if let Shape::Loft(loft) = &mut figure.shapes[0] {
        loft.bones.push("tail".to_owned());
    }
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains("shape 0") && error.contains("\"tail\""), "{error}");

    let mut figure = small();
    if let Shape::Loft(loft) = &mut figure.shapes[2] {
        loft.thickness = None;
    }
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains("shape 2") && error.contains("thickness"), "{error}");

    let mut figure = small();
    figure.max_triangles = 10;
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains("budget of 10"), "{error}");

    let mut figure = small();
    figure.joints[2].parent = Some("head".to_owned());
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains("\"chest\"") && error.contains("before"), "{error}");

    let mut figure = small();
    figure.regions = (0..7).map(|_| figure.regions[0].clone()).collect();
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains("regions"), "{error}");

    let mut figure = small();
    figure.regions[0].albedo[0].1 = "teal".to_owned();
    let regions: Vec<&Region> = figure.regions.iter().collect();
    let error = paint::palette_png(&regions, None).unwrap_err().to_string();
    assert!(error.contains("\"cloth\"") && error.contains("#rrggbb"), "{error}");
}

#[test]
fn a_map_paints_only_regions_that_own_texels() {
    let region = small().regions.remove(0);
    let one = Some(Maps { size: 1, grain: 0.0 });
    assert!(paint::control_png(&[], one).is_err());
    assert!(paint::control_png(&[&region; 9], None).is_err());
    // Only region zero has a texel. Unused cells need no material ID.
    assert_eq!(paint::control_png(&[&region; 9], one).unwrap(), paint::control_png(&[&region], one).unwrap());
}

#[test]
fn uneven_cells_keep_the_per_texel_gradient_and_grain() {
    use crate::color::{linear_to_srgb, unorm8};
    use crate::samples::noise::hash;

    let mut light = small().regions.remove(0);
    light.albedo = vec![(0.0, "#000000".into()), (1.0, "#ffffff".into())];
    let mut dark = light.clone();
    dark.albedo.truncate(1);
    let regions = [&light, &dark, &light];
    for grain in [0.0, 0.04] {
        let maps = Maps { size: 64, grain };
        let expected = image::RgbImage::from_fn(maps.size, maps.size, |x, y| {
            let v = (y as f32 + 0.5) / maps.size as f32;
            let srgb = if x * 3 / maps.size == 1 { 0.0 } else { linear_to_srgb(v) };
            image::Rgb([1, 2, 3].map(|channel| {
                let seed = hash(x.wrapping_mul(0x9e37_79b9) ^ hash(y.wrapping_add(channel << 28)));
                unorm8(srgb + (seed as f32 / u32::MAX as f32 - 0.5) * grain)
            }))
        });
        assert!(
            paint::palette_png(&regions, Some(maps)).unwrap() == combat::png(expected).unwrap(),
            "grain {grain}"
        );
    }
}

#[test]
fn the_control_map_holds_each_region_s_id_and_the_mask_its_glow() {
    use sapphire_assets::character_maps::ilm::decode_material_id;
    let figure = small();
    let regions: Vec<&Region> = figure.regions.iter().collect();
    let control = image::load_from_memory(&paint::control_png(&regions, None).unwrap()).unwrap().to_rgba8();
    let layers = image::load_from_memory(&paint::layers_png(&regions, None).unwrap()).unwrap().to_rgba8();
    let (width, height) = control.dimensions();
    for (index, _) in figure.regions.iter().enumerate() {
        let x = (index as u32 * 2 + 1) * width / 4;
        let id = decode_material_id(f32::from(control.get_pixel(x, height / 2).0[3]) / 255.0);
        assert_eq!(usize::from(id.get()), index);
    }
    // The glow's emission ramps up down its cell; the cloth has none.
    let glow = |y: u32| layers.get_pixel(3 * width / 4, y).0[2];
    assert!(glow(0) < 4, "{}", glow(0));
    assert_eq!(glow(height - 1), 255);
    assert_eq!(layers.get_pixel(width / 4, height - 1).0[2], 0);
}

/// Every enemy's figure has KayKit's 23 joints by their names and parents, so the pack's clips retarget
/// onto it by sidecar and what finds the warrior's joints by name finds its. A character's has a humanoid
/// of its own instead.
#[test]
fn every_figure_has_kaykit_s_joints() {
    const KAYKIT: [(&str, Option<&str>); 23] = [
        ("root", None),
        ("hips", Some("root")),
        ("spine", Some("hips")),
        ("chest", Some("spine")),
        ("head", Some("chest")),
        ("upperarm.l", Some("chest")),
        ("lowerarm.l", Some("upperarm.l")),
        ("wrist.l", Some("lowerarm.l")),
        ("hand.l", Some("wrist.l")),
        ("handslot.l", Some("hand.l")),
        ("upperarm.r", Some("chest")),
        ("lowerarm.r", Some("upperarm.r")),
        ("wrist.r", Some("lowerarm.r")),
        ("hand.r", Some("wrist.r")),
        ("handslot.r", Some("hand.r")),
        ("upperleg.l", Some("hips")),
        ("lowerleg.l", Some("upperleg.l")),
        ("foot.l", Some("lowerleg.l")),
        ("toes.l", Some("foot.l")),
        ("upperleg.r", Some("hips")),
        ("lowerleg.r", Some("upperleg.r")),
        ("foot.r", Some("lowerleg.r")),
        ("toes.r", Some("foot.r")),
    ];
    let paths = specs(&specs_dir()).unwrap();
    assert!(!paths.is_empty(), "no specs in tools/figures");
    for path in paths {
        let figure = read(&path).unwrap();
        // A character's figure (M5 C8's hero) is a humanoid VRM, whose joints its humanoid map names.
        if figure.character.is_some() {
            continue;
        }
        for (name, parent) in KAYKIT {
            let joint = figure.joints.iter().find(|joint| joint.name == name);
            let joint = joint.unwrap_or_else(|| panic!("{}: no joint {name:?}", path.display()));
            assert_eq!(joint.parent.as_deref(), parent, "{}: {name}'s parent", path.display());
        }
        assert_eq!(figure.joints.len(), KAYKIT.len(), "{}: joints beyond KayKit's", path.display());
    }
}

#[test]
fn generating_twice_is_byte_identical() {
    for path in specs(&specs_dir()).unwrap() {
        let figure = read(&path).unwrap();
        assert_eq!(files(&figure).unwrap(), files(&figure).unwrap(), "{}", path.display());
    }
}

fn compare_generated(name: &str, committed: &[u8], generated: &[u8]) {
    if name.ends_with(".glb") || name.ends_with(".vrm") {
        assert_glb_matches(name, committed, generated, |_, a, b| a == b);
    } else {
        assert_png_matches(name, committed, generated);
    }
}

#[test]
#[should_panic(expected = "small.vrm.nodes[0].name")]
fn changed_vrm_nodes_get_model_diagnostics() {
    let mut built = build(&small()).unwrap();
    let original = built.to_glb();
    built.rig.names[0] = "changed".into();
    compare_generated("small.vrm", &original, &built.to_glb());
}

/// The committed models and maps are what their specs make, byte for byte, on every target and OS:
/// rings are placed by `det::sin_cos`, joint rotations come from `det::quat_from_mat3`, and colours
/// go through `det::pow`, so nothing reaches a platform's C library or glam's SIMD backends. A failure
/// on one OS is a determinism bug, never bytes to commit per platform: the comparison by value says
/// how far off it is first. Regenerate with `cargo run -p sapphire_pipeline --profile tools --
/// gen-figures --specs tools/figures --out content --force`.
#[test]
fn the_committed_figures_are_generated() {
    let content = repo().join("content");
    for path in specs(&specs_dir()).unwrap() {
        let figure = read(&path).unwrap();
        for (name, generated) in files(&figure).unwrap() {
            let committed = fs::read(content.join(&name))
                .unwrap_or_else(|error| panic!("{name}: {error}; regenerate it with gen-figures"));
            if committed == generated {
                continue;
            }
            compare_generated(&name, &committed, &generated);
            panic!("{name}: the generated bytes differ from the committed ones");
        }
    }
}

/// Every committed figure cooks under its spec's budget at LOD0 in both cooks, by its sidecar, and
/// each coarser level has fewer triangles than the one before.
#[test]
fn every_figure_cooks_under_its_budget() {
    use crate::cook::{Cook, cook_mesh, cook_mesh_in};
    let content = repo().join("content");
    for path in specs(&specs_dir()).unwrap() {
        let figure = read(&path).unwrap();
        let extension = if figure.character.is_some() { "vrm" } else { "glb" };
        let model = content.join(&figure.dir).join(format!("{}.{extension}", figure.name));
        let meta = crate::meta::read(&crate::meta::sidecar_path(&model)).unwrap();
        let settings = meta.importer.mesh().expect("a mesh's sidecar").clone();
        for cook in Cook::ALL {
            // Merges and shared rigs can both reference sources outside the model's folder.
            let mesh = if settings.merge.is_empty() && meta.importer.shared_rig().is_none() {
                cook_mesh(&model, &settings, cook).unwrap()
            } else {
                cook_mesh_in(&content, &model, cook).unwrap()
            };
            let triangles: Vec<u32> = mesh
                .lods
                .iter()
                .map(|lod| lod.submeshes.iter().map(|submesh| submesh.index_count / 3).sum())
                .collect();
            assert!(triangles[0] <= figure.max_triangles, "{} {cook}: {triangles:?}", figure.name);
            assert!(
                triangles.windows(2).all(|pair| pair[1] < pair[0]),
                "{} {cook}: {triangles:?}",
                figure.name
            );
        }
    }
}

/// Chains hang after the spec's joints, level by level, so every prefix of the skeleton holds each
/// joint's parent; copies turned around are named by copy and placed by turning.
#[test]
fn chains_hang_level_by_level() {
    let mut figure = small();
    figure.chains = vec![
        Chain {
            name: "panel".to_owned(),
            parent: "hips".to_owned(),
            from: [0.0, 1.0, 0.15],
            to: [0.0, 0.6, 0.25],
            joints: 3,
            around: Some(Around { count: 4, step: 90.0 }),
        },
        Chain {
            name: "tail".to_owned(),
            parent: "head".to_owned(),
            from: [0.0, 1.9, -0.1],
            to: [0.0, 1.5, -0.2],
            joints: 2,
            around: None,
        },
    ];
    let joints = build::all_joints(&figure).unwrap();
    let names: Vec<&str> = joints.iter().map(|joint| joint.name.as_str()).collect();
    let own = figure.joints.len();
    assert_eq!(
        names[own..],
        [
            "panel_00_0",
            "panel_01_0",
            "panel_02_0",
            "panel_03_0",
            "tail_0",
            "panel_00_1",
            "panel_01_1",
            "panel_02_1",
            "panel_03_1",
            "tail_1",
            "panel_00_2",
            "panel_01_2",
            "panel_02_2",
            "panel_03_2",
        ]
    );
    for (index, joint) in joints.iter().enumerate() {
        if let Some(parent) = &joint.parent {
            assert!(names[..index].contains(&parent.as_str()), "{}'s parent comes after it", joint.name);
        }
    }
    // A quarter turn from +X toward −Z takes the front panel (+Z) to the figure's left (+X).
    let at = |name: &str| Vec3::from(joints.iter().find(|joint| joint.name == name).unwrap().at);
    assert!(at("panel_01_0").distance(Vec3::new(0.15, 1.0, 0.0)) < 1e-5, "{}", at("panel_01_0"));
    assert!(at("panel_02_2").distance(Vec3::new(0.0, 0.6, -0.25)) < 1e-5, "{}", at("panel_02_2"));
    let copies = build::chain_copies(&figure).unwrap();
    let springs: Vec<&str> = copies.iter().map(|(copy, _)| copy.name.as_str()).collect();
    assert_eq!(springs, ["panel_00", "panel_01", "panel_02", "panel_03", "tail"]);
    // Built, the chains' joints skin a shape that names them with `*`.
    if let Shape::Loft(loft) = &mut figure.shapes[2] {
        loft.bones = vec!["hips".to_owned(), "panel_*".to_owned()];
    }
    let built = build(&figure).unwrap();
    assert_eq!(built.rig.names.len(), own + 14);
    let skinned: std::collections::BTreeSet<u16> =
        built.primitives[0].geometry.influences[0].joints.iter().map(|joints| joints[0]).collect();
    assert!(
        skinned.iter().any(|&joint| built.rig.names[usize::from(joint)].starts_with("panel_")),
        "{skinned:?}"
    );
}

/// `detail` cuts every loft finer, and `maps` unwraps each shape across its cell, clear of its sides.
#[test]
fn detail_cuts_finer_and_maps_unwrap() {
    let coarse = build(&small()).unwrap().triangles();
    let mut figure = small();
    figure.detail = 2;
    figure.maps = Some(Maps { size: 64, grain: 0.1 });
    let built = build(&figure).unwrap();
    assert!(built.triangles() > 3 * coarse, "{} against {coarse}", built.triangles());
    let margin = 1.5 / 64.0;
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for uv in &built.primitives[0].geometry.uvs {
        let within = (uv[0] * 2.0).fract();
        assert!(
            within >= margin * 2.0 - 1e-5 && within <= 1.0 - margin * 2.0 + 1e-5,
            "{uv:?} is in a cell's margin"
        );
        if uv[0] < 0.5 {
            (low, high) = (low.min(uv[0]), high.max(uv[0]));
        }
    }
    assert!(high - low > 0.4, "the cloth spans {low}..{high} of its cell");
    // Exactly as many triangles as `triangles` says, or an error saying how many.
    figure.triangles = Some(built.triangles() as u32 + 2);
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains(&format!("{} triangles", built.triangles())), "{error}");
    figure.triangles = None;
    // Painted at the maps' size, the grain moving the albedo off its gradient.
    let regions: Vec<&Region> = figure.regions.iter().collect();
    let palette =
        image::load_from_memory(&paint::palette_png(&regions, figure.maps).unwrap()).unwrap().to_rgb8();
    assert_eq!(palette.dimensions(), (64, 64));
    assert_ne!(palette.get_pixel(3, 10), palette.get_pixel(4, 10));
    figure.maps = Some(Maps { size: 100, grain: 0.0 });
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains("power of two"), "{error}");
}

/// Several materials make a primitive and a set of maps each; a region's material is its own.
#[test]
fn materials_split_the_regions() {
    let mut figure = small();
    figure.materials = vec![
        MaterialSpec { name: "cloth".to_owned(), surface: Surface::Body, double_sided: false },
        MaterialSpec { name: "glow".to_owned(), surface: Surface::Body, double_sided: true },
    ];
    figure.regions[0].material = Some("cloth".to_owned());
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains("\"glow\"") && error.contains("names no material"), "{error}");
    figure.regions[1].material = Some("glow".to_owned());
    let built = build(&figure).unwrap();
    let names: Vec<&str> = built.primitives.iter().map(|primitive| primitive.material.as_str()).collect();
    assert_eq!(names, ["cloth", "glow"]);
    let model = ::gltf::Gltf::from_slice(&built.to_glb()).unwrap();
    assert_eq!(model.materials().map(|material| material.double_sided()).collect::<Vec<_>>(), [false, true]);
    let files = figure_files(&figure).unwrap();
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "test/small.glb",
            "test/small_cloth_palette.png",
            "test/small_cloth_control.png",
            "test/small_cloth_layers.png",
            "test/small_glow_palette.png",
            "test/small_glow_control.png",
            "test/small_glow_layers.png",
            "test/small_matcap.png",
        ]
    );
    let dir = TempDir::new("figure_materials");
    let path = dir.path().join("small.glb");
    fs::write(&path, &files[0].bytes).unwrap();
    let mesh = gltf::import(&path).expect("it imports");
    let slots: Vec<&str> = mesh.materials.iter().map(|slot| slot.name.as_str()).collect();
    assert_eq!(slots, ["cloth", "glow"]);
    // Expressions need a face material to move.
    figure.expressions = vec![ExpressionSpec {
        preset: "aa".to_owned(),
        moves: vec![Move::Pull { at: [0.0, 1.3, 0.1], radius: 0.2, by: [0.0, 0.01, 0.0], mirror: false }],
        binary: false,
        override_blink: None,
        override_look_at: None,
        override_mouth: None,
    }];
    let error = build(&figure).unwrap_err().to_string();
    assert!(error.contains("face material"), "{error}");
}
