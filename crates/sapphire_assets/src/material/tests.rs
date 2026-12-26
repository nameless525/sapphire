use sapphire_serialize::{from_ron, to_ron};

use super::*;
use crate::character_maps::{eye_mask, layer_mask};
use crate::texture::Component;

const TEXTURE: &str = "7c4b0a9e-3f1d-4c2a-9b8e-5d6f7a8b9c0d";
const RAMP: &str = "0e1f2a3b-4c5d-4e6f-8a9b-0c1d2e3f4a5b";

fn id(text: &str) -> AssetId {
    text.parse().unwrap()
}

/// ASTC's two-channel swizzle.
const RA01: Swizzle = Swizzle([Component::R, Component::A, Component::Zero, Component::One]);

/// One document of every family, each binding at least one texture and setting fields away
/// from their defaults.
fn documents() -> Vec<AnyMaterialDocument> {
    let character = AnimeCharacterMaterial {
        surface: CharacterSurface::Hair(HairShading {
            mask_map: Some(id(TEXTURE)),
            highlight: HairHighlight {
                style: HighlightStyle::AngelRing,
                strength: 0.6,
                ..HairHighlight::default()
            },
            transmission: HairTransmission { strength: 0.5, sharpness: 6.0 },
        }),
        base_color_map: Some(id(TEXTURE)),
        alpha: AlphaMode::Mask { cutoff: 0.4 },
        diffuse: DiffuseMode::Ramp(RampDiffuse { map: id(RAMP), mix: 0.3 }),
        regions: vec![
            CharacterRegion { ramp_row: Some(2), night_ramp_row: Some(7), ..CharacterRegion::default() },
            CharacterRegion {
                shade_color: [0.9, 0.5, 0.4],
                gi: RegionGi { sphere: 1.0, skin: 0.75 },
                rim_strength: 0.5,
                rim_width: 1.5,
                rim_overlap: 0.0,
                ..CharacterRegion::default()
            },
        ],
        rim: Rim {
            width: 3.0,
            strength: 0.6,
            threshold: 0.05,
            fresnel: 0.8,
            light_gate: 0.25,
            back_light: 1.0,
        },
        matcap: Some(Matcap { map: id(TEXTURE), strength: 0.8, shadow_strength: 0.2 }),
        outline: Outline {
            curve: OutlineCurve { near: (0.25, 1.5), mid: 2.0, far: (12.0, 0.5), cutoff: 60.0 },
            model_scale: 0.6,
            flatten: 0.05,
            albedo: 0.75,
            lighting: 0.5,
            ..Outline::default()
        },
        ..AnimeCharacterMaterial::default()
    };
    let environment = EnvironmentMaterial {
        normal_map: Some(id(TEXTURE)),
        terminator: Terminator {
            growth: 0.002,
            band: Some(TerminatorBand { map: id(RAMP), strength: 0.5 }),
            ..Terminator::default()
        },
        wrap: 0.4,
        emission: [1.2, 0.6, 0.2],
        emission_steady: 0.25,
        ..EnvironmentMaterial::default()
    };
    let foliage =
        FoliageMaterial { mask_map: Some(id(TEXTURE)), canopy_occlusion: 0.7, ..FoliageMaterial::default() };
    let sky = SkyMaterial {
        stars: Stars { nebula: Some(id(TEXTURE)), ..Stars::default() },
        clouds: CloudLayer {
            map: Some(id(TEXTURE)),
            scale: 3.0,
            shading: CloudShading::Lit,
            ..CloudLayer::default()
        },
        ..SkyMaterial::default()
    };
    let fog = FogCardMaterial { map: Some(id(TEXTURE)), scroll: [0.01, 0.0], ..FogCardMaterial::default() };
    vec![
        AnyMaterialDocument::AnimeCharacter(character),
        AnyMaterialDocument::Environment(environment),
        AnyMaterialDocument::Foliage(foliage),
        AnyMaterialDocument::Sky(sky),
        AnyMaterialDocument::FogCard(fog),
        AnyMaterialDocument::Water(WaterMaterial {
            normal_map: Some(id(TEXTURE)),
            ..WaterMaterial::default()
        }),
    ]
}

/// `RA01` for every bound slot.
fn swizzles(document: &AnyMaterialDocument) -> Vec<Swizzle> {
    document
        .textures()
        .iter()
        .map(|texture| if texture.is_some() { RA01 } else { Swizzle::IDENTITY })
        .collect()
}

/// Each slot's field is named one for one (M6 T5): a slot added without its field fails here, not as an index in
/// a cook. Every family, each character surface, and every material in the content.
#[test]
fn every_texture_slot_has_its_field() {
    let mut all = documents();
    for surface in [
        CharacterSurface::Body,
        CharacterSurface::Face(FaceShading::new(id(TEXTURE))),
        CharacterSurface::Hair(HairShading::default()),
        CharacterSurface::Eye(EyeShading::default()),
    ] {
        all.push(AnyMaterialDocument::AnimeCharacter(AnimeCharacterMaterial {
            surface,
            ..Default::default()
        }));
    }
    let content = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
    let mut folders = vec![content];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.to_string_lossy().ends_with(".material.ron") {
                let text = std::fs::read_to_string(&path).unwrap();
                all.push(
                    AnyMaterialDocument::from_ron(&text).unwrap_or_else(|error| panic!("{path:?}: {error}")),
                );
            }
        }
    }
    assert!(all.len() > 100, "{}", all.len());
    for document in all {
        let (family, fields) = (document.family(), document.texture_fields());
        assert_eq!(fields.len(), family.texture_slots().len(), "{family}: {fields:?}");
        assert_eq!(fields.len(), document.textures().len(), "{family}");
        assert!(fields.iter().all(|field| !field.is_empty() && !field.contains(' ')), "{family}: {fields:?}");
    }
}

#[test]
fn every_family_round_trips_as_a_document() {
    let mut registry = TypeRegistry::new();
    register_types(&mut registry);
    for document in documents() {
        let text = document.to_ron().unwrap();
        let family = document.family();
        assert!(text.contains("type: \"sapphire::render::"), "{family}: {text}");
        assert_eq!(AnyMaterialDocument::from_ron(&text).unwrap(), document, "{family}");
        // Registered for loading by name, as hot reload and the editor load documents.
        let dynamic = sapphire_serialize::from_ron_dynamic(&registry, &text).unwrap();
        assert_eq!(dynamic.reflect_type_path(), text.split('"').nth(1).unwrap(), "{family}");
        assert_eq!(document.textures().len(), family.texture_slots().len(), "{family}");
    }
    let text = to_ron(&AnimeCharacterMaterial::default()).unwrap();
    assert_eq!(from_ron::<AnimeCharacterMaterial>(&text).unwrap(), AnimeCharacterMaterial::default());
}

#[test]
fn documents_may_leave_fields_out() {
    let text = format!(
        r#"(type: "sapphire::render::AnimeCharacterMaterial", version: 2, data: (
            base_color: (1.0, 0.5, 0.25, 1.0),
            base_color_map: "{TEXTURE}",
            diffuse: Bands((deep_threshold: -0.4)),
            regions: [(shade_color: (0.8, 0.4, 0.4), gi: (sphere: 1.0))],
            surface: Face((shadow_map: "{RAMP}")),
            outline: (width: 4.0),
        ))"#
    );
    let AnyMaterialDocument::AnimeCharacter(material) = AnyMaterialDocument::from_ron(&text).unwrap() else {
        panic!("an anime character material");
    };
    assert_eq!(material.base_color_map, Some(id(TEXTURE)), "`Some` may be left out");
    assert_eq!(material.diffuse, DiffuseMode::Bands(BandDiffuse { deep_threshold: Some(-0.4) }));
    assert_eq!(material.regions[0].outline_color, CharacterRegion::default().outline_color);
    assert_eq!(material.regions[0].gi, RegionGi { sphere: 1.0, skin: 0.0 }, "a face region's GI");
    assert_eq!(material.rim, Rim::default());
    assert_eq!(material.outline, Outline { width: 4.0, ..Outline::default() }, "outlines v2's settings too");
    let CharacterSurface::Face(face) = &material.surface else { panic!("a face") };
    assert_eq!(face, &FaceShading::new(id(RAMP)), "a face's settings may be left out too");
    assert_eq!((face.mask_map, face.expression_map, face.softness), (None, None, 0.02));
    assert_eq!((face.hair_shadow, face.through_hair), (HairShadow::default(), None));
    let region = material.regions[0];
    assert_eq!((region.rim_strength, region.rim_width, region.rim_overlap), (1.0, 1.0, 1.0));

    let empty = r#"(type: "sapphire::render::SkyMaterial", version: 1, data: ())"#;
    assert_eq!(
        AnyMaterialDocument::from_ron(empty).unwrap(),
        AnyMaterialDocument::Sky(SkyMaterial::default())
    );
}

/// The nebula's slot and the card clouds' shading (M1 X1 part 2e) reach the sky's block, and a
/// sky that uses neither writes its document as before them.
#[test]
fn the_sky_block_packs_its_nebula_and_lit_clouds() {
    let swizzles = [Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()];
    let painted = SkyMaterial::default();
    let text = to_ron(&painted).unwrap();
    assert!(!text.contains("nebula") && !text.contains("shading"), "{text}");
    assert_eq!(painted.gpu_params(&swizzles).modes[..2], [0, 0]);
    let lit = SkyMaterial {
        stars: Stars { nebula: Some(id(TEXTURE)), ..Stars::default() },
        clouds: CloudLayer { shading: CloudShading::Lit, ..CloudLayer::default() },
        ..SkyMaterial::default()
    };
    assert_eq!(SkyMaterial::TEXTURE_SLOTS[SkyMaterial::NEBULA].name, "nebula");
    let modes = lit.gpu_params(&swizzles).modes;
    assert_eq!(modes[..2], [1 << SkyMaterial::NEBULA, SkyParams::LIT_CLOUDS]);
    assert!(to_ron(&lit).unwrap().contains("shading: Lit"));
}

#[test]
fn documents_of_other_types_and_bad_ids_are_errors() {
    let other = r#"(type: "sapphire::input::InputBindings", version: 1, data: ())"#;
    let error = AnyMaterialDocument::from_ron(other).unwrap_err();
    assert!(matches!(error, DocumentError::WrongType { .. }), "{error}");
    let too_new = r#"(type: "sapphire::render::FogCardMaterial", version: 2, data: ())"#;
    assert!(matches!(AnyMaterialDocument::from_ron(too_new), Err(DocumentError::TooNew { .. })));
    let path = r#"(type: "sapphire::render::FogCardMaterial", version: 1, data: (map: "textures/fog.png"))"#;
    let error = AnyMaterialDocument::from_ron(path).unwrap_err();
    assert!(error.to_string().contains("asset ID"), "textures are referenced by ID, never path: {error}");
}

#[test]
fn validation_names_the_field() {
    let error = |document: AnyMaterialDocument| document.validate().unwrap_err().to_string();
    let character = |edit: fn(&mut AnimeCharacterMaterial)| {
        let mut material = AnimeCharacterMaterial::default();
        edit(&mut material);
        AnyMaterialDocument::AnimeCharacter(material)
    };
    assert!(error(character(|m| m.base_color[1] = f32::NAN)).starts_with("`base_color` "));
    assert!(error(character(|m| m.regions.clear())).starts_with("`regions` "));
    assert!(error(character(|m| m.regions = vec![CharacterRegion::default(); 9])).starts_with("`regions` "));
    assert!(
        error(character(|m| m.regions[0].outline_color = [-1.0; 3])).starts_with("`regions[0].outline_color")
    );
    assert!(error(character(|m| m.alpha = AlphaMode::Mask { cutoff: 2.0 })).starts_with("`alpha.cutoff"));
    assert!(
        error(character(|m| m.diffuse = DiffuseMode::Ramp(RampDiffuse { map: id(RAMP), mix: 1.5 })))
            .starts_with("`diffuse.mix")
    );
    assert!(error(character(|m| m.outline.width = -1.0)).starts_with("`outline.width"));
    assert!(error(character(|m| m.outline.curve.mid = 30.0)).starts_with("`outline.curve` "));
    assert!(error(character(|m| m.outline.curve.far.0 = f32::INFINITY)).starts_with("`outline.curve` "));
    assert!(error(character(|m| m.outline.curve.cutoff = 0.0)).starts_with("`outline.curve.cutoff"));
    assert!(error(character(|m| m.outline.curve.near.1 = -1.0)).starts_with("`outline.curve.near[1]`"));
    assert!(error(character(|m| m.outline.model_scale = f32::NAN)).starts_with("`outline.model_scale"));
    assert!(error(character(|m| m.outline.flatten = -0.1)).starts_with("`outline.flatten"));
    assert!(error(character(|m| m.outline.albedo = 1.5)).starts_with("`outline.albedo"));
    assert!(error(character(|m| m.outline.lighting = -0.5)).starts_with("`outline.lighting"));
    assert!(
        error(character(|m| m.regions[0].night_ramp_row = Some(16)))
            .starts_with("`regions[0].night_ramp_row")
    );
    assert!(error(character(|m| m.regions[0].gi.sphere = 1.5)).starts_with("`regions[0].gi.sphere"));
    assert!(error(character(|m| m.regions[0].gi.skin = f32::NAN)).starts_with("`regions[0].gi.skin"));
    let environment = EnvironmentMaterial { roughness_range: [0.6, 0.2], ..EnvironmentMaterial::default() };
    assert!(error(AnyMaterialDocument::Environment(environment)).starts_with("`roughness_range"));
    for steady in [-0.1, 1.5, f32::NAN] {
        let environment = EnvironmentMaterial { emission_steady: steady, ..EnvironmentMaterial::default() };
        assert!(error(AnyMaterialDocument::Environment(environment)).starts_with("`emission_steady"));
    }
    let foliage = FoliageMaterial { wrap: 3.0, ..FoliageMaterial::default() };
    assert!(error(AnyMaterialDocument::Foliage(foliage)).starts_with("`wrap"));
    let sky = SkyMaterial { sun: Disc { size: f32::INFINITY, softness: 0.1 }, ..SkyMaterial::default() };
    assert!(error(AnyMaterialDocument::Sky(sky)).starts_with("`sun.size"));
    let lit = CloudLayer { shading: CloudShading::Lit, ..CloudLayer::default() };
    let sky = SkyMaterial { cirrus: lit, ..SkyMaterial::default() };
    assert!(error(AnyMaterialDocument::Sky(sky)).starts_with("`cirrus.shading"), "the cirrus is painted");
    let fog = FogCardMaterial { camera_fade: [3.0, 1.0], ..FogCardMaterial::default() };
    assert!(error(AnyMaterialDocument::FogCard(fog)).starts_with("`camera_fade"));
    // Cooking validates too.
    let invalid = character(|m| m.light_split.softness = -0.1);
    assert!(matches!(invalid.cook(&swizzles(&invalid)), Err(MaterialError::Invalid { .. })));
}

#[test]
fn cooked_materials_round_trip_and_are_read_in_place() {
    for document in documents() {
        let family = document.family();
        let material = document.cook(&swizzles(&document)).unwrap();
        assert_eq!((material.family, material.params.len()), (family, family.params_size()));
        let bytes = material.to_cooked().unwrap();
        assert_eq!(&bytes[..4], b"SPCK");
        let archived = Material::read(&bytes).unwrap();
        assert_eq!(archived.family, family);
        assert_eq!(archived.params(), &material.params[..]);
        for (binding, texture) in archived.textures.iter().zip(document.textures()) {
            assert_eq!(binding.texture(), texture, "{family}");
            let expected = if texture.is_some() { RA01 } else { Swizzle::IDENTITY };
            assert_eq!(binding.swizzle(), expected, "{family}");
        }
        assert_eq!(Material::from_cooked(&bytes).unwrap(), material);
        // Deterministic: the same document cooks to the same bytes.
        let again = document.cook(&swizzles(&document)).unwrap().to_cooked().unwrap();
        assert!(again.as_slice() == bytes.as_slice(), "{family}");
    }
}

#[test]
fn unbound_slots_take_the_identity_swizzle() {
    let document = AnyMaterialDocument::FogCard(FogCardMaterial::default());
    let material = document.cook(&[RA01]).unwrap();
    assert_eq!(material.textures, [TextureBinding::UNBOUND]);
    let params: FogCardParams = bytemuck::pod_read_unaligned(&material.params);
    assert_eq!(params.swizzles[0], 0x688);
    assert_eq!(params.modes[0], 0, "no slot is bound");
    assert!(matches!(document.cook(&[]), Err(MaterialError::SlotCount { expected: 1, found: 0, .. })));
}

#[test]
fn cooked_materials_that_break_the_format_are_rejected() {
    let document = &documents()[0];
    let good = document.cook(&swizzles(document)).unwrap();
    let check = |edit: fn(&mut Material), expected: fn(&MaterialError) -> bool| {
        let mut material = good.clone();
        edit(&mut material);
        let error = Material::read(&material.to_cooked().unwrap()).unwrap_err();
        assert!(expected(&error), "{error}");
    };
    check(|m| m.params.push(0), |e| matches!(e, MaterialError::ParamsSize { found: 1873, .. }));
    check(
        |m| m.family = MaterialFamily::Sky,
        |e| matches!(e, MaterialError::ParamsSize { expected: 96, .. }),
    );
    check(|m| m.textures.pop().map_or((), drop), |e| matches!(e, MaterialError::SlotCount { found: 7, .. }));
    check(
        |m| m.textures[0].swizzle = *b"rgbx",
        |e| matches!(e, MaterialError::InvalidSwizzle { slot: 0, .. }),
    );
    check(
        |m| m.textures[2].swizzle = *b"ra01",
        |e| matches!(e, MaterialError::UnboundSwizzle { slot: 2, .. }),
    );
    check(|m| m.flags = 1 << 20, |e| matches!(e, MaterialError::UnknownFlags(_)));
    // The block itself: finite floats, and the bindings' bound slots and swizzles.
    check(
        |m| m.params[..4].copy_from_slice(&f32::NAN.to_le_bytes()),
        |e| matches!(e, MaterialError::NonFinite),
    );
    check(
        |m| m.textures[0] = TextureBinding::UNBOUND,
        |e| matches!(e, MaterialError::BlockMismatch("bound slots")),
    );
    check(|m| m.textures[0].swizzle = *b"rgba", |e| matches!(e, MaterialError::BlockMismatch("swizzles")));

    // bytecheck rejects an archive no material could have written: an unknown family.
    // rkyv puts the root at the end, and `family` is its first field.
    let mut bytes = good.to_cooked().unwrap();
    let at = bytes.len() - size_of::<ArchivedMaterial>();
    assert_eq!(bytes[at], MaterialFamily::AnimeCharacter as u8);
    bytes[at] = 9;
    assert!(matches!(Material::read(&bytes), Err(MaterialError::Cooked(_))));
    // A mesh is not a material.
    assert!(matches!(Material::read(&[0; 64]), Err(MaterialError::Cooked(_))));
}

#[test]
fn swizzles_pack_two_slots_to_a_word() {
    assert_eq!(swizzle_code(Swizzle::IDENTITY), 0x688);
    // r a 0 1: 0 | 3 << 3 | 4 << 6 | 5 << 9.
    assert_eq!(swizzle_code(RA01), 3 << 3 | 4 << 6 | 5 << 9);
    let words = pack_swizzles(&[Swizzle::IDENTITY, RA01, RA01]);
    assert_eq!(words, [0x688 | swizzle_code(RA01) << SWIZZLE_BITS, swizzle_code(RA01), 0, 0]);
}

#[test]
fn gpu_blocks_have_their_documented_sizes() {
    let sizes = MaterialFamily::ALL.map(MaterialFamily::params_size);
    assert_eq!(sizes, [1872, 144, 224, 96, 80, 384, 224]);
    assert!(sizes.iter().all(|size| size % 16 == 0), "WGSL storage arrays stride by 16");
    assert_eq!(size_of::<AnimeCharacterRegion>(), 96);
    for family in MaterialFamily::ALL {
        assert!(family.texture_slots().len() <= 8, "{family}: at most 8 slots fit the swizzle words");
        assert_eq!(MaterialFamily::ALL[family.index()], family);
    }
}

#[test]
fn the_anime_character_block_carries_every_field() {
    let AnyMaterialDocument::AnimeCharacter(document) = &documents()[0] else { unreachable!() };
    let material = Material::from_document(document, &swizzles(&documents()[0])).unwrap();
    let params: AnimeCharacterParams = bytemuck::pod_read_unaligned(&material.params);
    let bound = 1 << AnimeCharacterMaterial::BASE_COLOR
        | 1 << AnimeCharacterMaterial::RAMP
        | 1 << AnimeCharacterMaterial::SURFACE_MASK
        | 1 << AnimeCharacterMaterial::MATCAP;
    // The matcap's regions take it as MToon does by default: its layer is on (M1 C7).
    let flags = bound
        | AnimeCharacterParams::FLAG_RAMP
        | AnimeCharacterParams::FLAG_ALPHA_TEST
        | AnimeCharacterParams::FLAG_MATCAP;
    assert_eq!(
        params.modes,
        [flags, 2, AnimeCharacterParams::SURFACE_HAIR, AnimeCharacterParams::HIGHLIGHT_ANGEL_RING << 8]
    );
    assert_eq!(params.split, [0.0, 0.02, 0.0, 0.4]);
    assert_eq!(params.edges, [3.0, 0.6, 5.5, 0.0], "the rim's width in pixels and strength");
    assert_eq!(params.terms, [0.3, 0.05, 0.8, 0.2]);
    assert_eq!(params.surface[0], 0.6);
    assert_eq!((params.regions[0].shade[3], params.regions[0].deep_shade[3]), (2.0, 7.0), "ramp rows");
    // Region 1 keeps A7's rows for material ID 1: day row 1, night row 9.
    assert_eq!(params.regions[1].shade, [0.9, 0.5, 0.4, 1.0]);
    assert_eq!(params.regions[1].deep_shade[3], 9.0);
    // The GI weights ride in the subsurface and rim vectors' fourth components.
    assert_eq!((params.regions[1].subsurface[3], params.regions[1].rim[3]), (1.0, 0.75), "GI weights");
    assert_eq!((params.regions[0].subsurface[3], params.regions[0].rim[3]), (0.0, 0.0), "none by default");
    assert_eq!(params.regions[2], AnimeCharacterRegion::default(), "unused regions stay zero");
    // Outlines v2's settings follow the regions.
    assert_eq!(params.outline_curve, [0.25, 2.0, 12.0, 60.0]);
    assert_eq!(params.outline_shape, [1.5, 0.5, 0.6, 0.05]);
    assert_eq!(params.outline_color, [0.75, 0.5, 0.0, 0.0]);
    assert_eq!(std::mem::offset_of!(AnimeCharacterParams, outline_curve), 128 + 8 * 96);
    // C5's settings follow the outline's; a hair material has no hair shadow or eyes through it.
    assert_eq!(params.rim, [0.05, 0.8, 0.25, 1.0]);
    assert_eq!((params.hair_shadow, params.through_hair), ([0.0; 4], [0.0; 4]));
    assert_eq!(params.rim_regions[0], [1.0, 1.0, 1.0, 0.0], "a region's rim by default");
    assert_eq!(params.rim_regions[1], [0.5, 1.5, 0.0, 0.0]);
    assert_eq!(params.rim_regions[2], [0.0; 4], "unused regions stay zero");
    assert_eq!(std::mem::offset_of!(AnimeCharacterParams, rim), 128 + 8 * 96 + 3 * 16);
    assert_eq!(std::mem::offset_of!(AnimeCharacterParams, rim_regions), 128 + 8 * 96 + 6 * 16);
    assert_eq!(params.swizzles[0] & 0xfff, swizzle_code(RA01), "slot 0 is bound");
    assert_eq!(params.swizzles[0] >> SWIZZLE_BITS, 0x688, "slot 1 is not");
    // Its regions' highlight colors turn the layers on (M1 C7).
    let expected =
        MaterialFlags::ALPHA_TEST | MaterialFlags::OUTLINE | MaterialFlags::HAIR | MaterialFlags::LAYERS;
    assert_eq!(material.material_flags(), expected);
    assert!(expected.contains(MaterialFlags::HAIR) && !expected.contains(MaterialFlags::FACE));
}

#[test]
fn the_outline_curve_holds_world_width_outside_its_two_segments() {
    let curve = OutlineCurve { near: (0.5, 1.6), mid: 3.0, far: (20.0, 0.4), cutoff: 80.0 };
    let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
    // The knots, and halfway along each segment.
    assert!(close(curve.scale(0.5), 1.6) && close(curve.scale(3.0), 1.0) && close(curve.scale(20.0), 0.4));
    assert!(close(curve.scale(1.75), 1.3) && close(curve.scale(11.5), 0.7));
    // Outside them the width in the world holds: pixels × distance is constant.
    assert!(close(curve.scale(0.25) * 0.25, 1.6 * 0.5) && close(curve.scale(0.05) * 0.05, 0.8));
    assert!(close(curve.scale(40.0) * 40.0, 0.4 * 20.0) && close(curve.scale(75.0) * 75.0, 8.0));
    // The cutoff's fade over its last quarter.
    assert_eq!(
        (curve.fade(10.0), curve.fade(60.0), curve.fade(80.0), curve.fade(500.0)),
        (1.0, 1.0, 0.0, 0.0)
    );
    assert!(close(curve.fade(70.0), 0.5));
    // Empty segments: a pixel width kept close up with `near` at 0, a world width everywhere
    // with all three equal (MToon's world-space outlines).
    let pixels = OutlineCurve { near: (0.0, 1.0), ..curve };
    assert!(close(pixels.scale(0.01), 1.0) && close(pixels.scale(0.0), 1.0));
    let world = OutlineCurve { near: (2.0, 1.0), mid: 2.0, far: (2.0, 1.0), cutoff: 80.0 };
    for distance in [0.25, 1.0, 2.0, 7.0, 60.0] {
        assert!(close(world.scale(distance) * distance, 2.0), "{distance}");
    }
    // The default keeps C1's constant pixel width from half a meter to the mid distance, where
    // the sandbox's character stands.
    let default = OutlineCurve::default();
    assert!([0.5, 1.0, 2.5, 3.0].iter().all(|&d| close(default.scale(d), 1.0)));
    assert!(default.scale(10.0) < 1.0 && default.scale(40.0) < default.scale(20.0));
}

#[test]
fn face_materials_bind_their_maps_and_pack_their_settings() {
    let face = FaceShading {
        mask_map: Some(id(TEXTURE)),
        expression_map: Some(id(TEXTURE)),
        softness: 0.03,
        nose_line: 0.5,
        highlight: 0.25,
        highlight_reveal: 0.1,
        blush_color: [1.0, 0.5, 0.6],
        hair_shadow: HairShadow { distance: 0.02, strength: 0.75, softness: 0.01 },
        through_hair: Some(ThroughHair { opacity: 0.6, fade_yaw: 60.0, fade_pitch: 90.0, distance: 0.1 }),
        ..FaceShading::new(id(RAMP))
    };
    let document =
        AnimeCharacterMaterial { surface: CharacterSurface::Face(face.clone()), ..Default::default() };
    let textures = document.textures();
    assert_eq!(textures[AnimeCharacterMaterial::FACE_SHADOW], Some(id(RAMP)));
    assert_eq!(textures[AnimeCharacterMaterial::SURFACE_MASK], Some(id(TEXTURE)));
    assert_eq!(textures[AnimeCharacterMaterial::EXPRESSION], Some(id(TEXTURE)));
    assert_eq!(
        AnimeCharacterMaterial::TEXTURE_SLOTS[AnimeCharacterMaterial::EXPRESSION].usage,
        TextureUsage::Mask
    );
    let any = AnyMaterialDocument::AnimeCharacter(document.clone());
    let material = Material::from_document(&document, &swizzles(&any)).unwrap();
    let params: AnimeCharacterParams = bytemuck::pod_read_unaligned(&material.params);
    assert_eq!(params.modes[2], AnimeCharacterParams::SURFACE_FACE);
    assert_eq!(params.surface, [0.03, 0.5, 0.25, 0.1]);
    assert_eq!(params.surface_color, [1.0, 0.5, 0.6, 0.0]);
    let bound = 1 << AnimeCharacterMaterial::FACE_SHADOW
        | 1 << AnimeCharacterMaterial::SURFACE_MASK
        | 1 << AnimeCharacterMaterial::EXPRESSION;
    assert_eq!(params.modes[0], bound);
    assert_eq!(params.swizzles[3] >> SWIZZLE_BITS, swizzle_code(RA01), "slot 7, the expression map's");
    assert!(material.material_flags().contains(MaterialFlags::FACE | MaterialFlags::THROUGH_HAIR));
    assert_eq!(params.hair_shadow, [0.02, 0.75, 0.01, 0.0]);
    // A block edited after packing, through a copy out of the archive, as the sandbox derives
    // softened faces.
    let cooked = material.to_cooked().unwrap();
    let mut copy = Material::read(&cooked).unwrap().to_material().unwrap();
    assert_eq!(copy, material);
    assert!(copy.edit_anime_character(|params| params.hair_shadow[2] = 0.05));
    let edited: AnimeCharacterParams = bytemuck::pod_read_unaligned(&copy.params);
    assert_eq!(edited, AnimeCharacterParams { hair_shadow: [0.02, 0.75, 0.05, 0.0], ..params });
    let mut other = Material { family: MaterialFamily::Environment, ..copy.clone() };
    assert!(!other.edit_anime_character(|params| params.hair_shadow[2] = 1.0), "another family");
    assert_eq!(other.params, copy.params, "left as it was");
    let [opacity, yaw, pitch, distance] = params.through_hair;
    assert_eq!((opacity, distance), (0.6, 0.1));
    assert!((yaw - 0.5).abs() < 1e-6 && pitch.abs() < 1e-6, "the fades' cosines: {yaw}, {pitch}");

    // Eyes through hair needs the mask, whose B says which parts of a face draw through.
    let unmasked = FaceShading { mask_map: None, ..face };
    let document = AnimeCharacterMaterial { surface: CharacterSurface::Face(unmasked), ..Default::default() };
    assert!(!document.flags().contains(MaterialFlags::THROUGH_HAIR));
    assert!(document.validate().unwrap_err().to_string().starts_with("`surface.mask_map"));
    let transparent = AnimeCharacterMaterial { alpha: AlphaMode::Blend, ..document };
    transparent.validate().unwrap();
    // An eye draws all of itself through, unless its opacity is 0.
    let eye = |opacity| AnimeCharacterMaterial {
        surface: CharacterSurface::Eye(EyeShading {
            through_hair: Some(ThroughHair { opacity, ..ThroughHair::default() }),
            ..EyeShading::default()
        }),
        ..Default::default()
    };
    assert_eq!(eye(0.5).flags(), MaterialFlags::OUTLINE | MaterialFlags::EYE | MaterialFlags::THROUGH_HAIR);
    assert!(!eye(0.0).flags().contains(MaterialFlags::THROUGH_HAIR));
    let params = eye(0.5).gpu_params(&[Swizzle::IDENTITY; 8]);
    assert_eq!((params.through_hair[0], params.hair_shadow), (0.5, [0.0; 4]));

    let invalid = |edit: fn(&mut FaceShading)| {
        let mut face = FaceShading::new(id(RAMP));
        edit(&mut face);
        let document = AnimeCharacterMaterial { surface: CharacterSurface::Face(face), ..Default::default() };
        document.validate().unwrap_err().to_string()
    };
    assert!(invalid(|f| f.nose_line = -0.1).starts_with("`surface.nose_line"));
    assert!(invalid(|f| f.highlight_reveal = f32::NAN).starts_with("`surface.highlight_reveal"));
    assert!(invalid(|f| f.blush_color = [2.0, -1.0, 0.0]).starts_with("`surface.blush_color"));
    assert!(invalid(|f| f.hair_shadow.strength = 1.5).starts_with("`surface.hair_shadow.strength"));
    assert!(invalid(|f| f.hair_shadow.distance = -0.1).starts_with("`surface.hair_shadow.distance"));
    assert!(invalid(|f| f.hair_shadow.softness = f32::NAN).starts_with("`surface.hair_shadow.softness"));
    let through = |edit: fn(&mut ThroughHair)| {
        let mut through = ThroughHair::default();
        edit(&mut through);
        invalid_through(through)
    };
    assert!(through(|t| t.opacity = 1.5).starts_with("`surface.through_hair.opacity"));
    assert!(through(|t| t.fade_yaw = 0.0).starts_with("`surface.through_hair.fade_yaw"));
    assert!(through(|t| t.fade_pitch = 200.0).starts_with("`surface.through_hair.fade_pitch"));
    assert!(through(|t| t.distance = f32::NAN).starts_with("`surface.through_hair.distance"));
}

fn invalid_through(through: ThroughHair) -> String {
    let face = FaceShading { through_hair: Some(through), ..FaceShading::new(id(RAMP)) };
    let document = AnimeCharacterMaterial { surface: CharacterSurface::Face(face), ..Default::default() };
    document.validate().unwrap_err().to_string()
}

#[test]
fn rims_and_regions_validate_their_ranges() {
    let invalid = |edit: fn(&mut AnimeCharacterMaterial)| {
        let mut document = AnimeCharacterMaterial::default();
        edit(&mut document);
        document.validate().unwrap_err().to_string()
    };
    assert!(invalid(|m| m.rim.width = -1.0).starts_with("`rim.width"));
    assert!(invalid(|m| m.rim.threshold = f32::INFINITY).starts_with("`rim.threshold"));
    assert!(invalid(|m| m.rim.fresnel = 1.5).starts_with("`rim.fresnel"));
    assert!(invalid(|m| m.rim.light_gate = -0.5).starts_with("`rim.light_gate"));
    assert!(invalid(|m| m.rim.back_light = 2.0).starts_with("`rim.back_light"));
    assert!(invalid(|m| m.regions[0].rim_strength = -1.0).starts_with("`regions[0].rim_strength"));
    assert!(invalid(|m| m.regions[0].rim_width = f32::NAN).starts_with("`regions[0].rim_width"));
    assert!(invalid(|m| m.regions[0].rim_overlap = 1.5).starts_with("`regions[0].rim_overlap"));
}

/// Version 1 documents (M1 A3 to C4) load: their rim's width, the share of N·V it covered,
/// becomes the Fresnel gate, and everything new takes its default.
#[test]
fn version_1_documents_upgrade() {
    let text = format!(
        r#"(type: "sapphire::render::AnimeCharacterMaterial", version: 1, data: (
            base_color: (1.0, 0.5, 0.25, 1.0),
            regions: [(shade_color: (0.8, 0.4, 0.4), rim_color: (1.0, 0.9, 0.8))],
            surface: Face((shadow_map: "{RAMP}", softness: 0.03)),
            rim: (width: 0.3, strength: 0.6),
            outline: (width: 4.0),
        ))"#
    );
    let AnyMaterialDocument::AnimeCharacter(material) = AnyMaterialDocument::from_ron(&text).unwrap() else {
        panic!("an anime character material");
    };
    assert_eq!(material.rim, Rim { fresnel: 0.3, strength: 0.6, ..Rim::default() });
    assert_eq!(material.base_color, [1.0, 0.5, 0.25, 1.0]);
    assert_eq!(material.regions[0].rim_color, [1.0, 0.9, 0.8]);
    assert_eq!(material.regions[0].rim_overlap, 1.0);
    assert_eq!(material.outline.width, 4.0);
    let CharacterSurface::Face(face) = &material.surface else { panic!("a face") };
    assert_eq!(face, &FaceShading { softness: 0.03, ..FaceShading::new(id(RAMP)) });

    // A version 1 document that leaves the rim out keeps version 1's default extent.
    let bare = r#"(type: "sapphire::render::AnimeCharacterMaterial", version: 1, data: ())"#;
    let AnyMaterialDocument::AnimeCharacter(material) = AnyMaterialDocument::from_ron(bare).unwrap() else {
        panic!("an anime character material");
    };
    assert_eq!(
        material,
        AnimeCharacterMaterial { rim: Rim { fresnel: 0.22, ..Rim::default() }, ..Default::default() }
    );
    // What's written is version 2.
    let written = AnyMaterialDocument::AnimeCharacter(material).to_ron().unwrap();
    assert!(written.contains("version: 2"), "{written}");
}

/// Eye layers (M1 C6): the layer and its settings pack into the block's eye fields, overlays
/// blend and the eye doesn't, and an eye document from before the layers cooks to the same
/// block it did.
#[test]
fn eye_layers_pack_their_settings_and_blend_over_the_eye() {
    let eye = |layer, alpha| AnimeCharacterMaterial {
        surface: CharacterSurface::Eye(EyeShading {
            layer,
            parallax: 0.002,
            iris: Some(IrisShape { center: [0.4, 0.55], radius: [0.3, 0.35] }),
            through_hair: Some(ThroughHair::default()),
            ..EyeShading::default()
        }),
        alpha,
        outline: Outline { width: 0.0, ..Outline::default() },
        ..Default::default()
    };
    let identity = [Swizzle::IDENTITY; 8];
    let params = eye(EyeLayer::Iris, AlphaMode::Blend).gpu_params(&identity);
    assert_eq!(params.surface, [0.002, 0.0, 0.0, 0.0]);
    assert_eq!(params.surface_color, [0.4, 0.55, 0.3, 0.35]);
    assert_eq!(AnimeCharacterParams::eye_layer(params.modes), AnimeCharacterParams::EYE_LAYER_IRIS);
    let motion = HighlightMotion { drift: 0.001, drift_rate: 0.5, sparkle: 0.25, sparkle_rate: 2.0 };
    let highlight = eye(EyeLayer::Highlight(motion), AlphaMode::Blend);
    let params = highlight.gpu_params(&identity);
    assert_eq!(params.surface_color, [0.001, 0.5, 0.25, 2.0], "a highlight's motion, not the iris");
    assert_eq!(params.modes[3], AnimeCharacterParams::EYE_LAYER_HIGHLIGHT << 16);
    // Overlays are transparent eyes that draw through hair over their eye; the eye isn't.
    assert_eq!(
        highlight.flags(),
        MaterialFlags::EYE | MaterialFlags::TRANSPARENT | MaterialFlags::THROUGH_HAIR
    );
    let shadow = eye(EyeLayer::Shadow, AlphaMode::Blend).gpu_params(&identity);
    assert_eq!((shadow.surface_color, AnimeCharacterParams::eye_layer(shadow.modes)), ([0.0; 4], 1));
    // Drawing order is the layers' order.
    let order =
        [EyeLayer::Eye, EyeLayer::Shadow, EyeLayer::Iris, EyeLayer::Highlight(motion)].map(EyeLayer::index);
    assert_eq!(order, [0, 1, 2, 3]);
    // Another surface reads as the eye itself, whatever its high bits hold.
    let hair = AnimeCharacterMaterial {
        surface: CharacterSurface::Hair(HairShading {
            highlight: HairHighlight { style: HighlightStyle::KajiyaKay, ..HairHighlight::default() },
            ..HairShading::default()
        }),
        ..Default::default()
    };
    let params = hair.gpu_params(&identity);
    assert_eq!((params.modes[3] >> 8, AnimeCharacterParams::eye_layer(params.modes)), (2, 0));

    // Hair's transmission (M1 C8) packs into the surface's and its color's w, and off packs
    // nothing, whatever its sharpness, so hair from before it packs as it did.
    assert_eq!((params.surface[3], params.surface_color[3]), (0.0, 0.0), "off by default");
    let transmitting = |transmission| AnimeCharacterMaterial {
        surface: CharacterSurface::Hair(HairShading { transmission, ..HairShading::default() }),
        ..Default::default()
    };
    let on = transmitting(HairTransmission { strength: 0.75, sharpness: 3.0 }).gpu_params(&identity);
    assert_eq!((on.surface[3], on.surface_color[3]), (0.75, 3.0));
    let off = transmitting(HairTransmission { strength: 0.0, sharpness: 3.0 }).gpu_params(&identity);
    assert_eq!((off.surface[3], off.surface_color[3]), (0.0, 0.0));
    let written = to_ron(&transmitting(HairTransmission::default())).unwrap();
    assert!(!written.contains("transmission"), "{written}");
    for (transmission, field) in [
        (HairTransmission { strength: -1.0, sharpness: 4.0 }, "surface.transmission.strength"),
        (HairTransmission { strength: 1.0, sharpness: 0.0 }, "surface.transmission.sharpness"),
        (HairTransmission { strength: 1.0, sharpness: f32::INFINITY }, "surface.transmission.sharpness"),
    ] {
        let error = transmitting(transmission).validate().unwrap_err().to_string();
        assert!(error.starts_with(&format!("`{field}`")), "{error}");
    }

    // An eye material from before C6 (the eye layer, no iris) packs as it did: nothing in the
    // eye's new fields, so its cooked block is unchanged.
    let before = AnimeCharacterMaterial {
        surface: CharacterSurface::Eye(EyeShading { parallax: 0.0, ..EyeShading::default() }),
        ..Default::default()
    };
    let params = before.gpu_params(&identity);
    assert_eq!((params.surface, params.surface_color, params.modes[3]), ([0.0; 4], [0.0; 4], 0));
    let text = r#"(type: "sapphire::render::AnimeCharacterMaterial", version: 2, data: (
        surface: Eye((mask_map: None, parallax: 0.0, through_hair: None)),
    ))"#;
    let AnyMaterialDocument::AnimeCharacter(read) = AnyMaterialDocument::from_ron(text).unwrap() else {
        panic!("an anime character material");
    };
    assert_eq!(read.surface, before.surface, "C5's eye documents read as the eye layer");

    // Overlays must blend and the eye mustn't; the iris needs a positive size and the depth
    // and motion can't be negative.
    let error = |material: AnimeCharacterMaterial| material.validate().unwrap_err().to_string();
    assert!(error(eye(EyeLayer::Iris, AlphaMode::Opaque)).starts_with("`alpha"));
    assert!(error(eye(EyeLayer::Eye, AlphaMode::Blend)).starts_with("`alpha"));
    assert!(eye(EyeLayer::Eye, AlphaMode::Mask { cutoff: 0.5 }).validate().is_ok());
    let edited = |edit: fn(&mut EyeShading)| {
        let mut material = eye(EyeLayer::Iris, AlphaMode::Blend);
        let CharacterSurface::Eye(shading) = &mut material.surface else { unreachable!() };
        edit(shading);
        error(material)
    };
    assert!(edited(|e| e.parallax = -0.001).starts_with("`surface.parallax"));
    assert!(
        edited(|e| e.iris = Some(IrisShape { radius: [0.0, 0.2], ..IrisShape::default() }))
            .starts_with("`surface.iris.radius")
    );
    assert!(
        edited(|e| e.iris = Some(IrisShape { center: [f32::NAN, 0.5], ..IrisShape::default() }))
            .starts_with("`surface.iris.center")
    );
    assert!(
        edited(|e| e.layer = EyeLayer::Highlight(HighlightMotion { sparkle: -1.0, ..Default::default() }))
            .starts_with("`surface.layer.sparkle")
    );
}

/// A body material wearing every layer (M1 C7): a layer mask, a highlight, a tinted grayscale
/// matcap channel multiplying the albedo, a reflective region, stockings with a weave, and a
/// breathing glow.
fn layered() -> AnimeCharacterMaterial {
    let metal_matcap =
        RegionMatcap { channel: MatcapChannel::G, blend: MatcapBlend::Multiply, color: [1.5, 1.2, 0.8] };
    AnimeCharacterMaterial {
        layer_mask: Some(id(TEXTURE)),
        matcap: Some(Matcap { map: id(RAMP), strength: 1.2, shadow_strength: 0.4 }),
        specular: Specular { model: SpecularModel::Ggx, softness: 0.02, albedo: 0.75 },
        regions: vec![
            CharacterRegion {
                specular_color: [0.5, 0.4, 0.3],
                specular_size: 0.25,
                matcap: metal_matcap,
                metallic: 0.95,
                roughness: 0.2,
                ..CharacterRegion::default()
            },
            CharacterRegion {
                matcap: RegionMatcap { channel: MatcapChannel::Off, ..RegionMatcap::default() },
                stocking: 0.8,
                emission: [2.0, 0.5, 0.25],
                ..CharacterRegion::default()
            },
        ],
        stockings: Stockings {
            color: [0.02, 0.01, 0.03],
            edge_opacity: 0.9,
            facing_opacity: 0.3,
            range: [0.2, 0.7],
            sheen: [0.3, 0.3, 0.35],
            sheen_sharpness: 6.0,
            direction: FabricDirection::U,
            weave_scale: 400.0,
            weave_strength: 0.4,
        },
        emission: Emission { period: 2.5, depth: 0.5, bloom: 0.75 },
        ..AnimeCharacterMaterial::default()
    }
}

#[test]
fn layers_pack_after_the_rim_settings_and_set_their_flags() {
    let document = layered();
    let swizzles = vec![Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let material = Material::from_document(&document, &swizzles).unwrap();
    let params: AnimeCharacterParams = bytemuck::pod_read_unaligned(&material.params);
    // A body binds the layer mask in the surface mask slot.
    let bound = 1 << AnimeCharacterMaterial::SURFACE_MASK | 1 << AnimeCharacterMaterial::MATCAP;
    assert_eq!(material.textures[AnimeCharacterMaterial::SURFACE_MASK].texture, Some(id(TEXTURE)));
    let layers = AnimeCharacterParams::FLAG_LAYERS & !AnimeCharacterParams::FLAG_GLASS;
    assert_eq!(params.modes[0], bound | layers, "every layer but glass");
    assert_eq!(params.modes[3], AnimeCharacterParams::SPECULAR_GGX);
    assert_eq!(params.terms[1], 0.02, "the highlight's softness");
    assert_eq!(params.layers, [0.75, 0.4, 0.5, 0.75], "albedo share, breaths a second, depth, bloom");
    assert_eq!(params.stocking_color, [0.02, 0.01, 0.03, 0.9]);
    assert_eq!(params.stocking_shape, [0.2, 0.7, 0.3, 400.0]);
    assert_eq!(params.stocking_sheen, [0.3, 0.3, 0.35, 6.0]);
    assert_eq!(params.stocking_weave, [0.4, 0.0, 0.0, 0.0], "fabric along u");
    let [metal, legs] = [params.layer_regions[0], params.layer_regions[1]];
    assert_eq!(metal.matcap, [1.5, 1.2, 0.8, 2.0], "channel G");
    assert_eq!(metal.surface, [0.95, 0.2, 0.0, 1.0], "metallic, roughness, no stockings, multiplying");
    assert_eq!(legs.matcap[3], -1.0, "no matcap");
    assert_eq!(legs.surface, [0.0, 0.3, 0.8, 0.0]);
    assert_eq!(legs.emission, [2.0, 0.5, 0.25, 0.0]);
    assert_eq!(params.layer_regions[2], CharacterLayerRegion::default(), "unused regions stay zero");
    assert_eq!(params.regions[0].specular, [0.5, 0.4, 0.3, 0.25]);
    // They follow C5's settings, so every earlier offset holds.
    let rim_regions = 128 + 8 * 96 + 6 * 16;
    assert_eq!(std::mem::offset_of!(AnimeCharacterParams, layers), rim_regions + 8 * 16);
    assert_eq!(std::mem::offset_of!(AnimeCharacterParams, layer_regions), rim_regions + 8 * 16 + 5 * 16);
    assert_eq!(size_of::<CharacterLayerRegion>(), 64);
    // M5 L11's dissolve follows the layer regions.
    let dissolve = rim_regions + 8 * 16 + 5 * 16 + 8 * 64;
    assert_eq!(std::mem::offset_of!(AnimeCharacterParams, dissolve), dissolve);
    assert_eq!(material.material_flags(), MaterialFlags::OUTLINE | MaterialFlags::LAYERS, "the layers' bit");
}

/// The regions' control values (M6 K4): a vector a region after the dissolve's, each region's highlight mask,
/// shadow bias and highlight threshold, by default the values the shader took without a map. Documents leave
/// the defaults out and read them where they're missing, and a material cooked before them is refused with
/// the way out.
#[test]
fn regions_carry_their_control_values_after_the_dissolve() {
    let offset = std::mem::offset_of!(AnimeCharacterParams, control_regions);
    assert_eq!(offset, std::mem::offset_of!(AnimeCharacterParams, dissolve) + 2 * 16, "after the dissolve's");
    assert_eq!(offset + 8 * 16, size_of::<AnimeCharacterParams>(), "last in the block");
    let swizzles = [Swizzle::IDENTITY; 8];
    let params = AnimeCharacterMaterial::default().gpu_params(&swizzles);
    assert_eq!(params.control_regions[0], [1.0, 0.5, 0.5, 0.0], "the shader's values without a map");
    assert_eq!(params.control_regions[1], [0.0; 4], "unused regions stay zero");
    let folded = CharacterRegion {
        specular_mask: 0.2,
        shadow_bias: 0.6,
        specular_threshold: 0.4,
        ..CharacterRegion::default()
    };
    let document = AnimeCharacterMaterial {
        regions: vec![CharacterRegion::default(), folded],
        ..AnimeCharacterMaterial::default()
    };
    let params = document.gpu_params(&swizzles);
    assert_eq!(params.control_regions[..3], [[1.0, 0.5, 0.5, 0.0], [0.2, 0.6, 0.4, 0.0], [0.0; 4]]);

    // Skin to the weather (M6 Z3) in the spare component: an unmerged material is one tile, skin where its
    // region says so or takes the GI's skin tint, and everywhere on a face; a merged body's tiles are its own.
    let says = CharacterRegion { wet_skin: true, ..CharacterRegion::default() };
    let tinted = CharacterRegion { gi: RegionGi { sphere: 0.0, skin: 1.0 }, ..CharacterRegion::default() };
    let mut skins = AnimeCharacterMaterial {
        regions: vec![CharacterRegion::default(), says, tinted],
        ..AnimeCharacterMaterial::default()
    };
    let packed = |material: &AnimeCharacterMaterial| {
        let params = material.gpu_params(&swizzles);
        (params.dissolve[2], [0, 1, 2, 3].map(|region| params.control_regions[region][3]))
    };
    assert_eq!(packed(&skins), (1.0, [0.0, 1.0, 1.0, 0.0]));
    assert_eq!(from_ron::<AnimeCharacterMaterial>(&to_ron(&skins).unwrap()).unwrap(), skins);
    skins.surface = CharacterSurface::Face(FaceShading::new(AssetId::from_bytes([1; 16])));
    assert_eq!(packed(&skins), (1.0, [1.0, 1.0, 1.0, 0.0]));
    skins.surface = CharacterSurface::Body;
    skins.merged_skin = Some(MergedSkin { grid: 2, tiles: [0b1001, 0, 0b10, 0, 0, 0, 0, 0] });
    assert_eq!(packed(&skins), (2.0, [9.0, 0.0, 2.0, 0.0]));
    assert!(!to_ron(&skins).unwrap().contains("merged_skin"), "the cook's, never a document's");
    skins.merged_skin = Some(MergedSkin { grid: 5, tiles: [1 << MergedSkin::MAX_TILES; 8] });
    assert!(
        skins.validate().unwrap_err().to_string().contains("merged_skin"),
        "a tile past the block's bits"
    );

    // The defaults aren't written, and a document without them reads them.
    let text = to_ron(&AnimeCharacterMaterial::default()).unwrap();
    for field in ["specular_mask", "shadow_bias", "specular_threshold", "control_fold", "wet_skin"] {
        assert!(!text.contains(field), "{field} in {text}");
    }
    let read: AnimeCharacterMaterial = from_ron(&text).unwrap();
    assert_eq!(read, AnimeCharacterMaterial::default());
    let opted_out = AnimeCharacterMaterial { control_fold: false, ..document.clone() };
    let text = to_ron(&opted_out).unwrap();
    assert!(text.contains("control_fold: false") && text.contains("shadow_bias: 0.6"), "{text}");
    assert_eq!(from_ron::<AnimeCharacterMaterial>(&text).unwrap(), opted_out);
    // Each is a fraction, as the map's channel was.
    let mut wide = document.clone();
    wide.regions[1].shadow_bias = 1.5;
    let error = wide.validate().unwrap_err().to_string();
    assert!(error.contains("regions[1].shadow_bias"), "{error}");

    // A material cooked before them holds a shorter block: stale, and the error says to recook it.
    let mut bytes = Material::from_document(&document, &swizzles).unwrap().to_cooked().unwrap();
    bytes[16] = 12;
    let error = Material::read(&bytes).unwrap_err();
    assert!(
        matches!(error, MaterialError::Cooked(CookedError::Stale { found: 12, current: Material::VERSION })),
        "{error}"
    );
    assert!(error.to_string().contains("recook it"), "{error}");
}

#[test]
fn each_layer_turns_on_alone_and_none_by_default() {
    let flags = |document: &AnimeCharacterMaterial| {
        document.gpu_params(&[Swizzle::IDENTITY; 8]).modes[0] & AnimeCharacterParams::FLAG_LAYERS
    };
    let with_region = |region: CharacterRegion| AnimeCharacterMaterial {
        regions: vec![region],
        ..AnimeCharacterMaterial::default()
    };
    // Materials from before the layers set none of their flags, whatever their stockings and
    // emission settings say, until a region takes them.
    assert_eq!(flags(&AnimeCharacterMaterial::default()), 0);
    let mut stockings = AnimeCharacterMaterial::default();
    stockings.stockings.weave_scale = 300.0;
    assert_eq!(flags(&stockings), 0);
    let region = CharacterRegion::default();
    let turned_on = [
        (CharacterRegion { specular_color: [0.1; 3], ..region }, AnimeCharacterParams::FLAG_SPECULAR),
        (CharacterRegion { metallic: 0.91, ..region }, AnimeCharacterParams::FLAG_REFLECTION),
        (CharacterRegion { stocking: 0.1, ..region }, AnimeCharacterParams::FLAG_STOCKINGS),
        (CharacterRegion { emission: [0.0, 0.0, 0.5], ..region }, AnimeCharacterParams::FLAG_EMISSION),
    ];
    for (region, flag) in turned_on {
        let document = with_region(region);
        assert_eq!(flags(&document), flag, "{region:?}");
        assert!(document.flags().contains(MaterialFlags::LAYERS), "the permutation bit: {region:?}");
    }
    assert!(!AnimeCharacterMaterial::default().flags().contains(MaterialFlags::LAYERS));
    // Metallic at the threshold doesn't reflect: only texels above it do.
    let at = with_region(CharacterRegion { metallic: layer_mask::REFLECTS, ..region });
    assert_eq!(flags(&at), 0);
    // The matcap needs a map, some strength and a region that takes it.
    let matcap = Matcap { map: id(TEXTURE), strength: 1.0, shadow_strength: 0.0 };
    let with = AnimeCharacterMaterial { matcap: Some(matcap), ..AnimeCharacterMaterial::default() };
    assert_eq!(flags(&with), AnimeCharacterParams::FLAG_MATCAP);
    let dark = AnimeCharacterMaterial { matcap: Some(Matcap { strength: 0.0, ..matcap }), ..with.clone() };
    assert_eq!(flags(&dark), 0);
    let off_region = CharacterRegion {
        matcap: RegionMatcap { channel: MatcapChannel::Off, ..RegionMatcap::default() },
        ..region
    };
    let off = AnimeCharacterMaterial { regions: vec![off_region], ..with };
    assert_eq!(flags(&off), 0);
}

#[test]
fn see_through_regions_and_glass_pack_their_shares_and_route_through_the_alpha_test() {
    let veil = CharacterRegion { opacity: 0.4, ..CharacterRegion::default() };
    let lens = CharacterRegion { opacity: 0.25, glass: 0.8, roughness: 0.05, ..CharacterRegion::default() };
    let document = AnimeCharacterMaterial {
        regions: vec![CharacterRegion::default(), veil, lens],
        ..AnimeCharacterMaterial::default()
    };
    assert!(document.validate().is_ok());
    let params = document.gpu_params(&[Swizzle::IDENTITY; 8]);
    let see_through = params.layer_regions.map(|region| region.see_through);
    assert_eq!(see_through[0], [0.0; 4], "an opaque region keeps every pixel");
    assert_eq!(see_through[1], [0.6, 0.0, 0.0, 0.0]);
    assert_eq!(see_through[2], [0.75, 0.8, 0.0, 0.0]);
    let flags = params.modes[0];
    assert_eq!(flags & AnimeCharacterParams::FLAG_LAYERS, AnimeCharacterParams::FLAG_GLASS);
    assert_ne!(flags & AnimeCharacterParams::FLAG_SEE_THROUGH, 0);
    assert_eq!(flags & AnimeCharacterParams::FLAG_ALPHA_TEST, 0, "the block's own alpha test stays off");
    let material_flags = document.flags();
    assert!(material_flags.contains(MaterialFlags::ALPHA_TEST | MaterialFlags::LAYERS), "{material_flags:?}");
    // Glass alone keeps every pixel: a layer, drawn opaque.
    let glass = AnimeCharacterMaterial {
        regions: vec![CharacterRegion { glass: 0.5, ..CharacterRegion::default() }],
        ..AnimeCharacterMaterial::default()
    };
    assert!(!glass.flags().contains(MaterialFlags::ALPHA_TEST));
    assert_eq!(
        glass.gpu_params(&[Swizzle::IDENTITY; 8]).modes[0] & AnimeCharacterParams::FLAG_SEE_THROUGH,
        0
    );
    // Glass reads the sky's reflection, so the renderer builds it.
    let swizzles = vec![Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    let reflects = |document: &AnimeCharacterMaterial| {
        let cooked = Material::from_document(document, &swizzles).unwrap().to_cooked().unwrap();
        Material::read(&cooked).unwrap().reads_reflection()
    };
    assert!(reflects(&glass));
    assert!(!reflects(&AnimeCharacterMaterial::default()));
}

#[test]
fn materials_without_the_new_settings_pack_and_write_as_before() {
    // M5 L11's fields are written only when set, so earlier documents round-trip unchanged and
    // their blocks hold zeros where the new settings would go, beside the default dissolve.
    let document = layered();
    let written = to_ron(&document).unwrap();
    for field in ["opacity:", "glass:", "dissolve:"] {
        let set = written.lines().any(|line| line.trim_start().starts_with(field));
        assert!(!set, "{field} in {written}");
    }
    let params = document.gpu_params(&[Swizzle::IDENTITY; 8]);
    assert!(params.layer_regions.iter().all(|region| region.see_through == [0.0; 4]));
    assert_eq!(
        params.modes[0] & (AnimeCharacterParams::FLAG_GLASS | AnimeCharacterParams::FLAG_SEE_THROUGH),
        0
    );
    assert_eq!(params.dissolve, [20.0, 0.08, 1.0, 0.0]);
    assert_eq!(params.dissolve_edge, [1.6, 0.8, 0.3, 0.0]);
    let dissolve = Dissolve { scale: 8.0, edge: 0.2, edge_color: [0.2, 0.6, 2.0] };
    let custom = AnimeCharacterMaterial { dissolve, ..document };
    let read: AnimeCharacterMaterial = from_ron(&to_ron(&custom).unwrap()).unwrap();
    assert_eq!(read.dissolve, dissolve);
    let params = custom.gpu_params(&[Swizzle::IDENTITY; 8]);
    assert_eq!((params.dissolve, params.dissolve_edge), ([8.0, 0.2, 1.0, 0.0], [0.2, 0.6, 2.0, 0.0]));
}

#[test]
fn an_outline_needs_positive_width_at_every_scale_in_at_least_one_region() {
    let mut material = layered();
    material.outline.model_scale = 0.0;
    assert!(!material.flags().contains(MaterialFlags::OUTLINE));
    material.outline.model_scale = 1.0;
    for region in &mut material.regions {
        region.outline_width = 0.0;
    }
    assert!(!material.flags().contains(MaterialFlags::OUTLINE));
    material.regions[1].outline_width = 0.5;
    assert!(material.flags().contains(MaterialFlags::OUTLINE));
}

#[test]
fn layers_validate_their_ranges() {
    let invalid = |edit: fn(&mut AnimeCharacterMaterial)| {
        let mut document = layered();
        edit(&mut document);
        document.validate().unwrap_err().to_string()
    };
    assert!(layered().validate().is_ok());
    assert!(invalid(|m| m.specular.softness = 1.5).starts_with("`specular.softness"));
    assert!(invalid(|m| m.regions[0].specular_size = 1.5).starts_with("`regions[0].specular_size"));
    assert!(invalid(|m| m.specular.model = SpecularModel::Blinn).starts_with("`regions[0].specular_size"));
    let mut boundary = layered();
    boundary.regions[0].specular_size = 1.0;
    boundary.specular.softness = 1.0;
    boundary.validate().unwrap();
    boundary.specular.model = SpecularModel::Blinn;
    boundary.validate().unwrap();
    assert!(invalid(|m| m.specular.albedo = 1.5).starts_with("`specular.albedo"));
    assert!(invalid(|m| m.regions[0].metallic = -0.1).starts_with("`regions[0].metallic"));
    assert!(invalid(|m| m.regions[0].roughness = 2.0).starts_with("`regions[0].roughness"));
    assert!(invalid(|m| m.regions[1].stocking = f32::NAN).starts_with("`regions[1].stocking"));
    assert!(invalid(|m| m.regions[1].emission = [-1.0, 0.0, 0.0]).starts_with("`regions[1].emission"));
    assert!(
        invalid(|m| m.regions[0].matcap.color = [f32::INFINITY; 3]).starts_with("`regions[0].matcap.color")
    );
    assert!(invalid(|m| m.stockings.range = [0.8, 0.2]).starts_with("`stockings.range"));
    assert!(invalid(|m| m.stockings.facing_opacity = 1.5).starts_with("`stockings.facing_opacity"));
    assert!(invalid(|m| m.stockings.sheen_sharpness = 0.5).starts_with("`stockings.sheen_sharpness"));
    assert!(invalid(|m| m.stockings.weave_scale = -1.0).starts_with("`stockings.weave_scale"));
    assert!(invalid(|m| m.emission.depth = 2.0).starts_with("`emission.depth"));
    assert!(invalid(|m| m.emission.period = -1.0).starts_with("`emission.period"));
    assert!(invalid(|m| m.emission.bloom = 1.5).starts_with("`emission.bloom"));
    // Faces, hair and eyes bind their own masks in the layer mask's slot.
    let face =
        |m: &mut AnimeCharacterMaterial| m.surface = CharacterSurface::Face(FaceShading::new(id(RAMP)));
    assert!(invalid(face).starts_with("`layer_mask"));
    // M5 L11: opacity and glass are shares, for bodies that don't blend; the dissolve's cells
    // and edge stay in range.
    assert!(invalid(|m| m.regions[0].opacity = 1.5).starts_with("`regions[0].opacity"));
    assert!(invalid(|m| m.regions[0].glass = -0.5).starts_with("`regions[0].glass"));
    assert!(
        invalid(|m| {
            m.regions[0].opacity = 0.5;
            m.alpha = AlphaMode::Blend;
        })
        .contains("sees through by its alpha")
    );
    assert!(
        invalid(|m| {
            m.layer_mask = None;
            m.regions[0].glass = 0.5;
            m.surface = CharacterSurface::Face(FaceShading::new(id(RAMP)));
        })
        .starts_with("`regions[0].glass")
    );
    assert!(
        invalid(|m| {
            m.layer_mask = None;
            m.regions[0].opacity = 0.5;
            m.surface = CharacterSurface::Face(FaceShading::new(id(RAMP)));
        })
        .starts_with("`regions[0].opacity")
    );
    assert!(invalid(|m| m.dissolve.scale = 0.0).starts_with("`dissolve.scale"));
    assert!(invalid(|m| m.dissolve.edge = 1.5).starts_with("`dissolve.edge"));
    assert!(invalid(|m| m.dissolve.edge_color = [f32::NAN; 3]).starts_with("`dissolve.edge_color"));
}

#[test]
fn layer_references_match_their_shapes() {
    // Both highlight models peak at 1 facing the half vector and fall off monotonically, GGX's
    // tail longer than a Blinn lobe of about its width.
    for (model, size) in [(SpecularModel::Blinn, 64.0), (SpecularModel::Ggx, 0.2)] {
        assert!((model.shape(1.0, size) - 1.0).abs() < 1e-6, "{model:?}");
        let samples: Vec<f32> = (0..=20).map(|i| model.shape(1.0 - i as f32 * 0.05, size)).collect();
        assert!(samples.windows(2).all(|pair| pair[1] <= pair[0]), "{model:?}: {samples:?}");
    }
    assert!(SpecularModel::Ggx.shape(0.8, 0.2) > SpecularModel::Blinn.shape(0.8, 64.0));
    let floor = SpecularModel::MIN_GGX_ROUGHNESS;
    assert_eq!(SpecularModel::Ggx.shape(0.9, 0.0), SpecularModel::Ggx.shape(0.9, floor));
    // The denier: the edge's opacity at and below the range, facing's at and above it.
    let stockings =
        Stockings { edge_opacity: 0.9, facing_opacity: 0.3, range: [0.2, 0.7], ..Stockings::default() };
    assert_eq!(stockings.opacity(0.0), 0.9);
    assert_eq!(stockings.opacity(1.0), 0.3);
    assert!((stockings.opacity(0.45) - 0.6).abs() < 1e-6, "halfway");
    // A breath: full at its top, dimmed by the depth half a period later, steady without one.
    let emission = Emission { period: 4.0, depth: 0.4, bloom: 1.0 };
    assert!((emission.level(0.0, 0.0) - 1.0).abs() < 1e-6);
    assert!((emission.level(2.0, 0.0) - 0.6).abs() < 1e-6);
    let shifted = emission.level(1.0, std::f32::consts::PI);
    assert!((shifted - emission.level(3.0, 0.0)).abs() < 1e-6, "the phase");
    assert_eq!(Emission { period: 0.0, ..emission }.level(1.7, 0.3), 1.0);
}

/// Rates on the shaders' clock pack as whole cycles per wrap (review RS-003): a breath, drift or
/// sparkle with a fraction of a cycle left over at the wrap would jump there every hour. Packing
/// moves a rate by at most half a step an hour, and leaves rates that divide the hour, every
/// shipped one among them, exactly as authored.
#[test]
fn rates_on_the_shaders_clock_pack_as_whole_cycles_an_hour() {
    let identity = [Swizzle::IDENTITY; 8];
    // How many cycles a packed rate completes in a wrap, and whether they're whole (as an `f32`,
    // a rate is good to a few ten-thousandths of a cycle an hour).
    let cycles = |rate: f32| f64::from(rate) * SHADER_TIME_PERIOD;
    let whole = |cycles: f64| (cycles - cycles.round()).abs() < 1e-3;
    let off = |packed: f32, rate: f32| f64::from((packed - rate).abs());
    let highlight = |motion| AnimeCharacterMaterial {
        surface: CharacterSurface::Eye(EyeShading {
            layer: EyeLayer::Highlight(motion),
            ..EyeShading::default()
        }),
        alpha: AlphaMode::Blend,
        ..AnimeCharacterMaterial::default()
    };
    for (drift_rate, sparkle_rate, field) in [(1e36, 0.4, "drift_rate"), (0.3, 1e36, "sparkle_rate")] {
        let motion = HighlightMotion { drift_rate, sparkle_rate, ..HighlightMotion::default() };
        assert!(highlight(motion).validate().unwrap_err().to_string().contains(field));
    }
    for rate in [0.37f32, 1.0 / 7.0, 1.0 / 11.0, 0.013, 2.71] {
        let emission = Emission { period: rate.recip(), ..Emission::default() };
        let material = AnimeCharacterMaterial { emission, ..AnimeCharacterMaterial::default() };
        let breaths = material.gpu_params(&identity).layers[1];
        assert_eq!(breaths, emission.breaths(), "the block holds what the shaders run");
        assert!(whole(cycles(breaths)), "{rate} breaths a second: {} an hour", cycles(breaths));
        assert!(off(breaths, rate) <= 1.0 / 7200.0 + 1e-7, "{rate}: {breaths}");

        let motion = HighlightMotion { drift: 0.001, drift_rate: rate, sparkle: 0.5, sparkle_rate: rate };
        let [_, drift_rate, _, sparkle_rate] = highlight(motion).gpu_params(&identity).surface_color;
        assert_eq!(drift_rate, eye_mask::drift_rate(rate));
        assert_eq!(sparkle_rate, eye_mask::sparkle_rate(rate));
        // Both of the drift's axes, the second turning 1.5 times as fast.
        let second = cycles(drift_rate) * f64::from(eye_mask::DRIFT_RATIO);
        assert!(
            whole(cycles(drift_rate)) && whole(second),
            "{rate} Hz drifts {} and {second}",
            cycles(drift_rate)
        );
        assert!(off(drift_rate, rate) <= 1.0 / 3600.0 + 1e-7, "{rate}: {drift_rate}");
        assert!(whole(cycles(sparkle_rate)), "{rate} sparkles a second: {}", cycles(sparkle_rate));
        assert!(off(sparkle_rate, rate) <= 1.0 / 7200.0 + 1e-7, "{rate}: {sparkle_rate}");
    }
    // The shipped rates (the look-dev eye's and the sample face's, the defaults) and periods.
    for rate in [0.25, 0.3, 0.35, 0.4, 0.5, 2.0] {
        assert_eq!((eye_mask::drift_rate(rate), eye_mask::sparkle_rate(rate)), (rate, rate));
    }
    for period in [2.5f32, 3.0, 4.0] {
        assert_eq!(Emission { period, ..Emission::default() }.breaths(), period.recip(), "{period} s");
    }
    // Under one breath in two hours rounds to none: steady, as without a period.
    assert_eq!(Emission { period: 9000.0, ..Emission::default() }.breaths(), 0.0);
    assert_eq!(Emission { period: 0.0, ..Emission::default() }.breaths(), 0.0);
}

#[test]
fn accepted_material_documents_have_representable_derived_gpu_values() {
    let mut foliage = FoliageMaterial::default();
    foliage.translucency.color = [f32::MAX, 0.0, 1.0];
    foliage.translucency.strength = 2.0;
    assert!(matches!(foliage.validate(), Err(MaterialError::Invalid { .. })));
    assert!(Material::from_document(&foliage, &[Swizzle::IDENTITY; 2]).is_err());
    foliage.translucency.strength = 1.0;
    let material = Material::from_document(&foliage, &[Swizzle::IDENTITY; 2]).expect("finite product");
    Material::read(&material.to_cooked().expect("serialize")).expect("accepted block roundtrips");

    let mut character = AnimeCharacterMaterial::default();
    for period in [f32::from_bits(1), f32::MIN_POSITIVE] {
        character.emission.period = period;
        assert!(matches!(character.validate(), Err(MaterialError::Invalid { .. })), "{period}");
        assert!(Material::from_document(&character, &[Swizzle::IDENTITY; 8]).is_err());
    }
    for period in [0.0, 0.001, 4.0, f32::MAX] {
        character.emission.period = period;
        let material = Material::from_document(&character, &[Swizzle::IDENTITY; 8]).expect("usable phase");
        Material::read(&material.to_cooked().expect("serialize")).expect("accepted block roundtrips");
        assert!(character.emission.level(3599.0, 0.0).is_finite());
    }
    let limit = (f64::from(std::f32::consts::TAU) * SHADER_TIME_PERIOD / f64::from(f32::MAX)) as f32;
    let mut accepted = 0;
    let mut rejected = 0;
    for bits in limit.to_bits() - 8..=limit.to_bits() + 8 {
        character.emission.period = f32::from_bits(bits);
        if character.validate().is_ok() {
            accepted += 1;
            for seconds in [0.0, 1.0, 3599.0, 3599.9998] {
                assert!(character.emission.level(seconds, 0.0).is_finite());
            }
        } else {
            rejected += 1;
        }
    }
    assert!(accepted > 0 && rejected > 0, "the representability boundary is exercised");
}

/// The CPU references of motion on the shaders' clock (`Emission::level`, the eye mask's
/// `highlight_drift` and `highlight_sparkle`) read the clock wrapped as shaders do, at the packed
/// rates, so across the wrap (an hour in, two, and just before 0) they follow the same motion on
/// an unwrapped clock, within what it covers in a few milliseconds (review RS-003).
#[test]
fn motion_references_cross_the_shaders_clock_wrap_continuously() {
    use std::f64::consts::TAU;

    use eye_mask::{
        DRIFT_RATIO, SPARKLE_SHARPNESS, drift_rate, highlight_drift, highlight_sparkle, phase, sparkle_rate,
    };
    for rate in [0.37f32, 1.0 / 7.0, 1.0 / 11.0] {
        let emission = Emission { period: rate.recip(), depth: 1.0, bloom: 1.0 };
        for instance in [0, 5] {
            let phase = phase(instance);
            // The motion at the packed rates, in `f64` on the unwrapped clock.
            let angle = |rate: f32, seconds: f64| TAU * f64::from(rate) * seconds + f64::from(phase);
            let breath = |s| 0.5 + 0.5 * angle(emission.breaths(), s).cos();
            let drift = |s| {
                let a = angle(drift_rate(rate), s);
                [a.sin(), (f64::from(DRIFT_RATIO) * a + 1.0).sin()]
            };
            let glint = |s| 1.0 + (0.5 + 0.5 * angle(sparkle_rate(rate), s).sin()).powi(SPARKLE_SHARPNESS);
            for seconds in [-0.001f32, 0.001, 3599.999, 3600.001, 7199.999, 7200.001] {
                let s = f64::from(seconds);
                let near = |cpu: f32, continuous: f64, what: &str| {
                    let gap = (f64::from(cpu) - continuous).abs();
                    assert!(gap < 0.01, "{what} at {seconds} s, {rate} Hz: {cpu}, continuously {continuous}");
                };
                near(emission.level(seconds, phase), breath(s), "the breath");
                let ([x, y], [cx, cy]) = (highlight_drift(1.0, rate, seconds, phase), drift(s));
                near(x, cx, "the drift's x");
                near(y, cy, "the drift's y");
                near(highlight_sparkle(1.0, rate, seconds, phase), glint(s), "the sparkle");
            }
        }
    }
}

/// Documents from before the layers (M1 C7) load unchanged and draw as they did: no layer flag,
/// and a body's surface mask slot unbound.
#[test]
fn documents_from_before_the_layers_take_none() {
    let text = r#"(type: "sapphire::render::AnimeCharacterMaterial", version: 2, data: (
        regions: [(shade_color: (0.8, 0.4, 0.4), specular_color: (0.0, 0.0, 0.0), specular_size: 32.0)],
        specular: (model: Blinn, softness: 0.05),
        matcap: None,
    ))"#;
    let AnyMaterialDocument::AnimeCharacter(material) = AnyMaterialDocument::from_ron(text).unwrap() else {
        panic!("an anime character material");
    };
    assert_eq!(material.layer_mask, None);
    assert_eq!((material.stockings, material.emission), (Stockings::default(), Emission::default()));
    assert_eq!(material.regions[0].matcap, RegionMatcap::default());
    let params = material.gpu_params(&[Swizzle::IDENTITY; 8]);
    assert_eq!(params.modes[0] & AnimeCharacterParams::FLAG_LAYERS, 0);
    assert_eq!(material.textures()[AnimeCharacterMaterial::SURFACE_MASK], None);
}

/// The share of an environment material's emission kept steady at every hour (M1 W1's keyed
/// emission) packs into the emission vector's alpha, which blocks cooked before it hold as 0, its
/// default; documents write it only when set, so those from before it read and write as they
/// did.
#[test]
fn environment_emission_keeps_its_steady_share_in_the_blocks_alpha() {
    let swizzles = [Swizzle::IDENTITY; EnvironmentMaterial::TEXTURE_SLOTS.len()];
    let lantern = EnvironmentMaterial { emission: [2.4, 1.4, 0.55], ..EnvironmentMaterial::default() };
    assert_eq!(lantern.gpu_params(&swizzles).emission, [2.4, 1.4, 0.55, 0.0], "all of it keyed");
    let sign = EnvironmentMaterial { emission_steady: 1.0, ..lantern.clone() };
    assert_eq!(sign.gpu_params(&swizzles).emission, [2.4, 1.4, 0.55, 1.0], "all of it steady");

    // A document without the field, as every one before it: read and written as it was.
    let written = to_ron(&lantern).unwrap();
    assert!(!written.contains("emission_steady"), "left out at its default: {written}");
    assert_eq!(from_ron::<EnvironmentMaterial>(&written).unwrap(), lantern);
    let text = to_ron(&sign).unwrap();
    assert!(text.contains("emission_steady: 1.0"), "{text}");
    assert_eq!(from_ron::<EnvironmentMaterial>(&text).unwrap(), sign);
}

/// An environment material's porosity and puddle share (M5 L4) pack into free components under a
/// flag each, so a document without them, as every one before them, cooks to the very bytes it
/// did, which the shader reads as the defaults: porosity from the surface, puddles everywhere flat.
#[test]
fn environment_wetness_inputs_cook_nothing_new_until_authored() {
    let swizzles = [Swizzle::IDENTITY; EnvironmentMaterial::TEXTURE_SLOTS.len()];
    let paving = EnvironmentMaterial { roughness: 0.9, ..EnvironmentMaterial::default() };
    let plain = paving.gpu_params(&swizzles);
    let flags = EnvironmentParams::FLAG_POROSITY | EnvironmentParams::FLAG_PUDDLES;
    assert_eq!(plain.modes[0] & flags, 0, "no flag: the shader's defaults");
    assert_eq!((plain.shadow_tint[3], plain.distance[3]), (0.0, 0.0), "as blocks before them held");

    let glazed = EnvironmentMaterial { porosity: Some(0.0), puddles: Some(0.25), ..paving.clone() };
    let block = glazed.gpu_params(&swizzles);
    assert_eq!(block.modes[0] & flags, flags, "both authored");
    assert_eq!((block.shadow_tint[3], block.distance[3]), (0.0, 0.25));
    assert_eq!(block.shadow_tint[..3], plain.shadow_tint[..3], "the tint unmoved");
    assert_eq!(block.distance[..3], plain.distance[..3], "the desaturation unmoved");
    let soaked = EnvironmentMaterial { porosity: Some(0.8), ..paving.clone() }.gpu_params(&swizzles);
    assert_eq!((soaked.modes[0] & flags, soaked.shadow_tint[3]), (EnvironmentParams::FLAG_POROSITY, 0.8));

    let written = to_ron(&paving).unwrap();
    assert!(!written.contains("porosity") && !written.contains("puddles"), "left out: {written}");
    let text = to_ron(&glazed).unwrap();
    assert!(text.contains("porosity: Some(0.0)") && text.contains("puddles: Some(0.25)"), "{text}");
    assert_eq!(from_ron::<EnvironmentMaterial>(&text).unwrap(), glazed);
    for wrong in [-0.1, 1.5, f32::NAN] {
        let error = |document| AnyMaterialDocument::Environment(document).validate().unwrap_err().to_string();
        let porous = EnvironmentMaterial { porosity: Some(wrong), ..paving.clone() };
        assert!(error(porous).starts_with("`porosity"), "{wrong}");
        let pooled = EnvironmentMaterial { puddles: Some(wrong), ..paving.clone() };
        assert!(error(pooled).starts_with("`puddles"), "{wrong}");
    }
}

#[test]
fn double_sided_materials_set_their_flag_unless_they_blend() {
    // Off by default, so every document from before it draws culled as it did (M1 C8).
    assert!(!AnimeCharacterMaterial::default().flags().contains(MaterialFlags::DOUBLE_SIDED));
    let sided =
        |alpha| AnimeCharacterMaterial { double_sided: true, alpha, ..AnimeCharacterMaterial::default() };
    let swizzles = vec![Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
    for alpha in [AlphaMode::Opaque, AlphaMode::Mask { cutoff: 0.5 }] {
        let document = sided(alpha);
        assert!(document.flags().contains(MaterialFlags::DOUBLE_SIDED), "{alpha:?}");
        let material = Material::from_document(&document, &swizzles).unwrap();
        assert!(material.material_flags().contains(MaterialFlags::DOUBLE_SIDED), "{alpha:?}");
        // The block is the same: the sides are the pipeline's render state.
        let one_sided = AnimeCharacterMaterial { double_sided: false, ..document.clone() };
        assert_eq!(material.params, Material::from_document(&one_sided, &swizzles).unwrap().params);
    }
    // Blended surfaces draw unsorted: both faces would blend in the mesh's order, so they cull.
    assert!(!sided(AlphaMode::Blend).flags().contains(MaterialFlags::DOUBLE_SIDED));
    // Written only when set, so documents from before it read and write as they did.
    let text = to_ron(&sided(AlphaMode::Opaque)).unwrap();
    assert!(text.contains("double_sided: true"), "{text}");
    assert!(from_ron::<AnimeCharacterMaterial>(&text).unwrap().double_sided);
    let plain = to_ron(&AnimeCharacterMaterial::default()).unwrap();
    assert!(!plain.contains("double_sided"), "left out at its default: {plain}");
    assert!(!from_ron::<AnimeCharacterMaterial>(&plain).unwrap().double_sided);
    // Cooked materials' checks know the flag.
    let bits = MaterialFlags::DOUBLE_SIDED.bits();
    assert_eq!(MaterialFlags::from_bits(bits), Some(MaterialFlags::DOUBLE_SIDED));
    assert_eq!(MaterialFlags::from_bits(bits << 1), None);
}

#[test]
fn the_water_block_packs_its_bands_ripples_and_sparkles() {
    let document = WaterMaterial::default();
    let material = Material::from_document(&document, &[Swizzle::IDENTITY; 2]).unwrap();
    assert_eq!(material.family, MaterialFamily::Water);
    assert_eq!(material.material_flags(), MaterialFlags::TRANSPARENT);
    let params: WaterParams = bytemuck::pod_read_unaligned(&material.params);
    assert_eq!(params.bed[3], document.bands.middle_depth);
    assert_eq!(params.middle[3], document.bands.deep_depth);
    assert_eq!(params.deep[3], document.bands.softness);
    assert_eq!(params.modes[0], 0, "the renderer's own look binds no texture");
    // Each layer's drift is whole cycles an hour, near what was asked.
    for (layer, ripples) in document.ripples.iter().enumerate() {
        for axis in 0..2 {
            let rate = params.ripple_scroll[layer * 2 + axis];
            assert!((rate * 3600.0 - (rate * 3600.0).round()).abs() < 1e-3, "{layer} {axis}: {rate}");
            assert!((rate - ripples.scroll[axis] / ripples.size).abs() <= 0.5 / 3600.0 + 1e-7);
        }
    }
    // The CPU model of the bands: the bed's colour at the shore, the deep's past it, the middle between, and the
    // phones' look (no bed band) the middle at the shore.
    let rgb = |v: [f32; 4]| [v[0], v[1], v[2]];
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-5);
    assert!(close(band_color(&params, 0.0, true), rgb(params.bed)));
    assert!(close(band_color(&params, 0.0, false), rgb(params.middle)));
    assert!(close(band_color(&params, 1.4, true), rgb(params.middle)));
    assert!(close(band_color(&params, 10.0, true), rgb(params.deep)));
    assert_eq!(depth_alpha(&params, 0.0), 0.0);
    assert_eq!(depth_alpha(&params, document.clear_depth * 2.0), 1.0);
    assert_eq!(foam_cover(&params, 0.0), 1.0);
    assert_eq!(foam_cover(&params, document.foam.width), 0.0);
    // Onto the bank it fades out within a tenth of a metre, where the wet film draws.
    assert!(foam_cover(&params, -0.05) > 0.0 && foam_cover(&params, -0.05) < 1.0);
    assert_eq!(foam_cover(&params, -1.0), 0.0);
    let no_foam = WaterMaterial { foam: Foam { width: 0.0, ..Foam::default() }, ..WaterMaterial::default() };
    assert_eq!(foam_cover(&no_foam.gpu_params(&[Swizzle::IDENTITY; 2]), 0.0), 0.0);
    // A line narrower than the least softness, which the checks take, is the shader's: half at the shore, none past it.
    let sliver = WaterMaterial { foam: Foam { width: 5e-5, ..Foam::default() }, ..WaterMaterial::default() };
    assert!(sliver.validate().is_ok());
    let sliver = sliver.gpu_params(&[Swizzle::IDENTITY; 2]);
    assert_eq!([foam_cover(&sliver, 0.0), foam_cover(&sliver, 5e-5)], [0.5, 0.0]);
}

#[test]
fn a_water_material_out_of_its_ranges_is_refused_by_field() {
    let refused = |material: WaterMaterial| match material.validate() {
        Err(MaterialError::Invalid { field, .. }) => field,
        other => panic!("{other:?}"),
    };
    let mut material = WaterMaterial::default();
    material.bands.deep_depth = 0.1;
    assert_eq!(refused(material), "bands.deep_depth");
    let mut material = WaterMaterial::default();
    material.bands.row = MAX_BAND_ROW + 1;
    assert_eq!(refused(material), "bands.row");
    let mut material = WaterMaterial::default();
    material.ripples[1].size = 0.0;
    assert_eq!(refused(material), "ripples[1].size");
    for (layer, field) in ["ripples[0].scroll", "ripples[1].scroll"].into_iter().enumerate() {
        let mut material = WaterMaterial::default();
        material.ripples[layer].size = 1e-20;
        material.ripples[layer].scroll = [1e-20; 2];
        material.validate().unwrap();
        assert_eq!(material.gpu_params(&[Swizzle::IDENTITY; 2]).ripple_scroll[2 * layer], 1.0);
        for scroll in [1e20, 1e17] {
            material.ripples[layer].scroll[1] = scroll;
            assert_eq!(refused(material.clone()), field);
        }
    }
    let mut bright = WaterMaterial::default();
    bright.highlight.intensity = 2.0;
    bright.validate().unwrap();
    assert_eq!(bright.gpu_params(&[Swizzle::IDENTITY; 2]).ripple_sizes[2], 2.0);
    bright.highlight.color[0] = 2.0;
    assert_eq!(refused(bright), "highlight.color");
    let material = WaterMaterial { clear_depth: f32::NAN, ..WaterMaterial::default() };
    assert_eq!(refused(material), "clear_depth");
    let mut material = WaterMaterial::default();
    material.sparkles.threshold = 1.5;
    assert_eq!(refused(material), "sparkles.threshold");
    let mut material = WaterMaterial::default();
    material.highlight.size = 0.1;
    assert_eq!(refused(material), "highlight.size");
    let mut material = WaterMaterial::default();
    material.highlight.steps = MAX_HIGHLIGHT_STEPS + 1;
    assert_eq!(refused(material), "highlight.steps");
    // The default highlight is the plain lobe: white at full strength, the roughness's size, smooth.
    let params = WaterMaterial::default().gpu_params(&[Swizzle::IDENTITY; 2]);
    assert_eq!((params.depths[3], params.ripple_sizes[2], params.ripple_sizes[3]), (1.0, 1.0, 0.0));
    assert_eq!(params.modes[1], u32::MAX);
    // A document reads back by its type's name.
    let text = to_ron(&WaterMaterial::default()).unwrap();
    assert!(matches!(AnyMaterialDocument::from_ron(&text), Ok(AnyMaterialDocument::Water(_))));
}

/// A water material's waves (M6 H1a): packed through the wave model at a storm's share, refused by their field and
/// the number that broke the rule, flat where it names none, and a version 1 document reads as it was, flat.
#[test]
fn a_water_materials_waves_pack_and_are_refused_by_field_with_their_number() {
    let swell =
        GerstnerWave { direction: [1.0, 1.0], wavelength: 10.0, amplitude: 0.3, steepness: 0.8, speed: None };
    let ripple = DetailNormal { direction: [0.0, 1.0], wavelength: 0.8, amplitude: 0.01, speed: None };
    let material = WaterMaterial {
        waves: Waves {
            gerstner: vec![swell, GerstnerWave { wavelength: 5.0, ..swell }],
            details: vec![ripple],
        },
        ..WaterMaterial::default()
    };
    let cooked = Material::from_document(&material, &[Swizzle::IDENTITY; 2]).unwrap();
    assert_eq!(cooked.params.len(), 384);
    let params: WaterParams = bytemuck::pod_read_unaligned(&cooked.params);
    assert_eq!(params.waves, material.waves.set().unwrap().resolve());
    assert_eq!(params.waves.live[..2], [2, 1]);
    assert!((params.waves.max_amplitude() - 0.6).abs() < 1e-6);
    assert!(WaterMaterial::default().gpu_params(&[Swizzle::IDENTITY; 2]).waves.is_flat(), "none is flat");
    let refused = |gerstner: Vec<GerstnerWave>| match (WaterMaterial {
        waves: Waves { gerstner, details: vec![] },
        ..WaterMaterial::default()
    })
    .validate()
    {
        Err(MaterialError::OutOfRange { field, value, .. }) => (field, value),
        other => panic!("{other:?}"),
    };
    let refused_none = |gerstner: Vec<GerstnerWave>| {
        (WaterMaterial { waves: Waves { gerstner, details: vec![] }, ..WaterMaterial::default() })
            .validate()
            .is_ok()
    };
    // Four at k A = 2π × 0.3 / 6 and full steepness, about 1.26, fold.
    let steep = GerstnerWave { steepness: 1.0, wavelength: 6.0, ..swell };
    assert!(refused_none(vec![steep; 3]), "three of them don't");
    let (field, value) = refused(vec![steep; 4]);
    assert_eq!(field, "waves.gerstner");
    assert!((value - 4.0 * std::f32::consts::TAU * 0.05).abs() < 1e-5, "{value}");
    assert_eq!(
        refused(vec![swell, GerstnerWave { wavelength: 2.0, ..swell }]),
        ("waves.gerstner[1].amplitude".into(), 0.3)
    );
    assert_eq!(
        refused(vec![GerstnerWave { wavelength: 30.0, amplitude: 0.4, ..swell }]).0,
        "waves.gerstner[0].amplitude"
    );
    let error = refused(vec![swell; 5]);
    assert_eq!(error, ("waves.gerstner".into(), 5.0));
    let bad_detail = WaterMaterial {
        waves: Waves { gerstner: vec![], details: vec![DetailNormal { wavelength: -1.0, ..ripple }] },
        ..WaterMaterial::default()
    };
    let message = bad_detail.validate().unwrap_err().to_string();
    assert!(message.starts_with("`waves.details[0].wavelength` "), "{message}");
    // Versions 1, before waves, and 2, before running water (M6 H3b): the same look, the flow's defaults.
    for version in ["version: 1", "version: 2"] {
        let text = to_ron(&WaterMaterial::default()).unwrap().replace("version: 3", version);
        assert!(text.contains(version), "{text}");
        let Ok(AnyMaterialDocument::Water(read)) = AnyMaterialDocument::from_ron(&text) else {
            panic!("{text}")
        };
        assert_eq!(read, WaterMaterial::default());
    }
}

/// A version 1 foliage document reads with one palette of one white tint (M6 G4b): no variety, and a block whose
/// one tint unpacks to exactly 1, so it draws as before.
#[test]
fn version_1_foliage_documents_read_with_no_variety() {
    let text = r#"(type: "sapphire::render::FoliageMaterial", version: 1, data: (wrap: 0.4))"#;
    let AnyMaterialDocument::Foliage(material) = AnyMaterialDocument::from_ron(text).unwrap() else {
        panic!("a foliage material");
    };
    assert_eq!(material.wrap, 0.4);
    assert_eq!(material.palettes, vec![FoliagePalette { name: "default".to_owned(), tints: vec![[1.0; 3]] }]);
    let block = material.gpu_params(&[Swizzle::IDENTITY; 2]);
    assert_eq!(block.modes[2], 1 << 4, "one palette: its first tint 0, its count 1");
    assert_eq!(block.tints[0], [u32::MAX, 0, 0, 0]);
    assert_eq!(block.tints[1..], [[0; 4]; 3]);
}

/// The palettes pack one after another into the block's tints, each a byte of the table: its first tint and
/// count; a plant's byte picks `byte × count / 256`.
#[test]
fn foliage_palettes_pack_compactly_into_the_block() {
    let palette = |name: &str, tints: Vec<[f32; 3]>| FoliagePalette { name: name.to_owned(), tints };
    let material = FoliageMaterial {
        palettes: vec![
            palette("default", vec![[1.0; 3]]),
            palette("autumn", vec![[1.0, 0.5, 0.0], [0.0, 0.0, 1.0], [0.2, 0.4, 0.6]]),
            palette("dry", vec![[0.5; 3]; 8]),
        ],
        ..FoliageMaterial::default()
    };
    material.validate().expect("valid");
    let block = material.gpu_params(&[Swizzle::IDENTITY; 2]);
    assert_eq!(block.modes[2], 0x10 | (1 | 3 << 4) << 8 | (4 | 8 << 4) << 16);
    let words: [u32; MAX_TINTS] = bytemuck::cast(block.tints);
    assert_eq!(words[1], 0xff00_80ff, "orange: R 255, G 128, B 0");
    assert_eq!(words[2], 0xffff_0000);
    assert_eq!(words[3], pack_tint([0.2, 0.4, 0.6]));
    assert_eq!(words[4..12], [pack_tint([0.5; 3]); 8]);
    assert_eq!(words[12..], [0; 4]);
    assert_eq!([0, 85, 86, 170, 171, 255].map(|byte| tint_index(byte, 3)), [0, 0, 1, 1, 2, 2]);
    assert_eq!((0..=255).filter(|&byte| tint_index(byte, 8) == 7).count(), 32);
}

#[test]
fn foliage_palettes_are_refused_past_their_limits() {
    let palette =
        |name: &str, count: usize| FoliagePalette { name: name.to_owned(), tints: vec![[0.5; 3]; count] };
    let refused = |palettes: Vec<FoliagePalette>| {
        let material = FoliageMaterial { palettes, ..FoliageMaterial::default() };
        match material.validate() {
            Err(MaterialError::Invalid { field, .. }) => field,
            other => panic!("refused, not {other:?}"),
        }
    };
    assert_eq!(refused(Vec::new()), "palettes");
    assert_eq!(refused((0..5).map(|index| palette(&format!("p{index}"), 1)).collect()), "palettes");
    assert_eq!(refused(vec![palette("a", 1), palette("a", 1)]), "palettes[1].name");
    assert_eq!(refused(vec![palette(" ", 1)]), "palettes[0].name");
    assert_eq!(refused(vec![palette("a", 0)]), "palettes[0].tints");
    assert_eq!(refused(vec![palette("a", 9)]), "palettes[0].tints");
    assert_eq!(refused(vec![palette("a", 8), palette("b", 8), palette("c", 1)]), "palettes");
    let bright = FoliagePalette { name: "a".to_owned(), tints: vec![[1.5, 0.0, 0.0]] };
    assert_eq!(refused(vec![bright]), "palettes[0].tints[0]");
    let full =
        FoliageMaterial { palettes: vec![palette("a", 8), palette("b", 8)], ..FoliageMaterial::default() };
    full.validate().expect("16 tints in all fit");
}
