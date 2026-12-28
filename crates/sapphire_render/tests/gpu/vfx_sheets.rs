//! Painted sheets (M6 N4b): a library's effects atlas, a sprite that names a frame of it showing that layer in bands
//! and eroding by its alpha, a sprite that names none drawing to the byte as before, and the atlas let go with its
//! library. Run with `cargo test -p sapphire_render --test gpu vfx_sheets:: -- --ignored --test-threads=1`.
//!
//! The sheets are made here, every block of a layer one value and one coverage, so each pixel can be predicted:
//! BC5's two channels (the desktop cook's), and ASTC's void-extent blocks (the phones'), each where the device takes
//! it. The tests that aren't about the format load the one their device reads: a phone takes no BC.

use glam::Vec3;
use sapphire_assets::effect_sheet::{EffectSheet, LAYER_BYTES, LAYER_LEVELS, SheetTiming, sheet_format};
use sapphire_assets::material::AlignedVec;
use sapphire_assets::texture::AtlasTop;
use sapphire_render::{PipelineInventory, VfxAtlasId, VfxSheetFrame, VfxSprite, effect_atlas_layers};

use crate::vfx::{Frame, GREY, Harness, assert_near, dot, flat_settings, paths};

/// A layer's value and coverage, each 0 to 255.
type Layer = (u8, u8);

/// A 4×4 block of `layer` in the cook's format: BC5's red and green as two BC4 blocks whose ends are the value and
/// every index the first; ASTC's void-extent block of one LDR color, the value in RGB and the coverage in alpha.
fn block((value, coverage): Layer, mobile: bool) -> [u8; 16] {
    if mobile {
        let unorm16 = |byte: u8| u16::from(byte) * 257;
        let mut block = [0xFC, 0xFD, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0];
        for (channel, byte) in [value, value, value, coverage].into_iter().enumerate() {
            block[8 + 2 * channel..10 + 2 * channel].copy_from_slice(&unorm16(byte).to_le_bytes());
        }
        block
    } else {
        [value, value, 0, 0, 0, 0, 0, 0, coverage, coverage, 0, 0, 0, 0, 0, 0]
    }
}

/// A cooked sheet of `layers`, one frame each, over the life.
fn sheet(layers: &[Layer], mobile: bool) -> AlignedVec {
    let blocks_of_layer = (LAYER_BYTES / 16) as usize;
    let data = layers.iter().flat_map(|&layer| block(layer, mobile).repeat(blocks_of_layer)).collect();
    let frames = u32::try_from(layers.len()).expect("a test's sheet");
    EffectSheet {
        columns: frames,
        rows: 1,
        frames,
        timing: SheetTiming::Life,
        format: sheet_format(mobile).vk_format(),
        data,
    }
    .to_cooked()
    .expect("cooked")
}

/// Whether the harness's device samples the sheets of a cook: the phones' (`mobile`, ASTC) or the desktops' (BC5).
fn takes(harness: &Harness, mobile: bool) -> bool {
    let caps = harness.gpu.caps();
    if mobile { caps.texture_compression_astc } else { caps.texture_compression_bc }
}

/// The cook the harness's device reads, as `mobile`: the desktops' where it takes both, as Apple's do.
fn cook_for(harness: &Harness) -> bool {
    !takes(harness, false)
}

/// Loads `sheets` as one atlas, every level.
fn load(harness: &mut Harness, sheets: &[AlignedVec]) -> sapphire_render::EffectAtlas {
    let read: Vec<_> = sheets.iter().map(|bytes| EffectSheet::read(bytes).expect("a sheet")).collect();
    let gpu = harness.gpu.clone();
    harness.renderer.load_effect_atlas(&gpu, &read, AtlasTop::Whole).expect("an atlas")
}

/// A dot at the middle of the view showing `layer` of `atlas`, `alpha` as asked.
fn painted(atlas: VfxAtlasId, layer: u32, alpha: f32, color: Vec3) -> VfxSprite {
    VfxSprite {
        alpha,
        sheet: Some(VfxSheetFrame { atlas, layer }),
        ..dot(Vec3::new(0.0, 0.0, -4.0), 2.0, color)
    }
}

/// The layer table is the sheets' frames one after another, and the atlas holds what its layers cost.
#[test]
#[ignore = "needs a GPU"]
fn an_atlas_holds_its_sheets_layers_one_after_another() {
    let mut harness = Harness::new(flat_settings());
    let mobile = cook_for(&harness);
    let atlas = load(&mut harness, &[sheet(&[(0, 0); 3], mobile), sheet(&[(0, 0); 2], mobile)]);
    assert_eq!(atlas.layers, 5);
    assert_eq!(atlas.sheets.iter().map(|sheet| sheet.first_layer).collect::<Vec<_>>(), [0, 3]);
    assert_eq!(effect_atlas_layers(&[3, 2]), [0, 3]);
    assert_eq!(atlas.bytes, 5 * LAYER_BYTES);
    let gpu = harness.gpu.clone();
    let bytes = sheet(&[(0, 0); 2], mobile);
    let read = [EffectSheet::read(&bytes).expect("a sheet")];
    let half = harness.renderer.load_effect_atlas(&gpu, &read, AtlasTop::Half).expect("Mobile-Low's");
    assert_eq!(half.bytes, AtlasTop::Half.bytes(2), "from 128² down");
    assert_ne!(half.id, atlas.id);
    harness.render(|_| {});
    let stats = harness.renderer.stats().vfx;
    assert_eq!((stats.atlas_layers, stats.atlas_bytes), (7, atlas.bytes + half.bytes));
    assert_eq!(LAYER_LEVELS, 9);
}

/// A frame of `sprite` from `harness`, and one from `twin`.
fn both(harness: &mut Harness, twin: &mut Harness, sprite: VfxSprite) -> (Frame, Frame) {
    (
        harness.render(|packet| packet.vfx.sprites.push(sprite)),
        twin.render(|packet| packet.vfx.sprites.push(sprite)),
    )
}

/// With an atlas loaded, a frame whose sprites name no sheet (or one no atlas holds) draws to the byte as it did
/// with none, through the plain pipeline, on both paths.
#[test]
#[ignore = "needs a GPU"]
fn a_sprite_with_no_sheet_draws_to_the_byte_as_before() {
    for (path, settings) in paths() {
        // Each frame is held to a twin's with no atlas at the same frame, never to an earlier one of its own: on the
        // temporal path a frame is what the history made of those before it, which a software rasterizer's rounding
        // can carry a code from frame to frame (lavapipe's fourth frame did, 2026-12-07).
        let (mut harness, mut twin) = (Harness::new(settings), Harness::new(settings));
        let mobile = cook_for(&harness);
        let color = Vec3::new(0.6, 0.3, 0.1);
        let shape = dot(Vec3::new(0.0, 0.0, -4.0), 2.0, color);
        let (before, none) = both(&mut harness, &mut twin, shape);
        assert!(before.pixels == none.pixels, "{path}: before the atlas");
        let atlas = load(&mut harness, &[sheet(&[(255, 255)], mobile)]);
        let (after, none) = both(&mut harness, &mut twin, shape);
        assert!(after.pixels == none.pixels, "{path}: no sheet named");
        let elsewhere = painted(VfxAtlasId(atlas.id.0 + 7), 0, 1.0, color);
        let (unheld, none) = both(&mut harness, &mut twin, elsewhere);
        assert!(unheld.pixels == none.pixels, "{path}: an atlas nobody holds");
        let past = painted(atlas.id, 1, 1.0, color);
        let (outside, none) = both(&mut harness, &mut twin, past);
        assert!(outside.pixels == none.pixels, "{path}: a layer past the atlas's");
        let stats = harness.renderer.stats().vfx;
        assert_eq!(stats.textured_sprites, 0, "{path}");
        // The twin, through the same four frames, built the same pipelines: the plain ones alone (the mask's comes on
        // a frame of its own on the main pass's path).
        assert_eq!(stats.pipelines, twin.renderer.stats().vfx.pipelines, "{path}: no sheet having drawn");
    }
}

/// A painted sprite shows its own layer: its value lights it in three bands of its color, its coverage covers, and
/// its alpha erodes what covers less than `1 − alpha`; on both paths and in both cooks' formats.
#[test]
#[ignore = "needs a GPU"]
fn a_painted_sprite_shows_its_layer_in_bands_and_erodes_by_its_alpha() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        for mobile in [false, true] {
            if !takes(&harness, mobile) {
                let (format, cook) = if mobile { ("ASTC", "phones'") } else { ("BC", "desktops'") };
                eprintln!("{path}: the device takes no {format}; the {cook} cook is unproved here");
                continue;
            }
            // Layers: nothing, value 1 wholly covered, value ½ wholly, value 1 half covered.
            let layers = [(0, 0), (255, 255), (128, 255), (255, 128)];
            let atlas = load(&mut harness, &[sheet(&[(0, 0)], mobile), sheet(&layers, mobile)]);
            let first = atlas.sheets[1].first_layer;
            assert_eq!(first, 1);
            let color = Vec3::new(0.6, 0.3, 0.1);
            let middle = |harness: &mut Harness, layer: u32, alpha: f32| {
                let sprite = painted(atlas.id, first + layer, alpha, color);
                let frame = harness.render(|packet| packet.vfx.sprites.push(sprite));
                assert_eq!(harness.renderer.stats().vfx.textured_sprites, 1, "{path}");
                frame.middle()
            };
            let what = |layer: &str| format!("{path}, mobile {mobile}: {layer}");
            assert_near(middle(&mut harness, 0, 1.0), Vec3::splat(GREY), &what("no coverage"));
            assert_near(middle(&mut harness, 1, 1.0), Vec3::splat(GREY) + color, &what("the top band"));
            assert_near(
                middle(&mut harness, 2, 1.0),
                Vec3::splat(GREY) + color * 2.0 / 3.0,
                &what("the middle band"),
            );
            // Half covered: light by its coverage, until its alpha erodes it.
            assert_near(middle(&mut harness, 3, 1.0), Vec3::splat(GREY) + color * 0.5, &what("half covered"));
            assert_near(middle(&mut harness, 3, 0.3), Vec3::splat(GREY), &what("eroded"));
            // Wholly covered, eroding leaves it whole: a sheet's alpha cuts, never fades.
            assert_near(middle(&mut harness, 1, 0.3), Vec3::splat(GREY) + color, &what("not yet eroded"));
            assert!(harness.renderer.release_effect_atlas(atlas.id));
        }
    }
}

/// The atlas goes with its library: its bytes leave the counters, and its sprites show their shapes again, to the
/// byte; a second release is refused.
#[test]
#[ignore = "needs a GPU"]
fn an_atlas_let_go_leaves_its_sprites_their_shapes() {
    for (path, settings) in paths() {
        // Held to a twin that never loads one, frame for frame, as the test above is.
        let (mut harness, mut twin) = (Harness::new(settings), Harness::new(settings));
        let mobile = cook_for(&harness);
        let color = Vec3::new(0.2, 0.5, 0.3);
        let shape = dot(Vec3::new(0.0, 0.0, -4.0), 2.0, color);
        both(&mut harness, &mut twin, shape);
        let atlas = load(&mut harness, &[sheet(&[(255, 255)], mobile)]);
        let sprite = painted(atlas.id, 0, 1.0, color);
        let (shown, shaped) = both(&mut harness, &mut twin, sprite);
        assert!(shown.pixels != shaped.pixels, "{path}: the sheet shows");
        assert!(harness.renderer.release_effect_atlas(atlas.id), "{path}");
        assert!(!harness.renderer.release_effect_atlas(atlas.id), "{path}: let go once");
        let (after, shaped) = both(&mut harness, &mut twin, sprite);
        assert!(after.pixels == shaped.pixels, "{path}: its shape again");
        let stats = harness.renderer.stats().vfx;
        assert_eq!((stats.atlas_bytes, stats.atlas_layers, stats.textured_sprites), (0, 0, 0), "{path}");
    }
}

/// Two libraries' atlases in one frame: the first by name draws its painted sprites, the second's draw as their
/// shapes, and the frame counts them, so the wrong look is never silent.
#[test]
#[ignore = "needs a GPU"]
fn a_second_atlas_in_a_frame_draws_its_sprites_as_shapes_and_counts_them() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let mobile = cook_for(&harness);
        let first = load(&mut harness, &[sheet(&[(255, 255)], mobile)]);
        let second = load(&mut harness, &[sheet(&[(128, 255), (255, 255)], mobile)]);
        let near = |atlas, layer, x: f32| VfxSprite {
            position: Vec3::new(x, 0.0, -4.0),
            ..painted(atlas, layer, 1.0, Vec3::ONE)
        };
        harness.render(|packet| {
            packet.vfx.sprites.extend([
                near(first.id, 0, -1.0),
                near(second.id, 0, 1.0),
                near(second.id, 1, 1.5),
            ]);
        });
        let stats = harness.renderer.stats().vfx;
        assert_eq!((stats.textured_sprites, stats.sheets_as_shapes), (1, 2), "{path}");
        // A frame of the second's alone draws them painted.
        harness.render(|packet| packet.vfx.sprites.push(near(second.id, 0, 1.0)));
        let stats = harness.renderer.stats().vfx;
        assert_eq!((stats.textured_sprites, stats.sheets_as_shapes), (1, 0), "{path}");
    }
}

/// A tier change (M4 T3) carries the atlases to the new tier, at the levels they were loaded with, and its painted
/// sprites draw from them there: the main pass's path to after the resolve and back.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_carries_the_atlases() {
    let [(_, flat), (_, temporal)] = paths();
    let mut harness = Harness::new(flat);
    let mobile = cook_for(&harness);
    let atlas = load(&mut harness, &[sheet(&[(255, 255), (128, 255)], mobile)]);
    let shown = |harness: &mut Harness| {
        harness.render(|packet| packet.vfx.sprites.push(painted(atlas.id, 1, 1.0, Vec3::ONE)));
        harness.renderer.stats().vfx
    };
    let before = shown(&mut harness);
    assert_eq!((before.textured_sprites, before.atlas_layers, before.atlas_bytes), (1, 2, atlas.bytes));
    for settings in [temporal, flat] {
        harness.change_tier(settings);
        let after = shown(&mut harness);
        assert_eq!((after.textured_sprites, after.atlas_layers, after.atlas_bytes), (1, 2, atlas.bytes));
    }
    assert!(harness.renderer.release_effect_atlas(atlas.id), "still held after two changes");
}

/// A load that declares sheets builds the textured variant's two pipelines ahead, so a painted sprite's first frame
/// builds nothing; one that doesn't builds neither.
#[test]
#[ignore = "needs a GPU"]
fn a_load_with_sheets_builds_the_textured_variant_ahead() {
    for (path, settings) in paths() {
        let mut bare = Harness::new(settings);
        bare.renderer.prewarm(&PipelineInventory { effects: true, ..PipelineInventory::default() });
        assert_eq!(bare.renderer.stats().vfx.pipelines, 2, "{path}: the plain two");
        let mut declared = Harness::new(settings);
        let mobile = cook_for(&declared);
        declared.renderer.prewarm(&PipelineInventory {
            effects: true,
            effect_sheets: true,
            ..PipelineInventory::default()
        });
        assert_eq!(declared.renderer.stats().vfx.pipelines, 4, "{path}: and the textured two");
        let atlas = load(&mut declared, &[sheet(&[(255, 255)], mobile)]);
        let before = declared.renderer.stats().pipelines.first_use_builds;
        declared.render(|packet| packet.vfx.sprites.push(painted(atlas.id, 0, 1.0, Vec3::ONE)));
        assert_eq!(
            declared.renderer.stats().pipelines.first_use_builds,
            before,
            "{path}: nothing on the frame"
        );
        // A game that loads its atlas and then calls `prewarm_vfx`, as its doc says, gets the pair too.
        let mut game = Harness::new(settings);
        let atlas = load(&mut game, &[sheet(&[(255, 255)], mobile)]);
        game.renderer.prewarm_vfx();
        assert_eq!(game.renderer.stats().vfx.pipelines, 4, "{path}: prewarm_vfx with an atlas resident");
        let before = game.renderer.stats().pipelines.first_use_builds;
        game.render(|packet| packet.vfx.sprites.push(painted(atlas.id, 0, 1.0, Vec3::ONE)));
        assert_eq!(game.renderer.stats().pipelines.first_use_builds, before, "{path}: nothing on the frame");
        assert_eq!(game.renderer.stats().vfx.textured_sprites, 1, "{path}");
    }
}
