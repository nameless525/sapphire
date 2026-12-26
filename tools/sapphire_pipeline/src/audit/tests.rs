use sapphire_assets::character_maps::{MaterialId, ilm};
use sapphire_assets::mesh::{Lod, Submesh, Vertex};

use super::*;
use crate::import::image::ChannelLayout;
use crate::material::fold::SAME_VALUE;
use crate::test_util::material;

/// A `width` × `height` map, each texel `texel(x, y)`.
fn image(width: u32, height: u32, texel: impl Fn(u32, u32) -> [f32; 4]) -> SourceImage {
    let pixels =
        (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).map(|(x, y)| texel(x, y)).collect();
    SourceImage::new(width, height, ChannelLayout::Rgba, pixels).unwrap()
}

fn encoded(id: u8) -> f32 {
    ilm::encode_material_id(MaterialId::new(id).unwrap())
}

/// A control map of two regions side by side, ID 0 on the left half and 3 on the right: R constant, G
/// constant in each region, B a gradient down the right one.
fn control() -> SourceImage {
    image(8, 4, |x, y| {
        let right = x >= 4;
        let b = if right { y as f32 / 4.0 } else { 0.5 };
        [0.25, if right { 0.9 } else { 0.1 }, b, encoded(if right { 3 } else { 0 })]
    })
}

#[test]
fn channels_read_as_constant_per_region_or_varying() {
    let control = control();
    let regions = RegionIds::of(&control);
    let audit = channels(&control, Some(&regions), &[0, 1, 2]);
    assert_eq!(
        audit.regions,
        vec![RegionTexels { id: 0, texels: 16 }, RegionTexels { id: 3, texels: 16 }],
        "each half's texels, by the alpha's IDs"
    );
    let shapes: Vec<ChannelShape> = audit.channels.iter().map(|channel| channel.shape).collect();
    assert_eq!(shapes, [ChannelShape::Constant, ChannelShape::PerRegion, ChannelShape::Varies]);
    let g = &audit.channels[1];
    assert_eq!(
        g.regions,
        vec![RegionRange { id: 0, min: 0.1, max: 0.1 }, RegionRange { id: 3, min: 0.9, max: 0.9 }]
    );
    let b = &audit.channels[2];
    assert_eq!(b.regions[0], RegionRange { id: 0, min: 0.5, max: 0.5 }, "the left half holds one value");
    assert_eq!((b.regions[1].min, b.regions[1].max), (0.0, 0.75), "the right half's gradient");

    // Without regions, a channel is constant or it varies.
    let alone = channels(&control, None, &[1]);
    assert!(alone.regions.is_empty() && alone.channels[0].regions.is_empty());
    assert_eq!(alone.channels[0].shape, ChannelShape::Varies);
}

#[test]
fn a_map_of_another_size_reads_the_control_maps_regions_by_nearest_texel() {
    let control = control();
    let regions = RegionIds::of(&control);
    // Twice as wide and tall: its left half is region 0, as the control map's is.
    let layers = image(16, 8, |x, _| [if x < 8 { 0.0 } else { 1.0 }, 0.0, 0.0, 0.0]);
    let audit = channels(&layers, Some(&regions), &[0]);
    assert_eq!(audit.regions, vec![RegionTexels { id: 0, texels: 64 }, RegionTexels { id: 3, texels: 64 }]);
    assert_eq!(audit.channels[0].shape, ChannelShape::PerRegion);
}

#[test]
fn off_centre_control_boundaries_are_sampled_at_the_layer_texel_centres() {
    // Layer centres land on columns 1, 4, 7, 10 and rows 1, 5, 8.
    let control = image(12, 10, |x, y| [0.0, 0.0, 0.0, encoded(u8::from(x >= 4 && y >= 4))]);
    let layers = image(4, 3, |x, y| [if x >= 1 && y >= 1 { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0]);
    let audit = channels(&layers, Some(&RegionIds::of(&control)), &[0]);
    assert_eq!(audit.regions, [RegionTexels { id: 0, texels: 6 }, RegionTexels { id: 1, texels: 6 }]);
    assert_eq!(audit.channels[0].shape, ChannelShape::PerRegion);
}

#[test]
fn values_within_half_an_8_bit_step_are_one() {
    let near =
        image(2, 1, |x, _| [0.5 + x as f32 * SAME_VALUE * 0.9, 0.5 + x as f32 * SAME_VALUE * 1.5, 0.0, 0.0]);
    let audit = channels(&near, None, &[0, 1]);
    assert_eq!(audit.channels[0].shape, ChannelShape::Constant);
    assert_eq!(audit.channels[1].shape, ChannelShape::Varies);
}

/// A mesh of the triangles `uvs`, each vertex with the ID beside its UV.
fn mesh(triangles: &[[([f32; 2], u8); 3]]) -> ImportedMesh {
    let mut mesh = ImportedMesh {
        materials: vec![material("body")],
        lods: vec![Lod::default()],
        ..ImportedMesh::default()
    };
    for (index, triangle) in triangles.iter().enumerate() {
        for &(uv, id) in triangle {
            mesh.vertices.push(Vertex {
                position: [index as f32, uv[0], uv[1]],
                uv,
                flags: VertexFlags::with_material_id(MaterialId::new(id).unwrap()),
                ..Vertex::default()
            });
        }
        mesh.indices.extend((0..3).map(|corner| (index * 3 + corner) as u32));
    }
    mesh.lods[0].submeshes.push(Submesh {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: 0,
    });
    mesh
}

#[test]
fn triangles_disagree_where_they_cover_another_regions_texels_or_split_and_straddle_two_regions() {
    let regions = RegionIds::of(&control());
    let mesh = mesh(&[
        // Inside the left half, ID 0: agrees.
        [([0.05, 0.1], 0), ([0.4, 0.1], 0), ([0.05, 0.9], 0)],
        // Inside the right half with ID 0: disagrees.
        [([0.6, 0.1], 0), ([0.95, 0.1], 0), ([0.6, 0.9], 0)],
        // Across the halves with ID 3: covers left texels, disagrees.
        [([0.3, 0.1], 3), ([0.95, 0.1], 3), ([0.95, 0.9], 3)],
        // Smaller than a texel, in the right half: the texel under its centroid agrees.
        [([0.80, 0.50], 3), ([0.81, 0.50], 3), ([0.80, 0.51], 3)],
        // Its vertices split between IDs.
        [([0.05, 0.1], 0), ([0.4, 0.1], 0), ([0.05, 0.9], 3)],
        // Wrapped one repeat to the right of the left half: agrees, as a repeating sampler reads it.
        [([1.05, 0.1], 0), ([1.4, 0.1], 0), ([1.05, 0.9], 0)],
    ]);
    let triangles: Vec<[u32; 3]> = mesh.indices.as_chunks::<3>().0.to_vec();
    // Only the third covers both regions' texels: the second disagrees with its vertices' ID alone.
    assert_eq!(
        agreement(&mesh, &triangles, Some(&regions), None),
        Agreement { unfolding: None, split: 1, disagreeing: 3, straddling: 1, held: true, tiling: None }
    );
    assert_eq!(
        agreement(&mesh, &triangles, None, None),
        Agreement { unfolding: None, split: 1, disagreeing: 1, straddling: 0, held: false, tiling: None },
        "split alone"
    );
}

#[test]
fn a_slot_tiling_past_its_wraps_isnt_held_to_its_control_map() {
    // One triangle over eight repeats of a 2048² map: some 2.7e8 texel centres to test, were it held.
    let wide =
        SourceImage::new(2048, 2048, ChannelLayout::Rgba, vec![[0.0, 0.0, 0.0, encoded(0)]; 2048 * 2048])
            .unwrap();
    let regions = RegionIds::of(&wide);
    let tiling = mesh(&[[([0.0, 0.0], 0), ([8.0, 0.0], 0), ([0.0, 8.0], 3)]]);
    let triangles: Vec<[u32; 3]> = tiling.indices.as_chunks::<3>().0.to_vec();
    assert_eq!(
        agreement(&tiling, &triangles, Some(&regions), Some(1)),
        Agreement {
            unfolding: None,
            split: 1,
            disagreeing: 1,
            straddling: 0,
            held: false,
            tiling: Some([8.0, 8.0])
        },
        "split still counts; the map's regions aren't read, and its span is said"
    );
    assert_eq!(agreement(&tiling, &triangles, None, None).tiling, None, "without a map, nothing to tile");
    // Two repeats exactly is held: a slot spans at most `MAX_WRAPS` on each axis.
    let small = RegionIds::of(&control());
    let within = mesh(&[[([0.0, 0.0], 0), ([MAX_WRAPS, 0.0], 0), ([0.0, 0.5], 0)]]);
    let triangles: Vec<[u32; 3]> = within.indices.as_chunks::<3>().0.to_vec();
    let held = agreement(&within, &triangles, Some(&small), None);
    assert!(held.held && held.tiling.is_none());
    let past = mesh(&[[([0.0, 0.0], 0), ([0.0, 0.25 + MAX_WRAPS], 0), ([0.5, 0.0], 0)]]);
    let triangles: Vec<[u32; 3]> = past.indices.as_chunks::<3>().0.to_vec();
    let past = agreement(&past, &triangles, Some(&small), None);
    assert!(!past.held, "past it on v alone");
    assert_eq!(past.tiling, Some([0.5, 0.25 + MAX_WRAPS]));
    let slot = TilingSlot { source: "a/body.glb".to_owned(), slot: "skin".to_owned(), span: [0.5, 2.25] };
    assert_eq!(slot.to_string(), "a/body.glb#skin spans 0.50 x 2.25 repeats");
}

/// A folded material draws a pixel in the region the shader picks from its vertices' ID, and the bound map
/// in the one it picks from its texel's, each past the material's last region taken as the last (M6 K4): so
/// the refusal's count is of triangles whose picked regions differ, where K1's counts the IDs as painted.
#[test]
fn a_fold_is_held_to_the_regions_the_shader_picks_with_an_id_past_the_last_taken_as_it() {
    // The map's left half is ID 0, its right half 3.
    let regions = RegionIds::of(&control());
    let painted = mesh(&[
        // ID 0 over the left half: agrees whatever the regions.
        [([0.05, 0.1], 0), ([0.4, 0.1], 0), ([0.05, 0.9], 0)],
        // ID 0 over the right half's 3.
        [([0.6, 0.1], 0), ([0.95, 0.1], 0), ([0.6, 0.9], 0)],
        // Split between 0 and 3 over the left half.
        [([0.05, 0.1], 0), ([0.4, 0.1], 0), ([0.05, 0.9], 3)],
        // ID 5 over the right half's 3.
        [([0.6, 0.1], 5), ([0.95, 0.1], 5), ([0.6, 0.9], 5)],
    ]);
    let triangles: Vec<[u32; 3]> = painted.indices.as_chunks::<3>().0.to_vec();
    let both = agreement(&painted, &triangles, Some(&regions), Some(7));
    assert_eq!(both.disagreeing, 3, "K1's, as painted");
    assert_eq!(both.unfolding, Some(3), "eight regions: every ID is its own");
    // Four regions: 5 is 3, the right half's; two: 3 and 5 are both 1, so 0 still differs from them.
    assert_eq!(agreement(&painted, &triangles, Some(&regions), Some(3)).unfolding, Some(2));
    assert_eq!(agreement(&painted, &triangles, Some(&regions), Some(1)).unfolding, Some(2));
    // One region: every ID, the vertices' and the map's, is region 0, so a fold draws what the map does.
    assert_eq!(agreement(&painted, &triangles, Some(&regions), Some(0)).unfolding, Some(0));
    // ID 2 over the left half's 0, with two regions: 1 against 0.
    let past = mesh(&[[([0.05, 0.1], 2), ([0.4, 0.1], 2), ([0.05, 0.9], 2)]]);
    let triangles: Vec<[u32; 3]> = past.indices.as_chunks::<3>().0.to_vec();
    assert_eq!(agreement(&past, &triangles, Some(&regions), Some(1)).unfolding, Some(1));
    assert_eq!(agreement(&past, &triangles, Some(&regions), Some(0)).unfolding, Some(0));
}

/// A member of a merge group that folds draws with the group's material, the standing member's document, whose
/// shader takes an ID past its last region as its last (M5 L15, M6 K4): so a one-region member's triangles of
/// ID 2 draw region 2 of three folded, where its own map (all ID 0) draws region 0 bound, and are refused.
/// Unmerged, the same triangles draw with the member's own one-region material, region 0 either way, and pass;
/// so do the member's triangles of ID 0, merged.
#[test]
fn a_merged_member_is_held_to_the_regions_of_its_groups_material() {
    use crate::meta::{AssetMeta, MeshSettings};
    use crate::test_util::TempDir;
    use crate::texture::{IlmSettings, TextureClass, TextureSettings};
    use sapphire_assets::material::CharacterRegion;

    let dir = TempDir::new("audit_merged_fold");
    let mut sources = HashMap::new();
    let mut add = |name: &str, bytes: Vec<u8>, importer: ImportSettings| {
        let id = AssetId::from_bytes([sources.len() as u8 + 1; 16]);
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        sources.insert(id, SourceAsset { path, meta: AssetMeta::new(id, importer) });
        id
    };
    // A 12-texel square control map of `regions` vertical stripes, each its ID and region 0 the same values.
    let control = |regions: u32| {
        let image = ::image::RgbaImage::from_fn(12, 12, |x, _| {
            let region = x * regions / 12;
            let alpha = (encoded(region as u8) * 255.0).round() as u8;
            ::image::Rgba([200 - region as u8 * 50, 150, 100 + region as u8 * 40, alpha])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        ::image::DynamicImage::from(image).write_to(&mut bytes, ::image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    };
    let ilm = || ImportSettings::Texture(TextureSettings::from(TextureClass::Ilm(IlmSettings::default())));
    let one = add("one.png", control(1), ilm());
    let three = add("three.png", control(3), ilm());
    let mut document = |name: &str, map: AssetId, regions: usize| {
        let document = AnimeCharacterMaterial {
            control_map: Some(map),
            regions: vec![CharacterRegion::default(); regions],
            ..AnimeCharacterMaterial::default()
        };
        let bytes = crate::bench::document_bytes(&document);
        add(&format!("{name}.material.ron"), bytes, ImportSettings::Material(Default::default()))
    };
    let (a, b) = (document("a", one, 1), document("b", three, 3));
    let refs: HashMap<AssetId, &SourceAsset> = sources.iter().map(|(id, source)| (*id, source)).collect();
    let tree = Tree { sources: &refs, files: &Sources::default(), cook: Cook::Desktop };
    let bindings: BTreeMap<String, AssetId> = [("a".to_owned(), a), ("b".to_owned(), b)].into();
    let settings = |merged: bool| MeshSettings {
        materials: bindings.clone(),
        merge: merged
            .then(|| merge::MergeGroup {
                name: "body".to_owned(),
                slots: vec!["a".to_owned(), "b".to_owned()],
                cooks: merge::Cooks::Every,
            })
            .into_iter()
            .collect(),
        ..MeshSettings::default()
    };
    // Slot `a`: one triangle of `id` anywhere on its map; slot `b`: one triangle on each of its stripes 0 and
    // 2, of their IDs.
    let mesh_of = |id: u8| {
        let mut mesh = mesh(&[
            [([0.1, 0.1], id), ([0.9, 0.1], id), ([0.1, 0.9], id)],
            [([0.02, 0.1], 0), ([0.3, 0.1], 0), ([0.02, 0.9], 0)],
            [([0.7, 0.1], 2), ([0.98, 0.1], 2), ([0.7, 0.9], 2)],
        ]);
        mesh.materials = vec![material("a"), material("b")];
        mesh.lods[0].submeshes = vec![
            Submesh { first_index: 0, index_count: 3, material: 0 },
            Submesh { first_index: 3, index_count: 6, material: 1 },
        ];
        mesh
    };
    let source = Path::new("figures/merged.glb");
    let audit = |id: u8, merged: bool| {
        let groups = merge_groups(source, &settings(merged), &tree).unwrap();
        let slots = slot_records(&mesh_of(id), false, &bindings, &groups, &tree).unwrap();
        let verdict = refuse_unagreeing_folds(source, &slots, &tree).map_err(|error| error.to_string());
        let held: Vec<_> = slots.iter().map(|slot| (slot.folds, slot.unfolding)).collect();
        (merged_records(&groups), held, verdict)
    };

    let (records, slots, verdict) = audit(2, true);
    assert_eq!(records, [MergedAudit { group: "body".to_owned(), fold: ControlFold::Folded }]);
    assert_eq!(slots, [(true, Some(1)), (true, Some(0))], "slot a's ID 2 draws region 2, its map 0");
    let error = verdict.unwrap_err();
    assert!(error.contains("slot `a`") && error.contains("1 of its 1 triangles"), "{error}");

    let (_, slots, verdict) = audit(0, true);
    assert_eq!(slots, [(true, Some(0)), (true, Some(0))], "ID 0 draws region 0 either way");
    assert!(verdict.is_ok(), "{verdict:?}");

    let (records, slots, verdict) = audit(2, false);
    assert!(records.is_empty());
    assert_eq!(slots, [(true, Some(0)), (true, Some(0))], "its own one region: ID 2 draws region 0");
    assert!(verdict.is_ok(), "{verdict:?}");
}

/// The cooked levels are held to the audit's chain by triangles, vertices and error to the bit, on each
/// cook's levels: the mobile cook's skip drops LOD0 but never the last level.
#[test]
fn cooked_levels_are_held_to_the_chain_to_the_bit() {
    let level =
        |setting, triangles, vertices, error| optimize::ChainLevel { setting, triangles, vertices, error };
    let chain = ChainAudit {
        vertices: 40,
        seam: 0,
        morph: 0,
        border: 0,
        pinned: 0,
        locked: 0,
        cooked: vec![level(1, 50, 30, 0.002), level(2, 20, 14, 0.01)],
        relaxed: Vec::new(),
    };
    let cooked = |levels: &[(u32, u32, f32)]| -> Vec<CookedLevel> {
        levels
            .iter()
            .map(|&(triangles, vertices, error)| CookedLevel { triangles, vertices, error })
            .collect()
    };
    let desktop = cooked(&[(100, 40, 0.0), (50, 30, 0.002), (20, 14, 0.01)]);
    assert_eq!(chain_levels(100, &chain, 1, Cook::Desktop), desktop);
    assert!(same_levels(&desktop, &chain_levels(100, &chain, 1, Cook::Desktop)));
    assert_eq!(chain_levels(100, &chain, 1, Cook::Mobile), desktop[1..]);
    assert_eq!(chain_levels(100, &chain, 9, Cook::Mobile), desktop[2..], "never the last level");
    // The same triangles with a vertex more, or an error one step off, aren't the chain.
    let built = chain_levels(100, &chain, 0, Cook::Desktop);
    let more = cooked(&[(100, 40, 0.0), (50, 31, 0.002), (20, 14, 0.01)]);
    let off = cooked(&[(100, 40, 0.0), (50, 30, f32::from_bits(0.002_f32.to_bits() + 1)), (20, 14, 0.01)]);
    assert!(!same_levels(&more, &built) && !same_levels(&off, &built));
    assert!(!same_levels(&desktop[1..], &built), "a level fewer");
}

#[test]
fn the_report_reads_back_as_written() {
    let audit = CookAudit {
        cook: "desktop".to_owned(),
        textures: BTreeMap::from([("ILM".to_owned(), ClassBytes { maps: 1, bytes: 1234 })]),
        alpha: AlphaCensus {
            families: BTreeMap::from([(
                "anime character".to_owned(),
                AlphaCounts { opaque: 3, alpha_tested: 1, blended: 0 },
            )]),
            alpha_tested: vec!["a/eye.material.ron".to_owned()],
            blended: Vec::new(),
        },
        maps: vec![MapBytes {
            source: "a/body.ilm.ron".to_owned(),
            output: "a/body.ktx2".to_owned(),
            class: "ILM".to_owned(),
            bytes: 1234,
            levels: 0,
        }],
        materials: Vec::new(),
        meshes: vec![MeshAudit {
            source: "a/body.glb".to_owned(),
            output: "a/body.smesh".to_owned(),
            levels: vec![CookedLevel { triangles: 12, vertices: 8, error: 0.0 }],
            chain: None,
            slots: Vec::new(),
            merged: Vec::new(),
        }],
        tiling: Vec::new(),
    };
    let text = audit.to_ron().unwrap();
    assert!(text.starts_with("(\n    type: \"sapphire::pipeline::CookAudit\",\n    version: 2,"), "{text}");
    assert!(!text.contains("tiling"), "written only when a slot tiles: {text}");
    assert!(!text.contains("merged"), "written only when a mesh merges a control map: {text}");
    assert_eq!(CookAudit::from_ron(&text).unwrap(), audit);
    let tiling = CookAudit {
        tiling: vec![TilingSlot {
            source: "a/body.glb".to_owned(),
            slot: "skin".to_owned(),
            span: [0.5, 2.25],
        }],
        ..audit
    };
    let text = tiling.to_ron().unwrap();
    assert!(text.contains("tiling:"), "{text}");
    assert_eq!(CookAudit::from_ron(&text).unwrap(), tiling);
}

#[test]
fn names_are_relative_with_forward_slashes() {
    let root = Path::new("root");
    assert_eq!(relative(&root.join("a").join("b.png"), root), "a/b.png");
}

/// A slot whose material's cook folds its control map (M6 K4) must agree with the map to the triangle, since the
/// folded material takes each pixel's region from its vertices: one that disagrees, or tiles past what the audit
/// can hold to the map, is refused, naming the mesh, the slot and the way out. One that agrees passes, and so
/// does one whose material keeps its map (its map varies, or `control_fold: false`, so it doesn't fold).
#[test]
fn a_folded_material_on_triangles_that_disagree_with_its_map_is_refused() {
    let sources = HashMap::new();
    let tree = Tree { sources: &sources, files: &Sources::default(), cook: Cook::Desktop };
    let slot = |unfolding: Option<u32>, folds: bool| SlotRecord {
        slot: "body".to_owned(),
        material: None,
        control: None,
        triangles: 12,
        split: 0,
        disagreeing: unfolding,
        straddling: unfolding.map(|_| 0),
        tiling: unfolding.is_none().then_some([8.0, 8.0]),
        folds,
        unfolding,
    };
    let source = Path::new("figures/lancer.glb");
    assert!(refuse_unagreeing_folds(source, &[slot(Some(0), true)], &tree).is_ok(), "every triangle agrees");
    assert!(refuse_unagreeing_folds(source, &[slot(Some(5), false)], &tree).is_ok(), "the map stays bound");
    assert!(refuse_unagreeing_folds(source, &[slot(None, false)], &tree).is_ok(), "the map stays bound");
    let error = refuse_unagreeing_folds(source, &[slot(Some(0), true), slot(Some(5), true)], &tree)
        .unwrap_err()
        .to_string();
    for part in [
        "figures/lancer.glb",
        "slot `body`",
        "5 of its 12 triangles",
        "`_MATERIAL_ID`",
        "`control_fold: false`",
    ] {
        assert!(error.contains(part), "{part:?} in {error}");
    }
    let error = refuse_unagreeing_folds(source, &[slot(None, true)], &tree).unwrap_err().to_string();
    assert!(error.contains("more than") && error.contains("`control_fold: false`"), "{error}");
}
