use std::collections::BTreeMap;

use glam::Vec3;
use sapphire_assets::mesh::{Lod, Mesh, PositionFormat, Submesh, Vertex};

use super::super::{FoliageError, FoliageLevel, FoliageSettings, Hang, HangFrom, NormalTransfer, bake};
use super::{MAX_CARD_SHARE, PROXY_FILL, geodesic};
use crate::bake::DEFAULT_WELD_TOLERANCE;
use crate::cook::Cook;
use crate::mesh::ImportedMesh;
use crate::optimize::{self, LodSettings};
use crate::test_util::material;

/// A two-sided square card of `size` at `center`, facing `normal`.
fn card(mesh: &mut ImportedMesh, center: Vec3, normal: Vec3, size: f32) {
    let normal = normal.normalize();
    let tangent = normal.any_orthonormal_vector();
    let bitangent = normal.cross(tangent);
    let first = mesh.vertices.len() as u32;
    for (u, v) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
        let position = center + (tangent * u + bitangent * v) * size;
        mesh.vertices.push(Vertex {
            position: position.to_array(),
            normal: normal.to_array(),
            outline_normal: normal.to_array(),
            uv: [u + 0.5, 0.5 - v],
            ..Vertex::default()
        });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2].map(|i| first + i));
}

/// A tree: two clumps of 16 cards each round a crown 4 m up, and a trunk of 8 sides and 9 rings.
fn tree() -> ImportedMesh {
    tree_with(|mesh| {
        for (side, clump) in [-1.5f32, 1.5].into_iter().enumerate() {
            for index in 0..16 {
                let a = index as f32 * 0.7 + side as f32;
                let offset = Vec3::new(a.cos(), (index % 4) as f32 * 0.3 - 0.45, a.sin()) * 0.8;
                card(mesh, Vec3::new(clump, 4.0, 0.0) + offset, offset, 0.4);
            }
        }
    })
}

/// A tree whose leaves `cards` adds, on [`tree`]'s trunk.
fn tree_with(cards: impl FnOnce(&mut ImportedMesh)) -> ImportedMesh {
    let mut mesh = ImportedMesh::default();
    cards(&mut mesh);
    let leaves = mesh.indices.len() as u32;
    let first = mesh.vertices.len() as u32;
    let (sides, rings) = (8u32, 9u32);
    for ring in 0..rings {
        for side in 0..sides {
            let angle = side as f32 / sides as f32 * std::f32::consts::TAU;
            let normal = Vec3::new(angle.cos(), 0.0, angle.sin());
            let position = normal * 0.2 + Vec3::Y * (ring as f32 * 0.5);
            mesh.vertices.push(Vertex {
                position: position.to_array(),
                normal: normal.to_array(),
                outline_normal: normal.to_array(),
                uv: [side as f32 / sides as f32, ring as f32 / rings as f32],
                ..Vertex::default()
            });
        }
    }
    for ring in 0..rings - 1 {
        for side in 0..sides {
            let at = |r: u32, s: u32| first + r * sides + s % sides;
            let (a, b, c, d) =
                (at(ring, side), at(ring, side + 1), at(ring + 1, side + 1), at(ring + 1, side));
            mesh.indices.extend([a, c, b, a, d, c]);
        }
    }
    let wood = mesh.indices.len() as u32 - leaves;
    mesh.lods = vec![Lod {
        vertex_count: mesh.vertices.len() as u32,
        error: 0.0,
        submeshes: vec![
            Submesh { first_index: 0, index_count: leaves, material: 0 },
            Submesh { first_index: leaves, index_count: wood, material: 1 },
        ],
    }];
    mesh.materials = vec![material("Leaves"), material("Bark")];
    mesh.authored_outline = vec![false; mesh.vertices.len()];
    mesh
}

fn settings() -> FoliageSettings {
    FoliageSettings {
        normals: NormalTransfer::Clumps { count: 2 },
        slots: vec!["Leaves".to_owned()],
        levels: crate::tree::TREE_LEVELS.to_vec(),
        proxy: true,
        ..FoliageSettings::default()
    }
}

fn baked() -> ImportedMesh {
    let mut mesh = tree();
    bake(&mut mesh, &settings(), DEFAULT_WELD_TOLERANCE).expect("bakes");
    mesh
}

/// The triangles of `submesh`.
fn triangles<'a>(mesh: &'a ImportedMesh, submesh: &Submesh) -> &'a [[u32; 3]] {
    let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
    mesh.indices[range].as_chunks::<3>().0
}

/// The area of `triangles` on `mesh`.
fn area(mesh: &ImportedMesh, triangles: &[[u32; 3]]) -> f32 {
    triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| Vec3::from(mesh.vertices[i as usize].position));
            (b - a).cross(c - a).length() * 0.5
        })
        .sum()
}

#[test]
fn levels_thin_the_cards_clump_by_clump_and_keep_their_coverage() {
    let mesh = baked();
    assert_eq!(mesh.lods.len(), 4, "LOD0 and three levels");
    let cards_of = |lod: &Lod| triangles(&mesh, &lod.submeshes[0]);
    let lod0 = cards_of(&mesh.lods[0]);
    // 32 two-sided cards, four triangles each.
    assert_eq!(lod0.len(), 128);
    let full = area(&mesh, lod0);
    let mut previous_error = 0.0;
    for (lod, level) in mesh.lods[1..].iter().zip(crate::tree::TREE_LEVELS) {
        let cards = cards_of(lod).len() / 4;
        // Each clump of 16 keeps its share, rounded up.
        assert_eq!(cards, 2 * (16.0 * level.cards).ceil() as usize, "{level:?}");
        let covered = area(&mesh, cards_of(lod));
        assert!((covered / full - 1.0).abs() < 0.1, "coverage {covered} of {full} at {level:?}");
        assert!(lod.error >= previous_error && lod.error > 0.0, "{} after {previous_error}", lod.error);
        previous_error = lod.error;
        // A grown card keeps its card's wind data.
        for &index in cards_of(lod).iter().flatten() {
            assert_eq!(mesh.foliage[index as usize].flutter, 1.0);
        }
    }
    // Coarser levels' cards are among the finer ones': each level's card centers are a subset.
    let centers = |lod: &Lod| -> Vec<[u32; 3]> {
        let mut centers: Vec<[u32; 3]> = cards_of(lod)
            .chunks(4)
            .map(|card| {
                let corners: std::collections::BTreeSet<u32> = card.iter().flatten().copied().collect();
                let sum: Vec3 = corners.iter().map(|&i| Vec3::from(mesh.vertices[i as usize].position)).sum();
                (sum / corners.len() as f32 * 100.0).round().to_array().map(|c| c as i32 as u32)
            })
            .collect();
        centers.sort_unstable();
        centers
    };
    for pair in mesh.lods[1..].windows(2) {
        let (finer, coarser) = (centers(&pair[0]), centers(&pair[1]));
        assert!(coarser.iter().all(|center| finer.contains(center)), "nested");
    }
    // The wood simplifies, never past its budget.
    let wood0 = triangles(&mesh, &mesh.lods[0].submeshes[1]).len();
    let wood3 =
        mesh.lods[3].submeshes.iter().find(|s| s.material == 1).map_or(0, |s| triangles(&mesh, s).len());
    assert!(wood3 < wood0, "{wood3} of {wood0}");
}

#[test]
fn the_proxy_is_a_closed_hull_a_clump_casting_without_flutter() {
    let mesh = baked();
    let proxy = mesh.proxy.expect("a proxy");
    assert_eq!(proxy.material, 0, "the leaves' slot");
    let hull = triangles(&mesh, &proxy);
    let (sphere, faces) = geodesic();
    assert_eq!((sphere.len(), faces.len()), (42, 80));
    assert_eq!(hull.len(), 2 * 80, "a hull a clump");
    // Closed: every edge is shared by exactly two triangles, once each way.
    let mut edges = BTreeMap::new();
    for triangle in hull {
        for k in 0..3 {
            *edges.entry((triangle[k], triangle[(k + 1) % 3])).or_insert(0) += 1;
        }
    }
    assert!(
        edges.iter().all(|(&(a, b), &n)| n == 1 && edges.get(&(b, a)) == Some(&1)),
        "closed and wound alike"
    );
    // Wound outward: each face's normal points away from its clump's middle.
    for triangle in hull {
        let [a, b, c] = triangle.map(|i| Vec3::from(mesh.vertices[i as usize].position));
        let middle = (a + b + c) / 3.0;
        let clump = Vec3::new(middle.x.signum() * 1.5, 4.0, 0.0);
        assert!((b - a).cross(c - a).dot(middle - clump) > 0.0, "{triangle:?}");
    }
    for &index in hull.iter().flatten() {
        let data = mesh.foliage[index as usize];
        assert_eq!((data.flutter, data.gradient), (0.0, 1.0));
        assert!(data.sway > 0.0, "sways with the crown");
    }
    // Inside its cards' reach: the hull is drawn within the solid ellipsoid of their spread.
    let reach = hull.iter().flatten().map(|&i| {
        let p = Vec3::from(mesh.vertices[i as usize].position);
        (p - Vec3::new(p.x.signum() * 1.5, 4.0, 0.0)).length()
    });
    assert!(reach.fold(0.0, f32::max) < 1.2 * PROXY_FILL / 0.8, "within the clump");
}

#[test]
fn the_bake_repeats_and_cooks_a_valid_mesh_with_the_proxy_in_every_level_s_prefix() {
    let (a, b) = (baked(), baked());
    assert_eq!(a, b, "byte for byte");
    let cooked = |cook: Cook| -> Vec<u8> {
        let mut mesh = baked();
        optimize::optimize(&mut mesh, &LodSettings::none(), DEFAULT_WELD_TOLERANCE, cook);
        assert_eq!(mesh.lods.len(), 4, "the bake's levels kept on {cook:?}");
        let coarsest = mesh.lods.last().unwrap().vertex_count;
        let proxy = mesh.proxy.expect("kept");
        assert!(triangles(&mesh, &proxy).iter().flatten().all(|&i| i < coarsest));
        mesh.pack(PositionFormat::Unorm16, &BTreeMap::new()).unwrap().to_cooked().unwrap().to_vec()
    };
    for cook in [Cook::Desktop, Cook::Mobile] {
        let one = cooked(cook);
        let read = Mesh::read(&one).expect("valid");
        assert!(read.proxy.is_some());
        // Eight threads baking and cooking at once make one thread's bytes: nothing of the thread or
        // the order reaches them.
        let eight: Vec<Vec<u8>> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8).map(|_| scope.spawn(|| cooked(cook))).collect();
            threads.into_iter().map(|thread| thread.join().unwrap()).collect()
        });
        assert!(eight.iter().all(|bytes| *bytes == one), "{cook:?} on eight threads");
    }
}

#[test]
fn levels_and_proxies_are_checked() {
    let rising = FoliageSettings {
        levels: vec![FoliageLevel { cards: 0.25, wood: 0.5 }, FoliageLevel { cards: 0.5, wood: 0.5 }],
        ..settings()
    };
    assert!(rising.validate().is_err());
    let wood_rising = FoliageSettings {
        levels: vec![FoliageLevel { cards: 0.5, wood: 0.3 }, FoliageLevel { cards: 0.25, wood: 0.5 }],
        ..settings()
    };
    assert!(wood_rising.validate().is_err());
    // Each level fewer cards than the last, so only their number is wrong.
    let falling = [0.8, 0.6, 0.4, 0.2].map(|cards| FoliageLevel { cards, wood: 1.0 });
    let most = FoliageSettings { levels: falling[..3].to_vec(), ..settings() };
    assert_eq!(most.validate(), Ok(()));
    let too_many = FoliageSettings { levels: falling.to_vec(), ..settings() };
    assert_eq!(too_many.validate(), Err("foliage levels are at most 3, after LOD0"));
    let sphere = FoliageSettings { normals: NormalTransfer::Sphere, ..settings() };
    assert!(sphere.validate().is_err(), "a proxy needs clumps");
    assert!(FoliageSettings { proxy: false, ..sphere }.validate().is_ok(), "levels alone don't");
    // Written only when set, so sidecars without them read and write as they did.
    let plain = FoliageSettings::default();
    let text = sapphire_serialize::ron::to_string(&plain).unwrap();
    assert!(!text.contains("levels") && !text.contains("proxy"), "{text}");
    let mut skinned = tree();
    skinned.morph_targets.push(Default::default());
    assert_eq!(bake(&mut skinned, &settings(), DEFAULT_WELD_TOLERANCE), Err(FoliageError::NotStatic));
}

/// A canopy whose clumps are each one large piece (a kit's blob, or crossed quads welded at a corner) would
/// be kept whole at every level and drawn ever larger: levels refuse it, and a proxy alone still bakes.
#[test]
fn levels_refuse_cards_too_large_to_thin() {
    let blobs = || {
        tree_with(|mesh| {
            for clump in [-1.5f32, 1.5] {
                card(mesh, Vec3::new(clump, 4.0, 0.0), Vec3::Z, 2.0);
            }
        })
    };
    match bake(&mut blobs(), &settings(), DEFAULT_WELD_TOLERANCE) {
        Err(FoliageError::CoarseCards { cards, piece, radius, .. }) => {
            assert_eq!(cards, 1, "one piece a clump");
            assert!(piece > MAX_CARD_SHARE * radius, "{piece} against {radius}");
        }
        other => panic!("levels over two one-piece clumps bake: {other:?}"),
    }
    let proxy_alone = FoliageSettings { levels: Vec::new(), ..settings() };
    bake(&mut blobs(), &proxy_alone, DEFAULT_WELD_TOLERANCE).expect("a proxy needs no thinning");
}

/// A willow's: two clumps of 8 strands each, a strand a two-sided card 0.2 m wide hanging 1 or 1.5 m from its
/// twig's tip on a ring round each crown 4.5 m up.
fn willow() -> ImportedMesh {
    tree_with(|mesh| {
        for clump in [-1.5f32, 1.5] {
            for index in 0..8 {
                let a = index as f32 * 0.785 + clump;
                let out = Vec3::new(a.cos(), 0.0, a.sin());
                let top = Vec3::new(clump, 4.5 + (index % 3) as f32 * 0.2, 0.0) + out * 0.8;
                let down = Vec3::Y * (1.0 + (index % 2) as f32 * 0.5);
                let across = Vec3::Y.cross(out) * 0.1;
                let first = mesh.vertices.len() as u32;
                for corner in [top - across, top - across - down, top + across - down, top + across] {
                    mesh.vertices.push(Vertex {
                        position: corner.to_array(),
                        normal: out.to_array(),
                        outline_normal: out.to_array(),
                        ..Vertex::default()
                    });
                }
                mesh.indices.extend([0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2].map(|i| first + i));
            }
        }
    })
}

/// M6 G10: a hanging strand rides its crown's sway where it hangs and swings below it, its bend growing with
/// its depth, from the crown's (times `1 − share`) at its top to `share` more at the longest strand's tip; the
/// wood keeps the table's weights times `1 − share`, so a strand's top stays on its twig; and the proxy hangs
/// from its clump's top as the strands do, so the shadows swing with them.
#[test]
fn hanging_strands_swing_from_their_tops_and_their_proxy_with_them() {
    let standing = {
        let mut mesh = willow();
        bake(&mut mesh, &settings(), DEFAULT_WELD_TOLERANCE).expect("bakes");
        mesh
    };
    let share = 0.6;
    let hanging = FoliageSettings { hang: Some(Hang { share, from: HangFrom::Cards }), ..settings() };
    let mut mesh = willow();
    bake(&mut mesh, &hanging, DEFAULT_WELD_TOLERANCE).expect("bakes");
    let lod0 = mesh.lods[0].vertex_count as usize;
    let strands = 16 * 4;
    let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
    for card in 0..16 {
        let [top_left, bottom_left, bottom_right, top_right] =
            std::array::from_fn(|k| (mesh.foliage[4 * card + k], standing.foliage[4 * card + k]));
        for (hung, stood) in [top_left, top_right] {
            let top = close(hung.sway, stood.sway) && close(hung.bend, stood.bend * (1.0 - share));
            assert!(top, "card {card}'s top: {hung:?} against {stood:?}");
        }
        let length = mesh.vertices[4 * card].position[1] - mesh.vertices[4 * card + 1].position[1];
        for ((hung, _), (top, _)) in [(bottom_left, top_left), (bottom_right, top_right)] {
            assert!(close(hung.sway, top.sway), "card {card} rides its top's sway");
            assert!(close(hung.bend - top.bend, share * length / 1.5), "card {card} swings by its depth");
        }
        // Flutter, phase and gradient are the table's.
        for k in 0..4 {
            let (hung, stood) = (mesh.foliage[4 * card + k], standing.foliage[4 * card + k]);
            assert_eq!(
                (hung.flutter, hung.phase, hung.gradient),
                (stood.flutter, stood.phase, stood.gradient)
            );
        }
    }
    for (hung, stood) in mesh.foliage[strands..lod0].iter().zip(&standing.foliage[strands..lod0]) {
        assert!(close(hung.sway, stood.sway) && close(hung.bend, stood.bend * (1.0 - share)), "the wood");
    }
    // The proxy: each clump's hull rides one sway, and its bend grows with depth below the clump's top as the
    // strands' does, within the strands' bends (the hull reaches past the strands, so its foot swings as their
    // deepest do).
    let (least, most) = mesh.foliage[..strands]
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(least, most), v| (least.min(v.bend), most.max(v.bend)));
    let proxy = mesh.proxy.expect("a proxy");
    let hull: Vec<usize> = triangles(&mesh, &proxy).iter().flatten().map(|&i| i as usize).collect();
    let position = |index: usize| Vec3::from(mesh.vertices[index].position);
    for clump in [-1.5f32, 1.5] {
        let mine: Vec<usize> =
            hull.iter().copied().filter(|&i| position(i).x.signum() == clump.signum()).collect();
        let sway = mesh.foliage[mine[0]].sway;
        assert!(mine.iter().all(|&i| close(mesh.foliage[i].sway, sway)), "one sway a clump");
        let by_height = |a: &usize, b: &usize| position(*a).y.total_cmp(&position(*b).y);
        let lowest = mine.iter().copied().min_by(by_height).unwrap();
        let highest = mine.iter().copied().max_by(by_height).unwrap();
        assert!(
            mesh.foliage[lowest].bend > mesh.foliage[highest].bend + 0.2,
            "the hull swings below its top"
        );
        for &i in &mine {
            let bend = mesh.foliage[i].bend;
            assert!(
                least - 1e-3 <= bend && bend <= most + 1e-3,
                "proxy vertex {i} bends {bend}, past the strands'"
            );
        }
    }
}
