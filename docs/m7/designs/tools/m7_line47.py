"""M6 line 46 to 47 path review for M7. Standard library only, no checkout access.

Pass repository-relative strings from git diff --name-only --no-renames.
Each row assigns a primary M7 package and an existing acceptance scenario.
The check is proposed work. Membership does not certify a test or release.
All path products are closed lists, including filenames for every backend.
"""
from collections import Counter


def _files(folder, names):
    return [folder + "/" + name for name in names.split()]


def _row(group, owner, scenario, count, check, paths, cook=None):
    paths = sorted(paths)
    if len(paths) != count:
        raise ValueError(f"{group} defines {len(paths)} paths, expected {count}")
    return dict(group=group, owner=owner, scenario=scenario, count=count,
                check=check, paths=paths, cook=cook)


_PIPELINE = "tools/sapphire_pipeline"
_EDITOR = "tools/sapphire_editor"
_STAGE = "crates/sapphire_stage"
_ZONE = "crates/sapphire_zone/src"
_RENDER = "crates/sapphire_render"
_WORLD = "crates/sapphire_world"
_TESTKIT = "tools/sapphire_testkit/src"
_SANDBOX = "apps/sapphire_sandbox"
_EMBER = _EDITOR + "/walks/ember_wood"
_EMBER_DOCS = (
    "ember_wood.colliders", "ember_wood.foliage", "ember_wood.terrain",
    "ember_wood.terrainlayers", "ember_wood.zone", "soil.color.ptex",
    "soil.normal.ptex", "turf.color.ptex", "turf.normal.ptex",
)

_SOURCES = (
    # Release evidence, recipes, CI and test orchestration
    _row("release-contract", "D0", "S17", 4,
         "Reconcile each changed M6 rule, recipe and exit against the signed tag. "
         "Keep Z1 rehearsal separate from Z2 through Z4 and repeat the localized line recipe.",
         _files("docs", "engine-spec.md m6-exit-run.md m6-handoff.md m6-plan.md")),
    _row("job-matrix", "ED14", "S17", 6,
         "Rebuild the App bundle with its pipeline. Run graph and play sessions independently, "
         "run the forest recipe and check the 18 WARP shards and 45 minute lavapipe walk limit.",
         _files(".github", "scripts/app_tests_bundle.py scripts/test_app_tests_bundle.py workflows/ci.yml")
         + _files("docs", "architecture.md development-iteration.md getting-started.md")),
    _row("locked-dependencies", "ED14", "S17", 4,
         "Verify locked app and test builds. Check the new look dependency and keep the "
         "pipeline and testkit out of shipping links.",
         ["Cargo.lock", "game/game_combat/Cargo.toml", "crates/sapphire_cues/Cargo.toml",
          _STAGE + "/Cargo.toml"]),
    _row("patch-rehearsal", "NW5", "S86", 6,
         "Compare API and boot installations against the same successor. Require actual block "
         "transfer, installed pack equality and a second boot with no fetch. Exercise interruption.",
         _files("crates/sapphire_patch", "examples/patch_phases.rs tests/phases.rs")
         + _files("tools/patch_rehearsal", "prepare.py rehearse.py")
         + _files(_PIPELINE, "examples/patch_successor.rs tests/patch_successor.rs")),
    _row("character-reimport", "ST5", "S88", 2,
         "Raise the hair crown with --taller. Re-export and compare mesh revisions while "
         "preserving joint, slot and bound material IDs.",
         ["docs/blender-addon.md", "tools/blender/test_character.py"]),
    _row("graph-and-live-session", "ST4", "S88", 2,
         "Edit smoothing, cook, compare the pane and stage with the headless state, undo and "
         "replay the scripted game session. Verify the grass preview separately. Retain A5c.",
         _files(_EDITOR + "/tests", "play_in_game.rs viewport_stage.rs")),
    _row("cold-device-walk", "ED5", "S39", 5,
         "Use one tier per fresh installation for device-nature. Separate cold pipeline counts "
         "from phone-nature timings and repeat the full walk on physical devices.",
         _files("bench", "phone-session.ron scale.ron")
         + _files(_TESTKIT, "phone.rs scale/manifest.rs scale/report/verdict.rs")),
    _row("probe-arms", "BI10", "S28", 4,
         "Exercise terrain-look, terrain-wet, weather-rim-fight and meadow-grass. Verify dev "
         "switches and tier defaults. Measure phone-nature on device with its own cook.",
         ["bench/probes.ron"] + _files(_SANDBOX + "/src", "fight_bench.rs lib.rs options.rs")),
    _row("walk-counts", "BI10", "S28", 2,
         "Diff per-walk draws, bytes and generated digests separately from the lavapipe "
         "differences. Repeat each tier and keep GPU timings independent.",
         _files("tests/counts", "district-ci-vulkan-lavapipe.txt district-ci.txt")),
    _row("golden-runner", "ED14", "S17", 6,
         "Select exact scenes and shards. Stage the mobile cook only when selected on Metal. "
         "Check the named exclusions on both CPU backends and the cost of the last Metal shard.",
         _files(_TESTKIT, "main.rs scenes.rs scenes/costs.rs scenes/document.rs")
         + _files("xtask/src", "golden.rs main.rs")),

    # Query contracts, authoring and caches
    _row("collision-masks", "M2", "S18", 1,
         "Check all collision groups, including ice, below bit 8 and all 24 mark bits above "
         "the group range. Compare contact results before and after a rebase.",
         ["crates/sapphire_colliders/src/groups.rs"]),
    _row("climb-and-grapple", "M6", "S20", 3,
         "Replay inside and outside turns. Check the cast counters and visibility search when "
         "the best anchor is hidden. Hold the movement profile and replay checksums fixed.",
         _files("crates/sapphire_gameplay/src", "stats.rs traversal.rs")
         + ["crates/sapphire_moves/src/movement.rs"]),
    _row("swim-column", "M12", "S28", 1,
         "Verify the existing downward and conditional upward casts against submerged floors. "
         "Preserve the rest-water control when enabling waves.",
         ["crates/sapphire_gameplay/src/controller/swim.rs"]),
    _row("zone-cache", "ED3", "S38", 5,
         "Count shelter, scatter and probe dependency reads per zone and distinct mesh. "
         "Edit a kit piece during cook, reject mixed generations, then compare clean and warm bytes.",
         _files(_PIPELINE + "/src", "cook.rs cook/zone_tests.rs probes.rs probes/tests.rs zone.rs")),
    _row("look-warnings", "ED3", "S38", 2,
         "At 06 and 18 hours cross the far tint limit. Check saturation at every key and "
         "desaturation for ends in (250, 1000] metres. Verify warnings on hits and misses with "
         "unchanged cooked bytes.",
         _files(_PIPELINE + "/src", "cook/look_rule_tests.rs zone/look_rule.rs")),
    _row("plant-generator", "BI7", "S29", 6,
         "Generate a tree and a cover species twice. Check stable private IDs distinct from "
         "benchmark IDs, retained hand edits and refusal of cross-form collisions even with --force.",
         _files(_PIPELINE + "/src", "bench.rs bench/cover.rs bench/trees.rs lib.rs main.rs plant.rs")),
    _row("forest-recipe", "BI9", "S38", 23,
         "Run Ember Wood from an empty cook with all nine source and sidecar pairs. Compare "
         "the two cooks across the glade stroke. Run a full atlas capture and replays separately.",
         [_EDITOR + "/tests/forest_recipe.rs"]
         + _files(_EMBER, "grow.commands.ron stroke.commands.ron plants/ember_birch.tree.ron "
                  "plants/ember_grass.cover.ron")
         + [_EMBER + "/zone/" + name + suffix for name in _EMBER_DOCS for suffix in (".ron", ".ron.meta")]),
    _row("grass-editor", "ED2", "S38", 14,
         "Let grass settle, then compare pane, stage and ring clumps by ID. Paint across a cell boundary, save, "
         "undo and reopen terrain. Repeat through scripts and test the missing-terrain refusal.",
         _files(_EDITOR + "/src", "app.rs app/brush.rs app/foliage.rs app/zone.rs commands.rs "
                "foliage.rs terrain.rs viewport.rs")
         + _files(_EDITOR + "/tests", "foliage_cook/mod.rs foliage_grass.rs panes.rs scripts.rs")
         + [_STAGE + "/src/content.rs", _SANDBOX + "/tests/terrain_link.rs"]),
    _row("cover-strokes", "BI9", "S38", 5,
         "Check terrain cover deltas and no-op diagnostics. Flag foliage tile strokes ignored "
         "by the grass rule. Restore untouched cells and masks byte for byte.",
         _files(_ZONE, "terrain/edit.rs terrain/edit/tests.rs")
         + _files(_PIPELINE + "/src", "check.rs check/tests.rs content_check.rs")),
    _row("wall-strokes", "BI9", "S29", 4,
         "Compare cliff hits against collider faces, including ties at edges and terrain holes. "
         "Rebuild and undo wall vines without moving unrelated instances.",
         _files(_ZONE, "foliage/wall.rs foliage/wall_tests.rs")
         + [_EDITOR + "/src/ground.rs", _PIPELINE + "/src/zone/faces.rs"]),

    # Forest, ground and weather
    _row("species-art", "BI7", "S29", 16,
         "Regenerate all nine changed species and the young broadleaf fixture. Compare "
         "leaf clusters, wind weights and atlas edges across ages and cook targets.",
         _files("bench/cover", "cover.ron species/bush.cover.ron species/fern.cover.ron "
                "species/meadow_grass.cover.ron species/tall_grass.cover.ron species/vine.cover.ron")
         + _files("bench/trees", "trees.ron species/blossom.tree.ron species/broadleaf.tree.ron "
                  "species/conifer.tree.ron species/willow.tree.ron")
         + _files(_PIPELINE, "fixtures/tree/broadleaf_young.glb src/tree.rs src/tree/atlas.rs "
                  "src/tree/cover.rs src/tree/grow.rs")),
    _row("hanging-mesh", "BI3", "S28", 8,
         "Round-trip the eight-byte foliage stream. Byte 5 holds depth over 8 m, with zero "
         "on old and upright vertices. Reject nonzero bytes 6 or 7. Check every baked level.",
         _files("crates/sapphire_assets/src/mesh", "encoding.rs mod.rs tests.rs validate.rs")
         + _files(_PIPELINE + "/src", "bake/foliage.rs bake/foliage/levels.rs tree/cover/tests.rs")
         + ["crates/sapphire_synthetic_zone/src/lib.rs"]),
    _row("hanging-shader", "BI3", "S28", 10,
         "Compare willow and vine droop with the upright control. Verify vertex decoding, "
         "palette and ground tint, cutouts, culling, prepass and shadows through LOD changes.",
         _files(_RENDER, "shaders/foliage.wgsl src/foliage.rs src/mesh_pool/gpu_tests.rs src/shaders.rs")
         + _files(_RENDER + "/tests/gpu", "ambient.rs cutouts.rs foliage.rs render/runs.rs "
                  "render/sequences.rs view_culling.rs")),
    _row("warm-pipeline-identity", "ED5", "S39", 4,
         "Toggle the grass edge during concurrent reload and warm-up. Reject a stale field "
         "generation even at equal counts. Warm covered terrain before the first wet frame.",
         _files(_RENDER + "/src", "pipelines.rs renderer.rs shader_builds.rs warm_up.rs")),
    _row("ring-density", "BI3", "S28", 8,
         "Require a deterministic subset at Mobile-Low 50 percent in its 25 m ring. Switch "
         "density with chunks in flight. Compare pushed and cooked ground at small-terrain edges.",
         _files(_ZONE + "/foliage", "place.rs ring.rs ring_tests.rs tests.rs")
         + _files(_STAGE + "/src", "grass_ring.rs zone_field.rs")
         + _files(_RENDER, "src/quality.rs tiers.ron")),
    _row("grass-culling", "BI3", "S28", 5,
         "Compare 8 m block and ring culling with brute force through a cell eviction and "
         "re-entry. Keep every visible clump, its current tint and its trail displacement.",
         _files(_RENDER + "/src", "foliage_field.rs foliage_field/tests.rs grass_trail.rs")
         + _files(_WORLD + "/src", "field.rs field/tests.rs")),
    _row("nature-generator", "BI8", "S29", 6,
         "Repeat seeded grove and meadow placement across architectures. Compare generated "
         "and written hashes independently, and check route clearance and cover masks.",
         _files("bench", "README.md nature/nature.ron")
         + _files(_PIPELINE + "/src/bench", "nature.rs nature/forest.rs nature/tests.rs tests.rs")),
    _row("surface-generation", "BI4", "S28", 9,
         "Generate the five surface palettes and rock pattern. Keep older district source "
         "versions when representable. Check the boat and crates retain independent timber.",
         ["bench/nature/surfaces/" + kind + ".ptex.ron"
          for kind in ("forest_floor", "meadow", "rock", "sand", "snow")]
         + _files(_PIPELINE + "/src", "bench/district.rs bench/nature/floaters.rs procedural.rs "
                  "procedural/tests.rs")),
    _row("terrain-layer-schema", "BI4", "S28", 5,
         "Recook TerrainLayers v3 to v4 from v1 sources. Enforce white on the first four "
         "layers and finite (0, 8] stand-in multipliers beyond them. Reject malformed archives.",
         _files(_ZONE, "terrain.rs terrain/tests.rs")
         + _files(_STAGE + "/src", "terrain.rs scene/zone_tests.rs")
         + [_PIPELINE + "/src/terrain.rs"]),
    _row("slope-and-wetness", "BI4", "S28", 8,
         "Match CPU page margins to the 4 m shader reach on both cooks. Compare cliffs, "
         "sheltered and open rain and Mobile-Low wet_open. Reject simultaneous wet modes.",
         _files(_RENDER, "shaders/terrain_draw.wgsl shaders/terrain_fetch.wgsl src/terrain.rs "
                "src/terrain/draw.rs src/terrain/draw_tests.rs src/terrain/pages.rs "
                "src/terrain/tests.rs tests/gpu/terrain.rs")),
    _row("ice-surface", "IS7", "S93", 2,
         "Compare clear cyan ice, cloudy patches and subpixel cracks across view distances. "
         "Check support and navigation separately during freeze and break.",
         _files(_RENDER, "shaders/ice.wgsl tests/gpu/ice.rs")),
    _row("shadow-readback", "HI1", "S80", 1,
         "Collect classified versus tent readbacks even on matching frames. Require exact "
         "M7 equivalence independently of the diagnostic-only non-Metal logs.",
         [_RENDER + "/tests/gpu/shadows/classified.rs"]),
    _row("weather-documents", "BI6", "S28", 7,
         "Reopen legacy weather with white character tint and no shadow fade. Round-trip "
         "v5 keys, reject excess tint and verify interpolation around midnight.",
         _files("bench/nature", "day.weather.ron nature.weather.ron")
         + ["content/weather/presets.weather.ron"]
         + _files("crates/sapphire_tod/src", "light_rig.rs look.rs weather.rs weather/tests.rs")),
    _row("weather-runtime", "BI6", "S28", 8,
         "Cross clear and overcast keys with rim overrides, including zero. Check character "
         "hue, shadow contrast, sun and sky contributions and live allocation counts.",
         _files(_WORLD, "default_light_rigs.ron src/light_rig/tests.rs src/tod/tests.rs "
                "src/tod/time_of_day.rs src/weather/tests.rs tests/allocations.rs")
         + _files(_STAGE + "/src", "scene.rs scene/weather_tests.rs")),
    _row("cold-breath", "BI6", "S28", 1,
         "Read the shipped root keys and clips for all evasions. Sweep start offsets at "
         "20, 30, 60 and 144 Hz. Keep exertion distinct from cold dusting.",
         [_STAGE + "/src/scene/breath.rs"]),

    # Combat presentation
    _row("combat-elements", "VX1", "S32", 10,
         "Follow the striker through party changes, an unnamed boss and removal. Compare "
         "element tints and hitstop on trails and bursts without changing simulation hashes.",
         ["crates/sapphire_gameplay/src/replay/document.rs"]
         + _files("game/game_combat/src", "arena.rs cues.rs cutin.rs elements.rs fight.rs "
                  "fight/clock_tests.rs fight/scene_tests.rs lib.rs trails.rs")),
    _row("flash-and-cues", "VX7", "S32", 9,
         "Check default ordinary rank, finish and ultimate priority, cut-in suppression and "
         "restart. Observe final composite flashes separately from cue admission and marks.",
         ["crates/sapphire_assets/src/cue_table.rs"]
         + _files("crates/sapphire_cues", "default_cues.ron src/dispatch.rs src/lib.rs src/marks.rs "
                  "tests/marks.rs tests/new_effect.rs")
         + _files(_WORLD, "default_screen_effects.ron src/screen_effects/tests.rs")),
    _row("effect-tint", "VX3", "S32", 8,
         "Require bit parity for white. With a nonwhite tint inspect sprites, strips, meshes "
         "and untinted cores. Compare emitter defaults, forces and replayed lifetimes.",
         _files("crates/sapphire_vfx", "examples/forces_bench.rs src/document.rs src/mesh.rs "
                "src/presets.rs src/tests.rs src/tests/tint.rs src/world.rs src/world/strip.rs")),
    _row("effect-authoring", "VX5", "S38", 8,
         "Cook the revised presets, preview a size edit and compare typed and captured "
         "stands. Check stepped sparks, layer counts, undo and invalid lifetime rejection.",
         ["crates/sapphire_vfx/default_effects.ron", _SANDBOX + "/tests/look_dev.rs",
          _EDITOR + "/src/effects.rs", _PIPELINE + "/src/effects.rs"]
         + _files(_STAGE + "/src", "vfx.rs vfx/library.rs vfx/preview.rs vfx/terms.rs")),
    _row("fight-bloom", "AN4", "S23", 3,
         "Compare bloom around faces and thin lines at the changed day keys in the district, "
         "nature and proving hub. Keep exposure and cue intensity fixed.",
         ["bench/district/district_day.ron", "bench/nature/nature_day.ron",
          "content/zones/proving_hub/proving_hub_day.ron"]),
)

_FAMILIES = ("metal", "vulkan-lavapipe", "dx12-warp")
_TIERS = ("desktop-high", "desktop-low", "mobile-high", "mobile-low")


def _tiers(scene, plain_high=False):
    return tuple(scene if plain_high and tier == "desktop-high" else scene + "-" + tier
                 for tier in _TIERS)


def _png(group, owner, scenario, count, check, scenes, *, families=_FAMILIES, cook="desktop"):
    if isinstance(scenes, str):
        scenes = scenes.split()
    paths = [f"tests/golden/{scene}.{family}.png" for scene in scenes for family in families]
    return _row("golden-" + group, owner, scenario, count, check, paths, cook)


# The twins share command line, size and tick. Two desktop twins have no PNG
# change in this comparison. Never assume a mobile tier uses the mobile cook.
MOBILE_TWINS = {
    "cook-face-mobile-low": "tier-face-mobile-low",
    "cook-falls-mobile-high": "water-falls-mobile-high",
    "cook-falls-mobile-low": "water-falls-mobile-low",
    "cook-pit-mobile-low": "terrain-hole-mobile-low",
    "cook-snow-shelter-mobile-low": "cover-snow-shelter-mobile-low",
    "cook-street-mobile-high": "zone-district-street-crowd-mobile-high",
    "cook-ward-mobile-low": "tier-ward-mobile-low",
}


def _mobile(group, owner, scenario, count, check, scenes):
    names = scenes.split()
    pairs = ", ".join(name + " vs " + MOBILE_TWINS[name] for name in names)
    return _png(group, owner, scenario, count, check + " Compare " + pairs + ".",
                names, families=("metal",), cook="mobile")


_GOLDENS = (
    _row("golden-manifest", "ED14", "S17", 1,
         "Match the 693 desktop scenes on all three families and the seven additional "
         "mobile scenes on Metal only. Check each pair's size, ticks and arguments. "
         "Use ci_seconds only for scheduling.",
         ["tests/golden/scenes.ron"]),

    # Desktop cook. Each of these 199 scenes has three changed images.
    _png("fight", "VX1", "S32", 27,
         "Compare striker color, face clearance and burst timing for normal and boss fights "
         "through the ultimate landing and finish.",
         "arena-boss arena-fight-cut arena-fight-hit arena-fight-slash arena-ultimate-chop "
         "fight-ward-market hit-break-noon hit-finish-dusk hit-medium-noon"),
    _png("cutin", "AN5", "S23", 6,
         "Check full and reduced entry, then inspect consecutive frames for repeated flashes.",
         "cutin-enter cutin-reduced"),
    _png("hit-ladder", "VX7", "S32", 60,
         "Replay the same hit at native scale, the floor and all three rungs on each tier. "
         "Check thin lines, tint, timing and warm pipelines at every transition.",
         [name + suffix for name in _tiers("tier-hit")
          for suffix in ("", "-floor", "-rung-one", "-rung-two", "-rung-three")]),
    _png("vfx-library", "VX7", "S32", 15,
         "Inspect warm and cool combat tints beside magic and world effects with their own colors.",
         "vfx-library-combat-desktop-high vfx-library-combat-mobile-low "
         "vfx-library-magic-desktop-high vfx-library-magic-mobile-low vfx-library-world-desktop-high"),
    _png("vfx-emitters", "VX3", "S32", 30,
         "Compare arc and duel edges, stepped sparks, sheet timing and the plain-post control.",
         _tiers("vfx-sheets") + ("vfx-arc-night", "vfx-arc-noon", "vfx-duel-mobile-low",
                                "vfx-duel-noon", "vfx-hit-sunset", "vfx-plain")),
    _png("mesh-hit", "VX2", "S32", 3,
         "Check the skill mesh tint and silhouette at the recorded hitstop tick.",
         "vfxmesh-skill-hit"),
    _png("hud", "UX7", "S36", 27,
         "Compare English and Japanese labels, party cooldowns, kind icons and gate framing "
         "at the recorded tablet, wide and ultrawide sizes.",
         "game-hud-party-cooling-en game-hud-party-cooling-ja game-hud-party-kinds-en "
         "game-ward-gate-tablet-en game-ward-gate-tablet-ja game-ward-gate-ultrawide-en "
         "game-ward-gate-ultrawide-ja game-ward-gate-wide-en game-ward-gate-wide-ja"),
    _png("crowds", "WL1", "S25", 33,
         "Compare grounding, merged appearances, district and hub crowd coverage and LOD "
         "switches at the pinned cameras.",
         _tiers("lod-crowd") + ("crowd-hub-grounded", "crowd-hub-grounded-mobile-high",
                                "zone-district-street-crowd", "zone-district-street-crowd-mobile-high",
                                "zone-hub-people", "zone-hub-people-east", "zone-hub-people-mobile-high")),
    _png("district", "WL10", "S26", 15,
         "Compare lit streets through dusk, night, rain and a hub transition. Check load "
         "completion separately before taking a still.",
         "zone-district-plaza-night zone-district-plaza-phone zone-district-rain-walk "
         "zone-district-street-dusk zone-trip-hub"),
    _png("forest", "BI3", "S28", 36,
         "Check hanging wind, crowns, snow and impostor changes. Pair the forced palette "
         "with a separate named cook and a no-override control.",
         "forest-day forest-hanging-wind forest-hanging-wind-mobile-low forest-impostor-switch "
         "forest-impostor-switch-mobile-low forest-leaves-wind-desktop-high "
         "forest-leaves-wind-mobile-low forest-mobile-low forest-overlook-dusk forest-palettes "
         "forest-snow forest-snow-mobile-low"),
    _png("grass", "BI3", "S28", 18,
         "Inspect ring coverage and flower motion. Compare equal cameras after streaming settles.",
         _tiers("grass-ring") + ("meadow-flowers-wind", "meadow-flowers-wind-mobile-low")),
    _png("new-meadow", "BI3", "S28", 6,
         "Check the two new edge views at tick 900 and 17 hours. Compare meadow coverage "
         "and tree silhouettes on Desktop-High and Mobile-High.",
         "meadow-grass meadow-grass-mobile-high"),
    _png("trails", "WL8", "S26", 21,
         "Compare the blade trail, recovery and snow prints through motion. Check that "
         "unaffected ground retains its color.",
         _tiers("footprints-snow", True) + ("grass-trail-lane-desktop-high",
                                            "grass-trail-stand-desktop-high", "grass-trail-stand-mobile-low")),
    _png("ground", "BI4", "S28", 24,
         "Check slope blending and cutout edges at the recorded cameras. Inspect substitute "
         "layer color at Mobile-Low and compare the pit to its mobile twin.",
         _tiers("terrain-nature") + ("terrain-blend-desktop-high", "terrain-blend-mobile-low",
                                      "terrain-hole-desktop-high", "terrain-hole-mobile-low")),
    _png("ice", "IS7", "S93", 12,
         "Inspect pond cyan, mid-distance cracks and the horizon average across tiers.",
         _tiers("ice-sheet", True)),
    _png("ocean", "BI1", "S28", 33,
         "Compare both wave phases, wet shoreline and storm rain. Time ssr, ssr-lake "
         "and ssr-coast for the W10 kill line.",
         _tiers("ocean-coast") + ("coast-shore-waves-a", "coast-shore-waves-b",
                                   "coast-shore-waves-mobile-low", "ocean-coast-storm",
                                   "ocean-storm-rain", "ocean-storm-rain-mobile-low", "nature-golden-hour")),
    _png("river", "BI2", "S28", 27,
         "Read depth, flow and shore before judging falls and cliff rock. Check floater "
         "material and rainfall rings independently.",
         _tiers("water-falls") + ("debug-water-depth", "debug-water-flow", "debug-water-shore",
                                   "water-floaters", "water-rain-rings")),
    _png("reflections", "HI4", "S80", 6,
         "Check both the hub reflection and river falls. Keep the inland fog depth input "
         "live when reflection tracing is off.",
         "reflect-hub-square ssr-river-falls"),
    _png("fog", "BI5", "S28", 30,
         "Compare valley volumes, dry and rainy lamps and lake clipping. Repeat above and "
         "below the surface and with analytic mobile fog.",
         _tiers("fog-volume-valley", True) + ("froxel-lake-golden-hour", "froxel-lake-golden-hour-desktop-low",
                                              "froxel-night-lamps", "froxel-night-lamps-desktop-low",
                                              "froxel-night-lamps-rain", "froxel-night-lamps-rain-desktop-low")),
    _png("lights", "AN4", "S23", 30,
         "Inspect the cave lantern, lamp halos and moon flare against fixed exposure. "
         "Compare the tighter bloom with the prior keyed values.",
         _tiers("darkness-lantern", True) + _tiers("night-lamps") + ("glare-night-lamps", "moon-flare-night")),
    _png("clouds", "HI6", "S81", 18,
         "Check shafts and rolling shadow contrast separately from weather tint. "
         "Retain the Mobile-Low receiver-off control.",
         "cloud-shadows-storm cloud-shadows-storm-desktop-low cloud-shadows-storm-mobile-high "
         "cloud-shafts-desktop-high cloud-shafts-desktop-low cloud-shafts-mobile-high"),
    _png("shelter", "BI6", "S28", 27,
         "Compare inside and outside the shelter in rain and snow. Isolate cover, "
         "wet materials and open-only terrain darkening.",
         _tiers("cover-snow-shelter", True) + ("rain-shelter", "rain-shelter-mobile-high",
                                               "snow-shelter", "wet-hub-dusk", "wet-shelter-rain")),
    _png("characters", "BI6", "S28", 12,
         "Inspect wet fabric, dusting and cold breath separately from key tint and rim.",
         "rain-character-wet snow-character-dusted weather-cold-breath weather-cold-breath-mobile-low"),
    _png("weather-keys", "BI6", "S28", 36,
         "Check all ten preset endpoints and both transition samples for key hue, sun "
         "contrast and rim interpolation.",
         "weather-preset-blizzard weather-preset-clear weather-preset-drizzle weather-preset-hail "
         "weather-preset-mist weather-preset-overcast weather-preset-rain weather-preset-sandstorm "
         "weather-preset-snow weather-preset-storm weather-transition-early weather-transition-late"),
    _png("storms", "BI6", "S28", 45,
         "Separate atmospheric lighting from precipitation and world accumulation. Compare "
         "the two blizzard walk samples. N14 is closed. Qualify N8b + N9.",
         _tiers("weather-storm-sky", True) + ("weather-blizzard", "weather-blizzard-mobile-low",
                                              "weather-blizzard-walk-sixty", "weather-blizzard-walk-thirty",
                                              "weather-hail", "weather-lightning", "weather-sandstorm",
                                              "weather-sandstorm-mobile-low", "weather-storm-cells-desktop-high",
                                              "weather-storm-precipitation", "weather-storm-precipitation-mobile-low")),

    # Seven desktop scenes changed only on Metal. Their other families still exist.
    _png("metal-fight", "VX2", "S32", 2,
         "Inspect the skirmish and distortion replay on Metal. Re-run the unchanged "
         "lavapipe and WARP references independently.",
         "arena-skirmish distort-fight-heavy", families=("metal",)),
    _png("metal-debug", "WL4", "S25", 5,
         "Compare Metal district visibility, level selection, draw runs and texture views. "
         "Check the unchanged CPU references independently.",
         "debug-culling-district debug-levels-district debug-levels-district-mobile-high "
         "debug-runs-district debug-textures-district", families=("metal",)),

    # Seven new ASTC scenes. These alone have no WARP or lavapipe counterpart.
    _mobile("phone-face", "O1", "S15", 1,
            "Inspect the 8-bit face distance field, ASTC masks and ramps (O1, O2).", "cook-face-mobile-low"),
    _mobile("phone-falls", "BI2", "S28", 2,
            "Test the missing-rock regression on the 2 m cliff and 4 m water grid on both phone tiers.",
            "cook-falls-mobile-high cook-falls-mobile-low"),
    _mobile("phone-pit", "BI4", "S28", 1,
            "Inspect the terrain hole, layer blends and ASTC edges.", "cook-pit-mobile-low"),
    _mobile("phone-shelter", "BI6", "S28", 1,
            "Check the bare snow boundary under the roof with 1 m shelter texels.",
            "cook-snow-shelter-mobile-low"),
    _mobile("phone-street", "WL1", "S25", 1,
            "Inspect merged people, palettes and assemblies at dusk.", "cook-street-mobile-high"),
    _mobile("phone-ward", "WL4", "S25", 1,
            "Inspect shipped texture caps, missing finest mesh levels and probes (HI1, WL4).", "cook-ward-mobile-low"),
)

_ALL = _SOURCES + _GOLDENS
EXPECTED_COUNTS = {r["group"]: r["count"] for r in _ALL}


def _checked(paths, rows, total):
    expected = [path for row in rows for path in row["paths"]]
    if len(expected) != total or len(set(expected)) != total:
        raise ValueError("wrong cardinality or overlapping path rules in line 47 review")
    if len({row["group"] for row in rows}) != len(rows):
        raise ValueError("duplicate group in line 47 review")
    actual = Counter(paths)
    if any(not isinstance(path, str) for path in actual):
        raise ValueError("line 47 review requires repository-relative path strings")
    duplicates = sorted(path for path, count in actual.items() if count != 1)
    missing = sorted(set(expected) - actual.keys())
    unexpected = sorted(actual.keys() - set(expected))
    if duplicates or missing or unexpected:
        raise ValueError(f"line 47 coverage mismatch: duplicates={duplicates!r}, "
                         f"missing={missing!r}, unexpected={unexpected!r}")
    return [dict(row, paths=list(row["paths"])) for row in rows]


def coverage(paths):
    """Validate all 853 net paths and return independent, JSON-ready review rows."""
    return _checked(paths, _ALL, 853)


def golden_coverage(paths):
    """Validate exactly the 612 tests/golden paths, including scenes.ron."""
    return _checked(paths, _GOLDENS, 612)
