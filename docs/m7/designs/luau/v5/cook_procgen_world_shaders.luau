--!strict
--@cook
--@grants define, Stage.define

-- SapphireHostApi v5.7 declarative Procedural Graphics & Luau PCG cook showcase:
-- Pure-integer terrain/erosion/scatter/WFC/CGA grammar builders, AST-pruned material & VFX graphs,
-- and Desktop-only (DL/DH) offline Naga-audited WGSL custom shader & compute kernel with mandatory mobile_fallback.

local VALLEY_SEED = KernelMath.noise_hash2_u32(20260507, 42, 17)

Define.terrain_graph("terrain:sanctum_ridge", {
    seed = VALLEY_SEED,
    tile_size_m = 64.0,
    base_freq_q16 = 4096,
    max_octaves = 6,
    preserve_authored_strokes = true,
    nodes = {
        { id = "base_fbm", op = "fbm2", freq_q16 = 4096, amp_q16 = 32768, noise_kind = "fbm2" },
        { id = "ridge_warp", op = "ridged2", inputs = { "base_fbm" }, freq_q16 = 8192, amp_q16 = 16384, noise_kind = "ridged2" },
        { id = "terrace_out", op = "terrace", inputs = { "ridge_warp" } },
    },
})

Define.erosion_pass("erosion:valley_hydro", {
    iterations = 32,
    rain_q16 = 2048,
    sediment_cap_q16 = 16384,
    thermal_talus_q16 = 32768,
    active_tile_threshold_q16 = 64,
    priority_flood = true,
})

Define.scatter_rule("scatter:alpine_pines", {
    biome_key = "biome:sanctum_highlands",
    min_radius_m = 3.5,
    max_slope_deg = 32.0,
    moisture_min_q8 = 96,
    road_exclusion_m = 4.0,
    morton_cluster_size = 16,
    prefab_keys = { "prefab:pine_tall", "prefab:pine_windswept", "prefab:granite_boulder" },
})

Define.wfc_ruleset("ruleset:valley_fort", {
    max_wfc_tiles = 16,
    tile_size_m = 4.0,
    lead_ticks = 4,
    require_connectivity = true,
    tiles = {
        { id = 0, weight = 10, allow_rot90 = true, socket_n = 1, socket_e = 1, socket_s = 1, socket_w = 1 },
        { id = 1, weight = 6, allow_rot90 = true, socket_n = 2, socket_e = 1, socket_s = 2, socket_w = 1 },
        { id = 2, weight = 4, allow_rot90 = true, socket_n = 2, socket_e = 2, socket_s = 1, socket_w = 1 },
        { id = 3, weight = 2, allow_rot90 = false, socket_n = 2, socket_e = 2, socket_s = 2, socket_w = 2 },
    },
})

Define.grammar_rule("grammar:timber_keep", {
    style_key = "style:sanctum_stone_timber",
    max_grammar_depth = 8,
    lot_min_m = 12.0,
    collar_stitch_bs2 = true,
    productions = {
        { symbol = "Lot", rule = "SplitX(0.3, Yard, KeepMass)", weight = 10, max_depth = 2 },
        { symbol = "KeepMass", rule = "ExtrudeY(9.0, Facade, RoofHip)", weight = 10, max_depth = 4 },
        { symbol = "Facade", rule = "RepeatX(3.0, BayStone, BayWindow)", weight = 8, max_depth = 6 },
    },
})

Stage.define.material_graph("matgraph:mossy_cliff", {
    workflow = "stylized_pbr",
    max_nodes = 24,
    mobile_prune = true,
    nodes = {
        { id = "triplanar_rock", op = "sample_albedo", param_slot = 0 },
        { id = "slope_moss", op = "slope_mask", inputs = { "triplanar_rock" }, param_slot = 1 },
        { id = "pbr_out", op = "uber_surface", inputs = { "slope_moss" } },
    },
    params = {
        { name = "moss_coverage", slot = 26, default_val = 0.45 },
        { name = "roughness_bias", slot = 9, default_val = 0.72 },
    },
})

Stage.define.vfx_graph("vfxgraph:erosion_mist", {
    max_particles_ml = 128,
    max_particles_dh = 1024,
    max_nodes = 16,
    strobe_safe = true,
    nodes = {
        { id = "curl_advect", op = "curl_noise_3d", param_slot = 0 },
        { id = "soft_fade", op = "depth_fade", inputs = { "curl_advect" }, param_slot = 1 },
    },
})

Stage.define.custom_shader("proc:stylized_rim_dt", {
    stage = "fragment_surface",
    wgsl_asset = "pack:procgen/stylized_rim_dt.wgsl",
    entry_point = "fs_procgen_rim",
    tiers = { "DL", "DH" },
    mobile_fallback = "stylized_pbr",
    max_samplers = 4,
    single_exit_verified = true,
})

Stage.define.compute_kernel("proc:erosion_normal_dt", {
    wgsl_asset = "pack:procgen/erosion_normal_dt.wgsl",
    entry_point = "cs_erosion_normal",
    workgroup_size = { 8, 8, 1 },
    workgroup_sram_bytes = 2048,
    ssbo_bindings = 3,
    tiers = { "DL", "DH" },
    mobile_fallback = "stage_job_simd",
    readback = false,
})
