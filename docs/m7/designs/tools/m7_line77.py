"""M6 line 47 to 77 path review for M7. Standard library only, no checkout access.

Pass repository-relative strings from git diff --name-only --no-renames.
The first matching rule assigns a primary M7 package and an existing scenario.
Exact membership is held by the path digest in m7_release_review and by the
count of each group here. Membership does not certify a test or release.
"""
from collections import Counter
import re


TOTAL, GOLDEN = 1446, 808


def _rule(group, owner, scenario, count, check, pattern):
    return dict(group=group, owner=owner, scenario=scenario, count=count, check=check,
                match=re.compile("(?:" + pattern + r")\Z"))


_SOURCES = (
    # Release evidence, CI and measurement
    _rule("release-contract", "D0", "S17", 5,
          "Reconcile each changed M6 rule and exit against the tag. Z2 and Z3 have records at line 77. "
          "Z4, the 0.3.0 version and the tag remain open.",
          r"docs/(engine-spec|m5-plan|m6-exit-run|m6-handoff|m6-plan)\.md"),
    _rule("job-matrix", "ED14", "S17", 27,
          "Run the 22 WARP and 14 lavapipe golden shards, the ignored-test inventory and the flash lanes. "
          "Build each Android bundle in its own directory.",
          r"\.github/.*|AGENTS\.md|docs/(architecture|conventions|development-iteration|getting-started)\.md"
          r"|xtask/src/.*|platform/android/.*"),
    _rule("locked-dependencies", "ED14", "S17", 6,
          "Verify locked app and test builds and the tool-only links.",
          r"Cargo\.lock|.*/Cargo\.toml"),
    _rule("golden-runner", "ED14", "S17", 4,
          "Select exact scenes and shards. Compare the sparse 24-walk count table by key.",
          r"tools/sapphire_testkit/src/(main|scenes|counts|counts/table)\.rs"),
    _rule("scale-report", "ED5", "S39", 15,
          "Repeat the one-off label, void-round stop rule and translated reference on the release tag. "
          "Keep phone sessions separate.",
          r"tools/sapphire_testkit/src/(phone|scale|scale/.*)\.rs|bench/(README\.md|reference\.ron|scale\.ron)"),
    _rule("probe-arms", "BI10", "S28", 17,
          "Exercise each probe arm added since line 47 and record its tier default before repricing.",
          r"bench/probes\.ron|apps/sapphire_sandbox/.*"),
    _rule("walk-counts", "BI10", "S28", 2,
          "Diff the eight added walks and 28 added counters separately from the 6,608 retained cells.",
          r"tests/counts/.*"),
    _rule("replay-trails", "D3", "S17", 8,
          "Recook both baked zones. Require the third nature-encounter tables hash and 51 unchanged recordings.",
          r"tests/replays/.*|crates/sapphire_gameplay/.*"),

    # Schemas, content and cooks
    _rule("zone-schema", "ED3", "S38", 27,
          "Upgrade Zone v8 to v32 inputs. Preserve far dressing (v32) and far trees (v33) in D3's v34 and v35 writers and I9's v36.",
          r"crates/sapphire_zone/src/(cooked|cooked/.*|document)\.rs|crates/sapphire_zone/tests/.*"),
    _rule("mesh-schema", "L1", "S16", 2,
          "Read Mesh v19 with embedded Material v20 blocks, then write v20 at L1. Retain the hang byte.",
          r"crates/sapphire_assets/src/mesh/.*"),
    _rule("material-schema", "VX4", "S28", 15,
          "Read Material v20 (soaked skin) and write v21 at VX4. Pair the Mesh and Material versions.",
          r"crates/sapphire_assets/src/material/.*|crates/sapphire_render/(src/materials\.rs|shaders/materials\.wgsl)"
          r"|content/(ambient|combat)/.*\.material\.ron|tools/sapphire_pipeline/src/material(/.*)?\.rs"),
    _rule("wardrobe-look", "L3", "S16", 6,
          "Wear the hip blade look. Reject a part whose joint is outside the kind's skeleton.",
          r"content/combat/player/.*|crates/sapphire_assets/src/variant\.rs|crates/sapphire_stage/src/playable\.rs"),
    _rule("asset-server", "ED3", "S38", 3,
          "Load a voice table whose line fails and check that only the line falls back.",
          r"crates/sapphire_assets/src/(kind|server/.*)\.rs"),
    _rule("cook-cache", "ED3", "S38", 47,
          "Compare no-op, warm and clean cooks. Change one key, one sidecar and one output in turn.",
          r"tools/sapphire_pipeline/src/(cache|cache/.*|cook|cook/.*|cook_lock|check|check/.*|index|meta|pack|pack/.*"
          r"|sources|lib|main|refusal|audit|audit/.*|extract|merge|merge/.*|test_util|generators|preset|probes|probes/.*"
          r"|reflections|scaffold|scaffold/.*|zone|zone/look_rule|zone/proxy|zone/shelter|optimize)\.rs"
          r"|tools/sapphire_pipeline/tests/.*"),
    _rule("character-import", "ST5", "S88", 36,
          "Reimport FBX, glTF, BVH and authored levels. Compare joints, slots, maps and mesh revisions.",
          r"tools/sapphire_pipeline/(fixtures/.*|src/(import/.*|assembly|authored_levels|authored_levels/.*|bake"
          r"|character_maps|character_maps/.*|skeleton/.*|samples/.*|texture|texture/.*|ragdoll)\.rs)"
          r"|tools/blender/.*|docs/blender-.*\.md"),
    _rule("clip-cook", "AK8", "S30", 2,
          "Retarget the clip fixtures and compare the planted slide.",
          r"tools/sapphire_pipeline/src/clip/.*"),
    _rule("text-and-voice-cook", "UX6", "S36", 5,
          "Cook strings, dialogue, UI and fonts in both languages.",
          r"tools/sapphire_pipeline/src/(dialogue|font|loc|ui)\.rs|crates/sapphire_loc/.*"),
    _rule("lookdev-stage", "AN1", "S23", 5,
          "Compare the look-dev character stands and backdrops at each day key.",
          r"tools/sapphire_pipeline/src/lookdev(/.*)?\.rs|crates/sapphire_stage/src/lookdev(/.*)?\.rs"
          r"|crates/sapphire_stage/src/show\.rs"),

    # Editor
    _rule("documents", "ED2", "S38", 24,
          "Round-trip, merge, journal and undo each document kind. Save in place and recover an interrupted save.",
          r"tools/sapphire_document/.*"),
    _rule("forest-recipe", "BI9", "S38", 2,
          "Repeat Ember Wood from an empty cook.",
          r"tools/sapphire_editor/(tests/forest_recipe\.rs|walks/.*)"),
    _rule("editor-panes", "ED2", "S38", 34,
          "Walk roots off the frame thread. Undo, save and reopen each pane and compare the stage.",
          r"tools/sapphire_editor/.*"),

    # Nature
    _rule("nature-generator", "BI8", "S29", 15,
          "Repeat seeded nature and district generation. Compare hashes across architectures.",
          r"bench/nature/nature\.ron|tools/sapphire_pipeline/src/bench/.*|crates/sapphire_synthetic_zone/.*"),
    _rule("species-art", "BI7", "S29", 4,
          "Regenerate the outcrop and changed covers. Compare impostors through the switch.",
          r"bench/cover/.*|tools/sapphire_pipeline/src/tree/.*"),
    _rule("forest-and-grass", "BI3", "S28", 24,
          "Check far trees, impostor caps, coarse ring clumps, chunk sub-runs and wet foliage cutouts.",
          r"crates/sapphire_zone/src/foliage(/.*)?\.rs|crates/sapphire_render/src/(foliage|foliage_field|foliage_field/.*"
          r"|grass_trail|levels)\.rs|crates/sapphire_render/shaders/(foliage|grass_trail)\.wgsl"
          r"|crates/sapphire_render/tests/gpu/(foliage|cutouts)\.rs|crates/sapphire_stage/src/(foliage|grass_ring|zone_field)\.rs"
          r"|crates/sapphire_world/src/field(/.*)?\.rs|tools/sapphire_pipeline/src/(foliage|plant|zone/scatter|bake/.*)\.rs"),
    _rule("terrain", "BI4", "S28", 18,
          "Recook TerrainLayers v5 with each albedo mean. Compare the prepass depth, trenches and snow press.",
          r"bench/nature/surfaces/.*|crates/sapphire_zone/src/(shape|terrain|terrain/.*)\.rs"
          r"|crates/sapphire_render/src/(terrain|terrain/.*|trenches|snow_press)\.rs"
          r"|crates/sapphire_render/shaders/(terrain_draw|trench|snow_press)\.wgsl|crates/sapphire_render/tests/gpu/terrain\.rs"
          r"|crates/sapphire_stage/src/terrain\.rs|tools/sapphire_pipeline/src/(terrain|zone/terrain)\.rs"),
    _rule("water", "BI1", "S28", 33,
          "Recook WaterMesh v5 (metre info texture, curved falls) and write v6 at BI1. Check caustics, dives and coasts.",
          r"content/(water|zones/water_garden)/.*|crates/sapphire_zone/src/water(/.*)?\.rs|crates/sapphire_look/src/water/.*"
          r"|crates/sapphire_render/src/water\.rs|crates/sapphire_render/shaders/(water|water_caustics|waves)\.wgsl"
          r"|crates/sapphire_render/tests/gpu/water(/.*)?\.rs|crates/sapphire_stage/src/(water|floaters|scene/under_water"
          r"|scene/water_heights)\.rs|tools/sapphire_pipeline/src/zone/water\.rs"),
    _rule("ice-surface", "IS7", "S93", 3,
          "Compare ice and cracks across tiers.",
          r"crates/sapphire_render/(src/ice_surfaces\.rs|shaders/ice\.wgsl|tests/gpu/ice\.rs)"),
    _rule("weather", "BI6", "S28", 30,
          "Compare fused far sheets, cover, wet ground, lightning and character soaking at fixed clocks.",
          r"crates/sapphire_tod/.*|crates/sapphire_world/src/(weather|weather/.*|tod/.*)\.rs|crates/sapphire_look/src/wind\.rs"
          r"|crates/sapphire_render/src/(cover_surfaces|environment|precipitation|wind)\.rs"
          r"|crates/sapphire_render/shaders/(cover|environment|precipitation|procedural_particles|rings|wind)\.wgsl"
          r"|crates/sapphire_render/tests/gpu/(cover|precipitation|procedural_particles|wet)\.rs"
          r"|crates/sapphire_stage/src/scene/(breath|shelter|weather_tests|zone|zone_tests)\.rs"
          r"|crates/sapphire_cues/tests/storm\.rs|crates/sapphire_debug/src/time_of_day\.rs"),
    _rule("fog", "BI5", "S28", 11,
          "Compare volumes, late fog, beams and froxels with the skipped cascade read forced both ways.",
          r"crates/sapphire_look/src/fog\.rs|crates/sapphire_render/src/(fog|froxels|beams)\.rs"
          r"|crates/sapphire_render/shaders/(fog_card|froxels|beams)\.wgsl"
          r"|crates/sapphire_render/tests/gpu/(fog|late_fog|froxels|beams)\.rs"),
    _rule("sky-and-storm-deck", "HI6", "S81", 8,
          "Compare the baked storm deck, sky cube cadence and skipped layers against the full path.",
          r"crates/sapphire_render/src/(sky|sky/.*|shadows/clouds)\.rs|crates/sapphire_render/shaders/(clouds|sky)\.wgsl"
          r"|crates/sapphire_render/tests/gpu/shadows/clouds\.rs"),

    # Renderer
    _rule("shadows-and-probes", "HI1", "S80", 14,
          "Compare split and whole refits, held cascades and probe grids through a clearing storm.",
          r"crates/sapphire_render/src/(shadows|shadows/.*|held|held/.*|ambient|lights|lights/.*)\.rs"
          r"|crates/sapphire_render/shaders/probes\.wgsl|crates/sapphire_render/tests/gpu/(ambient|held|shadows|shadows/refit)\.rs"
          r"|crates/sapphire_stage/src/scene/held\.rs"),
    _rule("reflections", "HI4", "S80", 4,
          "Compare probe, screen and planar reflections with their fallbacks.",
          r"crates/sapphire_render/src/ambient/.*|crates/sapphire_render/shaders/(reflections|screen_reflections)\.wgsl"
          r"|crates/sapphire_render/tests/gpu/reflections\.rs"),
    _rule("character-pixel", "AN1", "S23", 6,
          "Compare soaked face and body skin, glass and outlines.",
          r"crates/sapphire_render/shaders/(anime_character|outline)\.wgsl|crates/sapphire_render/src/characters\.rs"
          r"|crates/sapphire_render/tests/gpu/(character|face|layers)\.rs"),
    _rule("skinning", "L6", "S13", 2,
          "Compare skinned vertices and pass order on each tier.",
          r"crates/sapphire_render/src/skinning(/.*)?\.rs"),
    _rule("post", "AN4", "S23", 13,
          "Compare glare, shafts, adaptation and layers at fixed exposure.",
          r"crates/sapphire_look/src/(lib|post)\.rs|crates/sapphire_render/src/(post|post/.*|temporal|after_resolve)\.rs"
          r"|crates/sapphire_render/shaders/post\.wgsl|crates/sapphire_render/tests/gpu/shafts\.rs"),
    # Effects, combat, audio and shell
    _rule("effects", "VX3", "S32", 33,
          "Read EffectLibrary v5 with its later fields. Draw placed CPU particles, meshes, strips and stateless motes.",
          r"crates/sapphire_vfx/.*|crates/sapphire_look/src/vfx/.*|crates/sapphire_world/src/effects(/.*)?\.rs"
          r"|crates/sapphire_render/(shaders/vfx.*\.wgsl|src/vfx(/.*)?\.rs)|crates/sapphire_stage/src/vfx(/.*)?\.rs"
          r"|crates/sapphire_render/tests/gpu/vfx_.*\.rs|tools/sapphire_pipeline/src/effects\.rs"),
    _rule("cues-and-flashes", "VX7", "S32", 12,
          "Check flash rank, stack and suppression in the final composite.",
          r"crates/sapphire_cues/.*|crates/sapphire_assets/src/cue(_table)?\.rs|crates/sapphire_world/(default_screen_effects\.ron"
          r"|src/screen_effects(/.*)?\.rs)"),
    _rule("combat-presentation", "VX1", "S32", 7,
          "Follow strikes, cut-ins and live terrain through a fight without changing simulation hashes.",
          r"game/game_combat/.*"),
    _rule("game-shell", "UX7", "S36", 14,
          "Check HUD, photo mode, zone trips and boot.",
          r"game/game_(app|flow|ui)/.*(?<!update)\.rs|crates/sapphire_debug/.*"),
    _rule("patch-install", "NW5", "S86", 14,
          "Interrupt a download, a moved-block run and the final flush. Never both install and give up.",
          r"crates/sapphire_(patch|platform)/.*|tools/patch_rehearsal/.*|game/game_flow/src/update\.rs"),
    _rule("audio", "UX5", "S37", 14,
          "Retain a sound another cue still uses. Check occlusion, music and voice fallback.",
          r"crates/sapphire_audio/.*|crates/sapphire_stage/src/audio(/.*)?\.rs|crates/sapphire_world/src/ambience(/.*)?\.rs"),
    _rule("secondary-motion", "R1", "S12", 7,
          "Compare the clearance search with its unpruned control and capture its reads.",
          r"crates/sapphire_anim/.*"),
    _rule("worker-pool", "I5", "S17", 3,
          "Run the group tick with one worker and with allocation checks.",
          r"crates/sapphire_jobs/.*"),
    _rule("streaming", "WL4", "S25", 7,
          "Shed and stream texture levels at a zone trip. Compare culling to brute force.",
          r"crates/sapphire_world/.*|crates/sapphire_stage/src/texture_levels(/.*)?\.rs"),
    _rule("stage-frame", "I6", "S11", 8,
          "Step the stage API at 30, 60 and 120 Hz with playables and graphs live.",
          r"crates/sapphire_stage/.*"),
    _rule("shot-camera", "Q22", "S22", 1,
          "Compare the default camera through a fight.",
          r"crates/sapphire_camera/.*"),

    # Last, because its patterns are the widest
    _rule("view-culling", "WL11", "S28", 3,
          "Compare each view's culled draws with the unculled list.",
          r"crates/sapphire_render/(src/view_cull(/.*)?|tests/gpu/view_culling)\.rs"),
    _rule("renderer-pipelines", "ED5", "S39", 38,
          "Warm and reload every pipeline. Compare depth-equal nature frames, tier changes and GPU caps.",
          r"crates/sapphire_render/(gpus|tiers)\.ron|crates/sapphire_render/src/.*|crates/sapphire_rhi/.*"
          r"|crates/sapphire_render/shaders/(debug_view|frame|measure|prepass)\.wgsl|crates/sapphire_render/tests/gpu/.*"),
)


def _png(group, owner, scenario, count, check, scenes):
    return _rule("golden-" + group, owner, scenario, count, check,
                 r"tests/golden/(?:" + scenes + r")\.(?:metal|vulkan-lavapipe|dx12-warp)\.png")


_GOLDENS = (
    _rule("golden-manifest", "ED14", "S17", 1,
          "Match 734 desktop scenes on three families and eight mobile-cook scenes on Metal only.",
          r"tests/golden/scenes\.ron"),
    _png("mobile-cook", "ED14", "S17", 5,
         "Compare each mobile-cook scene to its desktop-cook twin at the same tier.", r"cook-.*"),
    _png("hit-ladder", "VX7", "S32", 10, "Replay the same hit at native scale, the floor and all three rungs on both desktops.",
         r"tier-hit-.*"),
    _png("combat", "VX1", "S32", 37,
         "Compare hits, telegraphs, color vision and landing frames.",
         r"arena-.*|fight-.*|hit-.*|color-vision-.*"),
    _png("cutscenes", "AN5", "S23", 23,
         "Compare cut-ins, cutscenes, wipes and stylized screen effects.",
         r"cutin-.*|cutscene-.*|timeline-.*|trip-.*|effects-.*|dissolve-.*|distort-(?!fight).*|dof-.*"),
    _png("effects", "VX3", "S32", 35,
         "Compare sprites, meshes, strips, decals and world effects.",
         r"vfx.*|cues-.*|decal-.*|distort-fight-.*|world-effect-.*"),
    _png("faces", "AN1", "S23", 84,
         "Compare faces, look-dev stands, soaked skin and character rungs.",
         r"face-.*|lookdev-.*|tier-face-.*|rain-face-.*|night-character|turntable-.*|fade-.*"),
    _png("traversal", "M6", "S20", 5,
         "Compare climb, glide, mantle and swim poses at each recorded tick.", r"traverse-.*"),
    _png("shell", "UX7", "S36", 20,
         "Compare HUD, title, checkpoint and photo mode at the recorded sizes.", r"game-.*"),
    _png("crowds", "WL1", "S25", 9, "Compare grounding, crowd coverage and level switches at the pinned cameras.",
         r"crowd-.*|lod-crowd-.*|zone-hub-people.*|zone-district-street-crowd.*"),
    _png("city", "WL4", "S25", 20,
         "Compare zones, levels and debug visibility.",
         r"zone-.*|lod-.*|debug-(?!water).*|tier-ward-.*"),
    _png("shadows", "HI1", "S80", 32,
         "Compare contact, party, pillar and spot shadows and the probe grids.",
         r"shadows-.*|ambient-.*|probe-grid-.*"),
    _png("reflections", "HI4", "S80", 9,
         "Compare probe and screen reflections.", r"reflect-.*|ssr-.*"),
    _png("river", "BI2", "S28", 48,
         "Read depth, flow and shore before judging falls and their mist. Check floaters and rainfall rings.",
         r"debug-water-.*|fall-mist-.*|water-(falls|river|floaters|rain-(?!storm)).*"),
    _png("water", "BI1", "S28", 105,
         "Compare caustics, dives, lakes, waves and coasts.",
         r"water-.*|coast-.*|ocean-.*|swim-.*"),
    _png("ice", "IS7", "S93", 12, "Compare the ice sheet across tiers.", r"ice-.*"),
    _png("trails", "WL8", "S26", 21, "Compare the blade trail, its recovery and snow prints through motion.",
         r"grass-trail-.*|footprints-.*"),
    _png("forest-and-grass", "BI3", "S28", 74,
         "Compare far trees, foliage, meadows and the ring edge.",
         r"forest-.*|foliage-.*|far-forest-.*|grass-.*|meadow-.*"),
    _png("terrain", "BI4", "S28", 42,
         "Compare trenches, far ridges and terrain blends.",
         r"terrain-.*|deform-.*|far-ridge-.*"),
    _png("fog", "BI5", "S28", 59,
         "Compare volumes, mist banks, froxels and shafts.",
         r"fog-.*|froxel-.*|mist-.*|shafts-.*|moon-shafts-.*"),
    _png("lights", "AN4", "S23", 32,
         "Compare lamps, glare and flares at fixed exposure.", r"glare-.*|night-lamps-.*|darkness-.*|moon-flare-.*"),
    _png("sky", "HI6", "S81", 26,
         "Compare clouds, aurora, halo and rainbow.", r"cloud-.*|sky-.*"),
    _png("weather", "BI6", "S28", 99,
         "Compare rain, snow, storms, wet ground and environment keys.",
         r"weather-.*|rain-(?!face).*|snow-.*|wet-.*|cover-.*|environment-.*|nature-.*"),
)

_ALL = _SOURCES + _GOLDENS


def _assign(paths, rows, total):
    paths = list(paths)
    if any(not isinstance(path, str) for path in paths):
        raise ValueError("line 77 review requires repository-relative path strings")
    if len(paths) != total or len(set(paths)) != total:
        raise ValueError(f"line 77 review expects {total} distinct paths")
    found = {row["group"]: [] for row in rows}
    for path in sorted(paths):
        for row in rows:
            if row["match"].match(path):
                found[row["group"]].append(path)
                break
        else:
            raise ValueError(f"line 77 review has no owner for {path}")
    wrong = {row["group"]: len(found[row["group"]]) for row in rows
             if len(found[row["group"]]) != row["count"]}
    if len(found) != len(rows) or wrong:
        raise ValueError(f"line 77 group counts differ: {wrong}")
    return [dict(group=row["group"], owner=row["owner"], scenario=row["scenario"], count=row["count"],
                 check=row["check"], paths=found[row["group"]]) for row in rows]


def coverage(paths):
    """Validate all 1,446 net paths and return independent, JSON-ready review rows."""
    return _assign(paths, _ALL, TOTAL)


def golden_coverage(paths):
    """Validate exactly the 808 tests/golden paths, including scenes.ron."""
    return _assign(paths, _GOLDENS, GOLDEN)
