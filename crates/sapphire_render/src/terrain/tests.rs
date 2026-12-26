use std::collections::HashMap;

use sapphire_math::{Frustum, Vec3};

use super::*;

/// Four by three cells of 32 m at 1 m, from cell (−2, −1): 129 × 97 samples.
pub(super) const SHAPE: TerrainShape = TerrainShape {
    first: [-2, -1],
    cells: [4, 3],
    cell_size: 32.0,
    spacing: 1.0,
    height_min: -10.0,
    height_max: 50.0,
};

/// Small patches over few levels, so the test terrain holds every level's borders: ranges of 40, 80, 160 and
/// 320 m.
pub(super) const SETTINGS: TerrainSettings = TerrainSettings {
    patch: 8,
    near: 5.0,
    levels: 4,
    morph: 0.2,
    coarse_level: 2,
    pages: 512,
    layers: 8,
    noise: true,
    normal_maps: true,
    slope_side: true,
    broad: true,
    broad_slope: true,
    object_lights: true,
    object_light_cap: 4,
    wet: true,
    wet_open: false,
};

/// Rolling ground with a ridge, smooth enough that a pop shows as more than a step of the eye moves it.
pub(super) fn raw(sample: [u32; 2]) -> u16 {
    let [x, z] = sample.map(|value| value as f64);
    let metres = 20.0 + 10.0 * (x / 13.0).sin() * (z / 17.0).cos() + 3.0 * (x / 3.1 + z / 4.7).sin();
    ((metres + 10.0) / 60.0 * 65535.0).round() as u16
}

/// Each cell's tile, by its offset from the first, its edges shared with its neighbours'.
pub(super) fn tiles(shape: &TerrainShape, height: fn([u32; 2]) -> u16) -> Vec<Vec<u16>> {
    let side = shape.side();
    let mut tiles = Vec::new();
    for z in 0..shape.cells[1] {
        for x in 0..shape.cells[0] {
            let origin = [x, z].map(|cell| cell * (side - 1));
            let samples = (0..side).flat_map(|j| (0..side).map(move |i| (i, j)));
            tiles.push(samples.map(|(i, j)| height([origin[0] + i, origin[1] + j])).collect());
        }
    }
    tiles
}

pub(super) fn tree(shape: TerrainShape, settings: TerrainSettings, height: fn([u32; 2]) -> u16) -> Quadtree {
    let tiles = tiles(&shape, height);
    Quadtree::new(shape, settings, |[x, z]| &tiles[(z * shape.cells[0] + x) as usize]).unwrap()
}

/// A drawn patch's squares' rectangles, in samples from the terrain's corner, each `[low, high]`: a quarter
/// at a time.
fn rectangles(tree: &Quadtree, patch: &Patch) -> Vec<[[u32; 2]; 2]> {
    let half = (tree.settings().patch / 2) << patch.level;
    (0..4)
        .filter(|bit| patch.quarters & (1 << bit) != 0)
        .map(|bit| {
            let low = [patch.base[0] + (bit & 1) * half, patch.base[1] + (bit >> 1) * half];
            [low, low.map(|value| value + half)]
        })
        .collect()
}

/// Every triangle a selection draws, by its patch and its corners on the patch's grid, counter-clockwise from
/// above: each square's two by the diagonal from its −X −Z corner.
pub(super) fn corners(tree: &Quadtree, selection: &Selection) -> Vec<(Patch, [[u32; 2]; 3])> {
    let half = tree.settings().patch / 2;
    let mut corners = Vec::new();
    for patch in selection.patches() {
        for bit in (0..4u32).filter(|bit| patch.quarters & (1 << bit) != 0) {
            let low = [(bit & 1) * half, (bit >> 1) * half];
            for j in low[1]..low[1] + half {
                for i in low[0]..low[0] + half {
                    for triangle in [[[0, 0], [0, 1], [1, 1]], [[0, 0], [1, 1], [1, 0]]] {
                        corners.push((*patch, triangle.map(|[di, dj]| [i + di, j + dj])));
                    }
                }
            }
        }
    }
    corners
}

/// Whether a triangle covers any ground: a morphed or clamped one may fold to a line.
fn has_area([a, b, c]: &[[f32; 3]; 3]) -> bool {
    (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]) != 0.0
}

/// Every triangle a selection draws, as the CPU's model of the vertex stage stands it, folded ones too.
fn triangles(tree: &Quadtree, selection: &Selection, eye: [f32; 2]) -> Vec<[[f32; 3]; 3]> {
    let height = |sample: [u32; 2]| tree.metres(raw(sample));
    corners(tree, selection)
        .into_iter()
        .map(|(patch, grid)| grid.map(|grid| tree.vertex(&patch, grid, eye, height)))
        .collect()
}

/// How many edges of `triangles` no other triangle meets the other way round, bit for bit, but along the
/// terrain's own border: the cracks. Every triangle counts, those folded to a line too: in a morph's band a
/// vertex may slide onto its patch's edge, and the triangle beside it then runs along that edge past a
/// neighbour's vertex that hasn't slid as far, which is a fold of the mesh, not a crack. A fully morphed
/// border's slid vertices meet their own edges, of no length.
pub(super) fn open_edges(shape: &TerrainShape, triangles: &[[[f32; 3]; 3]]) -> usize {
    let (corner, far) = (shape.corner(), shape.far());
    let on_border = |a: [f32; 3], b: [f32; 3]| {
        (0..2).any(|axis| {
            let index = axis * 2;
            [corner[axis], far[axis]].iter().any(|&edge| a[index] == edge && b[index] == edge)
        })
    };
    let key = |point: [f32; 3]| point.map(f32::to_bits);
    fn edges(triangle: &[[f32; 3]; 3]) -> impl Iterator<Item = ([f32; 3], [f32; 3])> + '_ {
        (0..3).map(move |side| (triangle[side], triangle[(side + 1) % 3]))
    }
    let mut seen: HashMap<([u32; 3], [u32; 3]), u32> = HashMap::new();
    for (a, b) in triangles.iter().flat_map(edges) {
        *seen.entry((key(a), key(b))).or_default() += 1;
    }
    (triangles.iter().flat_map(edges))
        .filter(|&(a, b)| !on_border(a, b) && !seen.contains_key(&(key(b), key(a))))
        .count()
}

/// Eyes over the terrain and beyond it, at heights that don't matter to a level.
pub(super) fn eyes() -> Vec<[f32; 3]> {
    let mut eyes = vec![[-64.0, 30.0, -32.0], [0.0, 5.0, 0.0], [61.3, 80.0, 63.7], [200.0, 10.0, -100.0]];
    for k in 0..12 {
        let t = k as f32 * 0.731;
        eyes.push([-64.0 + 128.0 * t.fract(), 25.0, -32.0 + 96.0 * (t * 1.618).fract()]);
    }
    eyes
}

/// A pushed cell's number is anyone's (M6 W14b): each in the terrain is found from the first, and each outside it,
/// however far, is none, never an overflow.
#[test]
fn a_cell_is_counted_from_the_first_and_none_past_the_terrain() {
    assert_eq!(SHAPE.cell_of([-2, -1]), Some([0, 0]));
    assert_eq!(SHAPE.cell_of([1, 1]), Some([3, 2]));
    for outside in
        [[-3, 0], [2, 0], [0, -2], [0, 2], [i32::MIN, 0], [i32::MAX, 0], [0, i32::MIN], [0, i32::MAX]]
    {
        assert_eq!(SHAPE.cell_of(outside), None, "{outside:?}");
    }
    let far = TerrainShape { first: [i32::MAX - 1, i32::MIN], ..SHAPE };
    assert_eq!(far.cell_of([i32::MIN, i32::MIN]), None);
    assert_eq!(far.cell_of([i32::MAX, i32::MIN + 2]), Some([1, 2]));
}

#[test]
fn the_shipped_settings_hold_and_a_near_range_too_short_to_morph_whole_is_refused() {
    TerrainSettings::default().validate().unwrap();
    SETTINGS.validate().unwrap();
    assert!((TerrainSettings::least_near(0.2) - 4.714).abs() < 1e-3);
    let short = TerrainSettings { near: 4.6, ..SETTINGS };
    assert_eq!(short.validate().unwrap_err().0, "terrain.near");
    for (settings, field) in [
        (TerrainSettings { patch: 12, ..SETTINGS }, "terrain.patch"),
        (TerrainSettings { levels: 9, ..SETTINGS }, "terrain.levels"),
        (TerrainSettings { morph: 0.5, ..SETTINGS }, "terrain.morph"),
        (TerrainSettings { coarse_level: 0, ..SETTINGS }, "terrain.coarse_level"),
        (TerrainSettings { layers: 3, ..SETTINGS }, "terrain.layers"),
        (TerrainSettings { layers: 9, ..SETTINGS }, "terrain.layers"),
        (TerrainSettings { object_light_cap: 0, ..SETTINGS }, "terrain.object_light_cap"),
        (TerrainSettings { object_light_cap: 5, ..SETTINGS }, "terrain.object_light_cap"),
    ] {
        assert_eq!(settings.validate().unwrap_err().0, field);
    }
    assert_eq!(SETTINGS.range(1.0, 0), 40.0);
    assert_eq!(SETTINGS.range(2.0, 3), 640.0, "a phone's 2 m samples double every range");
}

#[test]
fn a_shape_finds_each_sample_in_the_tile_below_it_and_reads_a_shared_edge_from_the_first() {
    assert_eq!(SHAPE.side(), 33);
    assert_eq!(SHAPE.samples(), [129, 97]);
    assert_eq!(SHAPE.corner(), [-64.0, -32.0]);
    assert_eq!(SHAPE.locate([0, 0]), ([0, 0], [0, 0]));
    assert_eq!(SHAPE.locate([32, 33]), ([0, 1], [32, 1]), "the edge between two cells is the first's");
    assert_eq!(SHAPE.locate([128, 96]), ([3, 2], [32, 32]));
    let tree = tree(SHAPE, SETTINGS, raw);
    let tiles = tiles(&SHAPE, raw);
    for sample in [[0, 0], [32, 33], [33, 64], [128, 96], [77, 5]] {
        let (cell, local) = SHAPE.locate(sample);
        let tile = &tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize];
        assert_eq!(tile[(local[1] * 33 + local[0]) as usize], raw(sample));
    }
    assert!(Quadtree::new(SHAPE, SETTINGS, |_| &[0u16; 4][..]).is_err(), "a tile of the wrong side");
    let _ = tree;
}

#[test]
fn a_height_decodes_as_the_zones_metres_bit_for_bit() {
    for (min, max) in [(-10.0, 50.0), (0.0, 64.0), (-16384.0, 16384.0), (123.25, 124.0)] {
        let shape = TerrainShape { height_min: min, height_max: max, ..SHAPE };
        let tree = tree(shape, SETTINGS, raw);
        for value in (0..=u16::MAX).step_by(7).chain([u16::MAX]) {
            let zone = sapphire_zone::terrain::metres(value, min, max);
            assert_eq!(tree.metres(value).to_bits(), zone.to_bits(), "{value} over {min}..{max}");
        }
    }
}

#[test]
fn every_point_of_the_terrain_is_drawn_by_exactly_one_patch() {
    let tree = tree(SHAPE, SETTINGS, raw);
    let mut selection = Selection::default();
    for eye in eyes() {
        tree.select(eye, None, 0, &mut selection);
        let rectangles: Vec<[[u32; 2]; 2]> =
            selection.patches().iter().flat_map(|patch| rectangles(&tree, patch)).collect();
        let [width, depth] = SHAPE.samples().map(|samples| samples - 1);
        for j in 0..depth {
            for i in 0..width {
                let holding = (rectangles.iter())
                    .filter(|[low, high]| (low[0]..high[0]).contains(&i) && (low[1]..high[1]).contains(&j))
                    .count();
                assert_eq!(holding, 1, "square ({i}, {j}) for an eye at {eye:?}");
            }
        }
        let by_level = selection.by_level();
        assert_eq!(by_level.iter().sum::<u32>() as usize, selection.patches().len());
    }
}

#[test]
fn levels_coarsen_with_distance_and_neighbours_differ_by_one_level_at_most() {
    let tree = tree(SHAPE, SETTINGS, raw);
    let mut selection = Selection::default();
    let mut levels_seen = [false; 4];
    for eye in eyes() {
        tree.select(eye, None, 0, &mut selection);
        let squares: Vec<([[u32; 2]; 2], u8)> = (selection.patches().iter())
            .flat_map(|patch| rectangles(&tree, patch).into_iter().map(|rectangle| (rectangle, patch.level)))
            .collect();
        for &([low, high], level) in &squares {
            levels_seen[usize::from(level)] = true;
            // Nearer than the next finer level's range, a square would have been split.
            if level > 0 {
                let corner = SHAPE.corner();
                let gap = |axis: usize| {
                    let (a, b) = (corner[axis] + low[axis] as f32, corner[axis] + high[axis] as f32);
                    let e = [eye[0], eye[2]][axis];
                    (a - e).max(e - b).max(0.0)
                };
                let distance = (gap(0).powi(2) + gap(1).powi(2)).sqrt();
                assert!(
                    distance > tree.range(u32::from(level) - 1),
                    "a level-{level} square at {distance} m"
                );
            }
            for &([other_low, other_high], other) in &squares {
                let touch_x = (low[0] == other_high[0] || high[0] == other_low[0])
                    && low[1] < other_high[1]
                    && other_low[1] < high[1];
                let touch_z = (low[1] == other_high[1] || high[1] == other_low[1])
                    && low[0] < other_high[0]
                    && other_low[0] < high[0];
                if touch_x || touch_z {
                    assert!(
                        level.abs_diff(other) <= 1,
                        "levels {level} and {other} meet for an eye at {eye:?}"
                    );
                }
            }
        }
    }
    assert_eq!(levels_seen, [true; 4], "the eyes see every level");
}

#[test]
fn the_drawn_surface_is_watertight_across_every_level_border() {
    // Every edge of a triangle with area is met by the same edge, the other way round, of a neighbouring
    // triangle, bit for bit, but along the terrain's own border: no crack opens anywhere, morphing or not.
    let tree = tree(SHAPE, SETTINGS, raw);
    let corner = SHAPE.corner();
    let mut selection = Selection::default();
    let mut eyes = eyes();
    // Eyes where level borders morph: each level's range from a node's corner, and just inside it.
    for level in 0..3 {
        let range = tree.range(level);
        eyes.push([corner[0] + range * 0.9, 20.0, corner[1]]);
        eyes.push([corner[0] + range * 0.99, 20.0, corner[1] + 3.0]);
    }
    for eye in eyes {
        tree.select(eye, None, 0, &mut selection);
        let triangles = triangles(&tree, &selection, [eye[0], eye[2]]);
        let open = open_edges(&SHAPE, &triangles);
        assert_eq!(open, 0, "open edges for an eye at {eye:?}, of {} triangles", triangles.len());
    }
}

/// The drawn surface's height at each of `probes`, `None` where nothing is drawn.
fn drawn_heights(triangles: &[[[f32; 3]; 3]], probes: &[[f32; 2]]) -> Vec<Option<f32>> {
    const BUCKET: f32 = 4.0;
    let mut buckets: HashMap<[i32; 2], Vec<usize>> = HashMap::new();
    for (index, triangle) in triangles.iter().enumerate().filter(|(_, triangle)| has_area(triangle)) {
        let lowest = |axis: usize| triangle.iter().map(|point| point[axis]).fold(f32::INFINITY, f32::min);
        let highest =
            |axis: usize| triangle.iter().map(|point| point[axis]).fold(f32::NEG_INFINITY, f32::max);
        let cell = |value: f32| (value / BUCKET).floor() as i32;
        for bz in cell(lowest(2))..=cell(highest(2)) {
            for bx in cell(lowest(0))..=cell(highest(0)) {
                buckets.entry([bx, bz]).or_default().push(index);
            }
        }
    }
    probes
        .iter()
        .map(|&[x, z]| {
            let bucket = [(x / BUCKET).floor() as i32, (z / BUCKET).floor() as i32];
            buckets.get(&bucket)?.iter().find_map(|&index| {
                let [a, b, c] = triangles[index];
                let area = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
                let wa = ((b[0] - x) * (c[2] - z) - (c[0] - x) * (b[2] - z)) / area;
                let wb = ((c[0] - x) * (a[2] - z) - (a[0] - x) * (c[2] - z)) / area;
                let wc = 1.0 - wa - wb;
                (wa >= -1e-6 && wb >= -1e-6 && wc >= -1e-6).then(|| wa * a[1] + wb * b[1] + wc * c[1])
            })
        })
        .collect()
}

#[test]
fn a_split_or_a_merge_draws_the_surface_the_step_before_drew() {
    // The quadtree's choice needs no hysteresis: as the eye walks, a node splits or merges where its children
    // have morphed whole into it, so the ground under a probe moves no more than the eye's step moves the
    // morph. A pop would move it by a coarser level's error over this rolling ground, metres here.
    let tree = tree(SHAPE, SETTINGS, raw);
    let corner = SHAPE.corner();
    let probes: Vec<[f32; 2]> = (0..96)
        .flat_map(|j| (0..128).map(move |i| [i as f32 + 0.13, j as f32 + 0.21]))
        .map(|[x, z]| [corner[0] + x, corner[1] + z])
        .collect();
    let surface = |eye: [f32; 3], selection: &Selection| {
        drawn_heights(&triangles(&tree, selection, [eye[0], eye[2]]), &probes)
    };
    let (mut selection, mut previous) = (Selection::default(), Selection::default());
    let mut previous_eye = None;
    let mut switches = 0;
    // From beyond the terrain's −X edge across it, a centimetre a step: every level's border passes the eye.
    let mut x = corner[0] - 340.0;
    while x < corner[0] + 64.0 {
        let eye = [x, 20.0, corner[1] + 40.0];
        tree.select(eye, None, 0, &mut selection);
        if let Some(before) = previous_eye
            && previous.patches() != selection.patches()
        {
            switches += 1;
            let (then, now) = (surface(before, &previous), surface(eye, &selection));
            for ((probe, now), then) in probes.iter().zip(&now).zip(&then) {
                let (now, then) = (now.expect("ground drawn"), then.expect("ground drawn"));
                assert!((now - then).abs() < 0.01, "{then} m became {now} m at {probe:?}, eye at {x}");
            }
        }
        std::mem::swap(&mut selection, &mut previous);
        previous_eye = Some(eye);
        x += 0.01;
    }
    assert!(switches > 10, "the walk crosses level borders: {switches} switches");
}

#[test]
fn an_unmorphed_vertex_stands_on_its_sample_and_a_morphed_one_on_the_next_levels_grid() {
    let tree = tree(SHAPE, SETTINGS, raw);
    let height = |sample: [u32; 2]| tree.metres(raw(sample));
    let patch = Patch { level: 1, quarters: WHOLE, base: [16, 16] };
    let corner = SHAPE.corner();
    let at = |sample: [u32; 2]| [corner[0] + sample[0] as f32, height(sample), corner[1] + sample[1] as f32];
    // Standing on the patch: no morph.
    let near = [corner[0] + 20.0, corner[1] + 20.0];
    assert_eq!(tree.vertex(&patch, [3, 5], near, height), at([22, 26]));
    // Past level 1's range: every odd vertex lies on its −X −Z even neighbour.
    let far = [corner[0] + 16.0 + 500.0, corner[1]];
    assert_eq!(tree.vertex(&patch, [3, 5], far, height), at([20, 24]));
    assert_eq!(tree.vertex(&patch, [4, 5], far, height), at([24, 24]));
    assert_eq!(tree.vertex(&patch, [4, 6], far, height), at([24, 28]));
    // Halfway through the morph: halfway along the diagonal, on the finer level's own surface.
    let range = tree.range(1);
    let distance = range * (1.0 - SETTINGS.morph / 2.0);
    let half = [corner[0] + 22.0 + distance, corner[1] + 22.0];
    let slid = tree.vertex(&patch, [3, 3], half, height);
    let (a, b) = (at([22, 22]), at([20, 20]));
    for axis in 0..3 {
        assert!((slid[axis] - (a[axis] + b[axis]) / 2.0).abs() < 1e-3, "{slid:?} between {a:?} and {b:?}");
    }
    assert_eq!(tree.morph(tree.top(), 1e9), 0.0, "the top level never morphs");
}

#[test]
fn a_view_draws_only_nodes_inside_its_frustum_and_a_cascade_no_finer_than_it_asks() {
    let tree = tree(SHAPE, SETTINGS, raw);
    let mut all = Selection::default();
    let eye = [0.0, 30.0, 0.0];
    tree.select(eye, None, 0, &mut all);
    // Looking down +X: nothing behind the eye.
    let view = glam::camera::rh::view::look_at_mat4(Vec3::from(eye), Vec3::new(10.0, 30.0, 0.0), Vec3::Y);
    let projection = glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 1.0, 0.1);
    let frustum = Frustum::from_view_proj(&(projection * view));
    let mut ahead = Selection::default();
    tree.select(eye, Some(&frustum), 0, &mut ahead);
    assert!(ahead.patches().len() < all.patches().len());
    for patch in ahead.patches() {
        let size = (SETTINGS.patch << patch.level) as f32;
        assert!(SHAPE.corner()[0] + patch.base[0] as f32 + size > eye[0], "{patch:?} lies behind the eye");
    }
    let mut cascade = Selection::default();
    tree.select(eye, None, 2, &mut cascade);
    assert!(cascade.patches().iter().all(|patch| patch.level >= 2));
    assert_eq!(cascade.by_level()[..2], [0, 0]);
}

#[test]
fn pages_hold_every_tile_in_reach_and_give_one_back_only_past_the_margin() {
    let wide = TerrainShape { cells: [24, 20], ..SHAPE };
    let mut pages = Pages::new(wide, &SETTINGS).unwrap();
    let reach = Pages::reach(&wide, &SETTINGS);
    assert_eq!(
        reach,
        80.0 + std::f32::consts::SQRT_2 * 16.0 + 4.0,
        "level 1's range, its diagonal and the slope rule's reach"
    );
    let shader = include_str!("../../shaders/terrain_fetch.wgsl");
    let constant = format!("const TERRAIN_SLOPE_REACH: f32 = {:?};", pages::SLOPE_REACH);
    assert!(shader.contains(&constant), "the shader's reach is the pages'");
    // The rule's reach is the land's, 4 m whatever the samples stand apart, while a sample is no wider.
    assert_eq!([0.5, 1.0, 2.0, 4.0, 8.0].map(pages::slope_samples), [8, 4, 2, 1, 1]);
    let phone = TerrainSettings { coarse_level: 1, ..SETTINGS };
    for spacing in [1.0, 2.0] {
        let shape = TerrainShape { spacing, ..wide };
        let levels = phone.range(spacing, 0) + std::f32::consts::SQRT_2 * phone.side(spacing, 0);
        assert_eq!(
            Pages::reach(&shape, &phone) - levels,
            4.0,
            "level 0 alone reads pages, {spacing} m a sample"
        );
    }
    let needed = Pages::needed(&wide, &SETTINGS);
    assert_eq!(pages.slots(), needed);
    let corner = wide.corner();
    let distance = |cell: [u32; 2], eye: [f32; 2]| {
        let gap = |axis: usize| {
            let low = corner[axis] + cell[axis] as f32 * 32.0;
            (low - eye[axis]).max(eye[axis] - (low + 32.0)).max(0.0)
        };
        (gap(0).powi(2) + gap(1).powi(2)).sqrt()
    };
    let mut eye = [corner[0] + 10.0, corner[1] + 10.0];
    let mut uploads = 0;
    for step in 0..400 {
        // A walk across the terrain and back along a cell's edge.
        eye = if step < 300 {
            [eye[0] + 1.9, eye[1] + 1.3]
        } else {
            [eye[0], eye[1] + if step % 2 == 0 { 0.5 } else { -0.5 }]
        };
        let uploaded = pages.follow(eye).len();
        uploads += uploaded;
        if step > 301 {
            assert_eq!(uploaded, 0, "stepping back and forth across a cell's edge uploads nothing");
        }
        for z in 0..20 {
            for x in 0..24 {
                let resident = pages.table()[(z * 24 + x) as usize] != NO_PAGE;
                let away = distance([x, z], eye);
                assert!(away > reach || resident, "cell ({x}, {z}) at {away} m isn't resident");
                assert!(away <= reach * PAGE_RETURN || !resident, "cell ({x}, {z}) at {away} m stays");
            }
        }
    }
    assert!(uploads > 0 && pages.resident() <= needed);
    let current = pages.table().to_vec();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(pages.follow([bad, eye[1]]).is_empty());
        assert_eq!(pages.table(), current);
        assert!(!pages.table_changed);
    }
    assert!(pages.resident() > 0);
    assert!(pages.follow([1e6; 2]).is_empty());
    assert_eq!(pages.resident(), 0);
    assert!(pages.table_changed, "evictions alone invalidate the GPU table");
    assert!(pages.follow([1e6; 2]).is_empty());
    assert!(!pages.table_changed);
    let small = TerrainSettings { pages: needed - 1, ..SETTINGS };
    assert!(matches!(Pages::new(wide, &small), Err(TerrainError::Pages { .. })));
}

/// M6 W16d: every tier's levels morph within the spread the cook's sink allows for
/// (`sapphire_zone::foliage::sink::MORPH_SPREAD`).
#[test]
fn every_tiers_levels_morph_within_the_sinks_spread() {
    use sapphire_zone::foliage::sink::MORPH_SPREAD;
    for tier in crate::quality::TierTable::shipped().tiers() {
        let terrain = tier.terrain;
        let spread = std::f32::consts::SQRT_2 / (terrain.morph * terrain.near * terrain.patch as f32);
        assert!(spread <= MORPH_SPREAD * 1.0001, "{:?}: {spread}", tier.id);
    }
}

/// M6 W16d: no impostor tree's card stands above the drawn ground at its distance. A tree's root stands on the
/// height field (the finest level's surface); sunk by its cooked byte (`sapphire_zone::foliage::sink`) read at the
/// coarsest grid [`TerrainSettings::sink_grid`] bounds at its distance, it stands at or under the surface the
/// CPU's model of the vertex stage draws there, morph and all, from every eye, at every root past half the finest
/// level's range; and the renderer's decode is the cook's. Over this rolling ground, many roots would float
/// unsunk.
#[test]
fn no_sunk_card_stands_above_the_drawn_ground_at_its_distance() {
    use sapphire_zone::foliage::sink::{GRIDS, TerrainSink, sink_metres};
    use sapphire_zone::terrain::{CookedFieldCell, CookedTerrainField};

    use crate::foliage_field::impostor_sink;
    let tree = tree(SHAPE, SETTINGS, raw);
    let side = SHAPE.side();
    let mut cells: Vec<CookedFieldCell> = tiles(&SHAPE, raw)
        .into_iter()
        .enumerate()
        .map(|(index, heights)| {
            let (x, z) = (index as u32 % SHAPE.cells[0], index as u32 / SHAPE.cells[0]);
            let coord = [SHAPE.first[0] + x as i32, SHAPE.first[1] + z as i32];
            CookedFieldCell {
                coord,
                heights,
                holes: vec![0; ((side - 1) * (side - 1)).div_ceil(32) as usize],
            }
        })
        .collect();
    // The field holds its cells by ascending `[x, z]`.
    cells.sort_by_key(|cell| cell.coord);
    let (height_min, height_max) = (SHAPE.height_min, SHAPE.height_max);
    let field = CookedTerrainField { spacing: SHAPE.spacing, side, height_min, height_max, cells };
    // These levels morph over 8 grid steps, not the tiers' 16: their shares spread twice as far.
    let spread = std::f32::consts::SQRT_2 / (SETTINGS.morph * SETTINGS.near * SETTINGS.patch as f32);
    let sink = TerrainSink::with_spread(&field, spread).expect("cells");
    for byte in 0..=255u8 {
        for grid in GRIDS {
            let cooked = sink_metres(byte, grid);
            let drawn = impostor_sink(byte, grid / SETTINGS.sink_grid(), SETTINGS.sink_grid());
            assert!((cooked - drawn).abs() <= 1e-5 * cooked.max(1.0), "{byte} at {grid} m");
        }
    }
    let (corner, far) = (SHAPE.corner(), SHAPE.far());
    let roots: Vec<[f32; 2]> = (0..61)
        .flat_map(|j| (0..83).map(move |i| [i, j]))
        .map(|[i, j]| [corner[0] + 0.3 + i as f32 * 1.537, corner[1] + 0.2 + j as f32 * 1.571])
        .filter(|&[x, z]| x < far[0] && z < far[1])
        .collect();
    let bytes: Vec<u8> =
        roots.iter().map(|&[x, z]| sink.byte([x, field.height_at(x, z).expect("on the field"), z])).collect();
    let (mut floated, mut checked) = (0, 0);
    let mut selection = Selection::default();
    for eye in eyes() {
        tree.select(eye, None, 0, &mut selection);
        let triangles = triangles(&tree, &selection, [eye[0], eye[2]]);
        for ((&[x, z], &byte), drawn) in roots.iter().zip(&bytes).zip(drawn_heights(&triangles, &roots)) {
            let distance = ((x - eye[0]).powi(2) + (z - eye[2]).powi(2)).sqrt();
            if distance < SETTINGS.range(SHAPE.spacing, 0) / 2.0 {
                continue;
            }
            let drawn = drawn.expect("every point is drawn");
            let root = field.height_at(x, z).expect("on the field");
            let sunk = root - impostor_sink(byte, distance, SETTINGS.sink_grid());
            assert!(sunk <= drawn + 1e-3, "at ({x}, {z}) from {eye:?}: {sunk} over {drawn}, byte {byte}");
            floated += usize::from(root > drawn + 0.05);
            checked += 1;
        }
    }
    assert!(floated > checked / 20, "{floated} of {checked} roots would float unsunk");
}

/// Every tier but Mobile-Low ships its quarters' lists at four lights (M6 W13e), so the cap changes no shipped frame;
/// Mobile-Low's ground goes without them since W13e's step (its lists over W13d's line, the cap of one untimed).
#[test]
fn every_tier_but_mobile_low_ships_four_lights_a_quarter() {
    let table = crate::quality::TierTable::shipped();
    for tier in table.tiers() {
        let terrain = tier.render_settings().terrain;
        assert_eq!(terrain.object_light_cap, 4, "{:?}", tier.id);
        assert_eq!(terrain.object_lights, tier.id != crate::quality::TierId::MobileLow, "{:?}", tier.id);
    }
}

#[test]
fn shapes_require_a_finite_height_span_and_representable_tile_and_sample_counts() {
    let small = TerrainShape { cells: [8, 1], cell_size: 1024.0, ..SHAPE };
    small.validate().expect("whole grid");
    assert_eq!(small.samples(), [8193, 1025]);
    for bad in [
        TerrainShape { height_max: f32::INFINITY, ..small },
        TerrainShape { height_min: f32::NEG_INFINITY, ..small },
        TerrainShape { height_min: f32::MIN, height_max: f32::MAX, ..small },
        TerrainShape { cells: [1 << 22, 1], ..small },
        TerrainShape { cells: [1, 1 << 22], ..small },
        TerrainShape { cells: [1 << 16, 1 << 16], ..small },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
}
