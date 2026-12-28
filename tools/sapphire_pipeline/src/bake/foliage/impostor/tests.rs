use glam::{Vec2, Vec3, Vec4};

use super::*;
use crate::texture::mips::{self, Level, MipFilter};

/// A small tree: a trunk's box, and a crown of crossed cards, one cut out in its map's left half.
fn tree() -> ImpostorScene {
    let mut triangles = Vec::new();
    let mut quad = |corners: [Vec3; 4], normal: Vec3, material: u32| {
        let uvs = [Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 0.0)];
        let shape = [Vec2::new(1.0, 0.25), Vec2::new(1.0, 0.5), Vec2::new(0.8, 1.0), Vec2::new(0.8, 0.75)];
        for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
            triangles.push(ImpostorTriangle {
                positions: [corners[a], corners[b], corners[c]],
                normals: [normal; 3],
                uvs: [uvs[a], uvs[b], uvs[c]],
                shape: [shape[a], shape[b], shape[c]],
                material,
            });
        }
    };
    // The trunk: four sides of a box 0.4 m wide and 2 m tall.
    let (w, h) = (0.2, 2.0);
    let v = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    quad([v(-w, 0.0, w), v(w, 0.0, w), v(w, h, w), v(-w, h, w)], Vec3::Z, 0);
    quad([v(w, 0.0, -w), v(-w, 0.0, -w), v(-w, h, -w), v(w, h, -w)], -Vec3::Z, 0);
    quad([v(w, 0.0, w), v(w, 0.0, -w), v(w, h, -w), v(w, h, w)], Vec3::X, 0);
    quad([v(-w, 0.0, -w), v(-w, 0.0, w), v(-w, h, w), v(-w, h, -w)], -Vec3::X, 0);
    // The crown: two crossed cards 3 m wide, standing from 1.5 to 4 m.
    quad([v(-1.5, 1.5, 0.0), v(1.5, 1.5, 0.0), v(1.5, 4.0, 0.0), v(-1.5, 4.0, 0.0)], Vec3::Y, 1);
    quad([v(0.0, 1.5, 1.5), v(0.0, 1.5, -1.5), v(0.0, 4.0, -1.5), v(0.0, 4.0, 1.5)], Vec3::Y, 1);
    let bark = ImpostorMaterial {
        base_color: Vec4::new(0.4, 0.3, 0.2, 1.0),
        gradient_root: Vec4::new(1.0, 1.0, 1.0, 0.0),
        gradient_tip: Vec3::ONE,
        map: None,
        alpha_cutoff: 0.0,
    };
    // The leaves' map: clear in its left half, green in its right.
    let texels = (0..16).map(|index| if index % 4 < 2 { [0.0; 4] } else { [0.2, 0.6, 0.1, 1.0] }).collect();
    let leaves = ImpostorMaterial {
        base_color: Vec4::ONE,
        gradient_root: Vec4::new(0.5, 0.6, 0.5, 0.4),
        gradient_tip: Vec3::new(1.0, 1.0, 0.9),
        map: Some(ImpostorMap { width: 4, height: 4, texels }),
        alpha_cutoff: 0.5,
    };
    ImpostorScene { triangles, materials: vec![bark, leaves] }
}

fn frame(scene: &ImpostorScene) -> Frame {
    let points = scene.triangles.iter().flat_map(|triangle| triangle.positions);
    let (min, max) =
        points.fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(min, max), p| (min.min(p), max.max(p)));
    Frame::around(min, max)
}

/// The hemi-octahedral point of `direction` (toward the viewer, +Y up), as the shader encodes it.
fn encode(direction: Vec3) -> Vec2 {
    let q = direction / (direction.x.abs() + direction.y.abs() + direction.z.abs());
    Vec2::new(q.x + q.z, q.x - q.z)
}

#[test]
fn the_atlas_must_hold_a_texel_per_view_before_casting_rows() {
    let scene = ImpostorScene::default();
    let frame = Frame::around(Vec3::ZERO, Vec3::ONE);
    for size in [0, 8, VIEWS - 1, u32::MAX] {
        assert!(matches!(bake(&scene, frame, size), Err(BakeError::Settings(_))));
    }
    let atlas = bake(&scene, frame, VIEWS).unwrap();
    assert_eq!(atlas.albedo.len(), (VIEWS * VIEWS) as usize);
}

#[test]
fn the_bake_rejects_invalid_materials_before_workers_index_them() {
    let mut scene = tree();
    let frame = frame(&scene);
    scene.materials[1].map.as_mut().unwrap().height = u32::MAX;
    assert!(matches!(bake(&scene, frame, VIEWS), Err(BakeError::Settings(_))));
    scene.materials.pop();
    assert!(matches!(bake(&scene, frame, VIEWS), Err(BakeError::Settings(_))));
}

#[test]
fn dilation_averages_normals_across_the_fold() {
    let hit = |normal: Vec3, ao, depth| {
        Some(Texel { albedo: [0.5, 0.25, 0.75, 1.0], surface: pack_surface(normal, ao, depth) })
    };
    let center = |mut hits: [Option<Texel>; 9]| {
        dilate(&mut hits, 3);
        hits[4].unwrap()
    };
    let mut hits = [None; 9];
    let near_back = Vec3::new(0.1, 0.1, -1.0);
    for other in [Vec3::new(-0.1, -0.1, -1.0), near_back] {
        hits[3] = hit(near_back, 0.5, 0.25);
        hits[5] = hit(other, 1.0, 0.75);
        let pad = center(hits);
        assert!(surface_normal(pad.surface).z < -0.98);
        assert_eq!(&pad.surface[2..], &[0.75, 0.5]);
        assert_eq!(pad.albedo, [0.5, 0.25, 0.75, 0.0]);
    }
    hits[3] = hit(Vec3::X, 1.0, 0.5);
    hits[5] = hit(-Vec3::X, 1.0, 0.5);
    assert_eq!(surface_normal(center(hits).surface), Vec3::Z);
}

#[test]
fn dilation_at_cell_edges_matches_frozen_passes() {
    for side in [1usize, 2, 3, 7, 13] {
        // Two corners of different colours. Their fronts can meet, or leave clear texels.
        let mut hits = vec![None; side * side];
        for (index, value) in [(0, 0.15), (side * side - 1, 0.93)] {
            hits[index] = Some(Texel { albedo: [value, 0.0, 0.0, 1.0], surface: MISS.surface });
        }
        let mut expected = hits.clone();
        for _ in 0..DILATE {
            let before = expected.clone();
            for (index, slot) in expected.iter_mut().enumerate() {
                if slot.is_some() {
                    continue;
                }
                let neighbours = before.iter().enumerate().filter_map(|(other, texel)| {
                    let near = (index % side).abs_diff(other % side) <= 1
                        && (index / side).abs_diff(other / side) <= 1;
                    texel.filter(|_| near).map(|t| t.albedo[0])
                });
                let (sum, count) = neighbours.fold((0.0, 0), |(sum, n), red| (sum + red, n + 1));
                if count > 0 {
                    *slot =
                        Some(Texel { albedo: [sum / count as f32, 0.0, 0.0, 0.0], surface: MISS.surface });
                }
            }
        }
        dilate(&mut hits, side);
        assert_eq!(hits, expected, "cell side {side}");
    }
}

#[test]
fn mip_filtering_preserves_a_back_facing_surface_across_the_fold() {
    let side = 2 * VIEWS;
    let a = pack_surface(Vec3::new(-0.1, -0.1, -1.0), 0.25, 0.5);
    let b = pack_surface(Vec3::new(0.1, 0.1, -1.0), 0.75, 1.0);
    let pixels = [a, b].repeat((side * side / 2) as usize);
    let base = Level { width: side, height: side, pixels };
    let chain = levels(base.clone(), MipFilter::Data, 2, false);
    assert_eq!(chain[0], base);
    for &pixel in &chain[1].pixels {
        assert!(surface_normal(pixel).z < -0.99);
        assert_eq!(&pixel[2..], &[0.5, 0.75]);
    }
}

#[test]
fn each_view_decodes_from_its_cell_and_encodes_back_to_it() {
    for j in 0..VIEWS {
        for i in 0..VIEWS {
            let direction = view_direction(i, j);
            assert!((direction.length() - 1.0).abs() < 1e-5);
            assert!(direction.y >= 0.0, "view ({i}, {j}) looks from below");
            let cell = (encode(direction) * 0.5 + Vec2::splat(0.5)) * VIEWS as f32 - Vec2::splat(0.5);
            assert!((cell - Vec2::new(i as f32, j as f32)).abs().max_element() < 1e-4, "({i}, {j}): {cell}");
            let (right, up) = view_basis(direction);
            assert!(right.y.abs() < 1e-6 && right.dot(direction).abs() < 1e-5 && up.y >= 0.0);
        }
    }
}

/// Whether a ray from `origin` along `dir` meets the triangle, the textbook way (Möller and Trumbore),
/// apart from the ray caster's hierarchy: its distance and barycentric weights.
fn brute_hit(corners: [Vec3; 3], origin: Vec3, dir: Vec3) -> Option<(f32, f32, f32)> {
    let (e1, e2) = (corners[1] - corners[0], corners[2] - corners[0]);
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let s = origin - corners[0];
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = dir.dot(q) / det;
    let t = e2.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some((t, u, v))
}

#[test]
fn a_view_of_the_atlas_matches_a_ray_cast_of_the_mesh_from_that_view() {
    let scene = tree();
    let frame = frame(&scene);
    let size = 12 * 24;
    let atlas = bake(&scene, frame, size).unwrap();
    let cell = cell_size(size);
    // Views on the horizon, high and oblique (straight down, the crossed cards are edge-on).
    for (i, j) in [(6, 0), (2, 6), (11, 6), (2, 9)] {
        let direction = view_direction(i, j);
        let (right, up) = view_basis(direction);
        let (mut covered, mut checked, mut apart) = (0, 0, 0);
        for y in 0..cell {
            for x in 0..cell {
                let s = (x as f32 + 0.5) / cell as f32 * 2.0 - 1.0;
                let t = 1.0 - (y as f32 + 0.5) / cell as f32 * 2.0;
                let origin =
                    frame.center + direction * (2.0 * frame.radius) + (right * s + up * t) * frame.radius;
                // The nearest covered hit over every triangle, cut-outs passed.
                let nearest = (scene.triangles.iter())
                    .filter_map(|triangle| {
                        let (t, u, v) = brute_hit(triangle.positions, origin, -direction)?;
                        let material = &scene.materials[triangle.material as usize];
                        let uv = triangle.uvs[0] * (1.0 - u - v) + triangle.uvs[1] * u + triangle.uvs[2] * v;
                        let alpha = material.map.as_ref().map_or(1.0, |map| map.at(uv).w);
                        (material.alpha_cutoff <= 0.0 || alpha >= material.alpha_cutoff)
                            .then_some((t, triangle))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                let index = ((j * cell + y) * size + i * cell + x) as usize;
                let (albedo, surface) = (atlas.albedo[index], atlas.surface[index]);
                // A ray grazing an edge may fall either side of it in the two casts: those are counted,
                // never more than a few.
                match nearest {
                    // The texel centre's hit is the same surface: its material's colour and its depth.
                    Some((t, triangle)) if albedo[3] == 1.0 => {
                        covered += 1;
                        let depth = (0.5 + (2.0 * frame.radius - t) / (2.0 * frame.radius)).clamp(0.0, 1.0);
                        let wood = triangle.material == 0;
                        if (surface[3] - depth).abs() > 1e-3 || wood != (albedo[2] > 0.15) {
                            apart += 1;
                        }
                    }
                    None if albedo[3] == 0.0 => {}
                    _ => apart += 1,
                }
                checked += 1;
            }
        }
        assert!(apart * 100 <= checked, "view ({i}, {j}): {apart} of {checked} texels differ from the cast");
        assert!(
            covered > checked / 20 && covered < checked,
            "view ({i}, {j}): {covered} of {checked} covered"
        );
    }
}

#[test]
fn the_atlas_is_the_same_bytes_twice_and_pinned() {
    let scene = tree();
    let frame = frame(&scene);
    let atlas = bake(&scene, frame, 12 * 16 + 5).unwrap();
    assert_eq!(atlas, bake(&scene, frame, 12 * 16 + 5).unwrap());
    let mut hasher = blake3::Hasher::new();
    for texel in atlas.albedo.iter().chain(&atlas.surface) {
        for channel in texel {
            hasher.update(&channel.to_bits().to_le_bytes());
        }
    }
    // Pinned on Apple silicon; CI's x86 runners hold it on a second architecture.
    // Atlas v6 changed only the normal pairs of 2,841 uncovered texels in this tree.
    let pinned = "ba873f3f42293b24e3cc9960a96fe4e2e2c5f1e2291afdfe312a8af11480e5f8";
    assert_eq!(hasher.finalize().to_hex().as_str(), pinned);
}

#[test]
fn texels_past_the_views_cells_and_far_from_a_hit_are_clear() {
    let scene = tree();
    let atlas = bake(&scene, frame(&scene), 12 * 8 + 3).unwrap();
    let size = atlas.size as usize;
    // The last three columns and rows lie past every cell.
    for y in 0..size {
        for x in 96..size {
            assert_eq!(atlas.albedo[y * size + x], [0.0; 4]);
            assert_eq!(atlas.albedo[x * size + y], [0.0; 4]);
        }
    }
    assert!(atlas.albedo.iter().all(|texel| texel[3] == 0.0 || texel[3] == 1.0));
}

/// A kind's two maps cooked from one cast (M6 W16b) are the bytes W16's cast a map made, on both cooks; and the
/// desktop cook's tail of a map and the level above it hold those bytes split.
#[test]
fn one_cast_cooks_both_maps_to_the_bytes_of_a_cast_a_map() {
    use sapphire_assets::AssetId;
    use sapphire_assets::texture::TextureTail;
    use sapphire_assets::texture_level::TextureLevel;

    use crate::cook::Cook;
    use crate::foliage::AtlasMap;
    let scene = tree();
    let frame = frame(&scene);
    for cook in [Cook::Desktop, Cook::Mobile] {
        let cooked = |map: AtlasMap, atlas: &mut Atlas| map.cook(atlas, cook).expect("an atlas cooks");
        let mut once = bake(&scene, frame, 256).unwrap();
        let both = AtlasMap::ALL.map(|map| cooked(map, &mut once));
        for map in AtlasMap::ALL {
            let alone = cooked(map, &mut bake(&scene, frame, 256).unwrap());
            assert_eq!(both[map.index()], alone, "{cook:?} {}", map.name());
        }
        if cook != Cook::Desktop {
            continue;
        }
        // Split at the level above the tail, as the desktop cook splits its 2048² atlases.
        for whole in &both {
            let tail = whole.tail(1);
            let tail = TextureTail::from_ktx2(&tail).expect("a tail");
            assert_eq!((tail.above, tail.whole()), (1, whole.desc));
            let below: Vec<&[u8]> = whole.levels[1..].iter().map(Vec::as_slice).collect();
            assert_eq!(tail.texture.levels, below);
            let id = AssetId::from_text("5d1b7e1c-2f0a-4c9e-8b3d-6a7f0e2c4b91");
            let level = whole.level(id, 0).expect("a level");
            let level = TextureLevel::read(&level).expect("it reads");
            assert_eq!((level.texture(), level.level(), level.data()), (id, 0, &whole.levels[0][..]));
        }
    }
}

/// Each cell's share of texels a level's coverage passes, by cell, as `levels` assigns texels to cells.
fn passing_shares(level: &Level, size: u32) -> Vec<f64> {
    passing(level, size)
        .into_iter()
        .map(|(passed, texels)| f64::from(passed) / f64::from(texels.max(1)))
        .collect()
}

/// Each cell's texels a level's coverage passes and its texels, by cell.
fn passing(level: &Level, size: u32) -> Vec<(u32, u32)> {
    let edges = cell_edges(size);
    let side = tiles(size, level.width, &edges);
    let width = level.width as usize;
    let (mut passed, mut texels) = (vec![0u32; 144], vec![0u32; 144]);
    for (index, texel) in level.pixels.iter().enumerate() {
        if let Some(cell) = cell_of(&side, index % width, index / width) {
            texels[cell] += 1;
            passed[cell] += u32::from(texel[3] >= COVERAGE_CUTOFF);
        }
    }
    passed.into_iter().zip(texels).collect()
}

/// M6 W16d: an atlas's levels keep each view's coverage, to within a texel or two and a hundredth of a cell's
/// texels at its levels of 16 and 8 texels a side, where the plain chain's thin a crown's (its leaves averaged
/// with the gaps between them) and mix the views at their borders; and a level holds only its own view's texels.
#[test]
fn an_atlas_level_keeps_each_views_coverage_and_mixes_no_views() {
    let scene = tree();
    // 12 × 32 texels and 5 more past the cells: a cell of 32, 8 texels at the third level.
    let size = 12 * 32 + 5;
    let atlas = bake(&scene, frame(&scene), size).unwrap();
    let level0 = Level { width: size, height: size, pixels: atlas.albedo.clone() };
    let kept = levels(level0.clone(), MipFilter::Color, u32::MAX, true);
    let plain = mips::chain(level0, MipFilter::Color, u32::MAX);
    let base = passing_shares(&kept[0], size);
    let mut plain_past = 0;
    for level in 1..=2 {
        let (ours, theirs) = (passing(&kept[level], size), passing(&plain[level], size));
        let (mut kept_off, mut plain_off) = (0.0f64, 0.0f64);
        for (cell_index, &share) in base.iter().enumerate() {
            // Within a texel or two of the cell's base share and a hundredth of its texels, since texels of one
            // coverage pass or fail together.
            let (passed, texels) = ours[cell_index];
            let within = 2.0 + 0.01 * f64::from(texels);
            let off = (f64::from(passed) - share * f64::from(texels)).abs();
            assert!(off <= within, "level {level} cell {cell_index}: {passed} of {texels} for {share}");
            let theirs = (f64::from(theirs[cell_index].0) - share * f64::from(texels)).abs();
            plain_past += usize::from(theirs > within);
            (kept_off, plain_off) = (kept_off + off, plain_off + theirs);
        }
        assert!(
            kept_off < plain_off,
            "level {level}: kept off by {kept_off} texels, the plain chain {plain_off}"
        );
    }
    assert!(plain_past > 0, "the plain chain keeps every view's coverage too: the test would show nothing");
    // A view with no coverage at its base has none at any level, and colour never crosses a view's border: the
    // depth of each filtered surface texel stays within its own cell's range.
    let surface = Level { width: size, height: size, pixels: atlas.surface };
    let edges = cell_edges(size);
    let filtered = levels(surface.clone(), MipFilter::Data, u32::MAX, false);
    for level in &filtered[1..4] {
        let side = tiles(size, level.width, &edges);
        let width = level.width as usize;
        for (index, texel) in level.pixels.iter().enumerate() {
            let Some(cell) = cell_of(&side, index % width, index / width) else { continue };
            let (ci, cj) = ((cell % 12) as u32 * 32, (cell / 12) as u32 * 32);
            let own = (cj..cj + 32).flat_map(|y| (ci..ci + 32).map(move |x| (y * size + x) as usize));
            let (low, high) = own
                .map(|at| surface.pixels[at][3])
                .fold((f32::MAX, f32::MIN), |(low, high), v| (low.min(v), high.max(v)));
            assert!(
                (low - 1e-6..=high + 1e-6).contains(&texel[3]),
                "cell {cell}: {} outside {low}..{high}",
                texel[3]
            );
        }
    }
    for (cell_index, &share) in base.iter().enumerate() {
        if share == 0.0 {
            for level in &kept[1..4] {
                assert_eq!(passing_shares(level, size)[cell_index], 0.0, "cell {cell_index}");
            }
        }
    }
    // The same bits again.
    let again =
        levels(Level { width: size, height: size, pixels: atlas.albedo }, MipFilter::Color, u32::MAX, true);
    assert_eq!(again, kept);
}
