//! `shaders/terrain.wgsl` against the CPU's model: it validates alone (no pipeline includes it yet), decodes a
//! height within its precision of the zone's own, and stands every vertex of a selection where the model does,
//! with no crack between patches.

use sapphire_rhi::wgpu::naga;

use super::tests::{SETTINGS, SHAPE, corners, eyes, open_edges, raw, tree};
use super::*;
use crate::shaders::{GpuEvaluator, ShaderFile};

fn include() -> &'static str {
    ShaderFile::Terrain.compiled_in()
}

#[test]
fn the_terrain_include_validates_alone_and_its_uniforms_are_gpu_terrains() {
    let source = format!(
        "{}
@group(0) @binding(0) var<uniform> terrain: TerrainUniforms;
@group(0) @binding(1) var<storage, read_write> results: array<vec4<f32>>;
@compute @workgroup_size(1)
fn cs_terrain(@builtin(global_invocation_id) id: vec3<u32>) {{
    let morph = terrain_morph(terrain, id.xy, vec2<u32>(16u), 1u);
    let at = terrain_position(terrain, morph, terrain_metres(terrain, id.x), terrain_metres(terrain, id.y));
    results[id.x] = vec4<f32>(at + terrain_normal(0.0, 1.0, 2.0, 3.0, 1.0), morph.k);
}}
",
        include()
    );
    let module = naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string_with_path(&source, "terrain.wgsl")));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
    let mut layouter = naga::proc::Layouter::default();
    layouter.update(module.to_ctx()).expect("layout");
    let (handle, _) = (module.types.iter())
        .find(|(_, ty)| ty.name.as_deref() == Some("TerrainUniforms"))
        .expect("the uniforms");
    assert_eq!(layouter[handle].size as usize, size_of::<GpuTerrain>());
    assert_eq!(size_of::<GpuTerrain>(), 176);
}

#[test]
#[ignore = "needs a GPU"]
fn a_height_decodes_within_four_ulps_of_the_zones_metres() {
    // The vertex stage decodes in `f32`, the zone in `f64` narrowed once: the same up to the rounding of the
    // larger end's few operations. A seam's two sides decode one value through one function, so they agree
    // exactly whatever this error is.
    let values: Vec<u16> = (0..=u16::MAX).step_by(97).chain([1, u16::MAX - 1, u16::MAX]).collect();
    let inputs: Vec<[f32; 4]> = values.iter().map(|&value| [f32::from(value), 0.0, 0.0, 0.0]).collect();
    let wgsl = format!("{}\n@group(0) @binding(0) var<uniform> terrain: TerrainUniforms;\n", include());
    let evaluator = GpuEvaluator::new(
        &wgsl,
        Some(size_of::<GpuTerrain>()),
        "vec4<f32>(terrain_metres(terrain, u32(input.x)), 0.0, 0.0, 0.0)",
        inputs.len(),
    );
    for (min, max) in [(-10.0, 50.0), (0.0, 64.0), (-16384.0, 16384.0), (123.25, 124.0), (-300.0, -40.0)] {
        let shape = TerrainShape { height_min: min, height_max: max, ..SHAPE };
        let uniforms = tree(shape, SETTINGS, raw).gpu([0.0; 2]);
        let results = evaluator.evaluate(Some(bytemuck::bytes_of(&uniforms)), &inputs);
        let bound = 4.0 * f32::EPSILON * f32::max(min.abs(), max.abs());
        for (&value, result) in values.iter().zip(results) {
            let zone = sapphire_zone::terrain::metres(value, min, max);
            assert!(
                (result[0] - zone).abs() <= bound,
                "{value} over {min}..{max}: {} against {zone}",
                result[0]
            );
        }
    }
}

/// Two by two of the test terrain's cells, 65 × 65 samples: their heights fit a uniform buffer's 16 KiB, the
/// least a device may give.
const GPU_SHAPE: TerrainShape = TerrainShape { cells: [2, 2], ..SHAPE };

/// The GPU test terrain's heights, packed two to a word, eight to a uniform vector.
fn packed_heights() -> Vec<[u32; 4]> {
    let [width, depth] = GPU_SHAPE.samples();
    let values: Vec<u16> = (0..depth).flat_map(|j| (0..width).map(move |i| raw([i, j]))).collect();
    let words: Vec<u32> = values
        .chunks(2)
        .map(|pair| u32::from(pair[0]) | u32::from(*pair.get(1).unwrap_or(&0)) << 16)
        .collect();
    words.chunks(4).map(|four| std::array::from_fn(|index| four.get(index).copied().unwrap_or(0))).collect()
}

#[test]
#[ignore = "needs a GPU"]
fn the_vertex_stage_stands_each_vertex_as_the_model_does_and_opens_no_crack() {
    let tree = tree(GPU_SHAPE, SETTINGS, raw);
    let heights = packed_heights();
    let width = GPU_SHAPE.samples()[0];
    let wgsl = format!(
        "{}
struct TerrainTest {{
    terrain: TerrainUniforms,
    heights: array<vec4<u32>, {}>,
}}
@group(0) @binding(0) var<uniform> test: TerrainTest;
fn test_height(sample: vec2<u32>) -> f32 {{
    let index = sample.y * {width}u + sample.x;
    let words = test.heights[index / 8u];
    let word = words[(index % 8u) / 2u];
    return terrain_metres(test.terrain, (word >> ((index % 2u) * 16u)) & 0xffffu);
}}
fn test_vertex(input: vec4<f32>) -> vec4<f32> {{
    let packed = u32(input.z);
    let base = vec2<u32>(packed % 1024u, packed / 1024u);
    let morph = terrain_morph(test.terrain, vec2<u32>(input.xy), base, u32(input.w));
    let at = terrain_position(test.terrain, morph, test_height(morph.near), test_height(morph.far));
    return vec4<f32>(at, morph.k);
}}
",
        include(),
        heights.len()
    );
    let mut selection = Selection::default();
    let mut checked = 0;
    for eye in eyes() {
        tree.select(eye, None, 0, &mut selection);
        let corners = corners(&tree, &selection);
        let inputs: Vec<[f32; 4]> = (corners.iter())
            .flat_map(|(patch, grid)| {
                let packed = (patch.base[0] + patch.base[1] * 1024) as f32;
                grid.map(|[i, j]| [i as f32, j as f32, packed, f32::from(patch.level)])
            })
            .collect();
        let mut uniforms = bytemuck::bytes_of(&tree.gpu([eye[0], eye[2]])).to_vec();
        uniforms.extend_from_slice(bytemuck::cast_slice(&heights));
        let evaluator = GpuEvaluator::new(&wgsl, Some(uniforms.len()), "test_vertex(input)", inputs.len());
        let results = evaluator.evaluate(Some(&uniforms), &inputs);
        let height = |sample: [u32; 2]| tree.metres(raw(sample));
        let mut triangles = Vec::new();
        for (index, (patch, grid)) in corners.iter().enumerate() {
            let triangle: [[f32; 3]; 3] = std::array::from_fn(|corner| {
                let [x, y, z, _] = results[index * 3 + corner];
                [x, y, z]
            });
            for (corner, gpu) in grid.iter().zip(&triangle) {
                let model = tree.vertex(patch, *corner, [eye[0], eye[2]], height);
                let apart = (0..3).map(|axis| (gpu[axis] - model[axis]).abs()).fold(0.0, f32::max);
                assert!(apart < 1e-3, "{patch:?} {corner:?}: the GPU's {gpu:?}, the model's {model:?}");
            }
            triangles.push(triangle);
        }
        assert_eq!(open_edges(&GPU_SHAPE, &triangles), 0, "open edges for an eye at {eye:?}");
        checked += triangles.len();
    }
    assert!(checked > 10_000, "{checked} triangles");
}
