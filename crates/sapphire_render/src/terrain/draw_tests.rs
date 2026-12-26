//! Terrain's drawing (`draw.rs`, `shaders/terrain_fetch.wgsl`): the CPU half's quarters, maps and refusals, and
//! on the GPU the fetch drawn through a view of the test's own: rasterised from oblique views it leaves no gap
//! where patches of neighbouring levels meet, and drawn from straight above it stands every vertex at the
//! model's height within the decode's precision.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use glam::camera::rh::{proj::directx, view::look_to_mat4};
use sapphire_math::{Mat4, Vec3};
use sapphire_rhi::wgpu;

use super::tests::{SETTINGS, SHAPE, corners, eyes, open_edges, raw, tiles};
use super::*;
use crate::shaders::ShaderFile;
use crate::shadows::MAX_CASCADES;
use crate::shadows::region::CasterRegions;

/// No cascade culled to the receivers in view, and none replayed (M6 S1g).
const NO_REGIONS: (&CasterRegions<'static>, &draw::ReplayEyes) =
    (&[None; MAX_CASCADES], &[None; MAX_CASCADES]);

/// A tile of `heights`, every sample's control map `control` and its tint white.
pub(super) fn tile(heights: Vec<u16>, control: u32) -> TerrainTile {
    TerrainTile { control: vec![control; heights.len()], tint: vec![[255; 4]; heights.len()], heights }
}

/// The test terrain's tiles, a plain control map naming a layer by cell.
fn terrain() -> TerrainTiles {
    let heights = tiles(&SHAPE, raw);
    let tiles =
        heights.into_iter().enumerate().map(|(index, heights)| tile(heights, index as u32 % 3)).collect();
    TerrainTiles {
        shape: SHAPE,
        tiles,
        look: TerrainLook::plain(&[[90, 140, 60], [140, 120, 100], [200; 3]]),
    }
}

fn frame() -> TerrainFrame {
    TerrainFrame::new(terrain(), SETTINGS).expect("the test terrain draws")
}

#[test]
fn a_square_is_cut_as_the_zone_cuts_it_and_a_quarter_is_its_squares() {
    assert_eq!(SQUARE_TRIANGLES, sapphire_zone::terrain::SQUARE_TRIANGLES);
    let indices = TerrainFrame::quarter_indices(4);
    assert_eq!(indices.len(), 4 * 4 * 6);
    // Square (1, 2)'s two triangles, on a row of five vertices.
    let at = |i: u32, j: u32| j * 5 + i;
    let square = (2 * 4 + 1) * 6;
    assert_eq!(indices[square..square + 6], [at(1, 2), at(1, 3), at(2, 3), at(1, 2), at(2, 3), at(2, 2)]);
}

#[test]
fn the_trail_and_press_only_take_bodies_at_the_ground() {
    use crate::CharacterBody;
    use crate::grass_trail::{GrassTrailSettings, TrailFrames};
    use crate::snow_press::PressFrames;
    use sapphire_look::WindField;

    let mut tiles = terrain();
    for tile in &mut tiles.tiles {
        tile.heights.fill(u16::MAX);
    }
    let cell = SHAPE.cell_of([0, 0]).unwrap();
    let tile = &mut tiles.tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize];
    tile.control[0] |= HOLE_BIT;
    tile.heights[2] = 0;
    let terrain = TerrainFrame::new(tiles, SETTINGS).unwrap();
    assert_eq!(terrain.ground_at(0.0, 0.0), None);
    assert_eq!(terrain.ground_at(1.75, 0.25), Some(20.0));
    assert_eq!(terrain.ground_at(1.25, 0.75), Some(50.0));
    let settings = GrassTrailSettings::default();
    let mut trail = TrailFrames::default();
    let mut press = PressFrames::default();
    let eye = Vec3::Y * SHAPE.height_max;
    let mut write = |time, x, clearance: f32, expected| {
        let base = eye + Vec3::new(x, 0.3 + clearance, 0.0);
        let bodies = [CharacterBody::capsule(base, base + Vec3::Y, 0.3)];
        let trail = trail.frame_on(&settings, time, eye, &bodies, &WindField::CALM, Some(&terrain));
        let press = press.frame_on(&settings, time, eye, &bodies, 0.0, Some(&terrain));
        assert_eq!(trail.uniforms.counts[1], expected);
        assert_eq!(press.uniforms.counts[1], expected);
        trail.uniforms.bodies[0].motion[3]
    };
    write(0.0, 0.0, 0.0, 0); // hole
    write(0.1, -1.0, 4.0, 0); // bridge
    write(0.2, -1.5, 4.0, 0);
    write(0.3, -1.5, 0.7, 0); // apex
    write(0.4, -1.5, 0.7, 0);
    write(0.5, -1.5, 0.0, 0); // still falling
    assert_eq!(write(0.6, -1.5, 0.0, 1), 1.0); // landing
    assert_eq!(write(0.7, -1.5, 0.0, 1), 0.0);
}

/// A body the stage says stands on something presses the snow there whatever the terrain under it does, on a bridge or
/// over a hole, at that surface's height; the grass, which grows from the terrain, only where that is what it stands
/// on. In the air, or with its pose off the floor, it presses neither, and neither does a picture's stand far below.
#[test]
fn a_body_on_a_bridge_presses_its_snow_and_not_the_grass_under_it() {
    use crate::grass_trail::{GrassTrailSettings, TrailFrames};
    use crate::snow_press::PressFrames;
    use crate::{CharacterBody, Footing};
    use sapphire_look::WindField;

    let mut tiles = terrain();
    for tile in &mut tiles.tiles {
        tile.heights.fill(u16::MAX);
    }
    let cell = SHAPE.cell_of([0, 0]).unwrap();
    tiles.tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize].control[0] |= HOLE_BIT;
    let terrain = TerrainFrame::new(tiles, SETTINGS).unwrap();
    let settings = GrassTrailSettings::default();
    let ground = SHAPE.height_max;
    let eye = Vec3::Y * ground;
    let written = |x: f32, foot: f32, footing: Footing| {
        let base = Vec3::new(x, foot + 0.3, 0.0);
        let bodies = [CharacterBody::capsule(base, base + Vec3::Y, 0.3).with_footing(footing)];
        let trail =
            TrailFrames::default().frame_on(&settings, 0.0, eye, &bodies, &WindField::CALM, Some(&terrain));
        let press = PressFrames::default().frame_on(&settings, 0.0, eye, &bodies, 0.0, Some(&terrain));
        let height = (press.uniforms.counts[1] > 0).then_some(press.uniforms.bodies[0].base[1]);
        (trail.uniforms.counts[1], height)
    };
    let bridge = ground + 4.0;
    assert_eq!(written(-1.5, ground, Footing::On(ground)), (1, Some(ground)), "on the terrain");
    assert_eq!(written(-1.5, bridge, Footing::On(bridge)), (0, Some(bridge)), "on a bridge");
    assert_eq!(written(0.0, ground, Footing::On(ground)), (0, Some(ground)), "on a floor over a hole");
    assert_eq!(written(-1.5, ground + 0.1, Footing::Air), (0, None), "just off the ground");
    assert_eq!(written(-1.5, ground + 0.8, Footing::On(ground)), (0, None), "a pose's own leap");
    assert_eq!(written(-1.5, -2000.0, Footing::On(-2000.0)), (0, None), "a picture's stand");
}

#[test]
fn a_frame_draws_each_selected_quarter_once_and_counts_its_patches() {
    let mut frame = frame();
    for eye in eyes() {
        frame.prepare(eye, None);
        let selection = frame.selection();
        let quarters: u32 = selection.patches().iter().map(|patch| patch.quarters.count_ones()).sum();
        assert_eq!(frame.instances().len() as u32, quarters);
        let squares = frame.quarter_squares();
        assert_eq!(corners(frame.tree(), selection).len() as u32, quarters * squares * squares * 2);
        let stats = frame.stats();
        assert_eq!(stats.patches, selection.by_level());
        assert_eq!(
            stats.pages_resident,
            frame.table().iter().filter(|&&slot| slot != NO_PAGE).count() as u32
        );
    }
    // The first frame uploads what it reaches; standing still uploads nothing more.
    let eye = [0.0, 20.0, 0.0];
    frame.prepare([500.0, 20.0, 500.0], None);
    let first = frame.prepare(eye, None).len() as u32;
    assert!(first > 0 && first == frame.stats().pages_uploaded);
    assert!(frame.prepare(eye, None).is_empty());
    assert_eq!(frame.stats().pages_uploaded, 0);
}

#[test]
fn the_coarse_map_holds_every_coarse_sample_and_the_last() {
    // Five cells of 32 m at 1 m are 161 samples, and every fourth with the last is 41 texels: 160 is a
    // multiple of 4. Three cells of 24 m (73 samples) at a coarse step of 4 leave the last off the grid.
    let frame = frame();
    let [width, depth] = frame.coarse_size();
    assert_eq!([width, depth], [33, 25]);
    let texels = frame.coarse_texels();
    let terrain = terrain();
    let at = |sample: [u32; 2]| {
        let (cell, local) = SHAPE.locate(sample);
        terrain.tile(cell).heights[(local[1] * SHAPE.side() + local[0]) as usize]
    };
    for k in 0..depth {
        for i in 0..width {
            assert_eq!(texels[(k * width + i) as usize][0], at([i * 4, k * 4]), "({i}, {k})");
        }
    }
    let odd = TerrainShape { cells: [3, 1], cell_size: 24.0, ..SHAPE };
    let tiles = TerrainTiles {
        shape: odd,
        tiles: tiles(&odd, raw).into_iter().map(|heights| tile(heights, 0)).collect(),
        look: TerrainLook::plain(&[[255; 3]]),
    };
    let frame = TerrainFrame::new(tiles, SETTINGS).expect("draws");
    assert_eq!(frame.coarse_size(), [19, 7]);
    let texels = frame.coarse_texels();
    assert_eq!(texels[18][0], raw([72, 0]), "the last column holds the last sample");
    assert_eq!(texels[6 * 19][0], raw([0, 24]), "the last row too");
}

/// The coarse map's hole bit is its square's, set only where every square under it is a hole in the field, each
/// read from its own tile: a whole coarse square of holes, one across a cell's edge (its sample the −X tile's
/// edge sample, its squares the +X tile's), a lone hole on a coarse sample, and a hole bit on a tile's spare edge
/// sample, which keys no square.
#[test]
fn the_coarse_maps_hole_is_set_only_where_every_square_under_it_is_one() {
    let side = SHAPE.side();
    let squares = side - 1;
    let mut tiles = terrain();
    let mut hole = |cell: [u32; 2], local: [u32; 2]| {
        let tile = &mut tiles.tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize];
        tile.control[(local[1] * side + local[0]) as usize] |= HOLE_BIT;
    };
    for z in 8..12 {
        for x in 8..12 {
            hole([0, 0], [x, z]);
        }
    }
    for z in 16..20 {
        for x in 0..4 {
            hole([1, 0], [x, z]);
        }
    }
    hole([1, 0], [16, 12]);
    hole([0, 0], [squares, 20]);
    let frame = TerrainFrame::new(tiles, SETTINGS).expect("draws");
    let [width, _] = frame.coarse_size();
    let texels = frame.coarse_texels();
    let cut: Vec<[u32; 2]> = (0..texels.len() as u32)
        .filter(|&index| texels[index as usize][3] & 0x100 != 0)
        .map(|index| [index % width, index / width])
        .collect();
    assert_eq!(cut, [[2, 2], [8, 4]], "the whole square, and the one across the edge; neither lone bit");
}

#[test]
fn a_terrain_it_cant_draw_is_refused() {
    let mut short = terrain();
    short.tiles.pop();
    assert!(matches!(
        TerrainFrame::new(short, SETTINGS),
        Err(TerrainError::Tiles { found: 11, expected: 12 })
    ));
    let mut torn = terrain();
    torn.tiles[5].control.pop();
    assert!(matches!(TerrainFrame::new(torn, SETTINGS), Err(TerrainError::Tile { x: -1, z: 0, .. })));
    for layers in [0, MAX_LAYERS + 1] {
        let colours = TerrainTiles { look: TerrainLook::plain(&vec![[128; 3]; layers]), ..terrain() };
        assert!(
            matches!(TerrainFrame::new(colours, SETTINGS), Err(TerrainError::Layers(found)) if found == layers)
        );
    }
    // A look that doesn't fit its layers: a missing tint, a stand-in past the first four, a texture short of its
    // levels, a slope rule past the table.
    let look = |problem: &str, tiles: TerrainTiles| match TerrainFrame::new(tiles, SETTINGS) {
        Err(TerrainError::Look(found)) => assert!(found.contains(problem), "{found}"),
        Err(TerrainError::Tile { .. }) if problem == "tint" => {}
        other => panic!("{problem}: {other:?}"),
    };
    let mut untinted = terrain();
    untinted.tiles[2].tint.pop();
    look("tint", untinted);
    let mut five = terrain();
    five.look = TerrainLook::plain(&[[128; 3]; 5]);
    five.look.low[4] = 4;
    look("layer 4 stand in", five);
    let mut short = terrain();
    short.look.albedo.layers[1].end -= 1;
    look("albedo: layer 1", short);
    let mut steep = terrain();
    steep.look.params.modes[2] = 4;
    look("layer 3 over slopes", steep);
}

#[test]
fn a_texel_carries_the_height_the_control_maps_blend_the_tint_and_the_hole() {
    let control = 2 | 5 << 4 | 200 << 8 | 1 << 16;
    let mut tiles = terrain();
    tiles.tiles[0].control[0] = control;
    tiles.tiles[0].tint[0] = [10, 20, 30, 255];
    let height = tiles.tiles[0].heights[0];
    let frame = TerrainFrame::new(tiles, SETTINGS).expect("draws");
    let mut texels = Vec::new();
    frame.page_texels_into([0, 0], &mut texels);
    assert_eq!(texels[0], [height, (control & 0xffff) as u16, 10 | 20 << 8, 30 | 1 << 8]);
}

#[test]
fn a_tier_holding_fewer_layers_draws_the_later_ones_as_their_stand_ins() {
    let mut tiles = terrain();
    tiles.look = TerrainLook::plain(&[[128; 3]; 6]);
    tiles.look.low[4] = 2;
    tiles.look.low[5] = 1;
    let all = TerrainFrame::new(tiles.clone(), SETTINGS).expect("draws");
    assert_eq!(all.held_layers(), 6);
    assert_eq!(all.slots(), [0, 1, 2, 3, 4, 5, 6, 7]);
    let low = TerrainFrame::new(tiles.clone(), TerrainSettings { layers: 4, ..SETTINGS }).expect("draws");
    assert_eq!(low.held_layers(), 4);
    assert_eq!(low.slots()[..6], [0, 1, 2, 3, 2, 1]);
    // A tier holding five draws the fifth as itself and only the sixth as its stand-in.
    let five = TerrainFrame::new(tiles, TerrainSettings { layers: 5, ..SETTINGS }).expect("draws");
    assert_eq!(five.held_layers(), 5);
    assert_eq!(five.slots()[..6], [0, 1, 2, 3, 4, 1]);
    assert_eq!(low.uniforms().cells[2], 4, "the arrays hold four");
}

/// A layer's stand-in colour (line 47's review) reaches the uniforms only on a tier drawing the layer through its
/// stand-in; the layers a tier holds, and every layer on a tier holding them all, stay white.
#[test]
fn a_stand_in_colour_reaches_only_the_layers_a_tier_draws_through_their_stand_ins() {
    let mut tiles = terrain();
    tiles.look = TerrainLook::plain(&[[128; 3]; 6]);
    tiles.look.low_color[4] = [0.9, 0.6, 0.7];
    tiles.look.low_color[5] = [1.2, 1.1, 1.0];
    let all = TerrainFrame::new(tiles.clone(), SETTINGS).expect("draws");
    assert!(all.uniforms().stand_in.iter().all(|color| *color == [1.0, 1.0, 1.0, 0.0]), "every layer held");
    let five = TerrainFrame::new(tiles.clone(), TerrainSettings { layers: 5, ..SETTINGS }).expect("draws");
    assert_eq!(five.uniforms().stand_in[4], [1.0, 1.0, 1.0, 0.0], "the fifth held");
    assert_eq!(five.uniforms().stand_in[5], [1.2, 1.1, 1.0, 0.0]);
    let low = TerrainFrame::new(tiles.clone(), TerrainSettings { layers: 4, ..SETTINGS }).expect("draws");
    assert_eq!(
        low.uniforms().stand_in[..6],
        [
            [1.0, 1.0, 1.0, 0.0],
            [1.0, 1.0, 1.0, 0.0],
            [1.0, 1.0, 1.0, 0.0],
            [1.0, 1.0, 1.0, 0.0],
            [0.9, 0.6, 0.7, 0.0],
            [1.2, 1.1, 1.0, 0.0]
        ]
    );
    tiles.look.low_color[4] = [0.0, 1.0, 1.0];
    assert!(TerrainFrame::new(tiles, SETTINGS).is_err(), "a channel at 0");
}

#[test]
fn only_the_quarters_over_a_hole_draw_alpha_tested_and_after_the_rest() {
    let plain = {
        let mut frame = frame();
        frame.prepare([0.0, 20.0, 0.0], None);
        assert!(!frame.has_holes());
        assert!(frame.main_range().holes.is_empty(), "a terrain with no hole draws none alpha-tested");
        frame.instances().to_vec()
    };
    // A hole in one square of cell (1, 0): square (3, 5) of its own, keyed by its −X −Z sample.
    let mut tiles = terrain();
    let side = SHAPE.side();
    let (i, j) = (3, 5);
    tiles.tiles[1].control[(j * side + i) as usize] |= HOLE_BIT;
    let mut frame = TerrainFrame::new(tiles, SETTINGS).expect("draws");
    assert!(frame.has_holes());
    frame.prepare([0.0, 20.0, 0.0], None);
    let split = frame.main_range();
    assert!(!split.holes.is_empty(), "the quarters over it");
    assert_eq!(split.plain.end, split.holes.start);
    assert_eq!(split.holes.end as usize, frame.instances().len());
    let squares = frame.quarter_squares();
    let hole = [(side - 1) + i, j];
    let covers = |q: &QuarterInstance| {
        let span = squares << q[2];
        let [x, z] = [q[0] + (q[3] & 1) * span, q[1] + (q[3] >> 1) * span];
        (x..x + span).contains(&hole[0]) && (z..z + span).contains(&hole[1])
    };
    let range = |range: Range<u32>| &frame.instances()[range.start as usize..range.end as usize];
    assert_eq!(range(split.holes.clone()).len(), 1, "one quarter holds the one square");
    assert!(range(split.holes.clone()).iter().all(covers));
    assert!(!range(split.plain.clone()).iter().any(covers));
    // The same quarters as with no hole, the one moved last.
    let mut sorted = frame.instances().to_vec();
    let mut before = plain;
    sorted.sort_unstable();
    before.sort_unstable();
    assert_eq!(sorted, before);
}

/// What a frame draws from `eyes`, as one built fresh would: each eye's patches and quarters (holes' lists
/// included), the coarse map whole and every resident page's texels.
fn drawn(frame: &mut TerrainFrame) -> Vec<(Vec<Patch>, Vec<QuarterInstance>)> {
    eyes()
        .into_iter()
        .map(|eye| {
            frame.prepare(eye, None);
            (frame.selection().patches().to_vec(), frame.instances().to_vec())
        })
        .collect()
}

/// An edit of one tile (M6 W14b) changes what a frame built from the edited tiles would hold and nothing more: its
/// coarse texels are the fresh frame's, every other texel is the one it had, its page is the edited tile's, the
/// quadtree chooses and splits by holes as the fresh frame does, and the next frame counts the tile once.
#[test]
fn an_edited_tile_writes_its_own_coarse_texels_and_page_alone() {
    let mut frame = frame();
    frame.prepare([0.0, 20.0, 0.0], None);
    let before = frame.coarse_texels();
    let cell = [1, 1];
    let side = SHAPE.side();
    let mut edited = frame.tiles().tile(cell).clone();
    // A mound raised over the cell, past every height the terrain had, a hole in its middle and a painted layer.
    for j in 0..side {
        for i in 0..side {
            let at = (j * side + i) as usize;
            let rise = 40_000 - 30 * (i.abs_diff(side / 2) + j.abs_diff(side / 2)) as u16;
            edited.heights[at] = edited.heights[at].saturating_add(rise);
            edited.control[at] = 2;
        }
    }
    edited.control[(12 * side + 12) as usize] |= HOLE_BIT;
    let mut tiles = terrain();
    tiles.tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize] = edited.clone();
    let mut fresh = TerrainFrame::new(tiles, SETTINGS).expect("draws");

    assert!(frame.page_of(cell).is_some(), "the eye's cell is resident");
    assert_eq!(frame.replace_tiles(vec![(cell, edited.clone())]).expect("its side's"), [cell]);
    assert_eq!(frame.tiles().tile(cell), &edited);
    let after = frame.coarse_texels();
    assert_eq!(after, fresh.coarse_texels(), "the coarse map is the edited terrain's");
    let (origin, size) = frame.coarse_rect(cell);
    let [width, _] = frame.coarse_size();
    let inside = |index: usize| {
        let [i, k] = [index as u32 % width, index as u32 / width];
        (origin[0]..origin[0] + size[0]).contains(&i) && (origin[1]..origin[1] + size[1]).contains(&k)
    };
    let changed = (0..after.len()).filter(|&index| after[index] != before[index]).count();
    assert!(changed > 50, "the mound moves the cell's texels: {changed}");
    for index in (0..after.len()).filter(|&index| !inside(index)) {
        assert_eq!(after[index], before[index], "texel {index} lies outside the cell's rectangle");
    }
    assert_eq!(frame.coarse_texels_in(origin, size).len(), (size[0] * size[1]) as usize);
    let (mut page, mut expected) = (Vec::new(), Vec::new());
    frame.page_texels_into(cell, &mut page);
    fresh.page_texels_into(cell, &mut expected);
    assert_eq!(page, expected);
    assert!(frame.has_holes());

    frame.prepare([0.0, 20.0, 0.0], None);
    assert_eq!(frame.stats().tiles_edited, 1, "counted by the next frame");
    frame.prepare([0.0, 20.0, 0.0], None);
    assert_eq!(frame.stats().tiles_edited, 0, "and only that frame");
    assert_eq!(drawn(&mut frame), drawn(&mut fresh), "the patches and quarters of a fresh frame");

    // A cell outside the terrain, or a tile of another side, is refused, and nothing changes.
    assert!(matches!(
        frame.replace_tiles(vec![(cell, terrain().tiles[0].clone()), ([4, 0], edited.clone())]),
        Err(TerrainError::Cell { x: 2, z: -1 })
    ));
    let mut short = edited.clone();
    short.tint.pop();
    assert!(matches!(frame.replace_tiles(vec![(cell, short)]), Err(TerrainError::Tile { x: -1, z: 0, .. })));
    assert_eq!(frame.tiles().tile(cell), &edited);
}

/// A W14 stroke across the corner of four tiles, laid on the renderer's tiles as a running game lays a pushed one
/// (M6 W14b), keeps the seams: every tile holding a shared sample takes it, the drawn surface has no crack from any
/// eye, and the frame draws what a frame built fresh from the stroked tiles draws.
#[test]
fn a_stroke_across_four_tiles_keeps_the_seams() {
    use sapphire_zone::grid::CellCoord;
    use sapphire_zone::terrain::edit::{Brush, Edit, apply_writes, stroke};
    use sapphire_zone::terrain::{HeightRange, TileFile};

    let mut frame = frame();
    let side = SHAPE.side();
    let squares = side - 1;
    let cell_of = |coord: CellCoord| [coord.x - SHAPE.first[0], coord.z - SHAPE.first[1]].map(|at| at as u32);
    let file = |tile: &TerrainTile| TileFile {
        side,
        control: tile.control.clone(),
        tint: tile.tint.clone(),
        heights: tile.heights.clone(),
        cover: vec![[0; 2]; tile.heights.len()],
    };
    // The corner of cells (−1, −1), (0, −1), (−1, 0) and (0, 0): the origin.
    let tiles: std::collections::BTreeMap<CellCoord, TileFile> = [(-1, -1), (0, -1), (-1, 0), (0, 0)]
        .into_iter()
        .map(|(x, z)| {
            let coord = CellCoord { x, z };
            (coord, file(frame.tiles().tile(cell_of(coord))))
        })
        .collect();
    let range = HeightRange { min: SHAPE.height_min, max: SHAPE.height_max };
    let brush = Brush { centre: [0.0, 0.0], radius: 9.0, strength: 1.0, falloff: 0.5 };
    let writes = stroke(&tiles, range, Edit::Raise(6.0), &brush).expect("strokes");
    assert_eq!(writes.len(), 4, "every tile at the corner");
    let mut stroked = Vec::new();
    for (coord, writes) in writes {
        let mut tile = tiles[&coord].clone();
        apply_writes(&mut tile, &writes).expect("the stroke's writes");
        let drawn = TerrainTile { heights: tile.heights, control: tile.control, tint: tile.tint };
        stroked.push((cell_of(coord), drawn));
    }
    let mut whole = terrain();
    for (cell, tile) in &stroked {
        whole.tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize] = tile.clone();
    }
    let mut fresh = TerrainFrame::new(whole, SETTINGS).expect("draws");
    frame.replace_tiles(stroked).expect("the corner's tiles");

    // Each shared edge's samples, read from either tile.
    let at = |frame: &TerrainFrame, cell: [u32; 2], i: u32, j: u32| {
        frame.tiles().tile(cell).heights[(j * side + i) as usize]
    };
    for k in 0..side {
        assert_eq!(at(&frame, [1, 0], squares, k), at(&frame, [2, 0], 0, k), "the +X edge's sample {k}");
        assert_eq!(at(&frame, [1, 0], k, squares), at(&frame, [1, 1], k, 0), "the +Z edge's sample {k}");
    }
    let corner = at(&frame, [2, 1], 0, 0);
    assert!(corner > terrain().tile([2, 1]).heights[0], "the corner rose");
    assert_eq!(
        [
            at(&frame, [1, 0], squares, squares),
            at(&frame, [2, 0], 0, squares),
            at(&frame, [1, 1], squares, 0)
        ],
        [corner; 3]
    );
    // No crack, from any eye, on the frame's own heights.
    let shape = *frame.shape();
    for eye in eyes() {
        frame.prepare(eye, None);
        let tree = frame.tree();
        let height = |sample: [u32; 2]| {
            let (cell, local) = shape.locate(sample);
            tree.metres(frame.tiles().tile(cell).heights[(local[1] * side + local[0]) as usize])
        };
        let triangles: Vec<[[f32; 3]; 3]> = corners(tree, frame.selection())
            .into_iter()
            .map(|(patch, grid)| grid.map(|grid| tree.vertex(&patch, grid, [eye[0], eye[2]], height)))
            .collect();
        assert_eq!(open_edges(&shape, &triangles), 0, "open edges for an eye at {eye:?}");
    }
    assert_eq!(drawn(&mut frame), drawn(&mut fresh));
    assert_eq!(frame.coarse_texels(), fresh.coarse_texels());
}

/// A device, as the shader tests make one.
fn gpu() -> sapphire_rhi::GpuContext {
    use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device")
}

/// The fetch drawn through a matrix of the test's own, writing each pixel's world height.
const TEST_WGSL: &str = "
@group(0) @binding(0) var<uniform> test_clip_from_world: mat4x4<f32>;
struct TestVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) height: f32,
}
@vertex
fn vs_test(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> TestVaryings {
    let vertex = terrain_vertex(index, instance);
    return TestVaryings(test_clip_from_world * vec4<f32>(vertex.position, 1.0), vertex.position.y);
}
@fragment
fn fs_test(in: TestVaryings) -> @location(0) vec4<f32> {
    return vec4<f32>(in.height, 1.0, 0.0, 1.0);
}
struct TestPoint {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) height: f32,
}
// Each vertex as a point carrying its own height unblended, clipped away unless it stands on a sample.
@vertex
fn vs_test_points(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> TestPoint {
    let vertex = terrain_vertex(index, instance);
    let terrain = terrain_draw.terrain;
    let at = (vertex.position.xz - terrain.corner) / terrain.spacing;
    var clip = test_clip_from_world * vec4<f32>(vertex.position, 1.0);
    if any(fract(at) != vec2<f32>(0.0)) {
        clip = vec4<f32>(0.0, 0.0, -2.0, 1.0);
    }
    return TestPoint(clip, vertex.position.y);
}
@fragment
fn fs_test_points(in: TestPoint) -> @location(0) vec4<f32> {
    return vec4<f32>(in.height, 1.0, 0.0, 1.0);
}
struct TestGround {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) xz: vec2<f32>,
}
// The ground with its holes cut as the alpha-tested pipelines cut them.
@vertex
fn vs_test_holes(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> TestGround {
    let vertex = terrain_vertex(index, instance);
    return TestGround(test_clip_from_world * vec4<f32>(vertex.position, 1.0), vertex.position.xz);
}
@fragment
fn fs_test_holes(in: TestGround) -> @location(0) vec4<f32> {
    if terrain_hole(in.xz) {
        discard;
    }
    return vec4<f32>(0.0, 1.0, 0.0, 1.0);
}
";

/// What a [`Raster`] draws.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Triangles, each pixel's height.
    Triangles,
    /// Each vertex standing on a sample as a point, with its height.
    Points,
    /// Triangles, discarding over a hole (`terrain_hole`).
    Holes,
}

/// A target `size` pixels a side and what draws a frame's terrain into it.
struct Raster {
    gpu: sapphire_rhi::GpuContext,
    terrain: TerrainGpu,
    pipeline: wgpu::RenderPipeline,
    view_buffer: wgpu::Buffer,
    view_group: wgpu::BindGroup,
    target: wgpu::Texture,
    depth: wgpu::Texture,
    read: wgpu::Buffer,
    size: [u32; 2],
}

const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

impl Raster {
    /// What `mode` draws.
    fn new(frame: &TerrainFrame, size: [u32; 2], mode: Mode) -> Self {
        let (vertex, fragment) = match mode {
            Mode::Triangles => ("vs_test", "fs_test"),
            Mode::Points => ("vs_test_points", "fs_test_points"),
            Mode::Holes => ("vs_test_holes", "fs_test_holes"),
        };
        let gpu = gpu();
        let device = gpu.device();
        let group_layout = TerrainGpu::group_layout(device);
        let terrain = TerrainGpu::new(device, gpu.queue(), frame, &group_layout).expect("fits");
        let source =
            [ShaderFile::Terrain.compiled_in(), ShaderFile::TerrainFetch.compiled_in(), TEST_WGSL].join("\n");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain test"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let empty =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&view_layout), Some(&empty), Some(&group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("terrain test"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vertex),
                compilation_options: Default::default(),
                buffers: &[Some(INSTANCE_LAYOUT)],
            },
            // Both sides: a crack is any ray that crosses no triangle, whichever way it faces.
            primitive: wgpu::PrimitiveState {
                topology: if mode == Mode::Points {
                    wgpu::PrimitiveTopology::PointList
                } else {
                    wgpu::PrimitiveTopology::TriangleList
                },
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &[Some(TARGET_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let view_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size_of::<Mat4>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &view_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: view_buffer.as_entire_binding() }],
        });
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let target =
            texture(TARGET_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let depth = texture(wgpu::TextureFormat::Depth32Float, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(Self::row_bytes(size[0]) * size[1]),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { gpu, terrain, pipeline, view_buffer, view_group, target, depth, read, size }
    }

    fn row_bytes(width: u32) -> u32 {
        (width * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    }

    /// Draws `frame`'s last prepared quarters (`uploads` its pages) through `clip_from_world`: each pixel's
    /// height and whether any triangle covers it, row after row from the top.
    fn draw(
        &mut self,
        frame: &TerrainFrame,
        uploads: &[(u32, [u32; 2])],
        clip_from_world: Mat4,
    ) -> Vec<[f32; 2]> {
        self.draw_quarters(frame, uploads, clip_from_world, None)
    }

    /// As [`Self::draw`], the quarters cascade `cast` casts, if given (through [`TerrainGpu::draw_cast`], as a
    /// shadow pass draws them), else the main view's.
    fn draw_quarters(
        &mut self,
        frame: &TerrainFrame,
        uploads: &[(u32, [u32; 2])],
        clip_from_world: Mat4,
        cast: Option<usize>,
    ) -> Vec<[f32; 2]> {
        let (device, queue) = (self.gpu.device().clone(), self.gpu.queue().clone());
        self.terrain.upload(&device, &queue, frame, uploads);
        queue.write_buffer(&self.view_buffer, 0, bytemuck::cast_slice(&clip_from_world.to_cols_array()));
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let target = self.target.create_view(&Default::default());
            let depth = self.depth.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.view_group, &[]);
            match cast {
                Some(index) => {
                    let pipelines = [self.pipeline.clone(), self.pipeline.clone()];
                    self.terrain.draw_cast(&mut pass, &pipelines, frame, index);
                }
                None => self.terrain.draw(&mut pass),
            }
        }
        let row = Self::row_bytes(self.size[0]);
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width: self.size[0], height: self.size[1], depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        self.read.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let pixels = {
            let mapped = self.read.get_mapped_range(..).expect("mapped");
            (mapped.chunks(row as usize))
                .flat_map(|line| {
                    bytemuck::pod_collect_to_vec::<u8, [f32; 2]>(&line[..self.size[0] as usize * 8])
                })
                .collect()
        };
        self.read.unmap();
        pixels
    }
}

/// The levels `L` at which a level-`L` quarter of `frame`'s selection shares a stretch of edge with a
/// level-`L + 1` one: the borders the morph must close.
fn borders(frame: &TerrainFrame) -> BTreeSet<u8> {
    let half = frame.quarter_squares();
    let rectangles: Vec<(u8, [[u32; 2]; 2])> = (frame.instances().iter())
        .map(|&[x, z, level, quarter]| {
            let side = half << level;
            let low = [x + (quarter & 1) * side, z + (quarter >> 1) * side];
            (level as u8, [low, low.map(|value| value + side)])
        })
        .collect();
    let mut found = BTreeSet::new();
    for (level, [low, high]) in &rectangles {
        for (other, [other_low, other_high]) in &rectangles {
            if *other != level + 1 {
                continue;
            }
            let meets = (0..2).any(|axis| {
                let across = 1 - axis;
                let touch = high[axis] == other_low[axis] || low[axis] == other_high[axis];
                touch && low[across].max(other_low[across]) < high[across].min(other_high[across])
            });
            if meets {
                found.insert(*level);
            }
        }
    }
    found
}

#[test]
#[ignore = "needs a GPU"]
fn patches_of_neighbouring_levels_raster_with_no_gap_between_them() {
    // Seen along a fixed slant with no roll, a screen column is a vertical slice of the ground, and a sheet
    // over a rectangle crosses a slice's parallel rays in one run: a ray crosses it wherever its height above the
    // slice's line spans the ray's. So a covered pixel above and below an uncovered one in a column is a gap in
    // the drawn surface. Folded triangles cover nothing and need cover nothing.
    let mut frame = frame();
    let size = [768, 768];
    let mut raster = Raster::new(&frame, size, Mode::Triangles);
    let (corner, far) = (SHAPE.corner(), SHAPE.far());
    let middle = Vec3::new((corner[0] + far[0]) / 2.0, 20.0, (corner[1] + far[1]) / 2.0);
    let mut levels = BTreeSet::new();
    let mut covered = 0u64;
    for eye in eyes() {
        let uploads = frame.prepare(eye, None);
        levels.extend(borders(&frame));
        for (turn, slant) in [(0.3f32, 0.6f32), (1.9, 0.9), (3.4, 0.45), (4.8, 1.2)] {
            let toward = Vec3::new(turn.cos() * slant.cos(), -slant.sin(), turn.sin() * slant.cos());
            let view = look_to_mat4(middle - toward * 400.0, toward, Vec3::Y);
            let projection = directx::orthographic(-100.0, 100.0, -100.0, 100.0, 800.0, 1.0);
            let pixels = raster.draw(&frame, &uploads, projection * view);
            let at = |x: u32, y: u32| pixels[(y * size[0] + x) as usize][1] > 0.5;
            for x in 0..size[0] {
                let column: Vec<u32> = (0..size[1]).filter(|&y| at(x, y)).collect();
                covered += column.len() as u64;
                if let (Some(&top), Some(&bottom)) = (column.first(), column.last()) {
                    let gaps = (bottom - top + 1) as usize - column.len();
                    assert_eq!(gaps, 0, "a gap in column {x} for an eye at {eye:?} along {toward:?}");
                }
            }
        }
    }
    assert!(covered > 1_000_000, "{covered} pixels");
    let top = SETTINGS.levels as u8 - 1;
    assert_eq!(levels, (0..top).collect(), "a border between every pair of neighbouring levels");
}

#[test]
#[ignore = "needs a GPU"]
fn every_vertex_stands_at_the_models_height_within_the_decodes_precision() {
    // From straight above, a pixel a sample, each vertex standing on a sample (unmorphed, or morphed whole) drawn
    // as a point with its own height, which the rasteriser's interpolation can't blur: the pixel there holds
    // the height the vertex stage computed, which the model's height must be within the decode's precision of.
    let mut frame = frame();
    let samples = SHAPE.samples();
    let mut raster = Raster::new(&frame, samples, Mode::Points);
    let (corner, far) = (SHAPE.corner(), SHAPE.far());
    // Pixel (i, j)'s centre is sample (i, j): the left edge half a sample before the corner, and +Z down.
    let half = SHAPE.spacing / 2.0;
    let view = look_to_mat4(Vec3::new(0.0, 200.0, 0.0), Vec3::NEG_Y, Vec3::NEG_Z);
    let projection = directx::orthographic(
        corner[0] - half,
        far[0] + half,
        -(far[1] + half),
        -(corner[1] - half),
        400.0,
        1.0,
    );
    let bound = 4.0 * f32::EPSILON * f32::max(SHAPE.height_min.abs(), SHAPE.height_max.abs());
    let (mut checked, mut missed) = (0, 0);
    for eye in eyes() {
        let uploads = frame.prepare(eye, None);
        let pixels = raster.draw(&frame, &uploads, projection * view);
        let tree = frame.tree();
        let height = |sample: [u32; 2]| tree.metres(raw(sample));
        let mut standing: HashMap<[u32; 2], f32> = HashMap::new();
        for (patch, grid) in corners(tree, frame.selection()) {
            for corner in grid {
                let [x, y, z] = tree.vertex(&patch, corner, [eye[0], eye[2]], height);
                let sample = [x - SHAPE.corner()[0], z - SHAPE.corner()[1]];
                if sample.iter().all(|value| value.fract() == 0.0) {
                    standing.insert(sample.map(|value| value as u32), y);
                }
            }
        }
        for (sample, model) in standing {
            let [drawn, covered] = pixels[(sample[1] * samples[0] + sample[0]) as usize];
            // A vertex whose morph ends a rounding short of whole on one side and whole on the other stands on
            // the sample on only one: the GPU's then draws no point there.
            if covered < 0.5 {
                missed += 1;
                continue;
            }
            assert!((drawn - model).abs() <= bound, "sample {sample:?}: drawn {drawn}, the model's {model}");
            checked += 1;
        }
    }
    assert!(checked > 20_000, "{checked} vertices");
    assert!(missed * 100 <= checked, "{missed} of {checked} samples had no vertex on the GPU");
}

#[test]
#[ignore = "needs a GPU"]
fn a_hole_is_cut_exactly_where_the_field_has_one() {
    // Holes keyed by their squares' −X −Z samples: one square, a 2 × 2 block across a cell's edge, and a tile's
    // last square, whose +X +Z corners are the next tile's samples. Then in the last column of cells, which the
    // eye leaves out of its pages: a whole coarse square of holes (4 m at the coarse level), a lone hole on a coarse
    // sample, and a hole bit on the third column's spare edge sample at a coarse sample, which keys no square.
    let mut tiles = terrain();
    let [across, _] = SHAPE.cells;
    let side = SHAPE.side();
    let squares = side - 1;
    let mut holes =
        vec![[40, 5], [31, 20], [32, 20], [31, 21], [32, 21], [squares - 1, 2], [70, 30], [108, 48]];
    holes.extend((40..44).flat_map(|z| (100..104).map(move |x| [x, z])));
    for &[x, z] in &holes {
        let cell = [x / squares, z / squares];
        let tile = &mut tiles.tiles[(cell[1] * across + cell[0]) as usize];
        tile.control[((z % squares) * side + x % squares) as usize] |= HOLE_BIT;
    }
    tiles.tiles[(across + 2) as usize].control[(12 * side + squares) as usize] |= HOLE_BIT;
    let field = |x: u32, z: u32| holes.contains(&[x, z]);
    // Where a tile isn't resident the coarse map's square decides: cut only if every square of it is a hole.
    let step = 1 << SETTINGS.coarse_level;
    let coarse = |x: u32, z: u32| {
        let [x0, z0] = [x - x % step, z - z % step];
        (z0..z0 + step).all(|z| (x0..x0 + step).all(|x| field(x, z)))
    };
    let mut frame = TerrainFrame::new(tiles, SETTINGS).expect("draws");
    // From straight above, a pixel a square, its centre the square's.
    let [width, depth] = SHAPE.samples().map(|samples| samples - 1);
    let mut raster = Raster::new(&frame, [width, depth], Mode::Holes);
    let (corner, far) = (SHAPE.corner(), SHAPE.far());
    let view = look_to_mat4(Vec3::new(0.0, 200.0, 0.0), Vec3::NEG_Y, Vec3::NEG_Z);
    let projection = directx::orthographic(corner[0], far[0], -far[1], -corner[1], 400.0, 1.0);
    // 20 m off the −X edge: the pages reach about 105 m, so the last column of cells, 116 m off, isn't resident.
    let eye = [corner[0] - 20.0, 20.0, corner[1] + 20.0];
    let uploads = frame.prepare(eye, None);
    let pixels = raster.draw(&frame, &uploads, projection * view);
    let (mut checked, mut cut, mut far, mut far_cut) = (0, 0, 0, 0);
    for z in 0..depth {
        for x in 0..width {
            let drawn = pixels[(z * width + x) as usize][1] > 0.5;
            // Exact where the square's tile is resident, as wherever the finest levels draw; elsewhere the
            // coarse map's square's, never more than the field's.
            if frame.table()[((z / squares) * across + x / squares) as usize] == NO_PAGE {
                assert_eq!(drawn, !coarse(x, z), "far square ({x}, {z})");
                far += 1;
                far_cut += u32::from(!drawn);
                continue;
            }
            assert_eq!(drawn, !field(x, z), "square ({x}, {z})");
            checked += 1;
            cut += u32::from(!drawn);
        }
    }
    assert_eq!(cut, 7, "every resident hole cut");
    assert_eq!(far_cut, 16, "the far coarse square cut, the lone hole and the edge sample's bit not");
    assert!(checked > 5_000 && far > 1_000, "{checked} squares, {far} far");
}

#[test]
fn a_cascade_casts_no_finer_than_its_texels_tell_apart() {
    let frame = frame();
    // The test terrain's squares are 1 m at level 0, twice as wide a level up, and it has four levels.
    let finest: Vec<u32> = [0.25, 1.0, 1.5, 2.0, 3.9, 4.0, 100.0].map(|texel| frame.finest_for(texel)).into();
    assert_eq!(finest, [0, 0, 1, 1, 2, 2, 3]);
}

#[test]
fn a_cascade_casts_its_own_patches_after_the_main_views_from_the_same_eye() {
    let mut frame = frame();
    let eye = [0.0, 20.0, 0.0];
    frame.prepare(eye, None);
    let main = frame.instances().len() as u32;
    let main_patches = frame.stats().patches;
    // A cascade over the whole terrain from above, and one that sees none of it.
    let cascade = |middle: Vec3| {
        let view = look_to_mat4(middle + Vec3::Y * 400.0, Vec3::NEG_Y, Vec3::NEG_Z);
        let projection = directx::orthographic(-200.0, 200.0, -200.0, 200.0, 800.0, 1.0);
        sapphire_math::Frustum::from_view_proj(&(projection * view))
    };
    let (near, far) = (cascade(Vec3::ZERO), cascade(Vec3::new(5000.0, 0.0, 0.0)));
    frame.prepare_casts(&[(0, near, 0), (1, near, 2), (2, far, 0)], NO_REGIONS);
    assert_eq!(frame.stats().patches, main_patches, "the main view's counts stand");
    assert_eq!(frame.cast_range(0).map(|split| split.plain.start), Some(main), "after the main view's");
    let (fine, coarse) = (frame.cast_range(0).expect("cast"), frame.cast_range(1).expect("cast"));
    assert!(fine.holes.is_empty() && coarse.holes.is_empty(), "no hole, nothing alpha-tested");
    let (fine, coarse) = (fine.plain, coarse.plain);
    assert_eq!(fine.end, coarse.start);
    assert_eq!(coarse.end, frame.instances().len() as u32);
    assert!(frame.cast_range(2).is_none(), "a cascade that sees none of it casts nothing");
    let levels =
        |range: Range<u32>| frame.instances()[range.start as usize..range.end as usize].iter().map(|q| q[2]);
    assert!(levels(coarse.clone()).all(|level| level >= 2), "no finer than it asked");
    assert!(levels(fine.clone()).any(|level| level < 2), "the near cascade's own finest");
    assert!(coarse.len() < fine.len());
    let quarters = (fine.len() + coarse.len()) as u32;
    assert!(frame.stats().cast_patches > 0 && frame.stats().cast_patches <= quarters);
    // The next frame starts again: no cascade is kept from the last.
    frame.prepare(eye, None);
    assert!(frame.cast_range(0).is_none() && frame.instances().len() as u32 == main);
}

/// M6 S1f: a balanced refit's first half casts the first half of its cascade's quarters by count and keeps the rest,
/// which its second half casts as chosen then, from an eye moved since (through its first half's uniforms, which the
/// shadow GPU test reads); the two cast the quarters a whole draw at the first half does, each once. A second half
/// whose serial isn't the kept one's casts its cascade whole, as chosen now.
#[test]
fn a_balanced_refits_halves_share_a_cascades_quarters() {
    use crate::shadows::BalancedHalves;
    use crate::shadows::fit::{CascadeFit, LightSpace};
    let view = look_to_mat4(Vec3::Y * 400.0, Vec3::NEG_Y, Vec3::NEG_Z);
    let projection = directx::orthographic(-200.0, 200.0, -200.0, 200.0, 800.0, 1.0);
    let cascade = sapphire_math::Frustum::from_view_proj(&(projection * view));
    let sphere = crate::bounds::Sphere { center: Vec3::ZERO, radius: 200.0 };
    let fit = CascadeFit::new(LightSpace::new(Vec3::Y), sphere, 1024);
    let quarters = |frame: &TerrainFrame, index: usize| -> Vec<QuarterInstance> {
        frame.cast_range(index).map_or(Vec::new(), |split| {
            let lists = [split.plain, split.holes].into_iter();
            lists
                .flat_map(|range| frame.instances()[range.start as usize..range.end as usize].to_vec())
                .collect()
        })
    };
    let (eye, moved) = ([0.0, 20.0, 0.0], [30.0, 20.0, 10.0]);
    let fresh = frame;
    // A whole draw at the first half's eye.
    let mut whole = fresh();
    whole.prepare(eye, None);
    whole.prepare_casts(&[(1, cascade, 0)], NO_REGIONS);
    let all = quarters(&whole, 1);
    assert!(all.len() > 8, "{} quarters", all.len());

    let mut halves = fresh();
    halves.halves = BalancedHalves { first: Some((1, fit, 7)), second: None };
    halves.prepare(eye, None);
    halves.prepare_casts(&[(1, cascade, 0)], NO_REGIONS);
    let first = quarters(&halves, 1);
    assert_eq!(first.len(), all.len().div_ceil(2), "the first half of them by count");
    assert_eq!(first[..], all[..first.len()]);
    // The second half, the eye moved: the rest as chosen at the first half, drawn through its uniforms.
    halves.halves = BalancedHalves { first: None, second: Some((1, 7)) };
    halves.prepare(moved, None);
    halves.prepare_casts(&[(1, cascade, 0)], NO_REGIONS);
    let second = quarters(&halves, 1);
    assert_eq!([first, second].concat(), all, "each quarter once, as the whole draw chose it");
    // Drawn whole at the moved eye, the quarters differ: the second half's are its first half's.
    let mut now = fresh();
    now.prepare(moved, None);
    now.prepare_casts(&[(1, cascade, 0)], NO_REGIONS);
    assert_ne!(quarters(&now, 1), all);

    // A second half under another serial casts its cascade whole, as chosen now.
    let mut stray = fresh();
    stray.halves = BalancedHalves { first: Some((1, fit, 7)), second: None };
    stray.prepare(eye, None);
    stray.prepare_casts(&[(1, cascade, 0)], NO_REGIONS);
    stray.halves = BalancedHalves { first: None, second: Some((1, 8)) };
    stray.prepare(moved, None);
    stray.prepare_casts(&[(1, cascade, 0)], NO_REGIONS);
    assert_eq!(quarters(&stray, 1), quarters(&now, 1));
}

#[test]
fn a_software_rasterizer_filters_the_layers_without_anisotropy() {
    use super::draw::layer_anisotropy;
    assert_eq!(layer_anisotropy(wgpu::DeviceType::Cpu), 1, "lavapipe and WARP pay per anisotropic sample");
    for gpu in [
        wgpu::DeviceType::IntegratedGpu,
        wgpu::DeviceType::DiscreteGpu,
        wgpu::DeviceType::VirtualGpu,
        wgpu::DeviceType::Other,
    ] {
        assert_eq!(layer_anisotropy(gpu), 8, "{gpu:?}");
    }
}

/// The ground's colour a ring grass chunk takes for the ring's edge (M6 G4d): over ground of one layer, its slot's
/// albedo mean times the look's colour of the slot, through its stand-in (times the layer's stand-in colour) on a
/// tier holding fewer layers, as terrain draws it; over a blend of two, their mix by the blend; under a tint, times
/// the tint's linear colour.
#[test]
fn the_grounds_colour_is_its_layers_means_as_terrain_draws_them() {
    let close = |found: [f32; 3], expected: [f32; 3]| {
        assert!(
            found.iter().zip(expected).all(|(found, expected)| (found - expected).abs() < 1e-5),
            "{found:?} against {expected:?}"
        );
    };
    let mut tiles = terrain();
    tiles.look = TerrainLook::plain(&[[60, 200, 60], [128; 3], [128; 3], [128; 3], [128; 3], [230, 60, 60]]);
    tiles.look.low_color[5] = [2.0, 0.5, 0.5];
    let layer = |look: &TerrainLook, slot: usize, by: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|c| look.mean[slot][c] * look.params.layers[slot][c] * by[c])
    };
    let (min, max) = ([-20.0, -20.0], [20.0, 20.0]);
    for tile in &mut tiles.tiles {
        tile.control.fill(5);
    }
    let all = TerrainFrame::new(tiles.clone(), SETTINGS).expect("draws");
    close(all.ground_color(min, max), layer(&tiles.look, 5, [1.0; 3]));
    let low = TerrainFrame::new(tiles.clone(), TerrainSettings { layers: 4, ..SETTINGS }).expect("draws");
    close(low.ground_color(min, max), layer(&tiles.look, 0, [2.0, 0.5, 0.5]));
    // The first layer under the sixth at a blend of 51 / 255.
    for tile in &mut tiles.tiles {
        tile.control.fill(5 << 4 | 51 << 8);
    }
    let blended = TerrainFrame::new(tiles.clone(), SETTINGS).expect("draws");
    let (base, overlay) = (layer(&tiles.look, 0, [1.0; 3]), layer(&tiles.look, 5, [1.0; 3]));
    close(blended.ground_color(min, max), std::array::from_fn(|c| base[c] + (overlay[c] - base[c]) * 0.2));
    // Under a tint of sRGB 188, a half in linear.
    for tile in &mut tiles.tiles {
        tile.control.fill(5);
        tile.tint.fill([188, 188, 188, 255]);
    }
    let tinted = TerrainFrame::new(tiles.clone(), SETTINGS).expect("draws");
    let half = sapphire_math::color::srgb_to_linear(188.0 / 255.0);
    close(tinted.ground_color(min, max), layer(&tiles.look, 5, [half; 3]));
    // A look whose means don't fit is refused.
    tiles.look.mean[2] = [0.5, 1.5, 0.5];
    assert!(TerrainFrame::new(tiles, SETTINGS).is_err(), "a mean past 1");
}

/// M6 S1g: a cascade replayed (drawn again only because the receivers left the region its map was culled to) chooses
/// its quarters from the eye its map's were chosen from, whatever the frame's eye, and its uniforms are that eye's;
/// the next frame forgets it.
#[test]
fn a_replayed_cascade_casts_its_quarters_from_its_maps_eye() {
    let view = look_to_mat4(Vec3::Y * 400.0, Vec3::NEG_Y, Vec3::NEG_Z);
    let projection = directx::orthographic(-200.0, 200.0, -200.0, 200.0, 800.0, 1.0);
    let cascade = sapphire_math::Frustum::from_view_proj(&(projection * view));
    let quarters = |frame: &TerrainFrame, index: usize| -> Vec<QuarterInstance> {
        frame.cast_range(index).map_or(Vec::new(), |split| {
            let lists = [split.plain, split.holes].into_iter();
            lists
                .flat_map(|range| frame.instances()[range.start as usize..range.end as usize].to_vec())
                .collect()
        })
    };
    let (then, now) = ([0.0, 20.0, 0.0], [30.0, 20.0, 10.0]);
    let mut kept = frame();
    kept.prepare(then, None);
    kept.prepare_casts(&[(0, cascade, 0)], NO_REGIONS);
    let (chosen, uniforms) = (quarters(&kept, 0), kept.uniforms());
    let mut replay = [None; MAX_CASCADES];
    replay[0] = Some(then);
    let mut replayed = frame();
    replayed.prepare(now, None);
    replayed.prepare_casts(&[(0, cascade, 0)], (&[None; MAX_CASCADES], &replay));
    assert_eq!(quarters(&replayed, 0), chosen, "chosen from the map's eye");
    assert_eq!(replayed.replay(0), Some(then));
    assert_eq!(
        bytemuck::bytes_of(&replayed.uniforms_at(then)),
        bytemuck::bytes_of(&uniforms),
        "that eye's uniforms"
    );
    let mut current = frame();
    current.prepare(now, None);
    current.prepare_casts(&[(0, cascade, 0)], NO_REGIONS);
    assert_ne!(quarters(&current, 0), chosen, "the frame's eye chooses others");
    assert_ne!(bytemuck::bytes_of(&current.uniforms()), bytemuck::bytes_of(&uniforms));
    replayed.prepare(now, None);
    assert_eq!(replayed.replay(0), None, "forgotten the next frame");
}

/// M6 S1g: a replayed cascade draws its quarters as its map drew them from the eye they were chosen from, though the
/// frame's eye has moved metres: chosen from that eye, through uniforms of it that the upload writes into the cascade's
/// own buffer and the cast binds ([`TerrainGpu::draw_cast`]), every pixel's height the same to the bit. Drawn from
/// the frame's eye instead, the same cascade differs.
#[test]
#[ignore = "needs a GPU"]
fn a_replayed_cascade_draws_its_quarters_as_from_its_maps_eye() {
    let view = look_to_mat4(Vec3::Y * 400.0, Vec3::NEG_Y, Vec3::NEG_Z);
    let projection = directx::orthographic(-200.0, 200.0, -200.0, 200.0, 800.0, 1.0);
    let clip_from_world = projection * view;
    let cascade = sapphire_math::Frustum::from_view_proj(&clip_from_world);
    let (then, now) = ([0.0, 20.0, 0.0], [6.0, 20.0, 4.0]);
    let mut frame = frame();
    let size = [512, 512];
    let mut raster = Raster::new(&frame, size, Mode::Triangles);
    let mut draw = |frame: &mut TerrainFrame, eye: [f32; 3], replay: Option<[f32; 3]>| {
        let uploads = frame.prepare(eye, None);
        let mut replays = [None; MAX_CASCADES];
        replays[0] = replay;
        frame.prepare_casts(&[(0, cascade, 0)], (&[None; MAX_CASCADES], &replays));
        raster.draw_quarters(frame, &uploads, clip_from_world, Some(0))
    };
    let bits = |pixels: &[[f32; 2]]| pixels.iter().map(|pixel| pixel.map(f32::to_bits)).collect::<Vec<_>>();
    let kept = bits(&draw(&mut frame, then, None));
    assert!(kept.iter().filter(|pixel| f32::from_bits(pixel[1]) > 0.5).count() > 10_000, "the cascade casts");
    let replayed = bits(&draw(&mut frame, now, Some(then)));
    let differing = kept.iter().zip(&replayed).filter(|(a, b)| a != b).count();
    assert_eq!(differing, 0, "replayed: pixels differ from the map drawn at its eye");
    let afresh = bits(&draw(&mut frame, now, None));
    let differing = kept.iter().zip(&afresh).filter(|(a, b)| a != b).count();
    assert!(differing > 0, "drawn from the frame's eye, the cascade should differ");
}
