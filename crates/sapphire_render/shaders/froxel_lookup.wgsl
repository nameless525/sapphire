// Froxel fog's lookups (M6 V14b; `sapphire_render::froxels`, whose "Lookups" has the design): what the grid gathered
// in front of a point, for a draw after its composite. The composite adds each pixel's column's light to its
// surface; a draw over it that covers a share of what's behind (a puff of dust, a raindrop) hides that share of the
// light in front of it too, so it adds the light gathered to its own depth for the share it covers. Light that
// adds to what's behind (a spark) needs none: the light in front of it is in the frame already. The grid's medium is
// the analytic fog's, so a draw's own colour keeps the analytic transmittance it takes.
//
// Joined right after each file that reads it (`ShaderFile::includes`): `vfx.wgsl` and `precipitation.wgsl`. Each
// binds the grid's gathered texture and a filtering sampler in a group of its own family, and reads it only from an
// entry point of its own, so a pipeline without the lookups binds nothing new.

// The grid's slices deep, where its exponential starts and its far end, metres (`froxels::GRID`'s z, `START`, `FAR`).
const FROXEL_LOOKUP_SLICES: f32 = 64.0;
const FROXEL_LOOKUP_START: f32 = 1.0;
const FROXEL_LOOKUP_FAR: f32 = 120.0;

// What the grid gathered in front of view depth `depth` at the main view's texture coordinate `uv`, as the composite
// reads it (`fs_froxel_composite`): trilinearly, held to the grid's far end, which carries on past it, and in
// proportion to depth inside the first slice. Nothing at or behind the eye.
fn froxel_in_front(grid: texture_3d<f32>, grid_sampler: sampler, uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let z = clamp(depth, 1e-6, FROXEL_LOOKUP_FAR);
    let span = log(FROXEL_LOOKUP_FAR / FROXEL_LOOKUP_START);
    // Slice k's far edge lies at t = (k + 1) / slices, its texel's centre at (k + 0.5) / slices.
    let t = log(z / FROXEL_LOOKUP_START) / span;
    let w = t - 0.5 / FROXEL_LOOKUP_SLICES;
    let gathered = textureSampleLevel(grid, grid_sampler, vec3<f32>(uv, w), 0.0).rgb;
    let first = FROXEL_LOOKUP_START * exp(span / FROXEL_LOOKUP_SLICES);
    return select(vec3<f32>(0.0), gathered * saturate(z / first), depth > 0.0);
}

// `froxel_in_front` at a clip position of the view the grid follows (unjittered or not: the composite reads the
// output's pixels as the grid's columns too).
fn froxel_in_front_of_clip(grid: texture_3d<f32>, grid_sampler: sampler, clip: vec4<f32>) -> vec3<f32> {
    let ndc = clip.xy / select(1.0, clip.w, clip.w > 0.0);
    let uv = vec2<f32>(0.5 + 0.5 * ndc.x, 0.5 - 0.5 * ndc.y);
    return froxel_in_front(grid, grid_sampler, uv, clip.w);
}
