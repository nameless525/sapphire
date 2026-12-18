use super::tile::{CHANNELS, FILE_VERSION, MAGIC, channel_offsets, file_len};
use super::*;

const LAYERS: AssetId = AssetId::from_bytes([0x51; 16]);
const ALBEDO: AssetId = AssetId::from_bytes([0x52; 16]);
const NORMAL: AssetId = AssetId::from_bytes([0x53; 16]);

fn tile_id(x: i32, z: i32) -> AssetId {
    let mut bytes = [0x60; 16];
    bytes[0] = x as u8;
    bytes[1] = z as u8;
    AssetId::from_bytes(bytes)
}

/// A terrain over cells (0, 0) to (1, 1), its `tiles` replaced by `tiles` when given.
fn document_text(heights: &str, tiles: Option<&str>) -> String {
    let all: Vec<String> = (0..2)
        .flat_map(|x| (0..2).map(move |z| (x, z)))
        .map(|(x, z)| format!(r#"(cell: ({x}, {z}), tile: "{}")"#, tile_id(x, z)))
        .collect();
    let tiles = tiles.map_or_else(|| all.join(", "), str::to_owned);
    format!(
        r#"(type: "sapphire::zone::TerrainDocument", version: 1, data: (
            spacing: 1.0,
            heights: {heights},
            layers: "{LAYERS}",
            cells: (min: (0, 0), max: (1, 1)),
            tiles: [{tiles}],
        ))"#
    )
}

fn refused(text: &str) -> String {
    TerrainDocument::from_ron(text).expect_err("refused").to_string()
}

#[test]
fn a_document_reads_and_lists_its_tiles_by_cell() {
    let document = TerrainDocument::from_ron(&document_text("(min: -10.0, max: 90.0)", None)).unwrap();
    let cells: Vec<CellCoord> = document.tiles_by_cell().into_iter().map(|(cell, _)| cell).collect();
    assert_eq!(cells, document.cells.iter().collect::<Vec<_>>());
    assert_eq!(document.check_grid(Grid { cell_size: 64.0 }).ok(), Some(65));
    assert_eq!(document.check_grid(Grid { cell_size: 16.0 }).ok(), Some(17));
}

#[test]
fn each_refusal_names_its_field() {
    let range = "(min: 0.0, max: 50.0)";
    let spacing = document_text(range, None).replace("spacing: 1.0", "spacing: 2.0");
    assert!(refused(&spacing).contains("`spacing`"), "{}", refused(&spacing));
    for heights in
        ["(min: 5.0, max: 5.0)", "(min: 9.0, max: 1.0)", "(min: 0.0, max: inf)", "(min: NaN, max: 1.0)"]
    {
        let error = refused(&document_text(heights, None));
        assert!(error.contains("`heights`"), "{heights}: {error}");
    }
    let cells = document_text(range, None).replace("max: (1, 1)", "max: (-1, 1)");
    assert!(refused(&cells).contains("`cells`"), "{}", refused(&cells));

    let mut tiles: Vec<String> = (0..2)
        .flat_map(|x| (0..2).map(move |z| (x, z)))
        .map(|(x, z)| format!(r#"(cell: ({x}, {z}), tile: "{}")"#, tile_id(x, z)))
        .collect();
    let outside = format!(r#"{}, (cell: (2, 0), tile: "{}")"#, tiles.join(", "), tile_id(2, 0));
    let error = refused(&document_text(range, Some(&outside)));
    assert!(error.contains("`tiles[4].cell`") && error.contains("outside"), "{error}");
    let twice = format!(r#"{}, (cell: (1, 1), tile: "{}")"#, tiles.join(", "), tile_id(5, 5));
    assert!(refused(&document_text(range, Some(&twice))).contains("`tiles[4].cell`"));
    let shared = format!(r#"{}, (cell: (0, 0), tile: "{}")"#, tiles[1..].join(", "), tile_id(0, 1));
    assert!(refused(&document_text(range, Some(&shared))).contains("`tiles[3].tile`"));
    tiles.remove(2);
    let missing = refused(&document_text(range, Some(&tiles.join(", "))));
    assert!(missing.contains("`tiles`") && missing.contains("cell (1, 0) has no tile"), "{missing}");

    let document = TerrainDocument::from_ron(&document_text(range, None)).unwrap();
    for cell_size in [17.0, 3.0] {
        let error = document.check_grid(Grid { cell_size }).unwrap_err().to_string();
        assert!(error.contains("`grid.cell_size`"), "{error}");
    }
    let mut far = document;
    far.cells.max = [300, 1];
    assert!(far.check_grid(Grid { cell_size: 64.0 }).unwrap_err().to_string().contains("`cells`"));
}

fn layers_text(layers: &[&str]) -> String {
    format!(
        r#"(type: "sapphire::zone::TerrainLayersDocument", version: 1, data: (layers: [{}]))"#,
        layers.join(", ")
    )
}

fn layer(name: &str, low: Option<u8>) -> String {
    let low = low.map_or_else(String::new, |low| format!(", low: Some({low})"));
    format!(r#"(name: "{name}", albedo: "{ALBEDO}", normal: "{NORMAL}", tiling: 4.0{low})"#)
}

#[test]
fn a_layer_table_cooks_with_mobile_lows_stand_ins_and_refuses_by_field() {
    let names = ["grass", "rock", "sand", "soil", "moss", "snow"];
    let entries: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(index, name)| layer(name, (index >= 4).then(|| index as u8 - 3)))
        .collect();
    let refs: Vec<&str> = entries.iter().map(String::as_str).collect();
    let document = TerrainLayersDocument::from_ron(&layers_text(&refs)).unwrap();
    // Six layers of a 4 × 4 RGBA8 texture with its three levels, 84 bytes each.
    let textures = LayerTextures {
        format: 43,
        width: 4,
        height: 4,
        levels: 3,
        swizzle: *b"rgba",
        layers: vec![vec![7; 84]; names.len()],
    };
    let cooked = document.cook(textures.clone(), textures.clone(), grey).unwrap();
    assert_eq!(cooked.low, [0, 1, 2, 3, 1, 2]);
    let bytes = cooked.to_cooked().unwrap();
    let read = TerrainLayers::read(&bytes).unwrap();
    assert!(read.references().is_empty(), "it holds its textures and names no material");
    assert_eq!(read.albedo.layers.len(), 6);
    let mut invalid = cooked.clone();
    invalid.albedo.levels = 4;
    assert!(TerrainLayers::read(&invalid.to_cooked().unwrap()).is_err());
    let mut invalid = cooked;
    invalid.layers[1].name = invalid.layers[0].name.clone();
    assert!(TerrainLayers::read(&invalid.to_cooked().unwrap()).is_err());
    // A material is its one dependency.
    let material = AssetId::from_bytes([9; 16]);
    let named = TerrainLayersDocument { material: Some(material), ..document.clone() };
    let bytes = named.cook(textures.clone(), textures.clone(), grey).unwrap().to_cooked().unwrap();
    assert_eq!(TerrainLayers::read(&bytes).unwrap().references(), [material]);
    // Its textures one for each layer, each of one size.
    let mut short = textures.clone();
    short.layers.pop();
    let bytes = document.cook(short, textures.clone(), grey).unwrap().to_cooked().unwrap();
    assert!(TerrainLayers::read(&bytes).unwrap_err().to_string().contains("albedo"));
    let mut torn = textures.clone();
    torn.layers[3].pop();
    let bytes = document.cook(textures.clone(), torn, grey).unwrap().to_cooked().unwrap();
    assert!(TerrainLayers::read(&bytes).unwrap_err().to_string().contains("normal"));

    let error =
        |layers: &[&str]| TerrainLayersDocument::from_ron(&layers_text(layers)).unwrap_err().to_string();
    assert!(error(&[]).contains("`layers`"));
    let nine: Vec<String> =
        (0..9).map(|index| layer(&format!("l{index}"), (index >= 4).then_some(0))).collect();
    assert!(error(&nine.iter().map(String::as_str).collect::<Vec<_>>()).contains("`layers`"));
    assert!(error(&[&layer("a", Some(0))]).contains("`layers[0].low`"));
    let five: Vec<String> = (0..5).map(|index| layer(&format!("l{index}"), None)).collect();
    assert!(error(&five.iter().map(String::as_str).collect::<Vec<_>>()).contains("`layers[4].low`"));
    let past: Vec<String> =
        (0..5).map(|index| layer(&format!("l{index}"), (index == 4).then_some(4))).collect();
    assert!(error(&past.iter().map(String::as_str).collect::<Vec<_>>()).contains("`layers[4].low`"));
    let flat = layer("a", None).replace("tiling: 4.0", "tiling: 0.0");
    assert!(error(&[&flat]).contains("`layers[0].tiling`"));
    assert!(error(&[&layer("a", None), &layer("a", None)]).contains("`layers[1].name`"));
}

/// A layer's stand-in colour (line 47's review): cooked white where it names none, its own past the first four,
/// and refused on them, or at 0 or past [`MAX_LOW_COLOR`] in a channel.
#[test]
fn a_layers_stand_in_colour_cooks_past_the_first_four_and_refuses_by_field() {
    let colored = |name: &str, low: Option<u8>, color: &str| {
        let plain = layer(name, low);
        format!("{}, low_color: Some({color}))", &plain[..plain.len() - 1])
    };
    let mut entries: Vec<String> = (0..4).map(|index| layer(&format!("l{index}"), None)).collect();
    entries.push(colored("forest", Some(0), "(0.9, 0.6, 0.7)"));
    entries.push(layer("moss", Some(1)));
    let refs: Vec<&str> = entries.iter().map(String::as_str).collect();
    let document = TerrainLayersDocument::from_ron(&layers_text(&refs)).unwrap();
    let textures = LayerTextures {
        format: 43,
        width: 4,
        height: 4,
        levels: 3,
        swizzle: *b"rgba",
        layers: vec![vec![7; 84]; 6],
    };
    let bytes = document.cook(textures.clone(), textures, grey).unwrap().to_cooked().unwrap();
    let read = TerrainLayers::read(&bytes).unwrap();
    let colors: Vec<[f32; 3]> =
        read.layers.iter().map(|layer| layer.low_color.map(|channel| channel.to_native())).collect();
    assert_eq!(colors, [[1.0; 3], [1.0; 3], [1.0; 3], [1.0; 3], [0.9, 0.6, 0.7], [1.0; 3]]);

    let error =
        |layers: &[&str]| TerrainLayersDocument::from_ron(&layers_text(layers)).unwrap_err().to_string();
    let mut first = entries.clone();
    first[0] = colored("l0", None, "(1.0, 1.0, 1.0)");
    assert!(error(&first.iter().map(String::as_str).collect::<Vec<_>>()).contains("`layers[0].low_color`"));
    for bad in ["(0.0, 1.0, 1.0)", "(1.0, 9.0, 1.0)"] {
        let mut wrong = entries.clone();
        wrong[4] = colored("forest", Some(0), bad);
        assert!(
            error(&wrong.iter().map(String::as_str).collect::<Vec<_>>()).contains("`layers[4].low_color`")
        );
    }
}

/// A mid-grey albedo mean for every layer, as the cook hands them over.
fn grey(_: usize, _: &TerrainLayer) -> Result<[f32; 3], std::convert::Infallible> {
    Ok([0.5; 3])
}

/// The given albedo means, layer by layer.
fn given(
    means: &[[f32; 3]],
) -> impl FnMut(usize, &TerrainLayer) -> Result<[f32; 3], std::convert::Infallible> + '_ {
    move |index, _| Ok(means[index])
}

/// A layer's albedo mean (M6 G4d): the cook's, layer by layer, and a table read back refuses one past 0 to 1.
#[test]
fn a_layers_mean_cooks_as_the_cook_took_it() {
    let document =
        TerrainLayersDocument::from_ron(&layers_text(&[&layer("meadow", None), &layer("soil", None)]))
            .unwrap();
    let textures = LayerTextures {
        format: 43,
        width: 4,
        height: 4,
        levels: 3,
        swizzle: *b"rgba",
        layers: vec![vec![7; 84]; 2],
    };
    let bytes = document
        .cook(textures.clone(), textures.clone(), given(&[[0.2, 0.4, 0.1], [0.3, 0.2, 0.1]]))
        .unwrap()
        .to_cooked()
        .unwrap();
    let read = TerrainLayers::read(&bytes).unwrap();
    let means: Vec<[f32; 3]> =
        read.layers.iter().map(|layer| layer.mean.map(|channel| channel.to_native())).collect();
    assert_eq!(means, [[0.2, 0.4, 0.1], [0.3, 0.2, 0.1]]);

    let bytes = document
        .cook(textures.clone(), textures, given(&[[0.2, 1.5, 0.1], [0.3, 0.2, 0.1]]))
        .unwrap()
        .to_cooked()
        .unwrap();
    assert!(TerrainLayers::read(&bytes).is_err(), "a mean past 1 doesn't read");
}

#[test]
fn a_control_map_packs_its_fields_bit_for_bit() {
    let control = Control { base: 5, overlay: 2, blend: 200, hole: true, no_navigation: true };
    let bits = control.pack();
    assert_eq!(bits, 5 | 2 << 4 | 200 << 8 | 1 << 16 | 1 << 17);
    assert_eq!(Control::unpack(bits), control);
    assert_eq!(Control::USED, 0x0003_ff77, "bits 3, 7 and 18 to 31 are spare");
}

/// A tile of `side` whose height rises along +X and +Z, layer 1 over 0 at half.
fn sloped(side: u32) -> TileFile {
    let mut tile = TileFile::filled(
        side,
        Control { base: 0, overlay: 1, blend: 128, ..Control::default() },
        [255; 4],
        0,
        [0, 0],
    );
    for j in 0..side {
        for i in 0..side {
            tile.heights[(j * side + i) as usize] = (i * 100 + j) as u16;
            tile.cover[(j * side + i) as usize] = [i as u8, j as u8];
        }
    }
    tile
}

#[test]
fn a_tile_writes_and_reads_its_file_byte_for_byte() {
    let tile = sloped(17);
    let bytes = tile.to_bytes();
    assert_eq!(bytes.len(), file_len(17));
    assert_eq!(bytes.len(), 64 + 17 * 17 * 12);
    assert_eq!(channel_offsets(17), [64, 64 + 289 * 4, 64 + 289 * 8, 64 + 289 * 10]);
    let read = TileFile::read(&bytes).unwrap();
    assert_eq!(read, tile);
    assert_eq!(read.to_bytes(), bytes);
    // A region is byte ranges: (3, 2) of the heights is where the header says.
    let at = channel_offsets(17)[2] + (2 * 17 + 3) * 2;
    assert_eq!(u16::from_le_bytes([bytes[at], bytes[at + 1]]), 302);
}

#[test]
fn a_malformed_header_is_refused() {
    let good = sloped(17).to_bytes();
    let header = |edit: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = good.clone();
        edit(&mut bytes);
        match TileFile::read(&bytes) {
            Err(TileError::Header(problem)) => problem,
            other => panic!("not a header's refusal: {other:?}"),
        }
    };
    assert!(header(&|bytes| bytes.truncate(10)).contains("64 bytes"));
    assert!(header(&|bytes| bytes[0] = b'X').contains("not a tile's"));
    assert!(
        header(&|bytes| bytes[4..8].copy_from_slice(&(FILE_VERSION + 1).to_le_bytes())).contains("version")
    );
    assert!(header(&|bytes| bytes[8..12].copy_from_slice(&2u32.to_le_bytes())).contains("samples a side"));
    assert!(
        header(&|bytes| bytes[12..16].copy_from_slice(&(CHANNELS - 1).to_le_bytes())).contains("channels")
    );
    assert!(header(&|bytes| bytes[24..28].copy_from_slice(&0u32.to_le_bytes())).contains("channel 1"));
    assert!(header(&|bytes| bytes[56] = 1).contains("reserved"));
    assert!(header(&|bytes| bytes[48] ^= 4).contains("body"));
    assert!(header(&|bytes| bytes.push(0)).contains("bytes"));
    assert!(header(&|bytes| bytes[8..12].copy_from_slice(&19u32.to_le_bytes())).contains("channel 1"));
    assert_eq!(&good[..4], &MAGIC);
}

#[test]
fn a_tiles_samples_are_checked_for_a_cook() {
    let tile = sloped(17);
    tile.check(17, 16.0, 2).unwrap();
    assert_eq!(tile.check(33, 32.0, 2), Err(TileError::Side { found: 17, expected: 33, cell_size: 32.0 }));
    let error = tile.check(17, 16.0, 1).unwrap_err().to_string();
    assert!(error.contains("sample (0, 0)") && error.contains("overlay layer 1"), "{error}");
    let mut spare = tile.clone();
    spare.control[5] |= 1 << 3;
    assert!(spare.check(17, 16.0, 2).unwrap_err().to_string().contains("spare"));
    let mut edge = tile.clone();
    edge.control[16] |= Control::HOLE;
    assert!(edge.check(17, 16.0, 2).unwrap_err().to_string().contains("sample (16, 0)"));
    let mut top = tile.clone();
    top.control[16 * 17 + 3] |= Control::NO_NAVIGATION;
    assert!(top.check(17, 16.0, 2).unwrap_err().to_string().contains("sample (3, 16)"));
    let mut tint = tile;
    tint.tint[2 * 17 + 5][3] = 254;
    let error = tint.check(17, 16.0, 2).unwrap_err().to_string();
    assert!(error.contains("sample (5, 2)") && error.contains("tint's spare fourth byte to 254"), "{error}");
}

#[test]
fn halving_keeps_every_second_sample_and_any_hole() {
    let mut tile = sloped(17);
    tile.control[(5 * 17 + 3) as usize] |= Control::HOLE;
    let half = halve(&tile);
    assert_eq!(half.side, 9);
    for j in 0..9 {
        for i in 0..9 {
            assert_eq!(half.height(i, j), tile.height(i * 2, j * 2));
            assert_eq!(half.cover[(j * 9 + i) as usize], tile.cover[(j * 2 * 17 + i * 2) as usize]);
            let hole = (i, j) == (1, 2);
            assert_eq!(half.control(i, j).hole, hole, "({i}, {j})");
            assert_eq!(half.control(i, j).overlay, 1);
        }
    }
    half.check(9, 16.0, 2).unwrap();
}

#[test]
fn seams_are_held_equal_and_a_halved_pair_still_meets() {
    // Two tiles side by side along +X: the right one's -X column is the left one's +X column.
    let left = sloped(17);
    let mut right = sloped(17);
    for j in 0..17 {
        for i in 0..17 {
            right.heights[(j * 17 + i) as usize] = left.height(16, j) + i as u16;
        }
        right.cover[(j * 17) as usize] = left.cover[(j * 17 + 16) as usize];
    }
    let pair = [(CellCoord { x: 0, z: 0 }, &left), (CellCoord { x: 1, z: 0 }, &right)];
    check_seams(pair.iter().copied()).unwrap();
    let (half_left, half_right) = (halve(&left), halve(&right));
    for j in 0..9 {
        assert_eq!(half_left.height(8, j), half_right.height(0, j));
    }
    let mut cracked = right.clone();
    cracked.heights[(4 * 17) as usize] += 1;
    let error =
        check_seams([(CellCoord { x: 0, z: 0 }, &left), (CellCoord { x: 1, z: 0 }, &cracked)].into_iter())
            .unwrap_err()
            .to_string();
    assert!(
        error.contains("`tiles`") && error.contains("+X edge's heights") && error.contains("sample 4"),
        "{error}"
    );
}

#[test]
fn a_seam_holds_every_channel_but_each_squares_own_bits() {
    let below = sloped(17);
    let mut above = sloped(17);
    for i in 0..17 {
        let (ours, theirs) = (i as usize, (16 * 17 + i) as usize);
        above.heights[ours] = below.heights[theirs];
        above.cover[ours] = below.cover[theirs];
    }
    // A hole and no navigation are each square's, keyed by its -X -Z sample: the upper tile's first row may hold
    // them where the lower tile's last row can't.
    above.control[3] |= Control::HOLE | Control::NO_NAVIGATION;
    let at = |tile: &TileFile| {
        [(CellCoord { x: 4, z: -2 }, below.clone()), (CellCoord { x: 4, z: -1 }, tile.clone())]
    };
    let check = |tile: &TileFile| {
        let pair = at(tile);
        check_seams(pair.iter().map(|(cell, tile)| (*cell, tile)))
    };
    check(&above).unwrap();
    type Crack = fn(&mut TileFile);
    let channels: [(&str, Crack); 4] = [
        ("heights", |tile| tile.heights[5] += 1),
        ("control", |tile| tile.control[5] ^= 1 << 8),
        ("tint", |tile| tile.tint[5][1] = 7),
        ("cover", |tile| tile.cover[5][0] ^= 1),
    ];
    for (channel, edit) in channels {
        let mut cracked = above.clone();
        edit(&mut cracked);
        let error = check(&cracked).unwrap_err().to_string();
        let expected = format!("cell (4, -2)'s +Z edge's {channel} differs from cell (4, -1)'s at sample 5");
        assert!(error.contains("`tiles`") && error.contains(&expected), "{error}");
    }
}

#[test]
fn cells_at_the_ends_of_i32_are_refused_by_their_reach_without_overflow() {
    use crate::grid::{MAX_CELL_SIZE, MIN_CELL_SIZE};

    let mut document = TerrainDocument::from_ron(&document_text("(min: 0.0, max: 10.0)", None)).unwrap();
    for (min, max) in [
        ([i32::MAX - 1, 0], [i32::MAX, 1]),
        ([i32::MIN, 0], [i32::MIN + 1, 1]),
        ([0, i32::MAX - 1], [1, i32::MAX]),
        ([0, i32::MIN], [1, i32::MIN + 1]),
    ] {
        document.cells = CellRange { min, max };
        for cell_size in [MIN_CELL_SIZE, 64.0, MAX_CELL_SIZE] {
            let error = document.check_grid(Grid { cell_size }).unwrap_err().to_string();
            assert!(error.contains("`cells`") && error.contains("reach past"), "{error}");
        }
        // Even an exact multiple of the mobile step must pass the grid bounds first.
        for cell_size in [2.0, 2048.0] {
            let error = document.check_grid(Grid { cell_size }).unwrap_err().to_string();
            assert!(error.contains("`grid.cell_size`"), "{error}");
        }
    }
    // Seams at the edge of `i32` look for no neighbour past it.
    let tile = sloped(17);
    let edge =
        [(CellCoord { x: i32::MAX, z: i32::MAX }, &tile), (CellCoord { x: i32::MIN, z: i32::MIN }, &tile)];
    check_seams(edge.into_iter()).unwrap();
}

#[test]
fn metres_are_exact_at_both_ends_of_any_range() {
    for (min, max) in [(0.0, 100.0), (-16_384.0, 16_384.0), (-3.7, 61.3), (0.1, 0.3), (-16_384.0, -16_383.9)]
    {
        assert_eq!(metres(0, min, max), min);
        assert_eq!(metres(u16::MAX, min, max), max);
        let mut last = min;
        for value in [1, 255, 32_767, 65_534] {
            let now = metres(value, min, max);
            assert!(now >= last && now <= max, "{value} over {min} to {max}: {now}");
            last = now;
        }
    }
    assert_eq!(metres(1, -16_384.0, 16_384.0), -16_383.5, "the widest range steps 0.5 m");
}

#[test]
fn a_field_cell_holds_the_heights_whole_and_a_bit_a_hole() {
    let mut tile = sloped(17);
    tile.control[(3 * 17 + 15) as usize] |= Control::HOLE;
    let cell = field_cell(CellCoord { x: 2, z: -1 }, &tile);
    assert_eq!(cell.heights, tile.heights);
    assert_eq!(cell.holes.len(), hole_words(17));
    assert_eq!(hole_words(17), 8, "256 squares");
    let field =
        CookedTerrainField { spacing: 1.0, side: 17, height_min: 0.0, height_max: 100.0, cells: vec![cell] };
    let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&field).unwrap();
    let archived = rkyv::access::<ArchivedCookedTerrainField, rkyv::rancor::Error>(&bytes).unwrap();
    archived.validate(Grid { cell_size: 16.0 }).unwrap();
    let cell = archived.cell(CellCoord { x: 2, z: -1 }).unwrap();
    let holes: Vec<(u32, u32)> =
        (0..16).flat_map(|j| (0..16).map(move |i| (i, j))).filter(|&(i, j)| cell.is_hole(17, i, j)).collect();
    assert_eq!(holes, [(15, 3)]);
    assert_eq!(archived.metres(u16::MAX), 100.0);
    assert_eq!(archived.metres(0), 0.0);
    assert!(archived.validate(Grid { cell_size: 32.0 }).is_err(), "a side another grid's cells don't have");
}

#[test]
fn a_field_of_tiles_is_each_cells_field_in_the_order_given() {
    // The cook and a zone built in code (M6 W13a) both make their field here, so it must be exactly the cells
    // `field_cell` makes, at the source spacing over the document's range.
    let (west, east) = (sloped(17), sloped(17));
    let cells = [(CellCoord { x: -1, z: 0 }, &west), (CellCoord { x: 0, z: 0 }, &east)];
    let field = CookedTerrainField::of_tiles(17, HeightRange { min: -4.0, max: 60.0 }, cells);
    let expected = CookedTerrainField {
        spacing: SPACING,
        side: 17,
        height_min: -4.0,
        height_max: 60.0,
        cells: cells.iter().map(|(cell, tile)| field_cell(*cell, tile)).collect(),
    };
    assert_eq!(field, expected);
}

#[test]
fn a_cooked_tile_reads_back_and_refuses_a_spare_bit() {
    let stand_in = Some(AssetId::from_bytes([0x54; 16]));
    let tile =
        TerrainTile::of(CellCoord { x: 1, z: 2 }, halve(&sloped(17)), MOBILE_STEP, [-5.0, 45.0], stand_in);
    assert_eq!(tile.spacing, 2.0);
    let bytes = tile.to_cooked().unwrap();
    let read = TerrainTile::read(&bytes).unwrap();
    assert_eq!(read.stand_in.as_ref().copied(), stand_in, "its stand-in kept");
    assert_eq!(read.side, 9);
    assert_eq!(read.metres(0, 0), -5.0);
    for bit in [Control::HOLE, Control::NO_NAVIGATION] {
        let mut edge = tile.clone();
        *edge.control.last_mut().unwrap() |= bit;
        assert!(TerrainTile::read(&edge.to_cooked().unwrap()).is_err());
    }
    let mut high = tile.clone();
    high.height_max = MAX_COORDINATE + 1.0;
    assert!(TerrainTile::read(&high.to_cooked().unwrap()).is_err());
    let mut spare = tile;
    spare.control[0] |= 1 << 31;
    assert!(TerrainTile::read(&spare.to_cooked().unwrap()).unwrap_err().to_string().contains("spare"));
}

/// One diagonal for every square (M6 W12b): from its −X −Z sample to its +X +Z sample, both triangles holding it,
/// the two covering the square once, each counter-clockwise from above.
#[test]
fn a_square_is_two_triangles_on_one_diagonal_facing_up() {
    let mut area = 0.0;
    for triangle in SQUARE_TRIANGLES {
        assert!(triangle.contains(&[0, 0]) && triangle.contains(&[1, 1]), "{triangle:?} holds the diagonal");
        let [a, b, c] = triangle.map(|[di, dj]| [di as f32, dj as f32]);
        // The cross of its XZ edges: its normal's Y is this negated, so up is negative.
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        assert!(cross < 0.0, "{triangle:?} faces up");
        area += cross.abs() / 2.0;
    }
    assert_eq!(area, 1.0, "the two cover the square once");
}

#[test]
fn a_fields_height_is_its_squares_triangles_and_none_over_a_hole_or_off_it() {
    let mut tile = sloped(17);
    tile.control[(3 * 17 + 15) as usize] |= Control::HOLE;
    // A peak at sample (5, 6), so the two triangles of the squares round it differ.
    tile.heights[(6 * 17 + 5) as usize] = 40_000;
    let cell = field_cell(CellCoord { x: 2, z: -1 }, &tile);
    let field =
        CookedTerrainField { spacing: 1.0, side: 17, height_min: 0.0, height_max: 100.0, cells: vec![cell] };
    let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&field).unwrap();
    let archived = rkyv::access::<ArchivedCookedTerrainField, rkyv::rancor::Error>(&bytes).unwrap();
    let (x0, z0) = (32.0, -16.0);
    let sample = |i: u32, j: u32| archived.metres(tile.heights[(j * 17 + i) as usize]);
    // On a sample, the sample's own height, bit for bit.
    for (i, j) in [(0, 0), (5, 6), (4, 6), (5, 7)] {
        assert_eq!(archived.height_at(x0 + i as f32, z0 + j as f32), Some(sample(i, j)), "({i}, {j})");
    }
    // The far edge is the next cell's −X −Z edge, which this field hasn't; just short of it, the last square's.
    assert_eq!(archived.height_at(x0 + 16.0, z0 + 16.0), None);
    let corner = archived.height_at(x0 + 15.999, z0 + 15.999).expect("the last square");
    assert!((corner - sample(16, 16)).abs() < 0.1, "{corner} by {}", sample(16, 16));
    // Inside square (4, 5), whose (1, 1) corner is the peak: on the triangle with v >= u, then u >= v.
    let (a, b, c, d) = (sample(4, 5), sample(4, 6), sample(5, 6), sample(5, 5));
    assert_eq!(archived.height_at(x0 + 4.25, z0 + 5.75), Some(a + 0.75 * (b - a) + 0.25 * (c - b)));
    assert_eq!(archived.height_at(x0 + 4.75, z0 + 5.25), Some(a + 0.75 * (d - a) + 0.25 * (c - d)));
    assert_eq!(archived.height_at(x0 + 15.5, z0 + 3.5), None, "the hole");
    assert_eq!(archived.height_at(x0 - 0.5, z0 + 3.5), None, "off the terrain");
    assert_eq!(archived.height_at(f32::NAN, 0.0), None);
    // The owned field reads the same.
    for (x, z) in
        [(x0 + 4.25, z0 + 5.75), (x0 + 4.75, z0 + 5.25), (x0 + 15.5, z0 + 3.5), (x0 + 9.1, z0 + 0.3)]
    {
        assert_eq!(field.height_at(x, z), archived.height_at(x, z));
    }
}

/// A footstep's layer (M6 W13b): the layer that weighs most in its square, each corner's base and overlay by the
/// corner's bilinear weight and the blend, the least index winning a tie, on the tile of the cell under it and
/// none off the tiles; a cell's −X −Z corner at its coordinate times its size, on both cooks' spacings.
#[test]
fn ground_layers_name_the_layer_that_weighs_most_under_a_point() {
    // Cell (0, 0): meadow (0); its +X half from i = 4 rock (2). Cell (-1, 0), west of it: path (1) under a 3/4
    // blend of rock.
    let mut meadow = TileFile::filled(9, Control { base: 0, ..Control::default() }, [255; 4], 0, [0, 0]);
    for j in 0..9 {
        for i in 4..9 {
            meadow.control[(j * 9 + i) as usize] = Control { base: 2, ..Control::default() }.pack();
        }
    }
    let path = TileFile::filled(
        9,
        Control { base: 1, overlay: 2, blend: 191, ..Control::default() },
        [255; 4],
        0,
        [0, 0],
    );
    let tiles = [
        TerrainTile::of(CellCoord { x: 0, z: 0 }, meadow.clone(), 1, [0.0, 10.0], None),
        TerrainTile::of(CellCoord { x: -1, z: 0 }, path, 1, [0.0, 10.0], None),
    ];
    let bytes: Vec<_> = tiles.iter().map(|tile| tile.to_cooked().unwrap()).collect();
    let read: Vec<_> = bytes.iter().map(|bytes| TerrainTile::read(bytes).unwrap()).collect();
    let layers = GroundLayers::of_tiles(read.iter().copied()).unwrap();
    assert_eq!(layers.layer_at(1.2, 3.0), Some(0), "the meadow");
    assert_eq!(layers.layer_at(3.4, 3.0), Some(0), "the meadow's corners weigh 0.6");
    assert_eq!(layers.layer_at(3.6, 3.0), Some(2), "rock's weigh 0.6");
    assert_eq!(layers.layer_at(3.5, 3.0), Some(0), "a tie: the least index");
    assert_eq!(layers.layer_at(7.9, 7.9), Some(2), "rock to the cell's last sample");
    assert_eq!(layers.layer_at(-4.0, 2.0), Some(2), "rock's 3/4 over the path");
    assert_eq!(layers.layer_at(-4.0, 9.0), None, "off the tiles");
    assert_eq!(layers.layer_at(f32::NAN, 0.0), None);
    // The mobile cook's halved tile: rock still from its sample 2 (4 m) on.
    let halved = TerrainTile::of(CellCoord { x: 0, z: 0 }, halve(&meadow), MOBILE_STEP, [0.0, 10.0], None);
    let bytes = halved.to_cooked().unwrap();
    let mobile = GroundLayers::of_tiles([TerrainTile::read(&bytes).unwrap()]).unwrap();
    assert_eq!(mobile.layer_at(1.0, 1.0), Some(0));
    assert_eq!(mobile.layer_at(3.2, 1.0), Some(2), "rock's corner weighs 0.6 at 2 m");
    let mixed = GroundLayers::of_tiles([read[0], TerrainTile::read(&bytes).unwrap()]);
    assert!(mixed.is_err(), "two spacings");
    // What the ledger counts (M6 W13c): two bytes a sample a tile, and each tile's place in the list.
    let place = size_of::<([i32; 2], Vec<u16>)>() as u64;
    assert_eq!(layers.bytes(), 2 * (81 * 2 + place));
    assert_eq!(mobile.bytes(), 5 * 5 * 2 + place);
    assert_eq!(GroundLayers::default().bytes(), 0);

    // A live push paints the meadow's cell rock whole (M6 W14c): the layers take it, and refuse a cell they lack
    // or a map of another size.
    let mut pushed = layers.clone();
    let rock = [Control { base: 2, ..Control::default() }.pack() as u16; 81];
    assert!(pushed.lay_cell([0, 0], &rock));
    assert_eq!(pushed.layer_at(1.2, 3.0), Some(2), "rock where the meadow was");
    assert_eq!(pushed.layer_at(-4.0, 2.0), Some(2), "the path's cell as it was");
    assert!(!pushed.lay_cell([5, 5], &rock), "no such cell");
    assert!(!pushed.lay_cell([-1, 0], &rock[..25]), "another size");
    assert_eq!(pushed.layer_at(-7.5, 0.5), layers.layer_at(-7.5, 0.5));
}
