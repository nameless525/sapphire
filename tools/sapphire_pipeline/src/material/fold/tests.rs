use std::fs;

use sapphire_assets::character_maps::MaterialId;
use sapphire_assets::material::CharacterRegion;

use super::*;
use crate::import::image::ChannelLayout;
use crate::meta::SourceAsset;
use crate::sources::Sources;

/// A `width` × 1 control map, each texel `texel(x)`.
fn image(width: u32, texel: impl Fn(u32) -> [f32; 4]) -> SourceImage {
    SourceImage::new(width, 1, ChannelLayout::Rgba, (0..width).map(texel).collect()).unwrap()
}

fn encoded(id: u8) -> f32 {
    ilm::encode_material_id(MaterialId::new(id).unwrap())
}

fn byte(value: u8) -> f32 {
    f32::from(value) / 255.0
}

/// Three cells of a figure's kind: each region's R, G and B one byte, its ID in A.
fn cells() -> SourceImage {
    let cells = [[38, 128, 77], [0, 140, 128], [255, 191, 204]];
    image(6, |x| {
        let id = (x / 2) as u8;
        let [r, g, b] = cells[usize::from(id)].map(byte);
        [r, g, b, encoded(id)]
    })
}

fn material(regions: usize) -> AnimeCharacterMaterial {
    AnimeCharacterMaterial {
        control_map: Some(sapphire_assets::AssetId::from_text("31302265-bc9e-41db-88ee-099ad584a512")),
        regions: vec![CharacterRegion::default(); regions],
        ..AnimeCharacterMaterial::default()
    }
}

#[test]
fn the_half_step_tolerance_uses_the_lower_byte_across_a_rounding_boundary() {
    // Adjacent 16-bit samples that would otherwise cook to different bytes.
    let low = (100.0 * 257.0 + 128.0) / 65535.0;
    let high = low + 1.0 / 65535.0;
    assert_eq!([low, high].map(snapped), [byte(100), byte(101)]);
    let map = image(2, |x| [if x == 0 { high } else { low }, 0.0, 0.0, encoded(0)]);
    assert_eq!(fold(&map, 1), Ok(vec![Some([byte(100), 0.0, 0.0])]));
    let mut exact = material(1);
    exact.control_fold = false;
    assert_eq!(verdict(&exact, &map), Err(Kept::Asked));
}

#[test]
fn a_map_one_value_a_region_folds_to_what_it_draws() {
    let values = fold(&cells(), 3).expect("folds");
    assert_eq!(
        values,
        vec![
            Some([byte(38), byte(128), byte(77)]),
            Some([0.0, byte(140), byte(128)]),
            Some([1.0, byte(191), byte(204)])
        ]
    );
    // Within half an 8-bit step a channel is one value, snapped to the step the map cooks to.
    let near = image(2, |x| [byte(100) + x as f32 * SAME_VALUE * 0.9, 0.5, 0.5, encoded(0)]);
    assert_eq!(fold(&near, 1), Ok(vec![Some([byte(100), byte(128), byte(128)])]));

    // A region the map draws nowhere keeps the document's own values; the map is unbound.
    let mut authored = material(4);
    authored.regions[3].shadow_bias = 0.8;
    let folded = folded(&authored, &fold(&cells(), 4).unwrap());
    assert_eq!(folded.control_map, None);
    let region = |index: usize| {
        let region = &folded.regions[index];
        [region.specular_mask, region.shadow_bias, region.specular_threshold]
    };
    assert_eq!(region(0), [byte(38), byte(128), byte(77)]);
    assert_eq!(region(2), [1.0, byte(191), byte(204)]);
    assert_eq!(region(3), [1.0, 0.8, 0.5], "drawn nowhere");
    assert_eq!(folded.regions[0].shade_color, authored.regions[0].shade_color, "the rest as authored");
}

#[test]
fn a_region_is_the_shaders_the_ids_past_the_count_clamped_to_the_last() {
    // Two regions: IDs 1 and 2 both shade as region 1, so they fold only if they agree.
    assert_eq!(
        fold(&cells(), 2),
        Err(Kept::Varies(vec!["r".to_owned(), "g".to_owned(), "b".to_owned()])),
        "regions 1 and 2 of the map land on the material's last"
    );
    let alike = image(4, |x| [0.0, byte(140), byte(128), encoded(x.min(3) as u8)]);
    assert_eq!(fold(&alike, 2), Ok(vec![Some([0.0, byte(140), byte(128)]); 2]));
}

#[test]
fn a_channel_that_varies_within_a_region_keeps_the_map() {
    // The warrior's kind: G shades the bone's sockets darker down its cell.
    let gradient = image(4, |x| [0.25, 0.3 + x as f32 * 0.1, 0.5, encoded(0)]);
    assert_eq!(fold(&gradient, 1), Err(Kept::Varies(vec!["g".to_owned()])));
    let mut asked = material(3);
    assert!(verdict(&asked, &cells()).is_ok());
    asked.control_fold = false;
    assert_eq!(verdict(&asked, &cells()), Err(Kept::Asked), "the document keeps it");
}

#[test]
fn a_merge_group_folds_only_whole_and_alike() {
    let skin = image(2, |_| [byte(40), byte(128), byte(77), encoded(0)]);
    let top = image(4, |x| [byte(40), byte(128), byte(77), encoded(x as u8 / 2)]);
    let own = |control: &SourceImage, regions| verdict(&material(regions), control);
    // Region 0 alike in both, region 1 the top's alone.
    assert_eq!(
        together([("skin", own(&skin, 1)), ("top", own(&top, 2))]),
        Ok(vec![Some([byte(40), byte(128), byte(77)]); 2])
    );
    // Region 0 differs between them: one block can't hold both.
    assert_eq!(together([("skin", own(&skin, 1)), ("gear", own(&cells(), 3))]), Err(Kept::Differs(0)));
    // A member whose own map stays bound keeps the group's.
    let varies = image(2, |x| [0.25, 0.3 + x as f32 * 0.1, 0.5, encoded(0)]);
    assert_eq!(
        together([("skin", own(&skin, 1)), ("cloak", own(&varies, 1))]),
        Err(Kept::Member("cloak".to_owned()))
    );
}

/// Neither the warrior nor the look-dev heroine folds (M6 K4), so both cook as before but for the block's
/// appended values, and draw the same: the warrior's control map varies its shadow bias within a region, and
/// of the heroine's materials only her body's skin binds a map, whose shadow bias varies too.
#[test]
fn the_warrior_and_the_look_dev_heroine_keep_their_control_maps() {
    let content = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../content");
    let source = |relative: &str| {
        let path = content.join(relative);
        let meta = crate::meta::read(&crate::meta::sidecar_path(&path)).unwrap();
        SourceAsset { path, meta }
    };
    let document = |relative: &str| match crate::material::read(&fs::read(content.join(relative)).unwrap()) {
        Ok(sapphire_assets::material::AnyMaterialDocument::AnimeCharacter(document)) => document,
        other => panic!("{relative}: {other:?}"),
    };
    for (material, control) in [
        ("combat/enemy/warrior.material.ron", "combat/enemy/warrior.ilm.ron"),
        ("lookdev/character/materials/Body_00_SKIN.material.ron", "lookdev/character/body.ilm.ron"),
    ] {
        let (document, control) = (document(material), source(control));
        assert_eq!(document.control_map, Some(control.meta.id), "{material}");
        let image = source_image(HeldSource { asset: &control, files: &Sources::default() })
            .unwrap()
            .expect("an image");
        assert_eq!(verdict(&document, &image), Err(Kept::Varies(vec!["g".to_owned()])), "{material}");
    }
    let mut others = 0;
    for entry in fs::read_dir(content.join("lookdev/character/materials")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.ends_with(".material.ron") && name != "Body_00_SKIN.material.ron" {
            assert_eq!(document(&format!("lookdev/character/materials/{name}")).control_map, None, "{name}");
            others += 1;
        }
    }
    assert_eq!(others, 12, "the heroine's other materials");
}
