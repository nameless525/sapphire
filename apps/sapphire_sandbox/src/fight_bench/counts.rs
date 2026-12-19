//! What a bench of a fight or a walk counts beside its times (M5 B4): what each frame submitted, pass by pass
//! (`RenderStats::passes`), the ambient pass's compute dispatches and the reflection probes' among them
//! (M5 L3), what it skinned and lit, what the asset server held and let in, what animation posed, held and
//! thinned and in how many jobs (M5 C1), how many of a zone's ambient characters stood and how many of them
//! were in view (M5 C10), and the kind of core the frame's main thread was on.
//!
//! - **Counts need no rounds:** the same walk or fight draws the same frames, so a count row's spread is the
//!   scene's, not the machine's. Each is logged per phase with its 50th and 95th percentile, its worst
//!   frame, the tick and the metres walked it fell on, its total over the phase's frames, and spec §3.4's
//!   view budget where it has one (2,500 of the main view's draw calls and 64 lights a desktop frame, 700 and 8
//!   a phone's: m5-plan §3 puts the draws on `main draws`, and `draw calls`, every pass's, has none), and exit
//!   test 2's where it has one ([`Budget`], M5 Z2): nothing over a pool's budget in use and nothing loaded on
//!   the frame's thread, what's decoded and waiting held to the run's admission cap, and the streamed textures
//!   to the pool the run holds (`--texture-pool` where given), both read from its asset server. A row
//!   every frame read zero of says `not exercised`: nothing on this walk or fight fed it (a fourth cascade
//!   on a tier of three, say).
//! - **A plain bench of a walk** (`--zone-walk` with `--draw-every <n>`, which `bench.rs` runs) logs the same
//!   rows over the frames it drew ([`DrawnCounts`], M5 X4): only every `n`th frame runs its graph, and one
//!   that doesn't submits nothing. They're what CI's scale lane holds on a software GPU (`cargo xtask
//!   counts`), and they time nothing. So does a fight's bench under `--draw-every`, over the frames of its one
//!   phase that drew (M5 B5).
//! - **Core kinds:** each frame samples which kind of core the main thread was on as its CPU work ended
//!   (`sapphire_platform::current_core`: the chip's performance level, named as the OS names it), and each
//!   phase logs its frames' CPU and GPU times split by kind, which is what explained a ×2.6–3 spread between
//!   runs of one build on the MacBook: a frame on an efficiency core, its level 1. Beside
//!   them, the thread's CPU time over those frames (M6 B3), which says whether a slow frame worked or waited,
//!   and how many took over 4 ms of CPU frame (`cpu_over_4ms`: M6 J3's kill line, by the kind of core).

use std::time::Duration;

use sapphire_assets::{AssetBudgets, AssetKind, AssetStats};
use sapphire_platform::CoreKind;
use sapphire_render::graph::GraphStats;
use sapphire_render::terrain::TerrainStats;
use sapphire_render::{
    DrawListChange, FieldStats, FrameCounts, PIPELINE_PASSES, RenderStats, RunStats, StateChanges,
    UnseenDraws,
};
use sapphire_stage::TextureStreamingStats;
use sapphire_stage::animate::ClearanceMeasures;

use super::{Phase, Traced, spread};
use crate::LOG_TARGET;
use crate::offscreen::Stage;

/// What a frame counted, beside its times.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counted {
    pub passes: FrameCounts,
    /// The pipelines, materials and mesh streams the mesh passes set (M5 D1).
    pub state_changes: StateChanges,
    /// Of them, the pipelines each mesh pass set, in `sapphire_render::PIPELINE_PASSES`' order (M5 X4):
    /// set by [`Self::with_stage`], so the overlay's counts (`with_scene` alone) leave them 0. A pass counts
    /// as it runs, so a frame whose graph never ran (`--draw-every`'s lost frames) reads 0 in every one.
    pub pipelines_by_pass: [u32; PIPELINE_PASSES.len()],
    /// The ambient pass's compute dispatches, and of them the reflection probes' composition and prefilter
    /// (`AmbientStats::dispatches`, `AmbientStats::probe_dispatches`): compute work, which draws nothing.
    pub ambient_dispatches: u32,
    pub probe_dispatches: u32,
    /// The reflection probes the frame composed (`AmbientStats::composed_probes`), and whether its passes read a set
    /// shown under a cover before it was whole (`AmbientStats::read_unmade`, M6 E4: never, by construction).
    pub probes_composed: u32,
    pub read_unmade: bool,
    /// The reflection probe sets the renderer holds and their keys' bytes (`AmbientStats::probe_sets`,
    /// `AmbientStats::probe_key_bytes`, M6 E4): one zone's after a trip.
    pub probe_sets: u32,
    pub probe_key_bytes: u64,
    /// The instanced runs the view lists formed (M5 D2).
    pub runs: RunStats,
    /// Scene instances, and of the skinned ones those skinned this frame, their joints and vertices.
    pub instances: u32,
    pub skinned: u32,
    pub joints: u32,
    pub skinned_vertices: u32,
    /// Local lights the frame drew with, culled, and dropped past the tier's cap.
    pub lights: u32,
    pub lights_culled: u32,
    pub lights_dropped: u32,
    /// The asset server's: bytes admitted and reads held back this frame, and bytes decoded and waiting.
    pub admitted: u64,
    pub reads_held: u64,
    pub decoded_waiting: u64,
    /// Loads the frame's thread did in play since the last frame counted (exit test 2,
    /// `sapphire_core::frame_loads`): reads, decodes and checks, which the asset server's workers do. The bench
    /// fills it in; [`Self::of`] leaves it 0.
    pub frame_thread_loads: u64,
    /// The texture and mesh pools' bytes, and what every pool held over its budget, in use.
    pub texture_pool: u64,
    pub mesh_pool: u64,
    pub over_budget: u64,
    /// Bytes the frame uploaded.
    pub uploaded: u64,
    /// The renderer's mesh pool on the GPU: what its buffers hold, and its floor, which a compaction
    /// gives the rest back down to (M5 D9).
    pub mesh_pool_capacity: u64,
    pub mesh_pool_floor: u64,
    /// Bytes of texture levels the renderer wrote raising textures this frame (M5 M4), and the bytes
    /// the app gave back to the asset server, lowered levels (`AssetStats::given_back`).
    pub raised: u64,
    pub given_back: u64,
    /// Animation's (M5 C1, `AnimStats`): characters with something to play, those posed, those a level
    /// held, those posed below full or held, those held off screen, and the jobs they ran in (0 on the
    /// frame's thread).
    pub animated: u32,
    pub posed: u32,
    pub held: u32,
    pub thinned: u32,
    pub off_screen: u32,
    pub animation_jobs: u32,
    /// Characters whose spring bones stepped and wrote their pose (M5 C12, `AnimStats::springs`): a
    /// party's member on the field and every enemy with chains, against the ambient's none.
    pub springs_stepped: u32,
    /// Secondary motion's entries and the clothes' clearance (M6 J1, `AnimStats`): characters whose springs
    /// entered (seeded or settled from the pose), characters whose clearance solved any part, the parts it
    /// solved all told, and the characters whose clearance solved every part at once.
    pub spring_entries: u32,
    pub clearance_solves: u32,
    pub clearance_parts: u32,
    pub clearance_whole: u32,
    /// What the clothes' clearance measured to solve (M6 J1d, `ClearanceMeasures`): depth reads, probes read
    /// against the garment, probes built, probes tested against an arm, garment reads on an axis posed since it
    /// last refit (0 keeps the bounded search exact), and updates whose bounded and full searches differed
    /// under `--spring-search check` (0).
    pub clearance_measures: ClearanceMeasures,
    /// The air on hair and cloth (M6 Y3, `AnimStats`): characters whose springs stepped leaning into air that
    /// isn't calm, each one sample of the wind field, and the chains it moved, all told.
    pub wind_rigs: u32,
    pub wind_chains: u32,
    /// Face clips a timeline played that their characters refused (M6 A23, `AnimStats::face_clips_refused`):
    /// one that moves joints, fits another mesh or isn't a clip of the character's graph, a frame each.
    pub face_clips_refused: u32,
    /// A zone's ambient characters (M5 C10, `AmbientStats`): those standing, and of them those a view or
    /// its shadow shows.
    pub ambient_spawned: u32,
    pub ambient_in_view: u32,
    /// Of those in view, the ones in the animation levels' middle and far bands, and the people holding
    /// spring bones' state (M5 C11), which none do.
    pub ambient_middle_band: u32,
    pub ambient_far_band: u32,
    pub ambient_springs: u32,
    /// Skinned instances every view drew past their first level (M5 C11, `SkinningStats::coarser`).
    pub skinned_coarser: u32,
    /// Instances skinned with a new pose that is their last pose again, every joint and morph weight, and
    /// the vertices they skinned (M6 B8, `SkinningStats::same_pose`).
    pub same_pose: u32,
    pub same_pose_vertices: u32,
    /// Vertices skinned with a new pose whose joints, and weights if a morph target moves them, held since
    /// their instance's last pose, and the instances with any (M6 B8, `SkinningStats::still_vertices`).
    pub still_vertices: u32,
    pub still_instances: u32,
    /// Instances the main view drew last frame at another level of detail (M5 D4, `LevelStats`).
    pub level_switches: u32,
    /// The texture streamer's (M5 M5): textures in debt and the worst debt in frames, levels raised and
    /// lowered and lowers waiting their turn, bytes held against its pool, the tails' share and what the
    /// views would have it hold. What its work took is [`Timed`]'s.
    pub textures_in_debt: u64,
    pub worst_texture_debt: u64,
    pub levels_raised: u64,
    pub levels_lowered: u64,
    pub lowers_waiting: u64,
    /// Textures whose levels started loading (the trace's alone, no row).
    pub texture_starts: u64,
    pub streamed_bytes: u64,
    pub streamed_pool: u64,
    pub texture_tails: u64,
    pub texture_wanted: u64,
    /// The characters' capsules by cluster (M5 L18, `CapsuleBinStats`): the capsules binned in the
    /// shadows' and AO's lists, the main view's clusters with any bit set, the bits set over them all,
    /// and the most one cluster holds, which is the most lookups a pixel walks.
    pub shadow_capsules: u32,
    pub occlusion_capsules: u32,
    pub capsule_clusters: u32,
    pub capsule_bits: u32,
    pub capsule_fullest: u32,
    /// The other characters' shadows the characters receive this frame (M6 P1, `ShadowStats`): receiver
    /// and caster pairs read from the caster's map, and from its capsule.
    pub received_from_maps: u32,
    pub received_from_capsules: u32,
    pub received_traded: u32,
    /// Spot lights' shadow tiles (M5 L16, `ShadowStats`): drawn again this frame, sampled as
    /// drawn before, and the spot layer's bytes the spot pass loaded.
    pub spot_tiles_redrawn: u32,
    pub spot_tiles_cached: u32,
    pub spot_load_bytes: u64,
    /// The insets' pictures and character targets held while shown, and the transient bytes the ones drawn this
    /// frame take, their scene's color and depth (`InsetStats`; M6 E2 prices a cut-in's supersample by them).
    pub inset_held_bytes: u64,
    pub inset_drawn_bytes: u64,
    /// The interface's quads the frame draws, the HUD's among them (`UiStats::quads`; M6 W26's look counts by it).
    pub ui_quads: u32,
    /// The cascades drawn this frame, the cached ones among them drawn under the fit they had
    /// since something in them changed, and the casters that change their depth without the plan
    /// seeing it (M5 D8, `ShadowStats`).
    pub cascades_drawn: u32,
    pub cached_cascades_redrawn: u32,
    pub moving_shadow_casters: u32,
    /// Halves of held cascades' refits drawn this frame (M6 S1b, `ShadowStats::refit_halves`): 0 where every refit
    /// draws whole.
    pub cascade_refit_halves: u32,
    /// Bit `i`: cascade `i` drew its refit's first half this frame, and its second (M6 S1f,
    /// `ShadowStats::refit_masks`): which cascades' triangles each half's row sums.
    pub cascade_refit_masks: [u8; 2],
    /// The cascades the foliage field's chunks left stale this frame by changing their casting level (M6 W28c,
    /// `ShadowStats::field_restaled`): those whose kept maps the change reaches, or every one with
    /// `--field-cast-masks off`.
    pub field_cascades_restaled: u32,
    /// The cascades whose bounds were reduced this frame, each one drawn where the shadows classify (M6 S3,
    /// `ShadowStats::cascade_bounds`).
    pub cascade_bounds: u32,
    /// The frame's shadows took a step of the quantized key light, or held one back (M6 S1, `ShadowStats`).
    pub light_steps: u32,
    pub light_steps_held: u32,
    /// The character pixel's counters (M6 B6, `RenderStats::measured`, a dev sandbox's `--measure-pixels`):
    /// the newest frame the GPU counted, a few frames before this one, so a row's spread is the pixel's and its
    /// total counts a reading once a frame. 0 where they aren't built.
    pub character_pixels: u32,
    pub hull_pixels: u32,
    pub upscale_groups: u32,
    pub flat_upscale_groups: u32,
    /// The unseen draws' counter (M6 J7, `RenderStats::unseen`, a dev sandbox's `--measure-occlusion`): the
    /// newest frame the GPU counted, a few frames before this one, as the character pixel's. 0 where it isn't
    /// built.
    pub unseen: UnseenDraws,
    /// The probe grid's per-pixel lookups by path (M6 E3, `RenderStats::measured` under
    /// `--measure-probe-paths`, read as the character pixel's are): an open cell, a walled cell its class serves,
    /// a walled cell read whole, a cell with a corner outside the kept bricks, a point past the grid's box or in an
    /// empty brick.
    pub probe_lookups_open: u32,
    pub probe_lookups_classed: u32,
    pub probe_lookups_walled: u32,
    pub probe_lookups_edge: u32,
    pub probe_lookups_outside: u32,
    /// The cascade lookups by path (M6 S3, `RenderStats::measured` under `--measure-shadow-paths`): the main
    /// view's opaque environment and foliage pixels by their lookups' costliest path: none (past the cascades'
    /// reach), classified lit, classified shadowed, filtered by the tent.
    pub shadow_lookups_none: u32,
    pub shadow_lookups_lit: u32,
    pub shadow_lookups_shadowed: u32,
    pub shadow_lookups_filtered: u32,
    /// The sky's pixels (M6 W4c, `RenderStats::measured` under `--measure-sky-deck`, read as the character pixel's
    /// are): the main view's pixels the sky shaded, and those in 2 × 2 quads a storm deck covers whole, which skip
    /// the layers under it.
    pub sky_pixels: u32,
    pub sky_pixels_whole_deck: u32,
    /// The far line's swaps (M6 J7b, `ViewCullingStats::proxied_cells` and the two beside it): zone cells drawn as
    /// their proxies, and the instances and surface draws those stood in for.
    pub proxied_cells: u32,
    pub replaced: u32,
    pub replaced_draws: u32,
    /// The foliage field's (M6 G2a, `RenderStats::foliage_field`): its cull, levels and draws.
    pub foliage_field: FieldStats,
    /// Grass's interaction buffer's (M6 W15b, `RenderStats::grass_trail`): its writes and refills.
    pub grass_trail: sapphire_render::GrassTrailStats,
    /// The zone's cells on their way to the field (M6 G2b, `Content::zone_field_stats`): held, sent, and grass queued.
    pub zone_field: sapphire_world::field::FieldCellStats,
    /// The pixels the frame's effect sprites and ribbons shade, every layer counted (M6 B5, `VfxRenderStats::pixels`):
    /// the effects' fill, estimated from their quads as they're sorted.
    pub effect_pixels: u64,
    /// The pixels the frame's mesh particles and stateless particles shade, beside the sprites' and ribbons' (M6 Z3,
    /// `VfxRenderStats::mesh_particle_pixels` and `stateless_pixels`): falling leaves, debris and mist sheets, which
    /// `effect_pixels` doesn't see.
    pub mesh_particle_pixels: u64,
    pub stateless_pixels: u64,
    /// The effects' view test (M6 E1, `VfxRenderStats::effects_tested` and `effects_culled`): the live effects with
    /// anything to draw, those of them wholly off screen, which drew nothing, and whether the test ran on live
    /// effects (1) and whether every one was off screen (1), so a row's total counts such frames.
    pub effects_tested: u32,
    pub effects_culled: u32,
    pub effect_frames: u32,
    pub effect_frames_all_culled: u32,
    /// The effects' sprites drawn and, of them, those drawn as painted sheets' frames (M6 N4b,
    /// `VfxRenderStats::sprites` and `textured_sprites`), and the effects atlases resident: their bytes on the GPU
    /// and their layers.
    pub effect_sprites: u32,
    pub textured_sprites: u32,
    /// Of them, those whose look was held on a drawing clock and those lit in bands (M6 N5,
    /// `VfxStats::stepped_sprites` and `VfxRenderStats::banded_sprites`).
    pub stepped_sprites: u32,
    pub banded_sprites: u32,
    /// The strips drawn in banded light (M6 N6b, `VfxRenderStats::banded_strips`).
    pub banded_strips: u32,
    pub effect_atlas_bytes: u64,
    pub effect_atlas_layers: u32,
    /// A zone's terrain (M6 W13a, `RenderStats::terrain`): the main view's patches by level, the shadow cascades'
    /// patches, and its pages resident and uploaded this frame, a quarter counting as a patch. Zero without one.
    pub terrain: TerrainStats,
    /// The stateless particles (M6 N8b, `VfxRenderStats::stateless_*`): instances the effects worlds wrote, the
    /// view test culled, drew and the cap left out; the slots drawn and left out; their draws and bytes.
    pub stateless_written: u32,
    pub stateless_culled: u32,
    pub stateless_instances: u32,
    pub stateless_left_out: u32,
    pub stateless_particles: u32,
    pub stateless_particles_left_out: u32,
    pub stateless_draws: u32,
    pub stateless_bytes: u64,
    /// Eye adaptation (M6 V4, `PostStats::adaptation` and `RenderStats::adaptation`): whether its pass ran, and its
    /// offset from the authored exposure in thousandths of an EV, read back a few frames late, as the character
    /// pixel's counters are.
    pub adaptation_passes: u32,
    pub adaptation_offset_milli_ev: i32,
    /// Glare (M6 V15, `PostStats::glare` and `PostStats::glare_reads`): whether its arms drew, and the bilinear reads
    /// they took at their level of the bloom chain, two a tap.
    pub glare_frames: u32,
    pub glare_reads: u64,
    /// The world's own effects (M6 N9, `Scene::world_effect_stats`): those playing, a zone's placed effects whose
    /// places are in, and those placed effects started and stopped by their residency or their hours this frame.
    pub world_effects: u32,
    pub world_effects_resident: u32,
    pub world_effects_spawned: u32,
    pub world_effects_stopped: u32,
    /// Each effects world's own (M6 N10): combat's (`VfxRenderStats::simulation`, the frame's first writer) and the
    /// world's (`WorldEffectStats::vfx`): effects playing (the world's are `world_effects`), live CPU particles,
    /// stateless instances written, events fired since the frame before, the effects thinned and stopped by their
    /// distance from the eye, and B5's pixel estimate apart (`VfxRenderStats::world_pixels`, combat's the rest).
    pub combat_effects: u32,
    pub combat_particles: u32,
    pub combat_stateless: u32,
    pub combat_events: u32,
    pub combat_effects_thinned: u32,
    pub combat_effects_stopped: u32,
    pub combat_effect_pixels: u64,
    pub world_particles: u32,
    pub world_stateless: u32,
    pub world_events: u32,
    pub world_effects_thinned: u32,
    pub world_effects_stopped_by_distance: u32,
    pub world_effect_pixels: u64,
    /// Ribbons and beams (M6 N6): the ribbon points the renderer drew (`VfxRenderStats::ribbon_points`, trails' and
    /// strips'), and each world's strips (its emitters' ribbons and beams, `VfxStats::strips`) and their points
    /// written (`VfxStats::strip_points`), which share the tier's ribbon points with the trails.
    pub vfx_ribbon_points: u32,
    pub combat_strips: u32,
    pub combat_strip_points: u32,
    /// The combat world's ribbon points, trails' and strips', refused past the tier's cap (M6 N11,
    /// `VfxStats::dropped_ribbon_points`): a running total since the world last started over, as `combat mesh
    /// particles dropped` is, not a frame's; a strip's alone while the trails take theirs first.
    pub combat_ribbon_points_dropped: u64,
    pub world_strips: u32,
    pub world_strip_points: u32,
    /// Effects' lights (M6 N13): each world's lights cast this frame (`VfxStats::lights`), under the tier's cap on
    /// both together, and those the cap refused, both worlds'.
    pub combat_effect_lights: u32,
    pub world_effect_lights: u32,
    pub effect_lights_refused: u32,
    /// Particles' bends the renderer drew into the offsets (M6 N13, `VfxStats::sprite_bends`), both worlds', in the
    /// distortion pass ("Particles, distortion"): 0 on a tier without bends.
    pub bend_sprites: u32,
    /// A river's sites among the world's placed effects (M6 H3b, `WorldEffectStats::water_sites`): those resident,
    /// and those of them firing, playing and not stopped by their distance from the eye (M6 N10's levels).
    pub water_sites: u32,
    pub water_sites_firing: u32,
    /// The zone's ambient life (M6 V9, `Scene::ambient_life_stats`): the kinds of mote live, the motes they draw
    /// all told and by kind in rank order (the nearest and most specific first), and those past the tier's.
    pub ambient_kinds: u32,
    /// Kinds that would play but whose effect the library hasn't, or that has none stateless
    /// (`AmbienceStats::missing`): a misspelled ambience lays nothing, so it's counted here.
    pub ambient_kinds_missing: u32,
    pub ambient_motes: u32,
    pub ambient_motes_by_kind: [u32; 3],
    pub ambient_motes_left_out: u32,
    /// Motes stopped copies still draw as they fade, within the tier's with the live ones'.
    pub ambient_motes_fading: u32,
    /// Mesh particles (M6 N7): those the renderer drew (`VfxRenderStats::mesh_particles`) and the instanced calls
    /// their runs took (`mesh_runs`), and each world's written and dropped past its cap (`VfxStats::mesh_particles`,
    /// `dropped_mesh_particles`, counted each frame).
    pub vfx_mesh_particles: u32,
    pub vfx_mesh_runs: u32,
    /// Effect mesh layers the renderer drew (M6 Z3): its effect meshes less the mesh particles among them
    /// (`VfxRenderStats::meshes` − `mesh_particles`), each an effect's shape at its age, a lightning strike's bolt
    /// among them, which exit test 15's day holds.
    pub vfx_mesh_layers: u32,
    pub combat_mesh_particles: u32,
    pub combat_mesh_particles_dropped: u64,
    pub world_mesh_particles: u32,
    pub world_mesh_particles_dropped: u64,
    /// Falling leaves and petals (M6 G5, `Scene::shed_stats`): the chunks of trees shedding near the eye at the last
    /// step, the leaves falling (against the tier's cap: 48, 32, 24 and 12, under the world's effects), and the blows
    /// that burst a canopy, since the stage began.
    pub shedding_chunks: u32,
    pub leaves_live: u32,
    pub leaf_bursts: u64,
    /// Rain and snow (M6 W6, `RenderStats::precipitation`): the drops drawn a frame, every layer's, splashes
    /// counted; the passes drawn after the resolve (1, or 0 where they draw in the main pass or none fall); and the
    /// shelter map's bytes on the GPU.
    pub precipitation_drops: u32,
    pub precipitation_passes: u32,
    pub precipitation_shelter_bytes: u64,
    /// The render passes drawn over the resolved frame (M6 Y5c, `RenderStats::after_resolve_passes`): 1 where froxel
    /// fog's composite, the effects, the rain or the beams draw there, one a family with `--after-resolve-passes
    /// split`.
    pub after_resolve_passes: u32,
    /// Rain meeting water (M6 H6b, `RenderStats::precipitation`): the drops that end at the water's surface, every
    /// layer's, by its box's share under the water's rest surface (none where its pipelines read no water).
    pub precipitation_at_water: u32,
    /// Hail, dust and the far sheets (M6 Y5, `RenderStats::precipitation`): the layers drawn, each one draw; the
    /// far sheets past their drops, every layer's; and the pipelines built for it, 0 or 1.
    pub precipitation_layers: u32,
    pub precipitation_sheets: u32,
    pub precipitation_pipelines: u32,
    /// The storm's sky (M6 Y4, `SkyStats`): 1 on a frame that drew the storm deck, the storm cells standing on its
    /// horizon, as many as the tier draws, and the sky's pipelines built so far (12 with the storm's for the plainest
    /// sky, 6 without).
    pub storm_deck: u32,
    pub storm_cells: u32,
    pub sky_pipelines: u32,
    /// 1 on a frame whose receivers took the storm deck's shadow (M6 V12, `ShadowStats::clouds`).
    pub cloud_shadows: u32,
    /// The storm deck's body's texels baked on the CPU this frame (M6 Y4b, `ShadowStats::deck_texels_baked`): 4,096
    /// as its window first takes the camera, then a row or a column of 64 as it steps; 0 where the tier hashes.
    pub deck_texels_baked: u32,
    /// 1 on a frame whose light shafts streamed through the storm deck's gaps (M6 V16, `PostStats::cloud_shafts`),
    /// and the shafts' pipelines built reading them (`PostStats::cloud_shaft_pipelines`: 1 on a tier with shafts and
    /// cloud shadows).
    pub cloud_shafts: u32,
    pub cloud_shaft_pipelines: u32,
    /// Characters drawn under weather (M6 W9, `RenderStats::wet_characters`): wet, dusted with snow or by a
    /// waterline, instances counted as the renderer lists them.
    pub wet_characters: u32,
    /// The sky's optics (M6 V11, `SkyStats`): how many drew on the frame, of the rainbow, the halo, the aurora and
    /// a moon in a phase other than full (the sky's pipelines grow by four for the plainest sky with them).
    pub sky_optics: u32,
    /// 1 on a frame a lightning flash lit (M6 W8b, Z3; `LightningStats::flash`): what shows the weather struck, since
    /// a strike's bolt is a spawned effect that `world effects spawned` (placed effects) and `world events` (the
    /// effects' own events) don't count.
    pub lightning_flash: u32,
    /// Light beams (M6 V10, `RenderStats::beams`): those the frame offered and those it drew, the nearest and
    /// brightest in the tier's cap of slots of view (about the cap, more while beams straddle the view's edge or
    /// stand near a tie, at most 16); their pass after the resolve (1, or 0 in the main pass or with none); and
    /// whether the shafts drew from the moon (`PostStats::moon_shafts`), which the `night-lamps` probe reads.
    pub beams_offered: u32,
    pub beams_drawn: u32,
    pub beam_passes: u32,
    pub moon_shafts: u32,
    /// Froxel fog (M6 V14a, `RenderStats::froxels`): the froxels the frame lit (the grid's 589,824, or 0); the local
    /// lights its light pass read the clusters' lists from (the frame's drawn lights, every one binned, whether or
    /// not it reaches the grid); and of those, the lights whose drawn beams it left their air to (one glow a lamp,
    /// `FroxelStats::left_to_beams`).
    /// The `froxel-fog` probe reads them.
    pub froxels_lit: u32,
    pub froxel_lights: u32,
    pub froxel_lights_left_to_beams: u32,
    /// The characters' breath in the cold (M6 Y7, `Scene::breath_stats`): characters breathing, the tier's nearest
    /// within 12 m, and their puffs playing among the world's effects.
    pub characters_breathing: u32,
    pub breath_puffs: u32,
    /// The water surface (M6 W3b, `RenderStats::water`): its draws from above and below, the main view's pixels
    /// the drawn bodies' bounds cover (an upper bound of what it shades), and its bodies' info textures' bytes.
    pub water_draws: u32,
    pub water_underside_draws: u32,
    pub water_pixels: u64,
    pub water_info_bytes: u64,
    /// The water's waves (M6 H1a): the Gerstner waves the drawn bodies summed (`WaterStats::waves`), and the heights
    /// the stage's twin answered over a body (`Scene::water_twin_stats`), spec §3.2's "Water: the wave twin" row.
    pub water_waves: u32,
    pub water_twin_evaluations: u32,
    /// Ice (M6 V6, `RenderStats::ice_surfaces`): whether the frame drew a frozen body as ice, the bodies drawn, the
    /// main view's pixels their bounds cover (an upper bound of what the ice shades), and its pipelines, once built.
    pub ice_frames: u32,
    pub ice_draws: u32,
    pub ice_pixels: u64,
    pub ice_pipelines: u32,
    /// The zone's floaters (M6 H5, `Scene::floater_stats`): those placed, and those riding the twin, at most the
    /// tier's cap.
    pub floaters: u32,
    pub floaters_riding: u32,
    /// Their collisions (M6 H5b, `FloaterStats`), summed over the frame's steps: the pairs pushed apart (two
    /// floaters, or a floater and a body in the water), the moves the water's edge or the stage's ground stopped,
    /// and the overlap queries of that ground.
    pub floater_contacts: u32,
    pub floater_ground_stops: u32,
    pub floater_ground_queries: u32,
    /// The rings on the water (M6 W5): those the water read (`WaterStats::ring_events`, at most the tier's), those
    /// it didn't (the stage's live but past the tier's this frame, ring-frames over a run, and past its most kept,
    /// `WakeStats::dropped`), the splashes the stage spawned among the world's effects and those refused, and the
    /// swim events their list dropped before a presented frame drained them (`Scene::wake_stats`).
    pub water_ring_events: u32,
    pub water_ring_events_dropped: u32,
    pub water_splashes: u32,
    pub water_splashes_dropped: u32,
    pub water_swim_events_dropped: u32,
    /// The waders (M6 H6b, `Scene::wake_stats`): bodies on their feet followed in the water this frame
    /// (`WakeStats::waders`), and their marks (legs' rings, steps in and landings) and wake rings made since the last
    /// frame, on the same rings and cap as the swimmers'.
    pub water_waders: u32,
    pub water_wading_marks: u32,
    pub water_wading_points: u32,
    /// The zone's fog volumes (M6 V2, `Scene::zone_fog_volumes`), those the frame drew (`FogStats::volumes_drawn`,
    /// at most the tier's), and the frame's uniform bytes (`FogStats::frame_uniform_bytes`), the volumes' among
    /// them.
    pub fog_volumes_zone: u32,
    pub fog_volumes_drawn: u32,
    pub frame_uniform_bytes: u32,
    /// Of the fog volumes drawn, those the main view's cull leaves in, whatever the arm (M6 W28b,
    /// `FogStats::volumes_in_view`): under `view`, those the rays through its pixels walk, the rest skipped.
    pub fog_volumes_in_view: u32,
    /// Rain on surfaces (M6 W7, `RenderStats::rain_surfaces`): the ring layers a puddle walked, whether walls
    /// streaked and whether the wet frame read a shelter map, each 0 on a dry frame.
    pub wet_ring_layers: u32,
    pub wet_streaks: u32,
    pub wet_shelter: u32,
    /// Screen-space reflections (M6 W10, `RenderStats::screen_reflections`): whether the frame traced (on a desktop
    /// tier, a frame with something that asks: a wet surface, water, a reflective character), whether it read water,
    /// and the pixels its pass ran over, 0 on a frame that didn't. Under `--measure-pixels`, the pixels that marched,
    /// their hits and their fallbacks to the probe: the newest frame the GPU counted, a few frames before this one, as
    /// the character pixel's; 0 where they aren't built.
    pub ssr_frames: u32,
    pub ssr_water: u32,
    pub ssr_pixels: u64,
    pub ssr_marched: u32,
    pub ssr_hits: u32,
    pub ssr_fallbacks: u32,
    /// The characters mirrored in water (M6 W11, `RenderStats::planar_reflection`): whether the frame mirrored them
    /// (Mobile-High, water drawn with a character within reach of it) and the listed instances it mirrored, 0 on a
    /// frame that didn't.
    pub planar_frames: u32,
    pub planar_characters: u32,
    /// The sea's grid's draws and the vertices they stand (M6 H1b).
    pub water_grid_draws: u32,
    pub water_grid_vertices: u64,
    /// Drawn bodies whose water runs (M6 H3b, `WaterStats::flowing`): a river's.
    pub water_flowing: u32,
    /// The water's surface draws with its look as it ships (M6 H8a).
    pub water_look_draws: u32,
    /// Those drawing the bank's copy of their margin too (M6 H8a).
    pub water_bank_draws: u32,
    /// Darkness (M6 V3): the dark volumes the frame drew and the lights lifting them (`FogStats::dark_volumes`,
    /// `FogStats::lifts_drawn`), and the priority lights it drew, the party's carried light while it is on
    /// (`LightStats::priority`), which a phone's cap never drops.
    pub dark_volumes: u32,
    pub fog_lifts: u32,
    pub carried_lights: u32,
    /// The weather's cover (M6 V5, `RenderStats::cover_surfaces`): whether the frame drew through the cover
    /// pipelines and whether they glint, and its snow, sand and frost in thousandths, each 0 on a bare frame.
    pub cover_frames: u32,
    pub cover_glints: u32,
    pub cover_snow: u32,
    pub cover_sand: u32,
    pub cover_frost: u32,
    /// The footprints (M6 V7): the prints the stage's pool holds and those it laid and saw filled back in this frame
    /// (`Scene::footprint_stats`), and the ground decals and stamps the main pass drew (`VfxRenderStats::decals`,
    /// `::stamps`), and the stamps' atlas resident (`::stamp_atlas_bytes`: 5,592,400 once it's made, else 0).
    pub stamps_live: u32,
    pub stamps_laid: u32,
    pub stamps_refilled: u32,
    pub stamps_drawn: u32,
    pub stamp_atlas_bytes: u64,
    pub decals_drawn: u32,
    /// The refraction copy (M6 W4, `WaterStats::refraction_copies` and `refraction_bytes`): 1 and its bytes on a
    /// desktop frame with a surface drawn.
    pub water_refraction_copies: u32,
    pub water_refraction_bytes: u64,
    /// The dive's caustics (M6 H4, `WaterStats::dive_passes`): 1 on a desktop frame under water by day, not under
    /// ice (M6 Z3).
    pub water_dive_passes: u32,
    /// 1 on a frame the camera is under water (M6 W4, `FogStats::underwater`).
    pub under_water: u32,
    /// The rain's ring layers the drawn water walked (M6 H6).
    pub water_rain_rings: u32,
    /// The weather on foliage (M6 G4, `RenderStats::foliage_weather`): whether the frame's foliage drew through its
    /// weathered pipelines, and the foliage pipelines built with the weather's constant.
    pub foliage_weather_frames: u32,
    pub foliage_weather_pipelines: u32,
    /// What the renderer's bookkeeping worked on (M6 J6), for `--bench-trace` alone, never count rows: the frame
    /// graph's passes run and culled and its transients (`GraphStats`), 0 on a frame whose graph never ran
    /// (`Stage::lose_frames`), and the draw list's builds so far, patched or whole (`RenderStats::draw_list_builds`),
    /// which step on a frame that built it; then (M6 J6b) its patches so far (`RenderStats::draw_list_patches`) and
    /// the records the frame's build wrote for upload (`RenderStats::draw_records_written`).
    pub graph_passes: u32,
    pub graph_culled: u32,
    pub graph_transients: u32,
    pub draw_list_builds: u32,
    pub draw_list_patches: u32,
    pub draw_records: u32,
    /// Ragdolls (M6 A10, `AnimStats`): those held against the tier's cap, asleep or awake, the requests the
    /// cap refused, the drops ended after too long in the air, and the stepping's work: sub-steps run,
    /// contacts held and joint solves, all told; and what the solver had no room for (pairs, contacts and
    /// ground shapes).
    pub ragdolls: u32,
    pub ragdolls_refused: u32,
    pub ragdolls_lost: u32,
    pub ragdoll_substeps: u32,
    pub ragdoll_contacts: u32,
    pub ragdoll_joint_solves: u32,
    pub ragdoll_dropped: u32,
    /// Pairs of held ragdolls whose boxes met (M6 A11): ragdolls pass through each other.
    pub ragdolls_meeting: u32,
    /// Falls that came to rest and gave their ragdoll back, their fighters lying as they fell (M6 A11).
    pub ragdolls_rested: u32,
    /// Powered heavy-hit reactions (M6 A12): those held (within `ragdolls`), started, refused past the cap
    /// (within `ragdolls_refused`), handed back late and handed back forced.
    pub ragdolls_powered: u32,
    pub ragdolls_powered_started: u32,
    pub ragdolls_powered_refused: u32,
    pub ragdolls_powered_late: u32,
    pub ragdolls_powered_forced: u32,
}

impl Counted {
    /// Charge loads up to now once, including work on skipped frames.
    fn collect_loads(&mut self, previous: &mut u64) {
        let loads = sapphire_core::frame_loads::loads().total();
        self.frame_thread_loads += loads - std::mem::replace(previous, loads);
    }

    /// These counts with the stage's own in its last frame: what animation did (`Scene::anim_stats`) and
    /// which of a zone's ambient characters stood (`Scene::ambient_stats`), and the pipelines its renderer's
    /// mesh passes set, by pass.
    pub(super) fn with_stage(self, stage: &Stage, uploaded: u64) -> Self {
        // A lost frame's graph never ran, so the executor still holds the last one's.
        let graph = if stage.lose_frames { GraphStats::default() } else { stage.graph.stats() };
        Self {
            uploaded,
            pipelines_by_pass: stage.renderer.pipelines_by_pass(),
            graph_passes: graph.passes,
            graph_culled: graph.culled,
            graph_transients: graph.transients,
            ..self.with_scene(&stage.scene).with_field(stage.content.zone_field_stats())
        }
    }

    /// The grass ring's stopwatches are the CPU table's (`Timed`), never count rows (M6 W15a).
    pub(crate) fn with_field(mut self, field: sapphire_world::field::FieldCellStats) -> Self {
        self.zone_field =
            sapphire_world::field::FieldCellStats { grass_place_micros: 0, grass_wait_micros: 0, ..field };
        self
    }

    /// These counts with `scene`'s own in its last frame (as [`Self::with_stage`]), for the overlay's
    /// counts panel (M5 X1).
    pub(crate) fn with_scene(self, scene: &sapphire_stage::Scene) -> Self {
        let anim = scene.anim_stats();
        let ambient = scene.ambient_stats();
        let world_effects = scene.world_effect_stats();
        let life = scene.ambient_life_stats();
        let footprints = scene.footprint_stats();
        Self {
            ambient_kinds: life.kinds(),
            ambient_kinds_missing: life.missing,
            ambient_motes: life.motes,
            ambient_motes_by_kind: life.live.map(|live| live.map_or(0, |live| live.motes)),
            ambient_motes_left_out: life.left_out,
            ambient_motes_fading: life.fading,
            water_twin_evaluations: scene.water_twin_stats().evaluations,
            floaters: scene.floater_stats().placed,
            floaters_riding: scene.floater_stats().riding,
            floater_contacts: scene.floater_stats().contacts,
            floater_ground_stops: scene.floater_stats().ground_stops,
            floater_ground_queries: scene.floater_stats().ground_queries,
            water_ring_events_dropped: scene.wake_stats().dropped,
            water_splashes: scene.wake_stats().splashes,
            water_splashes_dropped: scene.wake_stats().splashes_dropped,
            water_swim_events_dropped: scene.wake_stats().swim_events_dropped,
            water_waders: scene.wake_stats().waders,
            water_wading_marks: scene.wake_stats().wading_marks,
            water_wading_points: scene.wake_stats().wading_points,
            world_effects: world_effects.vfx.effects,
            world_effects_resident: world_effects.resident,
            world_effects_spawned: world_effects.spawned,
            world_effects_stopped: world_effects.stopped,
            characters_breathing: scene.breath_stats().breathing,
            breath_puffs: scene.breath_stats().puffs,
            fog_volumes_zone: u32::try_from(scene.zone_fog_volumes().len()).unwrap_or(u32::MAX),
            world_particles: world_effects.vfx.particles,
            world_stateless: world_effects.vfx.stateless,
            world_events: world_effects.vfx.frame_events,
            world_effects_thinned: world_effects.vfx.thinned_effects,
            world_effects_stopped_by_distance: world_effects.vfx.stopped_effects,
            world_strips: world_effects.vfx.strips,
            world_strip_points: world_effects.vfx.strip_points,
            world_effect_lights: world_effects.vfx.lights,
            // The world's refused beside combat's, which the renderer's stats gave.
            effect_lights_refused: self.effect_lights_refused + world_effects.vfx.refused_lights,
            water_sites: world_effects.water_sites,
            water_sites_firing: world_effects.water_sites_playing,
            stamps_live: footprints.live,
            stamps_laid: footprints.laid,
            stamps_refilled: footprints.refilled,
            world_mesh_particles: world_effects.vfx.mesh_particles,
            world_mesh_particles_dropped: world_effects.vfx.dropped_mesh_particles,
            shedding_chunks: scene.shed_stats().chunks,
            leaves_live: scene.shed_stats().leaves,
            leaf_bursts: scene.shed_stats().bursts,
            animated: anim.characters,
            posed: anim.evaluated,
            held: anim.held,
            thinned: anim.thinned,
            off_screen: anim.off_screen,
            animation_jobs: anim.jobs,
            springs_stepped: anim.springs,
            spring_entries: anim.spring_entries,
            clearance_solves: anim.clearance_solves,
            clearance_parts: anim.clearance_parts,
            clearance_whole: anim.clearance_whole,
            clearance_measures: anim.clearance_measures,
            wind_rigs: anim.wind_rigs,
            wind_chains: anim.wind_chains,
            face_clips_refused: anim.face_clips_refused,
            ambient_spawned: ambient.spawned,
            ambient_in_view: ambient.in_view,
            ambient_middle_band: ambient.middle_band,
            ambient_far_band: ambient.far_band,
            ambient_springs: ambient.springs,
            ragdolls: anim.ragdolls,
            ragdolls_refused: anim.ragdolls_refused,
            ragdolls_lost: anim.ragdolls_lost,
            ragdoll_substeps: anim.ragdoll_substeps,
            ragdoll_contacts: anim.ragdoll_contacts,
            ragdoll_joint_solves: anim.ragdoll_joint_solves,
            ragdoll_dropped: anim.ragdoll_dropped,
            ragdolls_meeting: anim.ragdolls_meeting,
            ragdolls_rested: anim.ragdolls_rested,
            ragdolls_powered: anim.ragdolls_powered,
            ragdolls_powered_started: anim.ragdolls_powered_started,
            ragdolls_powered_refused: anim.ragdolls_powered_refused,
            ragdolls_powered_late: anim.ragdolls_powered_late,
            ragdolls_powered_forced: anim.ragdolls_powered_forced,
            lightning_flash: u32::from(scene.lightning_stats().flash > 0.0),
            ..self
        }
    }

    /// A frame's counts; `before` is the asset server's at the frame before, for what this one admitted, and
    /// `streaming` the texture streamer's.
    pub(crate) fn of(
        render: &RenderStats,
        assets: &AssetStats,
        before: &AssetStats,
        streaming: &TextureStreamingStats,
    ) -> Self {
        let pool = |kind: AssetKind| -> u64 {
            AssetKind::ALL
                .into_iter()
                .filter(|&counted| AssetBudgets::pool(counted) == kind)
                .map(|counted| assets.resident[counted.index()])
                .sum()
        };
        Self {
            passes: render.passes,
            state_changes: render.state_changes,
            ambient_dispatches: render.ambient.dispatches,
            probe_dispatches: render.ambient.probe_dispatches,
            probes_composed: render.ambient.composed_probes,
            read_unmade: render.ambient.read_unmade,
            probe_sets: render.ambient.probe_sets,
            probe_key_bytes: render.ambient.probe_key_bytes,
            runs: render.runs,
            instances: render.instances,
            skinned: render.skinning.skinned,
            joints: render.skinning.joints,
            skinned_vertices: render.skinning.vertices,
            skinned_coarser: render.skinning.coarser,
            same_pose: render.skinning.same_pose,
            same_pose_vertices: render.skinning.same_pose_vertices,
            still_vertices: render.skinning.still_vertices,
            still_instances: render.skinning.still_instances,
            lights: render.lights.drawn,
            lights_culled: render.lights.culled,
            lights_dropped: render.lights.dropped,
            admitted: assets.admitted_total.saturating_sub(before.admitted_total),
            reads_held: assets.reads_held.saturating_sub(before.reads_held),
            decoded_waiting: assets.decoded_waiting,
            texture_pool: pool(AssetKind::Texture),
            mesh_pool: pool(AssetKind::Mesh),
            over_budget: assets.over_budget.iter().sum(),
            mesh_pool_capacity: render.mesh_pool_capacity,
            mesh_pool_floor: render.mesh_pool.floor,
            raised: render.mip_streaming.bytes_written,
            given_back: assets.given_back.saturating_sub(before.given_back),
            level_switches: render.levels.switches(),
            textures_in_debt: u64::from(streaming.in_debt),
            worst_texture_debt: u64::from(streaming.worst_debt),
            levels_raised: u64::from(streaming.levels_raised),
            levels_lowered: u64::from(streaming.levels_lowered),
            lowers_waiting: u64::from(streaming.lowers_waiting),
            texture_starts: u64::from(streaming.started),
            streamed_bytes: streaming.resident,
            streamed_pool: streaming.pool,
            texture_tails: streaming.tails,
            texture_wanted: streaming.wanted,
            shadow_capsules: render.capsule_bins.shadow_capsules,
            occlusion_capsules: render.capsule_bins.occlusion_capsules,
            capsule_clusters: render.capsule_bins.marked_clusters,
            capsule_bits: render.capsule_bins.bits,
            capsule_fullest: render.capsule_bins.fullest,
            received_from_maps: render.shadows.received_from_maps,
            received_from_capsules: render.shadows.received_from_capsules,
            received_traded: render.shadows.received_traded,
            spot_tiles_redrawn: render.shadows.spot_tiles_drawn,
            spot_tiles_cached: render.shadows.spot_tiles_cached,
            spot_load_bytes: render.shadows.spot_load_bytes,
            inset_held_bytes: render.insets.held_bytes,
            inset_drawn_bytes: render.insets.drawn_bytes,
            ui_quads: render.ui.quads,
            cascades_drawn: render.shadows.cascades_drawn,
            cached_cascades_redrawn: render.shadows.cached_redrawn,
            cascade_refit_halves: render.shadows.refit_halves,
            cascade_refit_masks: render.shadows.refit_masks,
            field_cascades_restaled: render.shadows.field_restaled,
            moving_shadow_casters: render.shadows.moving_casters,
            cascade_bounds: render.shadows.cascade_bounds,
            light_steps: u32::from(render.shadows.light_stepped),
            light_steps_held: u32::from(render.shadows.light_step_held),
            character_pixels: render.measured.character_pixels,
            hull_pixels: render.measured.hull_pixels,
            upscale_groups: render.measured.upscale_groups,
            flat_upscale_groups: render.measured.flat_upscale_groups,
            unseen: render.unseen,
            probe_lookups_open: render.measured.probe_lookups_open,
            probe_lookups_classed: render.measured.probe_lookups_classed,
            probe_lookups_walled: render.measured.probe_lookups_walled,
            probe_lookups_edge: render.measured.probe_lookups_edge,
            probe_lookups_outside: render.measured.probe_lookups_outside,
            shadow_lookups_none: render.measured.shadow_lookups_none,
            shadow_lookups_lit: render.measured.shadow_lookups_lit,
            shadow_lookups_shadowed: render.measured.shadow_lookups_shadowed,
            shadow_lookups_filtered: render.measured.shadow_lookups_filtered,
            sky_pixels: render.measured.sky_pixels,
            sky_pixels_whole_deck: render.measured.sky_pixels_whole_deck,
            proxied_cells: render.view_culling.proxied_cells,
            replaced: render.view_culling.replaced,
            replaced_draws: render.view_culling.replaced_draws,
            foliage_field: FieldStats { cull_time: Duration::ZERO, ..render.foliage_field },
            grass_trail: render.grass_trail,
            effect_pixels: render.vfx.pixels,
            mesh_particle_pixels: render.vfx.mesh_particle_pixels,
            stateless_pixels: render.vfx.stateless_pixels,
            combat_effect_pixels: render.vfx.pixels.saturating_sub(render.vfx.world_pixels),
            world_effect_pixels: render.vfx.world_pixels,
            combat_effects: render.vfx.simulation.effects,
            combat_particles: render.vfx.simulation.particles,
            combat_stateless: render.vfx.simulation.stateless,
            combat_events: render.vfx.simulation.frame_events,
            combat_effects_thinned: render.vfx.simulation.thinned_effects,
            combat_effects_stopped: render.vfx.simulation.stopped_effects,
            combat_strips: render.vfx.simulation.strips,
            combat_strip_points: render.vfx.simulation.strip_points,
            combat_ribbon_points_dropped: render.vfx.simulation.dropped_ribbon_points,
            vfx_ribbon_points: render.vfx.ribbon_points,
            vfx_mesh_particles: render.vfx.mesh_particles,
            vfx_mesh_layers: render.vfx.meshes.saturating_sub(render.vfx.mesh_particles),
            vfx_mesh_runs: render.vfx.mesh_runs,
            combat_mesh_particles: render.vfx.simulation.mesh_particles,
            combat_mesh_particles_dropped: render.vfx.simulation.dropped_mesh_particles,
            combat_effect_lights: render.vfx.simulation.lights,
            effect_lights_refused: render.vfx.simulation.refused_lights,
            bend_sprites: render.vfx.sprite_bends,
            precipitation_drops: render.precipitation.drops,
            precipitation_passes: render.precipitation.passes,
            precipitation_shelter_bytes: render.precipitation.shelter_bytes,
            after_resolve_passes: render.after_resolve_passes,
            precipitation_at_water: render.precipitation.at_water,
            precipitation_layers: render.precipitation.layers,
            precipitation_sheets: render.precipitation.sheets,
            precipitation_pipelines: render.precipitation.pipelines,
            storm_deck: u32::from(render.sky.storm),
            storm_cells: render.sky.storm_cells,
            sky_pipelines: render.sky.pipelines,
            cloud_shadows: u32::from(render.shadows.clouds),
            deck_texels_baked: render.shadows.deck_texels_baked,
            cloud_shafts: u32::from(render.post.cloud_shafts),
            cloud_shaft_pipelines: render.post.cloud_shaft_pipelines,
            wet_ring_layers: render.rain_surfaces.rings,
            wet_streaks: render.rain_surfaces.streaks,
            wet_shelter: render.rain_surfaces.shelter,
            cover_frames: render.cover_surfaces.covered,
            ice_frames: render.ice_surfaces.frames,
            ice_draws: render.ice_surfaces.draws,
            ice_pixels: render.ice_surfaces.bound_pixels,
            ice_pipelines: render.ice_surfaces.pipelines,
            cover_glints: render.cover_surfaces.glints,
            cover_snow: render.cover_surfaces.snow,
            cover_sand: render.cover_surfaces.sand,
            cover_frost: render.cover_surfaces.frost,
            stamps_drawn: render.vfx.stamps,
            stamp_atlas_bytes: render.vfx.stamp_atlas_bytes,
            decals_drawn: render.vfx.decals,
            ssr_frames: u32::from(render.screen_reflections.ran),
            ssr_water: u32::from(render.screen_reflections.water),
            ssr_pixels: render.screen_reflections.pixels,
            ssr_marched: render.screen_reflections.counted.marched,
            ssr_hits: render.screen_reflections.counted.hits,
            ssr_fallbacks: render.screen_reflections.counted.fallbacks,
            planar_frames: u32::from(render.planar_reflection.mirrored),
            planar_characters: render.planar_reflection.characters,
            foliage_weather_frames: render.foliage_weather.weathered,
            foliage_weather_pipelines: render.foliage_weather.pipelines,
            wet_characters: render.wet_characters,
            sky_optics: [render.sky.rainbow, render.sky.halo, render.sky.aurora, render.sky.moon_phase]
                .into_iter()
                .map(u32::from)
                .sum(),
            beams_offered: render.beams.offered,
            beams_drawn: render.beams.drawn,
            beam_passes: render.beams.passes,
            moon_shafts: u32::from(render.post.moon_shafts),
            froxels_lit: render.froxels.froxels,
            froxel_lights: render.froxels.lights,
            froxel_lights_left_to_beams: render.froxels.left_to_beams,
            effects_tested: render.vfx.effects_tested,
            effects_culled: render.vfx.effects_culled,
            effect_frames: u32::from(render.vfx.effects_tested > 0),
            effect_frames_all_culled: u32::from(render.vfx.all_culled()),
            effect_sprites: render.vfx.sprites,
            textured_sprites: render.vfx.textured_sprites,
            stepped_sprites: render.vfx.simulation.stepped_sprites,
            banded_sprites: render.vfx.banded_sprites,
            banded_strips: render.vfx.banded_strips,
            effect_atlas_bytes: render.vfx.atlas_bytes,
            effect_atlas_layers: render.vfx.atlas_layers,
            water_draws: render.water.draws,
            water_underside_draws: render.water.underside_draws,
            water_pixels: render.water.bound_pixels,
            water_info_bytes: render.water.info_bytes,
            terrain: TerrainStats { quadtree_us: 0, ..render.terrain },
            stateless_written: render.vfx.stateless_written,
            stateless_culled: render.vfx.stateless_culled,
            stateless_instances: render.vfx.stateless_instances,
            stateless_left_out: render.vfx.stateless_left_out,
            stateless_particles: render.vfx.stateless_particles,
            stateless_particles_left_out: render.vfx.stateless_particles_left_out,
            stateless_draws: render.vfx.stateless_draws,
            stateless_bytes: render.vfx.stateless_bytes,
            water_waves: render.water.waves,
            water_ring_events: render.water.ring_events,
            fog_volumes_drawn: render.fog.volumes_drawn,
            fog_volumes_in_view: render.fog.volumes_in_view,
            frame_uniform_bytes: render.fog.frame_uniform_bytes,
            water_grid_draws: render.water.grid_draws,
            water_grid_vertices: render.water.grid_vertices,
            water_flowing: render.water.flowing,
            water_look_draws: render.water.look_draws,
            water_bank_draws: render.water.bank_draws,
            dark_volumes: render.fog.dark_volumes,
            fog_lifts: render.fog.lifts_drawn,
            carried_lights: render.lights.priority,
            adaptation_passes: u32::from(render.post.adaptation),
            adaptation_offset_milli_ev: render.adaptation.offset_milli_ev,
            water_refraction_copies: render.water.refraction_copies,
            water_refraction_bytes: render.water.refraction_bytes,
            water_dive_passes: render.water.dive_passes,
            under_water: u32::from(render.fog.underwater),
            water_rain_rings: render.water.rain_rings,
            glare_frames: u32::from(render.post.glare),
            glare_reads: render.post.glare_reads,
            draw_list_builds: render.draw_list_builds,
            draw_list_patches: render.draw_list_patches,
            draw_records: render.draw_records_written,
            ..Self::default()
        }
    }
}

/// What a frame's timed work took on the CPU, beside its [`Counted`]: readings for the CPU table and the trace,
/// never count rows, kept apart so the counts, which CI's scale lane holds exactly, hold no wall time.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Timed {
    /// The texture streamer's work, the raises' share of it, and the coverage estimate's (M5 M5): the CPU table's
    /// `texture streaming` (the streamer and the coverage estimate), `texture raising` and `texture coverage`.
    pub streaming: Duration,
    pub raising: Duration,
    pub coverage: Duration,
    /// The effects' view test (M6 E1, `RenderTimings::effects_view_test`): the CPU table's `effects view test`.
    pub effects_view_test: Duration,
    /// The renderer's bookkeeping (M6 J6, `RenderTimings`): the frame graph's compile, `None` on a frame whose
    /// graph never ran (`Stage::lose_frames`), and the draw list's build, zero on a frame that kept the list, with
    /// how the frame built it (M6 J6b): patched or rebuilt whole. The CPU table's `graph compile`, `draw list`,
    /// `draw list patched` and `draw list rebuilt`, each leaving out the frames it has nothing for.
    pub graph_compile: Option<Duration>,
    pub draw_list: Duration,
    pub draw_list_change: DrawListChange,
    /// A zone's terrain's quadtree walks, the main view's and the cascades' (M6 W13a, `TerrainStats::quadtree_us`):
    /// the CPU table's `terrain quadtree`, zero without terrain.
    pub terrain_quadtree: Duration,
    /// The foliage field's cull and listing, the main view's and the cascades' (M6 G2a, `FieldStats::cull_time`):
    /// the CPU table's `field cull`, zero without a field to cull.
    pub field_cull: Duration,
    /// The zone's grass ring (M6 W15a, `FieldCellStats`): the pool's time placing the chunks the frame took, the
    /// CPU table's `grass placing`, none of it the frame thread's; and the frame thread's wait for those still on
    /// the pool, `grass wait`. Each zero on a frame with none.
    pub grass_placing: Duration,
    pub grass_wait: Duration,
    /// The zone's floaters' poses on the water's twin (M6 H5, `FloaterStats::time`): the CPU table's `water twin`,
    /// `None` on a frame with no floater placed.
    pub water_twin: Option<Duration>,
}

impl Timed {
    /// A frame's readings: the texture streamer's `streaming`, and the stage's renderer's spans in its last frame.
    pub(crate) fn of(streaming: &TextureStreamingStats, stage: &Stage, render: &RenderStats) -> Self {
        let timings = stage.renderer.timings(&stage.graph);
        let grass = stage.content.zone_field_stats();
        Self {
            streaming: streaming.time,
            raising: streaming.raising,
            coverage: streaming.coverage_time,
            effects_view_test: timings.effects_view_test,
            graph_compile: (!stage.lose_frames).then_some(timings.graph_compile),
            draw_list: timings.draw_list,
            draw_list_change: timings.draw_list_change,
            terrain_quadtree: Duration::from_micros(u64::from(render.terrain.quadtree_us)),
            field_cull: render.foliage_field.cull_time,
            grass_placing: Duration::from_micros(u64::from(grass.grass_place_micros)),
            grass_wait: Duration::from_micros(u64::from(grass.grass_wait_micros)),
            water_twin: {
                let floaters = stage.scene.floater_stats();
                (floaters.placed > 0).then_some(floaters.time)
            },
        }
    }

    /// The draw list's build on a frame that `patched` it, or else rebuilt it whole, for any cause (M6 J6b).
    pub(crate) fn draw_list_by(&self, patched: bool) -> Option<Duration> {
        let built = match self.draw_list_change {
            DrawListChange::Patched => patched,
            DrawListChange::Rebuilt(_) => !patched,
            DrawListChange::Kept => false,
        };
        built.then_some(self.draw_list)
    }

    /// Why the frame rebuilt the draw list whole (M6 J6b), as the trace names it: empty where it didn't.
    pub(crate) fn draw_rebuild(&self) -> &'static str {
        match self.draw_list_change {
            DrawListChange::Rebuilt(why) => why.name(),
            DrawListChange::Kept | DrawListChange::Patched => "",
        }
    }

    /// What texture streaming added to the frame's CPU: the streamer's work and the coverage estimate's.
    pub(super) fn texture_streaming(&self) -> Duration {
        self.streaming + self.coverage
    }
}

const FRAME_LOADS: &str = "frame thread loads";

/// The load ledger runs only over measured play, outside development work. Its zero budget
/// belongs to the benchmark and cannot be judged from an overlay frame.
#[cfg(any(feature = "dev", test))]
pub(crate) fn live_rows() -> impl Iterator<Item = &'static CountRow> {
    COUNT_ROWS.iter().filter(|row| row.name != FRAME_LOADS)
}

/// A count the bench tracks per frame, its group, and spec §3.4's budget for it on each tier, if any: the one
/// source of the bench's count rows and the overlay's counts panel (M5 X1).
pub(crate) struct CountRow {
    /// The rows it is shown among in the overlay's counts panel, one of the group names below.
    #[cfg_attr(not(feature = "dev"), allow(dead_code, reason = "the overlay, in dev builds, reads it"))]
    pub group: &'static str,
    pub name: &'static str,
    pub read: fn(&Counted) -> u64,
    pub budget: Budget,
}

/// What a count row is budgeted against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Budget {
    /// A figure on each tier, or none: Desktop-High, Desktop-Low, Mobile-High, Mobile-Low.
    Tiers([Option<u64>; 4]),
    /// The asset server's admission cap as the run holds it ([`sapphire_assets::AssetBudgets::admission`]).
    Admission,
    /// The textures' pool as the run holds it: `--texture-pool` where given, else the tier's zone texture pool
    /// (the asset server's texture budget follows either, `Content::set_texture_pool`).
    TexturePool,
}

impl Budget {
    /// The figure on `run`, if any.
    pub(crate) fn on(self, run: &RunBudgets) -> Option<u64> {
        match self {
            Self::Tiers(tiers) => tiers[run.column],
            Self::Admission => Some(run.assets.admission),
            Self::TexturePool => Some(run.assets.resident(AssetKind::Texture)),
        }
    }
}

/// What a run's count rows are measured against: its tier's column of the fixed figures, and its asset server's
/// budgets as they stand, so a run's own pool is the pool's budget and nothing is a copy.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RunBudgets {
    pub column: usize,
    pub assets: AssetBudgets,
}

impl RunBudgets {
    pub(crate) fn of(stage: &Stage) -> Self {
        Self {
            column: super::tier_column(stage.quality.stats().tier.id),
            assets: stage.content.stats().budgets,
        }
    }
}

const fn row(group: &'static str, name: &'static str, read: fn(&Counted) -> u64) -> CountRow {
    CountRow { group, name, read, budget: Budget::Tiers([None; 4]) }
}

/// The triangles the cascades drawing a refit's first half (`half` 0) or its second (1) drew this frame (M6 S1f).
fn refit_half_triangles(c: &Counted, half: usize) -> u64 {
    let mask = c.cascade_refit_masks[half];
    let drawing = c.passes.cascades.iter().enumerate().filter(|(index, _)| mask & (1 << index) != 0);
    drawing.map(|(_, cascade)| cascade.triangles).sum()
}

/// The count rows' groups, in their order.
const FRAME: &str = "the frame";
const PASSES: &str = "passes";
const CULLING: &str = "culling";
const LEVELS: &str = "levels of detail";
const STATE: &str = "state changes";
const RUNS: &str = "instanced runs";
const SKINNING: &str = "instances and skinning";
const LIGHTS: &str = "lights";
const ASSETS: &str = "the asset server";
const ANIMATION: &str = "animation";
const CROWD: &str = "a zone's crowd";
const STREAMING: &str = "texture streaming";
const CAPSULES: &str = "capsules by cluster";
const CHARACTER_PIXEL: &str = "the character pixel";
const PROBE_LOOKUPS: &str = "probe-grid lookups";
const SHADOW_LOOKUPS: &str = "cascade lookups";
const EFFECTS: &str = "effects";
const SKY: &str = "the sky";
const RAGDOLLS: &str = "ragdolls";
const FAR_WORLD: &str = "the far world";
const WATER: &str = "water";
const FOLIAGE_FIELD: &str = "the foliage field";
const TERRAIN: &str = "terrain";
const FOG: &str = "fog";
const ADAPTATION: &str = "eye adaptation";
const GLARE: &str = "glare";
/// Every group, in the rows' order (a test holds `COUNT_ROWS` to it).
#[cfg(test)]
const GROUPS: [&str; 26] = [
    FRAME,
    PASSES,
    CULLING,
    LEVELS,
    STATE,
    RUNS,
    SKINNING,
    LIGHTS,
    ASSETS,
    ANIMATION,
    CROWD,
    STREAMING,
    CAPSULES,
    CHARACTER_PIXEL,
    PROBE_LOOKUPS,
    SHADOW_LOOKUPS,
    EFFECTS,
    SKY,
    RAGDOLLS,
    FAR_WORLD,
    WATER,
    FOLIAGE_FIELD,
    TERRAIN,
    FOG,
    ADAPTATION,
    GLARE,
];

/// What's logged, the frame's whole first, then pass by pass (spot lights' shadow tiles among them), the ambient pass's
/// dispatches, then what culled, the levels drawn (the main view's and the shadows' apart, and the main view's
/// switches, M5 D4), the state the mesh passes changed, the instanced runs, skinning, lights, the asset server's,
/// animation's, a zone's crowd's, the texture streamer's, the characters' capsules by cluster, the character pixel's
/// (M6 B6), the probe grid's lookups by path (M6 E3), the cascade lookups by path (M6 S3), the effects' pixels (M6 B5),
/// stateless particles (M6 N8b), each effects world's (M6 N10), the zone's ambient life (M6 V9), rain on surfaces
/// (M6 W7) and wet characters (M6 W9), the weather on foliage (M6 G4), the storm sky's (M6 Y4) with its deck's shadow
/// (M6 V12) and the shafts through its gaps (M6 V16), the ragdolls' (M6 A10), powered reactions' among them (M6 A12),
/// the far world's (M6 J7), the water's (M6 W3b, its waves M6 H1a, the sea's grid M6 H1b, running water M6 H3b, its ice
/// M6 V6, rain on it M6 H6, its caustics M6 H4), rain meeting water (M6 H6b), the foliage field's (M6 G2a) with the
/// zone's cells on their way to it (M6 G2b), its trees' casters (M6 G3) and its grass ring (M6 W15a), a zone's
/// terrain's (M6 W13a) with its light lists (M6 W13d), the fog's volumes (M6 V2), eye adaptation's (M6 V4), the
/// footprints (M6 V7), the glare's (M6 V15) and froxel fog's (M6 V14a).
pub(crate) static COUNT_ROWS: [CountRow; 440] = [
    // Every call the frame submitted, across all passes: m5-plan §3's second row, with no budget.
    row(FRAME, "draw calls", |c| u64::from(c.passes.total().draws)),
    row(FRAME, "triangles", |c| c.passes.total().triangles),
    row(FRAME, "draw instances", |c| u64::from(c.passes.total().instances)),
    row(FRAME, "outline draws", |c| u64::from(c.passes.total().outline_draws)),
    // §3.4: a desktop frame's 2,500 draws, a phone's 700, on the main view's calls after culling (m5-plan §3; a
    // run of equal draws is one call).
    CountRow {
        name: "main draws",
        group: PASSES,
        read: |c| u64::from(c.passes.main.draws),
        budget: Budget::Tiers([Some(2_500), Some(2_500), Some(700), Some(700)]),
    },
    // The instances those calls draw (M5 D2).
    row(PASSES, "main instances", |c| u64::from(c.passes.main.instances)),
    row(PASSES, "main triangles", |c| c.passes.main.triangles),
    row(PASSES, "character prepass draws", |c| u64::from(c.passes.character_prepass.draws)),
    row(PASSES, "scene prepass draws", |c| u64::from(c.passes.scene_prepass.draws)),
    row(PASSES, "cascade 0 draws", |c| u64::from(c.passes.cascades[0].draws)),
    row(PASSES, "cascade 1 draws", |c| u64::from(c.passes.cascades[1].draws)),
    row(PASSES, "cascade 2 draws", |c| u64::from(c.passes.cascades[2].draws)),
    row(PASSES, "cascade 3 draws", |c| u64::from(c.passes.cascades[3].draws)),
    row(PASSES, "shadow triangles", |c| c.passes.shadows().triangles),
    row(PASSES, "character map draws", |c| u64::from(c.passes.character_maps.draws)),
    // Other characters' shadows received (M6 P1): read from maps, at most the tier's `received_maps` a
    // receiver, and from capsules, each a lookup with no read.
    row(PASSES, "received map slots", |c| u64::from(c.received_from_maps)),
    row(PASSES, "received capsule slots", |c| u64::from(c.received_from_capsules)),
    row(PASSES, "received slots traded", |c| u64::from(c.received_traded)),
    // Kept cascades (M5 D8): a still view redraws none, and a cached one is drawn again under its
    // fit only for what changed in it.
    row(PASSES, "cascades drawn", |c| u64::from(c.cascades_drawn)),
    row(PASSES, "cached cascades redrawn", |c| u64::from(c.cached_cascades_redrawn)),
    row(PASSES, "moving shadow casters", |c| u64::from(c.moving_shadow_casters)),
    // A held cascade's refit over two frames (M6 S1b): each half drawn counts one; the `cascade-refit` probe reads
    // it beside `cascade 2 draws` and `cascade 3 draws`.
    row(PASSES, "cascade refit halves", |c| u64::from(c.cascade_refit_halves)),
    // Each half's triangles (M6 S1f): the instances', the foliage field's and terrain's in the cascade drawing
    // it, which `--shadow-refit balanced` holds within 60/40 of each other and `split` leaves the second about the
    // whole map. The second reads `not exercised` on CI's counted walks: under `--draw-every 7` it falls two frames
    // after a counted first half, on a lost frame, which clears the kept map, so the next counted frame draws the
    // map whole. Only the probes' every-frame walks read it.
    row(PASSES, "refit first half triangles", |c| refit_half_triangles(c, 0)),
    row(PASSES, "refit second half triangles", |c| refit_half_triangles(c, 1)),
    // The cascades a field chunk's change of casting level left stale (M6 W28c): only those whose kept maps it
    // reaches, or every one with `--field-cast-masks off`; the `nature-field-cast-masks` probes read it beside
    // `cached cascades redrawn`.
    row(PASSES, "field cascades restaled", |c| u64::from(c.field_cascades_restaled)),
    // The classified receiver (M6 S3): each cascade drawn reduces its bounds where the shadows classify.
    row(PASSES, "cascade bounds reduced", |c| u64::from(c.cascade_bounds)),
    // The key light's steps (M6 S1): each taken draws every cascade again; the latch holds the rest back.
    row(PASSES, "light steps", |c| u64::from(c.light_steps)),
    row(PASSES, "light steps held", |c| u64::from(c.light_steps_held)),
    // Spot lights' shadows (M5 L16): a still street redraws no tile.
    row(PASSES, "spot tiles redrawn", |c| u64::from(c.spot_tiles_redrawn)),
    row(PASSES, "spot tiles cached", |c| u64::from(c.spot_tiles_cached)),
    row(PASSES, "spot draws", |c| u64::from(c.passes.spots.draws)),
    row(PASSES, "spot load bytes", |c| c.spot_load_bytes),
    row(PASSES, "inset draws", |c| c.passes.insets.iter().map(|inset| u64::from(inset.draws)).sum()),
    row(PASSES, "inset held bytes", |c| c.inset_held_bytes),
    row(PASSES, "inset drawn bytes", |c| c.inset_drawn_bytes),
    row(PASSES, "temporal draws", |c| u64::from(c.passes.temporal.draws)),
    row(PASSES, "post draws", |c| u64::from(c.passes.post.draws)),
    row(PASSES, "upscale draws", |c| u64::from(c.passes.upscale.draws)),
    row(PASSES, "ui draws", |c| u64::from(c.passes.ui.draws)),
    row(PASSES, "ui quads", |c| u64::from(c.ui_quads)),
    row(PASSES, "ambient dispatches", |c| u64::from(c.ambient_dispatches)),
    row(PASSES, "probe dispatches", |c| u64::from(c.probe_dispatches)),
    // A set shown under a cover is made a bound a frame (M6 E4: four, one on Mobile-Low) and read only whole, and a
    // trip lets the last zone's keys go.
    row(PASSES, "probes composed", |c| u64::from(c.probes_composed)),
    row(PASSES, "probe set read unmade", |c| u64::from(c.read_unmade)),
    row(PASSES, "probe sets held", |c| u64::from(c.probe_sets)),
    row(PASSES, "probe key bytes", |c| c.probe_key_bytes),
    row(CULLING, "mesh draws considered", |c| u64::from(c.passes.total().considered)),
    row(CULLING, "culled by view", |c| u64::from(c.passes.total().culled_by_frustum)),
    row(CULLING, "culled by a pass", |c| u64::from(c.passes.total().culled_by_pass)),
    row(CULLING, "culled past outline cutoff", |c| u64::from(c.passes.total().culled_by_cutoff)),
    row(CULLING, "culled by distance", |c| u64::from(c.passes.total().culled_by_distance)),
    row(CULLING, "culled by size", |c| u64::from(c.passes.total().culled_by_size)),
    // Mesh instances by level, a run's each (M5 D2).
    row(LEVELS, "lod0 draws", |c| u64::from(c.passes.total().levels[0])),
    row(LEVELS, "lod1+ draws", |c| c.passes.total().levels[1..].iter().map(|&level| u64::from(level)).sum()),
    row(LEVELS, "main draws above level 0", |c| {
        c.passes.main.levels[1..].iter().map(|&level| u64::from(level)).sum()
    }),
    row(LEVELS, "shadow draws above level 0", |c| {
        c.passes.shadows().levels[1..].iter().map(|&level| u64::from(level)).sum()
    }),
    row(LEVELS, "level switches", |c| u64::from(c.level_switches)),
    row(STATE, "pipelines set", |c| u64::from(c.state_changes.pipelines)),
    row(STATE, "materials bound", |c| u64::from(c.state_changes.materials)),
    row(STATE, "vertex buffers bound", |c| u64::from(c.state_changes.vertex_buffers)),
    // Runs of more than one draw, every view list's (an undrawn scene prepass's too).
    row(RUNS, "runs", |c| u64::from(c.runs.runs)),
    row(RUNS, "run instances", |c| u64::from(c.runs.instances)),
    row(RUNS, "longest run", |c| u64::from(c.runs.longest)),
    row(RUNS, "median run", |c| u64::from(c.runs.median)),
    row(SKINNING, "scene instances", |c| u64::from(c.instances)),
    row(SKINNING, "skinned instances", |c| u64::from(c.skinned)),
    row(SKINNING, "joints", |c| u64::from(c.joints)),
    row(SKINNING, "skinned vertices", |c| u64::from(c.skinned_vertices)),
    // Skinned instances every view draws past level 0, a character's levels (M5 D5, C11).
    row(SKINNING, "skinned instances above level 0", |c| u64::from(c.skinned_coarser)),
    // Of the skinned, those posed again as their last pose was, every joint and morph weight, and their
    // vertices (M6 B8): what an instance's appearance skinned less often would save.
    row(SKINNING, "skinned again with the same pose", |c| u64::from(c.same_pose)),
    row(SKINNING, "vertices skinned again with the same pose", |c| u64::from(c.same_pose_vertices)),
    // The skinned vertices whose own joints held, and weights if morphed, whatever the rest did, and the
    // instances with any (M6 B8): what skinning only the blocks whose joints or weights moved would save.
    row(SKINNING, "skinned vertices that held still", |c| u64::from(c.still_vertices)),
    row(SKINNING, "skinned instances with vertices that held still", |c| u64::from(c.still_instances)),
    // §3.4: 64 lights a desktop frame, 8 a phone's.
    CountRow {
        name: "lights",
        group: LIGHTS,
        read: |c| u64::from(c.lights),
        budget: Budget::Tiers([Some(64), Some(64), Some(8), Some(8)]),
    },
    row(LIGHTS, "lights dropped", |c| u64::from(c.lights_dropped)),
    // §3.4: a zone texture pool of 2.5 GB on the desktop, 600 MB on a phone and 400 MB on Mobile-Low, as
    // the tier table writes them (`texture_pool_mib`: 2,560, 2,560, 600 and 400 MiB).
    CountRow {
        group: ASSETS,
        name: "texture pool bytes",
        read: |c| c.texture_pool,
        budget: Budget::Tiers([Some(2_560 << 20), Some(2_560 << 20), Some(600 << 20), Some(400 << 20)]),
    },
    // Exit test 2: no pool holds more than its budget in use, on any tier.
    CountRow {
        group: ASSETS,
        name: "bytes over budget in use",
        read: |c| c.over_budget,
        budget: Budget::Tiers([Some(0); 4]),
    },
    row(ASSETS, "bytes admitted", |c| c.admitted),
    // Exit test 2's cap on what's decoded and waiting for the GPU: the asset server's admission, as the run holds
    // it (256 MiB on a desktop, 64 on a phone).
    CountRow {
        group: ASSETS,
        name: "bytes decoded waiting",
        read: |c| c.decoded_waiting,
        budget: Budget::Admission,
    },
    row(ASSETS, "reads held", |c| c.reads_held),
    // Exit test 2: nothing loads on the frame's thread, on any tier.
    CountRow {
        group: ASSETS,
        name: FRAME_LOADS,
        read: |c| c.frame_thread_loads,
        budget: Budget::Tiers([Some(0); 4]),
    },
    row(ASSETS, "texture bytes raised", |c| c.raised),
    row(ASSETS, "bytes given back", |c| c.given_back),
    row(ASSETS, "mesh pool capacity", |c| c.mesh_pool_capacity),
    row(ASSETS, "mesh pool floor", |c| c.mesh_pool_floor),
    row(ANIMATION, "characters animated", |c| u64::from(c.animated)),
    row(ANIMATION, "poses evaluated", |c| u64::from(c.posed)),
    row(ANIMATION, "poses held", |c| u64::from(c.held)),
    row(ANIMATION, "characters thinned", |c| u64::from(c.thinned)),
    row(ANIMATION, "held off screen", |c| u64::from(c.off_screen)),
    row(ANIMATION, "animation jobs", |c| u64::from(c.animation_jobs)),
    // The characters whose hair and cloth ran this frame (M5 C12).
    row(ANIMATION, "spring rigs stepped", |c| u64::from(c.springs_stepped)),
    // Their entries and the clothes' clearance (M6 J1): a whole solve is the entry's spike J1 seeds away.
    row(ANIMATION, "spring entries", |c| u64::from(c.spring_entries)),
    row(ANIMATION, "clearance solves", |c| u64::from(c.clearance_solves)),
    row(ANIMATION, "clearance parts solved", |c| u64::from(c.clearance_parts)),
    row(ANIMATION, "clearance whole solves", |c| u64::from(c.clearance_whole)),
    // What the clearance measured (M6 J1d): the bounded search's work against `--spring-search full`'s, the
    // reads its bound rests on (0), and the checked arm's misses (0).
    row(ANIMATION, "clearance depth reads", |c| u64::from(c.clearance_measures.depth_reads)),
    row(ANIMATION, "clearance probe reads", |c| u64::from(c.clearance_measures.probe_reads)),
    row(ANIMATION, "clearance probe builds", |c| u64::from(c.clearance_measures.probe_builds)),
    row(ANIMATION, "clearance arm tests", |c| u64::from(c.clearance_measures.limb_tests)),
    row(ANIMATION, "clearance stale reads", |c| u64::from(c.clearance_measures.stale_reads)),
    row(ANIMATION, "clearance search misses", |c| u64::from(c.clearance_measures.search_misses)),
    // The air on hair and cloth (M6 Y3): spec §3.2's "Springs' and cloth's wind" row's work, one field sample
    // a rig.
    row(ANIMATION, "spring rigs in wind", |c| u64::from(c.wind_rigs)),
    row(ANIMATION, "spring chains in wind", |c| u64::from(c.wind_chains)),
    // A timeline's face clips its characters refused (M6 A23): what the cook can't check, since it can't see the
    // role's graph, shown where an author reads the counts.
    row(ANIMATION, "face clips refused", |c| u64::from(c.face_clips_refused)),
    row(CROWD, "ambient characters spawned", |c| u64::from(c.ambient_spawned)),
    row(CROWD, "ambient characters in view", |c| u64::from(c.ambient_in_view)),
    // Of those in view, by animation band, and those holding springs, which none may (M5 C11).
    row(CROWD, "ambient in the middle band", |c| u64::from(c.ambient_middle_band)),
    row(CROWD, "ambient in the far band", |c| u64::from(c.ambient_far_band)),
    row(CROWD, "ambient spring rigs", |c| u64::from(c.ambient_springs)),
    row(STREAMING, "textures in debt", |c| c.textures_in_debt),
    row(STREAMING, "worst texture debt frames", |c| c.worst_texture_debt),
    row(STREAMING, "texture levels raised", |c| c.levels_raised),
    row(STREAMING, "texture levels lowered", |c| c.levels_lowered),
    row(STREAMING, "texture lowers waiting", |c| c.lowers_waiting),
    // Exit test 2's pool: the one the run holds, `--texture-pool` where given (a binding pool), else the tier's.
    CountRow {
        group: STREAMING,
        name: "streamed texture bytes",
        read: |c| c.streamed_bytes,
        budget: Budget::TexturePool,
    },
    row(STREAMING, "streamed texture pool", |c| c.streamed_pool),
    row(STREAMING, "texture tail bytes", |c| c.texture_tails),
    row(STREAMING, "texture bytes wanted", |c| c.texture_wanted),
    row(CAPSULES, "shadow capsules", |c| u64::from(c.shadow_capsules)),
    row(CAPSULES, "ao capsules", |c| u64::from(c.occlusion_capsules)),
    row(CAPSULES, "capsule clusters marked", |c| u64::from(c.capsule_clusters)),
    row(CAPSULES, "capsule bits set", |c| u64::from(c.capsule_bits)),
    row(CAPSULES, "capsule bits in fullest cluster", |c| u64::from(c.capsule_fullest)),
    // The character pixel (M6 B6): the anime character family's triangles by pass, in every build, then what a dev
    // sandbox's `--measure-pixels` counts on the GPU: the main view's character pixels, the hull lines among them
    // outside every silhouette, and the phones' edge upscaler's 32-pixel groups and the wholly flat ones.
    row(CHARACTER_PIXEL, "main character triangles", |c| c.passes.main.character_triangles),
    row(CHARACTER_PIXEL, "character prepass triangles", |c| c.passes.character_prepass.character_triangles),
    row(CHARACTER_PIXEL, "scene prepass character triangles", |c| c.passes.scene_prepass.character_triangles),
    row(CHARACTER_PIXEL, "shadow character triangles", |c| c.passes.shadows().character_triangles),
    // The main pass's character draws whose material binds a control map (M6 K4): a figure whose cook folded
    // its map into its regions binds none, so the row shows which of a scene's figures the fold reached.
    row(CHARACTER_PIXEL, "main control map draws", |c| u64::from(c.passes.main.control_draws)),
    row(CHARACTER_PIXEL, "character pixels", |c| u64::from(c.character_pixels)),
    row(CHARACTER_PIXEL, "hull pixels", |c| u64::from(c.hull_pixels)),
    row(CHARACTER_PIXEL, "upscale groups", |c| u64::from(c.upscale_groups)),
    row(CHARACTER_PIXEL, "flat upscale groups", |c| u64::from(c.flat_upscale_groups)),
    // The probe grid's per-pixel lookups by path (M6 E3), which a dev sandbox's `--measure-probe-paths` counts
    // on the GPU: the main view's opaque environment and foliage pixels, by whether their cell was open, walled and
    // served by its class (each one corner's data), walled and read whole (all eight and the leak test), at the
    // kept bricks' edge, or past the grid's box or in an empty brick, where the grid speaks for nothing.
    row(PROBE_LOOKUPS, "probe lookups in open cells", |c| u64::from(c.probe_lookups_open)),
    row(PROBE_LOOKUPS, "probe lookups by class", |c| u64::from(c.probe_lookups_classed)),
    row(PROBE_LOOKUPS, "probe lookups read whole", |c| u64::from(c.probe_lookups_walled)),
    row(PROBE_LOOKUPS, "probe lookups at an edge", |c| u64::from(c.probe_lookups_edge)),
    row(PROBE_LOOKUPS, "probe lookups outside the grid", |c| u64::from(c.probe_lookups_outside)),
    // The cascade lookups by path (M6 S3), which a dev sandbox's `--measure-shadow-paths` counts on the GPU: the
    // main view's opaque environment and foliage pixels by their lookups' costliest path, none past the cascades'
    // reach, classified exactly lit or exactly shadowed by the cascade's bounds, or filtered by the tent (every
    // lookup where the shadows don't classify): the share the classified receiver saves the tent.
    row(SHADOW_LOOKUPS, "shadow lookups past the cascades", |c| u64::from(c.shadow_lookups_none)),
    row(SHADOW_LOOKUPS, "shadow lookups classified lit", |c| u64::from(c.shadow_lookups_lit)),
    row(SHADOW_LOOKUPS, "shadow lookups classified shadowed", |c| u64::from(c.shadow_lookups_shadowed)),
    row(SHADOW_LOOKUPS, "shadow lookups filtered", |c| u64::from(c.shadow_lookups_filtered)),
    // The effects' fill (M6 B5): the pixels their sprites and ribbons shade, every layer counted, from their quads
    // through the view, which N10 reads per world and N12's gauge shows.
    row(EFFECTS, "effect pixels", |c| c.effect_pixels),
    // What `effect pixels` doesn't see (M6 Z3, N16's review): the pixels mesh particles shade, each its shape's mean
    // silhouette at its scale, and stateless particles, each its quad, sampled as the vertex stage places them; both
    // worlds', facing the eye and cut to the frame. N16's and W27's kill lines read them beside `effect pixels`.
    row(EFFECTS, "effect mesh particle pixels", |c| c.mesh_particle_pixels),
    row(EFFECTS, "effect stateless pixels", |c| c.stateless_pixels),
    // The effects' view test (M6 E1): effects tested and culled a frame, and, by their totals, the frames with live
    // effects and those whose live effects were all off screen, which skip the pass after the resolve: E1's kill
    // line, which N10's levels read beside the pixels.
    row(EFFECTS, "effects tested", |c| u64::from(c.effects_tested)),
    row(EFFECTS, "effects culled", |c| u64::from(c.effects_culled)),
    row(EFFECTS, "frames with effects tested", |c| u64::from(c.effect_frames)),
    row(EFFECTS, "frames with every effect culled", |c| u64::from(c.effect_frames_all_culled)),
    // The painted sheets (M6 N4b): the sprites drawn, those of them drawn as sheets' frames (the rest as their
    // shapes), and the effects atlases resident, which `--effect-sheets on` loads for the combat library.
    row(EFFECTS, "effect sprites", |c| u64::from(c.effect_sprites)),
    row(EFFECTS, "textured sprites", |c| u64::from(c.textured_sprites)),
    row(EFFECTS, "effect atlas bytes", |c| c.effect_atlas_bytes),
    row(EFFECTS, "effect atlas layers", |c| u64::from(c.effect_atlas_layers)),
    // The look's terms (M6 N5): the sprites held on a drawing clock and those lit in bands, which
    // `--effect-terms on` lays over the sheets' map.
    row(EFFECTS, "stepped sprites", |c| u64::from(c.stepped_sprites)),
    row(EFFECTS, "banded sprites", |c| u64::from(c.banded_sprites)),
    // And the strips lit in bands (M6 N6b), which `--strip-bands on` lays over `--vfx-ribbons`' strips.
    row(EFFECTS, "banded strips drawn", |c| u64::from(c.banded_strips)),
    // The stateless particles (M6 N8b): instances written, culled with their effect, drawn and left out by the
    // tier's particles; the slots the one draw covers and those the cap left out (N8's kill line reads them beside
    // the effects' pass); the draws, one a frame with any; and the bytes they upload.
    row(EFFECTS, "stateless written", |c| u64::from(c.stateless_written)),
    row(EFFECTS, "stateless culled", |c| u64::from(c.stateless_culled)),
    row(EFFECTS, "stateless instances", |c| u64::from(c.stateless_instances)),
    row(EFFECTS, "stateless left out", |c| u64::from(c.stateless_left_out)),
    row(EFFECTS, "stateless particles", |c| u64::from(c.stateless_particles)),
    row(EFFECTS, "stateless particles left out", |c| u64::from(c.stateless_particles_left_out)),
    row(EFFECTS, "stateless draws", |c| u64::from(c.stateless_draws)),
    row(EFFECTS, "stateless bytes", |c| c.stateless_bytes),
    // The world's own effects (M6 N9): those playing, the zone's placed ones whose places are in, and those started
    // and stopped by their residency or their hours a frame.
    row(EFFECTS, "world effects", |c| u64::from(c.world_effects)),
    row(EFFECTS, "world effects resident", |c| u64::from(c.world_effects_resident)),
    row(EFFECTS, "world effects spawned", |c| u64::from(c.world_effects_spawned)),
    row(EFFECTS, "world effects stopped", |c| u64::from(c.world_effects_stopped)),
    // Each world's own (M6 N10): combat's and the world's effects, live CPU particles, stateless instances written,
    // events fired a frame (each against its world's row: effects, particles, stateless instances and events a step),
    // the effects their distance from the eye thinned and stopped (the levels' counts, the rest whole), and B5's
    // effect pixels apart, the world's from its own sprites and ribbons: §3's half-resolution trigger reads the
    // world's beside the frame's size on Mobile-High, and N12's gauge both.
    row(EFFECTS, "combat effects", |c| u64::from(c.combat_effects)),
    row(EFFECTS, "combat particles", |c| u64::from(c.combat_particles)),
    row(EFFECTS, "combat stateless", |c| u64::from(c.combat_stateless)),
    row(EFFECTS, "combat events", |c| u64::from(c.combat_events)),
    row(EFFECTS, "combat effects thinned", |c| u64::from(c.combat_effects_thinned)),
    row(EFFECTS, "combat effects stopped by distance", |c| u64::from(c.combat_effects_stopped)),
    row(EFFECTS, "combat effect pixels", |c| c.combat_effect_pixels),
    row(EFFECTS, "world particles", |c| u64::from(c.world_particles)),
    row(EFFECTS, "world stateless", |c| u64::from(c.world_stateless)),
    row(EFFECTS, "world events", |c| u64::from(c.world_events)),
    row(EFFECTS, "world effects thinned", |c| u64::from(c.world_effects_thinned)),
    row(EFFECTS, "world effects stopped by distance", |c| u64::from(c.world_effects_stopped_by_distance)),
    row(EFFECTS, "world effect pixels", |c| c.world_effect_pixels),
    // Ribbons and beams (M6 N6): the ribbon points drawn, trails' and strips', and each world's strips and their
    // points, which the `ribbons-beams` probe reads on against off.
    row(EFFECTS, "vfx ribbon points", |c| u64::from(c.vfx_ribbon_points)),
    row(EFFECTS, "combat strips", |c| u64::from(c.combat_strips)),
    row(EFFECTS, "combat strip points", |c| u64::from(c.combat_strip_points)),
    // A running total over the walk, as the mesh particles' below: its worst is how many in all (98 in all over
    // Mobile-Low's heavy walk at N11), its p50 how many by the walk's middle.
    row(EFFECTS, "combat ribbon points dropped", |c| c.combat_ribbon_points_dropped),
    row(EFFECTS, "world strips", |c| u64::from(c.world_strips)),
    row(EFFECTS, "world strip points", |c| u64::from(c.world_strip_points)),
    // Effects' lights (M6 N13): each world's cast, and those the tier's cap refused, which the `effect-lights` probe
    // reads beside its frame.
    row(EFFECTS, "combat effect lights", |c| u64::from(c.combat_effect_lights)),
    row(EFFECTS, "world effect lights", |c| u64::from(c.world_effect_lights)),
    row(EFFECTS, "effect lights refused", |c| u64::from(c.effect_lights_refused)),
    row(EFFECTS, "bend sprites drawn", |c| u64::from(c.bend_sprites)),
    // A river's sites among them (M6 H3b): those resident and those firing, under the world's cap.
    row(EFFECTS, "water sites", |c| u64::from(c.water_sites)),
    row(EFFECTS, "water sites firing", |c| u64::from(c.water_sites_firing)),
    // The zone's ambient life (M6 V9): its kinds live and those missing, their motes all told and by kind in rank
    // order, and those past the tier's, which the `ambient-life` probe reads.
    row(EFFECTS, "ambient kinds", |c| u64::from(c.ambient_kinds)),
    row(EFFECTS, "ambient kinds missing", |c| u64::from(c.ambient_kinds_missing)),
    row(EFFECTS, "ambient motes", |c| u64::from(c.ambient_motes)),
    row(EFFECTS, "ambient motes first kind", |c| u64::from(c.ambient_motes_by_kind[0])),
    row(EFFECTS, "ambient motes second kind", |c| u64::from(c.ambient_motes_by_kind[1])),
    row(EFFECTS, "ambient motes third kind", |c| u64::from(c.ambient_motes_by_kind[2])),
    row(EFFECTS, "ambient motes left out", |c| u64::from(c.ambient_motes_left_out)),
    row(EFFECTS, "ambient motes fading", |c| u64::from(c.ambient_motes_fading)),
    // Mesh particles (M6 N7): those drawn and their runs' calls, and each world's written and dropped past the
    // tier's cap, which the `mesh-particles` probe reads on against off.
    row(EFFECTS, "vfx mesh particles", |c| u64::from(c.vfx_mesh_particles)),
    // And the mesh layers drawn beside them (M6 Z3): an effect's own shapes, a strike's bolt among them, which exit
    // test 15's day holds above 0 (`lightning flash` alone is the frame's light, lit with the bolt dropped).
    row(EFFECTS, "vfx mesh layers", |c| u64::from(c.vfx_mesh_layers)),
    row(EFFECTS, "vfx mesh runs", |c| u64::from(c.vfx_mesh_runs)),
    row(EFFECTS, "combat mesh particles", |c| u64::from(c.combat_mesh_particles)),
    row(EFFECTS, "combat mesh particles dropped", |c| c.combat_mesh_particles_dropped),
    row(EFFECTS, "world mesh particles", |c| u64::from(c.world_mesh_particles)),
    row(EFFECTS, "world mesh particles dropped", |c| c.world_mesh_particles_dropped),
    // Falling leaves and petals (M6 G5): the chunks shedding near the eye, the leaves falling against the tier's cap,
    // and the blows that burst a canopy, which the `falling-leaves` probe reads on against off.
    row(EFFECTS, "shedding chunks", |c| u64::from(c.shedding_chunks)),
    row(EFFECTS, "leaves live", |c| u64::from(c.leaves_live)),
    row(EFFECTS, "leaf bursts", |c| c.leaf_bursts),
    // Rain and snow (M6 W6): the drops drawn, their pass after the resolve, and the shelter's bytes on the GPU,
    // which the `precipitation` probes read.
    row(EFFECTS, "precipitation drops", |c| u64::from(c.precipitation_drops)),
    row(EFFECTS, "precipitation passes", |c| u64::from(c.precipitation_passes)),
    row(EFFECTS, "precipitation shelter bytes", |c| c.precipitation_shelter_bytes),
    // The render passes over the resolved frame (M6 Y5c): one since Y5c however many families draw there, which the
    // `precip-sheets` probes read against `--after-resolve-passes split`.
    row(EFFECTS, "after-resolve passes", |c| u64::from(c.after_resolve_passes)),
    // Rain meeting water (M6 H6b): the drops that end at the water's surface, which the `rain-meets-water` probe
    // reads.
    row(EFFECTS, "precipitation drops at water", |c| u64::from(c.precipitation_at_water)),
    // Storm precipitation (M6 Y5): the layers drawn, the far sheets behind their drops and the one pipeline, which
    // the `storm-precipitation` probe reads.
    row(EFFECTS, "precipitation layers", |c| u64::from(c.precipitation_layers)),
    row(EFFECTS, "precipitation sheets", |c| u64::from(c.precipitation_sheets)),
    row(EFFECTS, "precipitation pipelines", |c| u64::from(c.precipitation_pipelines)),
    // Rain on surfaces (M6 W7): the ring layers a puddle walked, whether walls streaked and whether the wet frame
    // read a shelter map, which the `ripples` probe reads.
    row(EFFECTS, "wet ring layers", |c| u64::from(c.wet_ring_layers)),
    row(EFFECTS, "wet streaks", |c| u64::from(c.wet_streaks)),
    row(EFFECTS, "wet shelter", |c| u64::from(c.wet_shelter)),
    // The weather's cover (M6 V5): the frames drawn through the cover pipelines, those that glint, and the cover's
    // snow, sand and frost in thousandths, which the `weather-cover` probe reads.
    row(EFFECTS, "cover frames", |c| u64::from(c.cover_frames)),
    row(EFFECTS, "cover glints", |c| u64::from(c.cover_glints)),
    row(EFFECTS, "cover snow", |c| u64::from(c.cover_snow)),
    row(EFFECTS, "cover sand", |c| u64::from(c.cover_sand)),
    row(EFFECTS, "cover frost", |c| u64::from(c.cover_frost)),
    // The cover patches' lattice cells hashed into their window this frame (M6 V5e, held in deep snow's buffer): all
    // 16,384 as it first takes the camera, 128 a row or column of cells it steps into, which the `weather-cover` and
    // `day-snowy-night` probes read.
    row(EFFECTS, "cover lattice cells", |c| u64::from(c.grass_trail.press.lattice_cells)),
    // The footprints (M6 V7): the prints held, laid and filled back in, the stamps drawn and their atlas's bytes, and
    // the ground decals beside them, which the `footprints` probe reads.
    row(EFFECTS, "stamps live", |c| u64::from(c.stamps_live)),
    row(EFFECTS, "stamps laid", |c| u64::from(c.stamps_laid)),
    row(EFFECTS, "stamps refilled", |c| u64::from(c.stamps_refilled)),
    row(EFFECTS, "stamps drawn", |c| u64::from(c.stamps_drawn)),
    row(EFFECTS, "stamp atlas bytes", |c| c.stamp_atlas_bytes),
    row(EFFECTS, "decals drawn", |c| u64::from(c.decals_drawn)),
    // Screen-space reflections (M6 W10): whether the frame traced, whether it read water and the pixels its pass ran
    // over, which the `ssr` and `ssr-lake` probes read; under `--measure-pixels`, the pixels that marched, their hits
    // and their fallbacks to the probe.
    row(EFFECTS, "ssr frames", |c| u64::from(c.ssr_frames)),
    row(EFFECTS, "ssr water", |c| u64::from(c.ssr_water)),
    row(EFFECTS, "ssr pixels", |c| c.ssr_pixels),
    row(EFFECTS, "ssr marched", |c| u64::from(c.ssr_marched)),
    row(EFFECTS, "ssr hits", |c| u64::from(c.ssr_hits)),
    row(EFFECTS, "ssr fallbacks", |c| u64::from(c.ssr_fallbacks)),
    // The characters mirrored in water (M6 W11): whether the frame mirrored them and the instances it drew there,
    // which the `planar-characters` probe reads.
    row(EFFECTS, "planar frames", |c| u64::from(c.planar_frames)),
    row(EFFECTS, "planar characters", |c| u64::from(c.planar_characters)),
    // The weather on foliage (M6 G4): the frames whose foliage drew weathered and the foliage pipelines built with
    // the weather's constant, which the `foliage-weather` probe reads.
    row(EFFECTS, "foliage weather frames", |c| u64::from(c.foliage_weather_frames)),
    row(EFFECTS, "foliage weather pipelines", |c| u64::from(c.foliage_weather_pipelines)),
    // The weather on the characters (M6 W9): those drawn wet, dusted or by a waterline, which the `wet-characters`
    // probe's `rain-on` arm, `--weather-state rain` runs and the `ci` benchmark's four nature walks count (their plan
    // rains on the walk's character).
    row(EFFECTS, "wet characters", |c| u64::from(c.wet_characters)),
    // Light beams (M6 V10): offered, and drawn in the tier's cap of slots of view (about the cap), their pass after
    // the resolve, and the shafts' source, 1 where they streamed from the moon, which the `night-lamps` probe reads.
    row(EFFECTS, "beams offered", |c| u64::from(c.beams_offered)),
    row(EFFECTS, "beams drawn", |c| u64::from(c.beams_drawn)),
    row(EFFECTS, "beam passes", |c| u64::from(c.beam_passes)),
    row(EFFECTS, "moon shafts", |c| u64::from(c.moon_shafts)),
    // Froxel fog (M6 V14a): the froxels lit, the frame's drawn lights its light pass bins (not a count of those
    // within its 120 m), and of those the lights it leaves to their drawn beams, which `froxel-fog-lamps` reads.
    row(EFFECTS, "froxels lit", |c| u64::from(c.froxels_lit)),
    row(EFFECTS, "froxel frame lights", |c| u64::from(c.froxel_lights)),
    row(EFFECTS, "froxel lights left to beams", |c| u64::from(c.froxel_lights_left_to_beams)),
    // The characters' breath in the cold (M6 Y7): those breathing and their puffs playing, which the
    // `cold-characters` probe reads.
    row(EFFECTS, "characters breathing", |c| u64::from(c.characters_breathing)),
    row(EFFECTS, "breath puffs live", |c| u64::from(c.breath_puffs)),
    // The storm's sky (M6 Y4): the frames that drew its deck, the cells on its horizon and the sky's pipelines, which
    // the `storm-sky` probe reads.
    row(SKY, "storm deck", |c| u64::from(c.storm_deck)),
    row(SKY, "storm cells", |c| u64::from(c.storm_cells)),
    row(SKY, "sky pipelines", |c| u64::from(c.sky_pipelines)),
    row(SKY, "sky optics", |c| u64::from(c.sky_optics)),
    // The sky's pixels under a whole storm deck (M6 W4c), which a dev sandbox's `--measure-sky-deck` counts on the
    // GPU: the main view's sky pixels, and those in 2 × 2 quads the deck covers whole, which skip every layer under
    // it (counted with the skip on or off): the share of the sky the `sky-deck-skip` probe's saving reaches.
    row(SKY, "sky pixels", |c| u64::from(c.sky_pixels)),
    row(SKY, "sky pixels under a whole deck", |c| u64::from(c.sky_pixels_whole_deck)),
    // The weather's lightning (M6 W8b, Z3): the frames a strike's flash lit. Exit test 15's day lays one in its storm
    // (`--strike`, since none of the plan's strikes falls on the walk at its seed); the `nature-moon-*-night` walks'
    // storm strikes on its own; every other walk reads it not exercised.
    row(SKY, "lightning flash", |c| u64::from(c.lightning_flash)),
    // The storm deck's shadow on the world (M6 V12): the frames whose receivers took it, which the `cloud-shadows`
    // probe reads.
    row(SKY, "cloud shadows", |c| u64::from(c.cloud_shadows)),
    // The deck's body baked about the camera (M6 Y4b): its texels baked on the CPU a frame, which the `deck-shadow`
    // probe's baked arm reads.
    row(SKY, "cloud deck texels baked", |c| u64::from(c.deck_texels_baked)),
    // Light shafts through the deck's gaps (M6 V16): the frames whose shafts streamed through them, and the shafts'
    // pipelines built reading them (1, with the renderer), which the `cloud-shafts` probe reads.
    row(SKY, "cloud shafts", |c| u64::from(c.cloud_shafts)),
    row(SKY, "cloud shaft pipelines", |c| u64::from(c.cloud_shaft_pipelines)),
    // Ragdolls (M6 A10): held against each tier's cap (spec §5.13: 4, 2, 2 and 1), refused past it, ended
    // after too long in the air, and their stepping's work.
    CountRow {
        group: RAGDOLLS,
        name: "ragdolls held",
        read: |c| u64::from(c.ragdolls),
        budget: Budget::Tiers([Some(4), Some(2), Some(2), Some(1)]),
    },
    row(RAGDOLLS, "ragdolls refused", |c| u64::from(c.ragdolls_refused)),
    row(RAGDOLLS, "ragdolls lost", |c| u64::from(c.ragdolls_lost)),
    row(RAGDOLLS, "ragdoll sub-steps", |c| u64::from(c.ragdoll_substeps)),
    row(RAGDOLLS, "ragdoll contacts", |c| u64::from(c.ragdoll_contacts)),
    row(RAGDOLLS, "ragdoll joint solves", |c| u64::from(c.ragdoll_joint_solves)),
    // What the solver had no room for. The ground keeps the shapes nearest a ragdoll, so a ground shape
    // lost is most often an empty corner of the box gathered; a pair or a contact lost may be a limb that
    // falls through. Either way the budget is 0.
    CountRow {
        group: RAGDOLLS,
        name: "ragdoll ground dropped",
        read: |c| u64::from(c.ragdoll_dropped),
        budget: Budget::Tiers([Some(0); 4]),
    },
    // Pairs of held ragdolls whose boxes met (M6 A11): they pass through each other (spec §5.13), so this is
    // how often a fight's falls could show it.
    row(RAGDOLLS, "ragdolls meeting", |c| u64::from(c.ragdolls_meeting)),
    // Falls come to rest, their ragdolls given back for the next defeat (M6 A11).
    row(RAGDOLLS, "ragdolls rested", |c| u64::from(c.ragdolls_rested)),
    // Powered heavy-hit reactions (M6 A12): held within the cap above, and what they did.
    row(RAGDOLLS, "powered held", |c| u64::from(c.ragdolls_powered)),
    row(RAGDOLLS, "powered started", |c| u64::from(c.ragdolls_powered_started)),
    row(RAGDOLLS, "powered refused", |c| u64::from(c.ragdolls_powered_refused)),
    row(RAGDOLLS, "powered late", |c| u64::from(c.ragdolls_powered_late)),
    row(RAGDOLLS, "powered forced", |c| u64::from(c.ragdolls_powered_forced)),
    // The far world (M6 J7): of each pass's mesh draws (an instance's submesh, a run's instances one by one, so
    // `main mesh draws` is their whole), those whose instance lies wholly past 32, 64 and 128 m from the main
    // view's camera, and their triangles: what a far impostor could take. Then what a dev sandbox's
    // `--measure-occlusion` counts on the GPU: the main view's depth-writing surface draws it tested against the
    // frame's finished depth, those no sample of which survived it (what an occlusion test could take), those of
    // them past 64 m, those of them that covered no sample at all (off screen inside the view test's padding, or
    // between the samples), and the surface draws it left untested (foliage's).
    row(FAR_WORLD, "main mesh draws", |c| u64::from(c.passes.main.mesh_instances())),
    row(FAR_WORLD, "main draws past 32 m", |c| u64::from(c.passes.main.far_draws[0])),
    row(FAR_WORLD, "main draws past 64 m", |c| u64::from(c.passes.main.far_draws[1])),
    row(FAR_WORLD, "main draws past 128 m", |c| u64::from(c.passes.main.far_draws[2])),
    row(FAR_WORLD, "main triangles past 32 m", |c| c.passes.main.far_triangles[0]),
    row(FAR_WORLD, "main triangles past 64 m", |c| c.passes.main.far_triangles[1]),
    row(FAR_WORLD, "main triangles past 128 m", |c| c.passes.main.far_triangles[2]),
    row(FAR_WORLD, "scene prepass draws past 64 m", |c| u64::from(c.passes.scene_prepass.far_draws[1])),
    row(FAR_WORLD, "scene prepass triangles past 64 m", |c| c.passes.scene_prepass.far_triangles[1]),
    row(FAR_WORLD, "shadow mesh draws", |c| u64::from(c.passes.shadows().mesh_instances())),
    row(FAR_WORLD, "shadow draws past 32 m", |c| u64::from(c.passes.shadows().far_draws[0])),
    row(FAR_WORLD, "shadow draws past 64 m", |c| u64::from(c.passes.shadows().far_draws[1])),
    row(FAR_WORLD, "shadow draws past 128 m", |c| u64::from(c.passes.shadows().far_draws[2])),
    row(FAR_WORLD, "shadow triangles past 32 m", |c| c.passes.shadows().far_triangles[0]),
    row(FAR_WORLD, "shadow triangles past 64 m", |c| c.passes.shadows().far_triangles[1]),
    row(FAR_WORLD, "shadow triangles past 128 m", |c| c.passes.shadows().far_triangles[2]),
    row(FAR_WORLD, "draws past 64 m", |c| u64::from(c.passes.total().far_draws[1])),
    row(FAR_WORLD, "triangles past 64 m", |c| c.passes.total().far_triangles[1]),
    row(FAR_WORLD, "unseen draws tested", |c| u64::from(c.unseen.tested)),
    row(FAR_WORLD, "unseen triangles tested", |c| c.unseen.tested_triangles),
    row(FAR_WORLD, "unseen draws", |c| u64::from(c.unseen.unseen)),
    row(FAR_WORLD, "unseen triangles", |c| c.unseen.unseen_triangles),
    row(FAR_WORLD, "unseen draws past 64 m", |c| u64::from(c.unseen.unseen_far)),
    row(FAR_WORLD, "unseen triangles past 64 m", |c| c.unseen.unseen_far_triangles),
    row(FAR_WORLD, "uncovered draws", |c| u64::from(c.unseen.uncovered)),
    row(FAR_WORLD, "uncovered triangles", |c| c.unseen.uncovered_triangles),
    row(FAR_WORLD, "draws untested for unseen", |c| u64::from(c.unseen.untested)),
    // A zone cell's instances whose whole cell lies past each distance (M6 J7b): what a far cell's proxy takes.
    row(FAR_WORLD, "main draws in cells past 32 m", |c| u64::from(c.passes.main.cell_draws[0])),
    row(FAR_WORLD, "main draws in cells past 64 m", |c| u64::from(c.passes.main.cell_draws[1])),
    row(FAR_WORLD, "main draws in cells past 128 m", |c| u64::from(c.passes.main.cell_draws[2])),
    row(FAR_WORLD, "main triangles in cells past 32 m", |c| c.passes.main.cell_triangles[0]),
    row(FAR_WORLD, "main triangles in cells past 64 m", |c| c.passes.main.cell_triangles[1]),
    row(FAR_WORLD, "main triangles in cells past 128 m", |c| c.passes.main.cell_triangles[2]),
    row(FAR_WORLD, "scene prepass draws in cells past 64 m", |c| {
        u64::from(c.passes.scene_prepass.cell_draws[1])
    }),
    row(FAR_WORLD, "scene prepass triangles in cells past 64 m", |c| {
        c.passes.scene_prepass.cell_triangles[1]
    }),
    row(FAR_WORLD, "shadow draws in cells past 64 m", |c| u64::from(c.passes.shadows().cell_draws[1])),
    row(FAR_WORLD, "shadow triangles in cells past 64 m", |c| c.passes.shadows().cell_triangles[1]),
    row(FAR_WORLD, "cells drawn as proxies", |c| u64::from(c.proxied_cells)),
    row(FAR_WORLD, "instances proxies stood in for", |c| u64::from(c.replaced)),
    row(FAR_WORLD, "draws proxies stood in for", |c| u64::from(c.replaced_draws)),
    // The water surface (M6 W3b): its draws from above and below, the pixels its drawn bodies' bounds cover, and
    // its info textures' bytes against W3a's budget (4 MiB a zone on the desktops, 1 MiB on the phones).
    row(WATER, "water draws", |c| u64::from(c.water_draws)),
    row(WATER, "water underside draws", |c| u64::from(c.water_underside_draws)),
    row(WATER, "water bound pixels", |c| c.water_pixels),
    CountRow {
        group: WATER,
        name: "water info bytes",
        read: |c| c.water_info_bytes,
        budget: Budget::Tiers([Some(4 << 20), Some(4 << 20), Some(1 << 20), Some(1 << 20)]),
    },
    // The water's waves (M6 H1a): the waves its drawn bodies summed, and the heights the twin answered over a body
    // (the swim's bob; H5's floaters later), spec §3.2's "Water: the wave twin" row.
    row(WATER, "water waves", |c| u64::from(c.water_waves)),
    row(WATER, "water twin evaluations", |c| u64::from(c.water_twin_evaluations)),
    // The zone's floaters (M6 H5): those placed, and those riding the twin, the tier's nearest (64, 64, 32, 16).
    row(WATER, "floaters", |c| u64::from(c.floaters)),
    row(WATER, "floaters riding", |c| u64::from(c.floaters_riding)),
    // Their collisions (M6 H5b), summed over a frame's steps (at most four): pairs pushed apart, moves stopped at the
    // water's edge or the stage's ground, and that ground's overlap queries (one a moving floater a step).
    row(WATER, "floater contacts", |c| u64::from(c.floater_contacts)),
    row(WATER, "floater ground stops", |c| u64::from(c.floater_ground_stops)),
    row(WATER, "floater ground queries", |c| u64::from(c.floater_ground_queries)),
    // The rings on the water (M6 W5): those drawn (the tier's that show most: 32, 32, 16, 8) and those live but not
    // drawn this frame (summed over frames, ring-frames), the swims' splashes among the world's effects, on the
    // world's budget, and those it refused, and the swim events dropped before a presented frame drained them.
    row(WATER, "water ring events", |c| u64::from(c.water_ring_events)),
    row(WATER, "water ring events dropped", |c| u64::from(c.water_ring_events_dropped)),
    row(WATER, "water splashes", |c| u64::from(c.water_splashes)),
    row(WATER, "water splashes dropped", |c| u64::from(c.water_splashes_dropped)),
    row(WATER, "water swim events dropped", |c| u64::from(c.water_swim_events_dropped)),
    row(WATER, "water waders", |c| u64::from(c.water_waders)),
    row(WATER, "water wading marks", |c| u64::from(c.water_wading_marks)),
    row(WATER, "water wading wake points", |c| u64::from(c.water_wading_points)),
    // The sea's grid (M6 H1b): a draw a ring and the skirt's, a side, and the vertices they stand.
    row(WATER, "water grid draws", |c| u64::from(c.water_grid_draws)),
    row(WATER, "water grid vertices", |c| c.water_grid_vertices),
    // Running water (M6 H3b): the drawn bodies whose ripples ride a current, foam gathers and falls draw.
    row(WATER, "water flowing", |c| u64::from(c.water_flowing)),
    // Its surface draws with the look as it ships (M6 H8a): all of them, none on the `water-look` probe's `off` arm.
    row(WATER, "water look draws", |c| u64::from(c.water_look_draws)),
    // Those drawing the bank's copy of the margin too (M6 H8a), the bank's cost; none on the `off` arm.
    row(WATER, "water bank draws", |c| u64::from(c.water_bank_draws)),
    // Ice (M6 V6): the frames that drew a frozen body as ice, its draws, the pixels their bounds cover and its
    // pipelines, which the `ice-pond` probe reads (none where the tier or `--ice off` draws none).
    row(WATER, "ice frames", |c| u64::from(c.ice_frames)),
    row(WATER, "ice draws", |c| u64::from(c.ice_draws)),
    row(WATER, "ice bound pixels", |c| c.ice_pixels),
    row(WATER, "ice pipelines", |c| u64::from(c.ice_pipelines)),
    // Under water and the desktops' refraction (M6 W4): a frame the camera is in a body, and the half-sized copy of
    // the scene's colour taken on a frame a surface draws, with its bytes.
    row(WATER, "water frames under water", |c| u64::from(c.under_water)),
    row(WATER, "water refraction copies", |c| u64::from(c.water_refraction_copies)),
    row(WATER, "water refraction bytes", |c| c.water_refraction_bytes),
    // The dive's caustics (M6 H4): the frames that took their pass, which the `water-caustics` probe reads.
    row(WATER, "water dive passes", |c| u64::from(c.water_dive_passes)),
    // Rain on water (M6 H6): the rain's ring layers the drawn water walked, which the `rain-on-water` probe reads.
    row(WATER, "water rain ring layers", |c| u64::from(c.water_rain_rings)),
    // The foliage field (M6 G2a): the main view's chunks culled and drawn, its plants by level and its draws, and
    // the cascades' caster draws, each with those the tier's cap left out. Its cull's CPU (G2's kill line:
    // 0.3 ms on Desktop-Low) is the CPU table's `field cull`.
    row(FOLIAGE_FIELD, "field chunks culled", |c| u64::from(c.foliage_field.chunks_culled)),
    row(FOLIAGE_FIELD, "field chunks drawn", |c| u64::from(c.foliage_field.chunks_drawn)),
    // M6 G2c: of those, the chunks crossfading between two levels, each drawn at both, and the fades ended
    // because the tier's cap would have left out a fading draw.
    row(FOLIAGE_FIELD, "field chunks fading", |c| u64::from(c.foliage_field.chunks_fading)),
    row(FOLIAGE_FIELD, "field fades over the cap", |c| u64::from(c.foliage_field.fades_over_cap)),
    row(FOLIAGE_FIELD, "field plants at level 0", |c| u64::from(c.foliage_field.plants_by_level[0])),
    row(FOLIAGE_FIELD, "field plants at level 1", |c| u64::from(c.foliage_field.plants_by_level[1])),
    row(FOLIAGE_FIELD, "field plants at level 2", |c| u64::from(c.foliage_field.plants_by_level[2])),
    row(FOLIAGE_FIELD, "field plants at level 3", |c| u64::from(c.foliage_field.plants_by_level[3])),
    row(FOLIAGE_FIELD, "field draws", |c| u64::from(c.foliage_field.draws)),
    row(FOLIAGE_FIELD, "field draws over the cap", |c| u64::from(c.foliage_field.draws_over_cap)),
    row(FOLIAGE_FIELD, "field caster chunks", |c| u64::from(c.foliage_field.caster_chunks)),
    row(FOLIAGE_FIELD, "field caster draws", |c| u64::from(c.foliage_field.caster_draws)),
    row(FOLIAGE_FIELD, "field caster draws over the cap", |c| {
        u64::from(c.foliage_field.caster_draws_over_cap)
    }),
    // The zone's scatter cells on their way to the field (M6 G2b): those held, the plants in them and their bytes, the
    // cells sent and taken out, the grass chunks sent within the tier's budget (8 a frame on the desktops, 4 on the
    // phones) and those inside the ring still to come, and the kinds held resident for the whole zone (its trees, W16's far layer). Sent,
    // taken out and grass sent are the sampled frame's flush alone: a counted walk samples one frame in seven, so
    // they miss the flushes between and read near zero while the cells held climb.
    row(FOLIAGE_FIELD, "zone scatter cells held", |c| u64::from(c.zone_field.cells)),
    row(FOLIAGE_FIELD, "zone scatter plants held", |c| u64::from(c.zone_field.plants)),
    row(FOLIAGE_FIELD, "zone scatter bytes held", |c| c.zone_field.bytes),
    row(FOLIAGE_FIELD, "zone scatter cells sent", |c| u64::from(c.zone_field.placed)),
    row(FOLIAGE_FIELD, "zone scatter cells taken out", |c| u64::from(c.zone_field.removed)),
    row(FOLIAGE_FIELD, "zone grass chunks sent", |c| u64::from(c.zone_field.grass_sent)),
    row(FOLIAGE_FIELD, "zone grass chunks queued", |c| u64::from(c.zone_field.grass_queued)),
    // M6 W15a: the grass ring's chunks and clumps held, and those it started on the jobs pool and let go of a
    // frame: `bench/probes.ron`'s `grass-ring-forest`. The pool's time placing them, and the frame thread's wait for
    // them, are the CPU table's `grass placing` and `grass wait`.
    row(FOLIAGE_FIELD, "zone grass chunks held", |c| u64::from(c.zone_field.grass_chunks)),
    row(FOLIAGE_FIELD, "zone grass clumps held", |c| u64::from(c.zone_field.grass_plants)),
    row(FOLIAGE_FIELD, "zone grass chunks started", |c| u64::from(c.zone_field.grass_started)),
    row(FOLIAGE_FIELD, "zone grass chunks let go", |c| u64::from(c.zone_field.grass_dropped)),
    // What an arrival costs the renderer: since M6 G2e its chunks' plants written in ranges of their own, the field
    // laid out and its plant buffer written whole only where a range found no room (W15a's rows); then the ranges
    // written, the buffer's holes, the runs the draws search (more where ranges don't meet) and the field's buffers.
    row(FOLIAGE_FIELD, "field repacks", |c| u64::from(c.foliage_field.repacks)),
    row(FOLIAGE_FIELD, "field plant bytes uploaded", |c| c.foliage_field.plant_bytes_uploaded),
    row(FOLIAGE_FIELD, "field plant writes", |c| u64::from(c.foliage_field.plant_writes)),
    row(FOLIAGE_FIELD, "field plant hole bytes", |c| c.foliage_field.plant_hole_bytes),
    row(FOLIAGE_FIELD, "field runs", |c| u64::from(c.foliage_field.runs)),
    // M6 W28e: the run tables the draws find their runs through (one a group of three runs or more; none with
    // `--field-vertex shipped`); the `nature-field-vertex` probes read them beside `field runs` and `field chunks
    // drawn`.
    row(FOLIAGE_FIELD, "field run tables", |c| u64::from(c.foliage_field.run_tables)),
    // M6 G4d: the ring grass chunks whose ground the edge took again on the CPU (each once a terrain's turn, since
    // a chunk's ground is a pure function of its box and the terrain); `grass-ring-edge`'s probes read it.
    row(FOLIAGE_FIELD, "field grounds taken", |c| u64::from(c.foliage_field.grounds_taken)),
    // M6 G11c: the ring grass plants of the main view's drawn chunks left out as rooted past the ring, each of which
    // would shrink to its root in the vertex stage; `meadow-grass` reads it beside `field plants at level 0`.
    row(FOLIAGE_FIELD, "field ring plants left out", |c| u64::from(c.foliage_field.ring_plants_left_out)),
    row(FOLIAGE_FIELD, "field resident bytes", |c| c.foliage_field.resident_bytes),
    row(FOLIAGE_FIELD, "zone resident kinds", |c| u64::from(c.zone_field.resident_kinds)),
    // M6 G3: the plants cast through their kind's canopy proxy, and those cast with their leaf cards, in the cascades
    // and (since G2d) the spot tiles.
    row(FOLIAGE_FIELD, "field plants cast as proxies", |c| u64::from(c.foliage_field.proxy_casters)),
    row(FOLIAGE_FIELD, "field plants cast as cards", |c| u64::from(c.foliage_field.card_casters)),
    // M6 G2d: the spot lights' tiles drawn this frame, the field's chunks cast into them and their draws, with those
    // the tier's cap left out (the guard's reading: plants past a distance leave the tiles if they cost too much).
    row(FOLIAGE_FIELD, "field spot chunks", |c| u64::from(c.foliage_field.spot_chunks)),
    row(FOLIAGE_FIELD, "field spot draws", |c| u64::from(c.foliage_field.spot_draws)),
    row(FOLIAGE_FIELD, "field spot draws over the cap", |c| u64::from(c.foliage_field.spot_draws_over_cap)),
    // M6 G2d: on the per-object light path (the phones), the main view's chunks whose four lights were chosen again,
    // the distinct lists they took, and those left unlit for want of room in the list buffer.
    row(FOLIAGE_FIELD, "field chunks lit again", |c| u64::from(c.foliage_field.lights_chosen)),
    row(FOLIAGE_FIELD, "field light lists", |c| u64::from(c.foliage_field.light_lists)),
    row(FOLIAGE_FIELD, "field light lists over room", |c| u64::from(c.foliage_field.light_lists_over_room)),
    // M6 W16: the main view's trees drawn as impostors and its impostor draws, and the kinds' atlases' bytes resident.
    row(FOLIAGE_FIELD, "field impostors drawn", |c| u64::from(c.foliage_field.impostors)),
    row(FOLIAGE_FIELD, "field impostor draws", |c| u64::from(c.foliage_field.impostor_draws)),
    row(FOLIAGE_FIELD, "field impostors for the cap", |c| u64::from(c.foliage_field.cap_impostors)),
    // M6 W16c: the zone's far trees the field holds (the cells' whose set the streamer doesn't), and the main view's
    // drawn, all inside the impostors drawn above where the tier draws impostors.
    row(FOLIAGE_FIELD, "field far trees held", |c| u64::from(c.foliage_field.far_trees)),
    row(FOLIAGE_FIELD, "field far trees drawn", |c| u64::from(c.foliage_field.far_drawn)),
    row(FOLIAGE_FIELD, "field atlas bytes", |c| c.foliage_field.atlas_bytes),
    // M6 W16b: the cooked levels above the atlases' tops on the GPU, every atlas's textures' together (one each on
    // Desktop-Low with the desktop cook, whose atlas bytes are a quarter of Desktop-High's).
    row(FOLIAGE_FIELD, "field atlas levels skipped", |c| u64::from(c.foliage_field.atlas_levels_skipped)),
    // M6 G10: the vines the field holds (the plants of kinds wall strokes hang) and the main view's drawn, which
    // Mobile-Low's `vine_reach` keeps within 30 m.
    row(FOLIAGE_FIELD, "field vines held", |c| u64::from(c.foliage_field.vines)),
    row(FOLIAGE_FIELD, "field vines drawn", |c| u64::from(c.foliage_field.vines_drawn)),
    // M6 W15b: grass's interaction buffer's frame: the bodies and blasts written (on Mobile-Low, the bodies its vertex
    // stages push from), its refills and the texels the camera's move brought in.
    row(FOLIAGE_FIELD, "grass trail writes", |c| u64::from(c.grass_trail.body_writes)),
    row(FOLIAGE_FIELD, "grass trail blasts", |c| u64::from(c.grass_trail.blast_writes)),
    row(FOLIAGE_FIELD, "grass trail refills", |c| u64::from(c.grass_trail.refills)),
    row(FOLIAGE_FIELD, "grass trail texels brought in", |c| u64::from(c.grass_trail.texels_brought_in)),
    // M6 V8a: deep snow's press in that buffer: the bodies pressing, the texels its refill wrote (none a frame with
    // no body, no snowfall and nothing brought in), its refills and the bytes it holds (none where the load lays no
    // cover); and M6 V8b's, the square metres of ground with a trench in view.
    row(FOLIAGE_FIELD, "snow press bodies", |c| u64::from(c.grass_trail.press.bodies)),
    row(FOLIAGE_FIELD, "snow press texels", |c| u64::from(c.grass_trail.press.texels)),
    row(FOLIAGE_FIELD, "snow press refills", |c| u64::from(c.grass_trail.press.refills)),
    row(FOLIAGE_FIELD, "snow press bytes", |c| c.grass_trail.press.bytes),
    row(FOLIAGE_FIELD, "snow trenches in view", |c| u64::from(c.grass_trail.press.trenches)),
    // The frames each started over, every texel at rest: the first, and the first after a zone's change (M6 V8a).
    row(FOLIAGE_FIELD, "grass trail starts", |c| u64::from(c.grass_trail.started)),
    row(FOLIAGE_FIELD, "snow press starts", |c| u64::from(c.grass_trail.press.started)),
    // A zone's terrain (M6 W13a): the main view's patches by level (a quarter counting as a patch), the shadow
    // cascades' at their coarser levels, and its pages resident and uploaded: `bench/probes.ron`'s `terrain`. Its
    // draws are in the passes' rows (one a view, one a cascade that casts it); its quadtree's walks are the CPU
    // table's `terrain quadtree`.
    row(TERRAIN, "terrain patches", |c| u64::from(c.terrain.patches_drawn())),
    row(TERRAIN, "terrain patches at level 0", |c| u64::from(c.terrain.patches[0])),
    row(TERRAIN, "terrain patches at level 1", |c| u64::from(c.terrain.patches[1])),
    row(TERRAIN, "terrain patches at level 2", |c| u64::from(c.terrain.patches[2])),
    row(TERRAIN, "terrain patches at level 3", |c| u64::from(c.terrain.patches[3])),
    row(TERRAIN, "terrain patches at level 4", |c| u64::from(c.terrain.patches[4])),
    row(TERRAIN, "terrain patches at level 5", |c| u64::from(c.terrain.patches[5])),
    row(TERRAIN, "terrain patches at level 6", |c| u64::from(c.terrain.patches[6])),
    row(TERRAIN, "terrain patches at level 7", |c| u64::from(c.terrain.patches[7])),
    row(TERRAIN, "terrain cast patches", |c| u64::from(c.terrain.cast_patches)),
    row(TERRAIN, "terrain pages resident", |c| u64::from(c.terrain.pages_resident)),
    row(TERRAIN, "terrain pages uploaded", |c| u64::from(c.terrain.pages_uploaded)),
    // Terrain's local lights on the per-object path (M6 W13d, the phones'): the main view's quarters whose light lists
    // were chosen this frame (all of them when the frame's lights change, else only those not drawn the frame before)
    // and those whose list holds a light: `bench/probes.ron`'s `terrain-object-lights`. Zero on the clustered path.
    row(TERRAIN, "terrain light lists", |c| u64::from(c.terrain.light_lists)),
    row(TERRAIN, "terrain patches lit", |c| u64::from(c.terrain.patches_lit)),
    // The fog's volumes (M6 V2): the zone's, those the frame drew (its tier's nearest), and the frame's uniform
    // bytes, the 592 of the volumes' slots and their lifts among them, which V2's kill line reads beside the GPU's
    // rows.
    row(FOG, "fog volumes in the zone", |c| u64::from(c.fog_volumes_zone)),
    row(FOG, "fog volumes drawn", |c| u64::from(c.fog_volumes_drawn)),
    row(FOG, "frame uniform bytes", |c| u64::from(c.frame_uniform_bytes)),
    // Of those drawn, the ones the main view can see (M6 W28b): what the rays through its pixels walk, whatever the
    // arm of `--fog-volume-skip`; the rest are skipped, exactly. `bench/probes.ron`'s `nature-fog-volume-skip`.
    row(FOG, "fog volumes in view", |c| u64::from(c.fog_volumes_in_view)),
    // Darkness (M6 V3): the dark volumes drawn, the lights lifting them (the tier's 4, 4, 4 and 2 at most) and the
    // carried light, drawn whenever it is on, past the phones' cap.
    row(FOG, "dark fog volumes drawn", |c| u64::from(c.dark_volumes)),
    row(FOG, "lights lifting darkness", |c| u64::from(c.fog_lifts)),
    row(FOG, "carried lights drawn", |c| u64::from(c.carried_lights)),
    // Eye adaptation (M6 V4): its pass, once a frame on the three tiers that have it, and its offset from the authored
    // exposure in milli-EV, opened (into the dark) and closed (into daylight) apart, as a row counts upward. At most
    // 750 either way (±0.75 EV).
    row(ADAPTATION, "adaptation passes", |c| u64::from(c.adaptation_passes)),
    row(ADAPTATION, "adaptation opened milli-ev", |c| {
        c.adaptation_offset_milli_ev.max(0).unsigned_abs().into()
    }),
    row(ADAPTATION, "adaptation closed milli-ev", |c| {
        c.adaptation_offset_milli_ev.min(0).unsigned_abs().into()
    }),
    // Glare (M6 V15): the frames whose bloom up pass at the arms' level threw them, on the two desktops, and the
    // bilinear reads they took (that level's texels times the tier's arms times six taps, two reads each).
    row(GLARE, "glare frames", |c| u64::from(c.glare_frames)),
    row(GLARE, "glare reads", |c| c.glare_reads),
];

/// A frame's counts, the tick it was drawn at and the metres walked by then.
type Counting<'a> = (&'a Counted, u64, Option<f32>);

/// Logs each count row over the frames of `phase` that ran their graph under `--draw-every <every>`, as a phase
/// of its own, `drawn`, as [`DrawnCounts`] does a walk's (M5 B5): a fight's bench under it times nothing, and a
/// frame that runs no graph submits nothing.
pub(super) fn report_drawn(trace: &[Traced], phase: Phase, every: u32, budgets: &RunBudgets) {
    let frames = || trace.iter().filter(move |frame| frame.phase == phase && frame.frame % every == 0);
    if frames().next().is_none() {
        return;
    }
    rows(|| frames().map(|frame| (&frame.counted, frame.tick, frame.walked)), "drawn", budgets);
}

/// A tail frame's CPU frame: J3's kill line counts the frames over it (docs/m6-plan.md, Track J).
const TAIL: Duration = Duration::from_millis(4);

/// Logs each count row over `phase`'s frames, and its frames' times by the kind of core they ran on.
pub(super) fn report(trace: &[Traced], phase: Phase, budgets: &RunBudgets) {
    let frames = || trace.iter().filter(move |frame| frame.phase == phase && frame.read());
    if frames().next().is_none() {
        return;
    }
    rows(|| frames().map(|frame| (&frame.counted, frame.tick, frame.walked)), phase.name(), budgets);
    for core in [Some(CoreKind::Level0), Some(CoreKind::Level1), None] {
        let on = || frames().filter(move |frame| frame.core == core);
        let samples = on().count();
        if samples == 0 {
            continue;
        }
        let cpu = spread(on().map(|frame| (frame.cpu, frame.tick))).expect("frames");
        let gpu = spread(on().filter_map(|frame| Some((frame.gpu.span?, frame.tick))));
        // Beside the kind, how much of the frame its thread spent on a core (M6 B3).
        let on_core = spread(on().filter_map(|frame| Some((frame.cpu_on_core?, frame.tick))));
        let micros = |duration: Duration| format!("{:.1}", duration.as_secs_f64() * 1e6);
        let tails = on().filter(|frame| frame.cpu > TAIL).count();
        tracing::info!(
            target: LOG_TARGET,
            phase = phase.name(),
            core = core.map_or("unknown", CoreKind::name),
            level = core.map(CoreKind::level),
            samples,
            share = format_args!("{:.3}", samples as f64 / frames().count() as f64),
            cpu_over_4ms = tails,
            cpu_us_p50 = micros(cpu.p50),
            cpu_us_p95 = micros(cpu.p95),
            cpu_us_worst = micros(cpu.worst),
            on_core_us_p50 = on_core.map(|on_core| micros(on_core.p50)),
            on_core_us_p95 = on_core.map(|on_core| micros(on_core.p95)),
            gpu_us_p50 = gpu.map(|gpu| micros(gpu.p50)),
            gpu_us_p95 = gpu.map(|gpu| micros(gpu.p95)),
            "frames by core",
        );
    }
}

/// Logs each count row over `frames`, with its total over them.
fn rows<'a, I: Iterator<Item = Counting<'a>>>(frames: impl Fn() -> I, phase: &str, budgets: &RunBudgets) {
    for row in &COUNT_ROWS {
        // Counts ride in a spread's Duration as nanoseconds: one per unit.
        let values = frames()
            .enumerate()
            .map(|(at, (counted, _, _))| (Duration::from_nanos((row.read)(counted)), at as u64));
        let Some(spread) = spread(values) else { continue };
        if spread.worst.is_zero() {
            tracing::info!(target: LOG_TARGET, phase, row = row.name, "count row not exercised");
            continue;
        }
        let (_, worst_tick, worst_walked) =
            frames().nth(spread.worst_tick as usize).expect("the spread's frame");
        let budget = row.budget.on(budgets);
        let count = |value: Duration| value.as_nanos() as u64;
        tracing::info!(
            target: LOG_TARGET,
            phase,
            row = row.name,
            frames = frames().count(),
            p50 = count(spread.p50),
            p95 = count(spread.p95),
            worst = count(spread.worst),
            total = frames().map(|(counted, _, _)| (row.read)(counted)).sum::<u64>(),
            worst_tick,
            worst_walked_m = worst_walked.map(|walked| format!("{walked:.1}")),
            budget = ?budget,
            over_p50 = budget.is_some_and(|budget| count(spread.p50) > budget),
            over_worst = budget.is_some_and(|budget| count(spread.worst) > budget),
            "count row",
        );
    }
}

/// What a plain bench of a walk drew, frame by frame (see the module docs): every frame's asset server is
/// read, for what the next admitted, and a drawn frame's counts kept. A drawn frame's loads on the frame's
/// thread are those since the last drawn frame, so none done on a frame that wasn't drawn goes uncounted.
pub(crate) struct DrawnCounts {
    frames: Vec<(Counted, u64, Option<f32>)>,
    assets: AssetStats,
    loads: u64,
    /// The pipelines the frames drawn set, by pass (`sapphire_render::PIPELINE_PASSES`): logged beside the
    /// rows, not one, so two backends' `pipelines set` can be told apart by pass (M5 X4).
    pipelines: [u64; PIPELINE_PASSES.len()],
    /// Under `--bench-trace`, a line for every frame measured, drawn or not ([`WALK_TRACE_HEADER`]), so two
    /// backends' walks can be told apart frame by frame (M5 X4).
    trace: Option<String>,
}

/// The header of a counting walk's `--bench-trace` file (M5 X4): the frame, whether it ran its graph (1) or
/// was lost (0, `--draw-every`), then [`TRACE_COLUMNS`]. A lost frame's passes never ran, so what they count
/// reads 0 on it (the draws, triangles, culling and levels, and every `pipelines_` column); the rest
/// (skinning, animation, the ambient crowd, the asset server and streaming) count as on a drawn frame. `core`
/// is empty: the walk samples no core.
const WALK_TRACE_HEADER: &str = "frame,drawn,";

impl DrawnCounts {
    /// Before the bench's first frame, with room for `frames` drawn, and a trace of every frame measured if
    /// `trace`.
    pub(crate) fn new(stage: &Stage, frames: usize, trace: bool) -> Self {
        let loads = sapphire_core::frame_loads::loads().total();
        Self {
            frames: Vec::with_capacity(frames),
            assets: stage.content.stats(),
            loads,
            pipelines: [0; PIPELINE_PASSES.len()],
            trace: trace.then(|| format!("{WALK_TRACE_HEADER}{TRACE_COLUMNS}\n")),
        }
    }

    /// Advance the asset snapshot every frame. The trace includes skipped frames,
    /// while only measured draws collect counts and the loads since the previous draw.
    pub(crate) fn frame(&mut self, stage: &Stage, frame: u64, measured: bool, uploaded: u64) {
        use std::fmt::Write as _;
        let before = std::mem::replace(&mut self.assets, stage.content.stats());
        let drawn = !stage.lose_frames;
        if !measured || (!drawn && self.trace.is_none()) {
            return;
        }
        let streaming = stage.content.texture_streaming_stats();
        let render = stage.renderer.stats();
        let mut counted = Counted::of(&render, &self.assets, &before, &streaming).with_stage(stage, uploaded);
        let walked = stage.scene.zone_walked();
        if let Some(trace) = &mut self.trace {
            let _ = write!(trace, "{frame},{}", u8::from(drawn));
            counted_into(walked, None, &counted, &Timed::of(&streaming, stage, &render), trace);
            trace.push('\n');
        }
        if drawn {
            counted.collect_loads(&mut self.loads);
            for (total, pass) in self.pipelines.iter_mut().zip(counted.pipelines_by_pass) {
                *total += u64::from(pass);
            }
            self.frames.push((counted, frame, walked));
        }
    }

    /// Measured draws, excluding warm-up and skipped frames.
    pub(crate) fn measured(&self) -> usize {
        self.frames.len()
    }

    /// Writes the trace, if there is one, to `path`.
    pub(crate) fn write_trace(&self, path: &std::path::Path) -> std::io::Result<()> {
        match &self.trace {
            Some(trace) => std::fs::write(path, trace),
            None => Ok(()),
        }
    }

    /// Logs each count row over the frames drawn, as a phase of its own, `drawn`.
    pub(crate) fn log(&mut self, stage: &Stage) {
        // With sparse drawing there may be no next draw to collect the tail.
        if let Some((last, _, _)) = self.frames.last_mut() {
            last.collect_loads(&mut self.loads);
        }
        let budgets = RunBudgets::of(stage);
        rows(
            || self.frames.iter().map(|(counted, tick, walked)| (counted, *tick, *walked)),
            "drawn",
            &budgets,
        );
        log_stood_still("drawn", self.frames.iter().map(|(_, _, walked)| *walked));
        let by_pass: Vec<String> = PIPELINE_PASSES
            .iter()
            .zip(self.pipelines)
            .map(|(pass, total)| format!("{pass}={total}"))
            .collect();
        tracing::info!(
            target: LOG_TARGET,
            frames = self.frames.len(),
            by_pass = %by_pass.join(", "),
            "pipelines set by pass"
        );
    }
}

/// Logs how many of a phase's frames left its walk where the frame before had it, `walk stood still` (M6 Z3): the
/// frames past the rail's end, which all draw its last view. `walked` is how far along its rail each frame was.
/// Nothing without a walk.
pub(super) fn log_stood_still(phase: &str, walked: impl Iterator<Item = Option<f32>>) {
    let walked: Vec<f32> = walked.flatten().collect();
    if walked.is_empty() {
        return;
    }
    tracing::info!(
        target: LOG_TARGET,
        phase,
        frames = walked.len(),
        stood = stood_still(&walked),
        "walk stood still"
    );
}

/// How many of the frames in `walked` went no further than the frame before.
fn stood_still(walked: &[f32]) -> usize {
    walked.windows(2).filter(|pair| pair[1] <= pair[0]).count()
}

/// `--bench-trace`'s columns from `walked`. The last nine are the pipelines each mesh pass set, in
/// `sapphire_render::PIPELINE_PASSES`' order (M5 X4), after every older column so a reader by position keeps
/// its own; 0 on a frame that ran no graph ([`Counted::pipelines_by_pass`]).
pub(super) const TRACE_COLUMNS: &str = "walked,core,draw_calls,triangles,draw_instances,considered,culled_view,\
culled_pass,culled_cutoff,culled_distance,culled_size,lod0,lod1_up,main_draws,prepass_draws,shadow_draws,post_draws,ui_draws,skinned,joints,\
skinned_vertices,lights,admitted,decoded_waiting,reads_held,texture_pool,mesh_pool,over_budget,uploaded,raised,\
given_back,mesh_pool_capacity,mesh_pool_floor,ambient_dispatches,probe_dispatches,animated,posed,held,thinned,\
off_screen,animation_jobs,ambient_spawned,ambient_in_view,textures_in_debt,worst_texture_debt,levels_raised,\
levels_lowered,streamed_bytes,streaming_us,lowers_waiting,texture_wanted,raising_us,coverage_us,\
texture_starts,clearance_parts,clearance_depth_reads,clearance_probe_reads,clearance_probe_builds,\
clearance_arm_tests,clearance_stale_reads,clearance_search_misses,pipelines_character_prepass,\
pipelines_scene_prepass,pipelines_main,pipelines_cascades,pipelines_character_maps,pipelines_insets,\
pipelines_spots,pipelines_debug,pipelines_planar_reflection";

/// A frame's `--bench-trace` columns, from `walked`.
pub(super) fn trace_into(frame: &Traced, line: &mut String) {
    counted_into(frame.walked, frame.core, &frame.counted, &frame.timed, line);
}

/// [`TRACE_COLUMNS`] for a frame that walked `walked`, on a core of kind `core`, counted `c` and timed `timed`
/// (the streamer's three times, in whole microseconds), each after a comma.
fn counted_into(walked: Option<f32>, core: Option<CoreKind>, c: &Counted, timed: &Timed, line: &mut String) {
    use std::fmt::Write as _;
    match walked {
        Some(walked) => {
            let _ = write!(line, ",{walked:.2}");
        }
        None => line.push(','),
    }
    let core = match core {
        Some(CoreKind::Level0) => "0",
        Some(CoreKind::Level1) => "1",
        None => "",
    };
    let total = c.passes.total();
    let passes = &c.passes;
    let _ = write!(
        line,
        ",{core},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        total.draws,
        total.triangles,
        total.instances,
        total.considered,
        total.culled_by_frustum,
        total.culled_by_pass,
        total.culled_by_cutoff,
        total.culled_by_distance,
        total.culled_by_size,
        total.levels[0],
        total.levels[1..].iter().sum::<u32>(),
        passes.main.draws,
        passes.character_prepass.draws + passes.scene_prepass.draws,
        passes.shadows().draws,
        passes.post.draws + passes.temporal.draws + passes.upscale.draws,
        passes.ui.draws,
        c.skinned,
        c.joints,
        c.skinned_vertices,
        c.lights,
        c.admitted,
        c.decoded_waiting,
        c.reads_held,
        c.texture_pool,
        c.mesh_pool,
        c.over_budget,
        c.uploaded,
        c.raised,
        c.given_back,
        c.mesh_pool_capacity,
        c.mesh_pool_floor,
        c.ambient_dispatches,
        c.probe_dispatches,
        c.animated,
        c.posed,
        c.held,
        c.thinned,
        c.off_screen,
        c.animation_jobs,
        c.ambient_spawned,
        c.ambient_in_view,
    );
    let _ = write!(
        line,
        ",{},{},{},{},{},{},{},{},{},{},{}",
        c.textures_in_debt,
        c.worst_texture_debt,
        c.levels_raised,
        c.levels_lowered,
        c.streamed_bytes,
        timed.streaming.as_micros(),
        c.lowers_waiting,
        c.texture_wanted,
        timed.raising.as_micros(),
        timed.coverage.as_micros(),
        c.texture_starts,
    );
    // What the clothes' clearance solved and measured, a frame at a time (M6 J1d): an entry's tick reads here.
    let measures = &c.clearance_measures;
    let _ = write!(
        line,
        ",{},{},{},{},{},{},{}",
        c.clearance_parts,
        measures.depth_reads,
        measures.probe_reads,
        measures.probe_builds,
        measures.limb_tests,
        measures.stale_reads,
        measures.search_misses,
    );
    for pipelines in c.pipelines_by_pass {
        let _ = write!(line, ",{pipelines}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_walks_charge_skipped_and_final_loads_once() {
        use sapphire_core::frame_loads::{InPlay, LoadWork, count, loads};
        let _in_play = InPlay::begin();
        for every in [1, 3] {
            for read in 0..5 {
                let start = loads().total();
                let mut previous = start;
                let mut draws = Vec::new();
                for frame in 0_u32..5 {
                    if frame == read {
                        count(LoadWork::Read);
                    }
                    if frame.is_multiple_of(every) {
                        let mut draw = Counted::default();
                        draw.collect_loads(&mut previous);
                        draws.push(draw);
                    }
                }
                draws.last_mut().unwrap().collect_loads(&mut previous);
                assert_eq!(loads().total() - start, 1);
                assert_eq!(draws.iter().map(|draw| draw.frame_thread_loads).sum::<u64>(), 1);
            }
        }
    }

    #[test]
    fn live_rows_keep_field_counts_and_omit_unmeasured_loads() {
        let counted = Counted::default().with_field(sapphire_world::field::FieldCellStats {
            cells: 3,
            grass_chunks: 12,
            grass_queued: 4,
            grass_place_micros: 5,
            ..Default::default()
        });
        let value = |name: &str| live_rows().find(|row| row.name == name).map(|row| (row.read)(&counted));
        assert_eq!(value("zone scatter cells held"), Some(3));
        assert_eq!(value("zone grass chunks held"), Some(12));
        assert_eq!(value("zone grass chunks queued"), Some(4));
        assert_eq!(counted.zone_field.grass_place_micros, 0);
        assert_eq!(value("frame thread loads"), None);
        let row = COUNT_ROWS.iter().find(|row| row.name == FRAME_LOADS).unwrap();
        assert_eq!((row.read)(&Counted { frame_thread_loads: 1, ..counted }), 1);
    }

    /// A frame stood still where its walk went no further than the frame before: past the rail's end (M6 Z3).
    #[test]
    fn a_walk_past_its_rails_end_stood_still() {
        assert_eq!(stood_still(&[0.1, 0.2, 0.3]), 0);
        assert_eq!(stood_still(&[0.1, 0.2, 0.2, 0.2]), 2);
        assert_eq!(stood_still(&[]), 0);
    }

    /// A counting walk's trace line has its header's fields, and the pipelines by pass come last, in
    /// `PIPELINE_PASSES`' order (M5 X4), so the columns before them keep their places.
    #[test]
    fn a_walk_trace_line_ends_with_the_pipelines_by_pass() {
        let header = format!("{WALK_TRACE_HEADER}{TRACE_COLUMNS}");
        let counted = Counted {
            uploaded: 196_824,
            raised: 196_608,
            pipelines_by_pass: [1, 2, 3, 4, 5, 6, 7, 8, 9],
            ..Counted::default()
        };
        let mut line = String::from("40,1");
        counted_into(Some(1.5), None, &counted, &Timed::default(), &mut line);
        assert_eq!(line.split(',').count(), header.split(',').count(), "{line}");
        assert!(line.starts_with("40,1,1.50,,"), "{line}");
        let column = |name| header.split(',').zip(line.split(',')).find(|(key, _)| *key == name).unwrap().1;
        assert_eq!(column("uploaded"), "196824");
        assert_eq!(column("raised"), "196608");
        let names: Vec<&str> = header.split(',').rev().take(PIPELINE_PASSES.len()).collect();
        let column = |pass: &&str| format!("pipelines_{}", pass.replace(' ', "_"));
        let passes: Vec<String> = PIPELINE_PASSES.iter().rev().map(column).collect();
        assert_eq!(names, passes);
        assert!(line.ends_with(",1,2,3,4,5,6,7,8,9"), "{line}");
        assert!(header.starts_with("frame,drawn,walked,core,draw_calls,"), "the older columns keep places");
    }

    #[test]
    fn count_rows_run_in_their_groups_order() {
        let mut seen: Vec<&str> = Vec::new();
        for row in &COUNT_ROWS {
            if seen.last() != Some(&row.group) {
                assert!(!seen.contains(&row.group), "{} comes back to {}", row.name, row.group);
                seen.push(row.group);
            }
        }
        assert_eq!(seen, GROUPS, "every group, in order, and none empty");
    }

    #[test]
    fn budgets_are_spec_section_3_4s_and_exit_test_2s_alone() {
        // Desktop-High, Desktop-Low, Mobile-High, Mobile-Low; nothing measured.
        let mib = |mib: u64| Some(mib << 20);
        let budgeted: Vec<(&str, Budget)> = COUNT_ROWS
            .iter()
            .filter(|row| row.budget != Budget::Tiers([None; 4]))
            .map(|row| (row.name, row.budget))
            .collect();
        assert_eq!(
            budgeted,
            [
                ("main draws", Budget::Tiers([Some(2_500), Some(2_500), Some(700), Some(700)])),
                ("lights", Budget::Tiers([Some(64), Some(64), Some(8), Some(8)])),
                ("texture pool bytes", Budget::Tiers([mib(2_560), mib(2_560), mib(600), mib(400)])),
                ("bytes over budget in use", Budget::Tiers([Some(0); 4])),
                ("bytes decoded waiting", Budget::Admission),
                ("frame thread loads", Budget::Tiers([Some(0); 4])),
                ("streamed texture bytes", Budget::TexturePool),
                ("ragdolls held", Budget::Tiers([Some(4), Some(2), Some(2), Some(1)])),
                ("ragdoll ground dropped", Budget::Tiers([Some(0); 4])),
                // W3a's water budget (M6 W3b): a zone's info textures.
                ("water info bytes", Budget::Tiers([mib(4), mib(4), mib(1), mib(1)])),
            ]
        );
        // The pool's figures are the tier table's, which writes §3.4's row.
        let pool = COUNT_ROWS.iter().find(|row| row.name == "texture pool bytes").expect("a row");
        let table = sapphire_render::quality::TierTable::shipped();
        for tier in table.tiers() {
            let run =
                RunBudgets { column: super::super::tier_column(tier.id), assets: AssetBudgets::DESKTOP };
            assert_eq!(pool.budget.on(&run), mib(u64::from(tier.texture_pool_mib)), "{:?}", tier.id);
        }
    }

    /// Exit test 2 under a binding pool (M5 Z2): what's decoded and waiting is held to the admission cap, and the
    /// streamed textures to the pool the run holds, both read from the run's asset server, never a copy.
    #[test]
    fn the_admission_cap_and_the_pool_are_the_runs_own() {
        use sapphire_core::target::FormFactor;
        let row = |name: &str| COUNT_ROWS.iter().find(|row| row.name == name).expect("a row").budget;
        let desktop = RunBudgets { column: 1, assets: AssetBudgets::for_form_factor(FormFactor::Desktop) };
        let phone = RunBudgets { column: 3, assets: AssetBudgets::for_form_factor(FormFactor::Mobile) };
        assert_eq!(row("bytes decoded waiting").on(&desktop), Some(256 << 20));
        assert_eq!(row("bytes decoded waiting").on(&phone), Some(64 << 20));
        let binding =
            RunBudgets { assets: phone.assets.with_resident(AssetKind::Texture, 331 << 20), ..phone };
        assert_eq!(row("streamed texture bytes").on(&binding), Some(331 << 20), "the run's --texture-pool");
        assert_eq!(
            row("streamed texture bytes").on(&desktop),
            Some(desktop.assets.resident(AssetKind::Texture))
        );
    }
}
