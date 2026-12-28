# Sapphire M7 · M6 line 77 handoff

[Plan](m7-plan.md#m6-handoff) · [Archived line 47 record](m7-line47.md) · [Older comparisons](m7-m6-update.md) · [Migrations](#schema-migrations) · [Changes by package](#changes-by-package) · [Exit status](#exit-status) · [Recheck at the tag](#recheck-at-the-tag)

This is the current M6 review record. Use [`08a72450`](https://github.com/nameless525/sapphire/tree/08a7245043f33f74bcdf5e78e7fb7412a2870211) (line 77, 2026-12-22) as the entry baseline for M7 planning and for every line 77 comparison. It is 483 commits after [line 47](m7-line47.md). The 1,446 changed paths comprise 188 additions, 4 deletions and 1,254 modifications. 808 of them are under `tests/golden/`. M6 has no `v0.3.0` tag yet and its workspace version is 0.2.0. [Compare the tag](#recheck-at-the-tag) before `D0` freezes migration.

DH, DL, MH and ML are Desktop-High, Desktop-Low, Mobile-High and Mobile-Low. Times are M6's own measurements on its Mac Studio (M5 Max). None was repeated for this record.

## Reproduce the review

Run from the kit root with a local engine checkout containing the reviewed commits. Both commands read committed objects. Keep the output with the revision under test.

```sh
python3 -ISB designs/tools/m7_check.py --line77 /path/to/sapphire-checkout
python3 -ISB designs/tools/m7_release_review.py --engine /path/to/sapphire-checkout --candidate 08a7245043f33f74bcdf5e78e7fb7412a2870211 --json
```

| Comparison to `08a72450` | Changed paths | What to review |
|---|---:|---|
| Cumulative from `b04f89ad8` | 1,764 | `tree_diff` covers 1,032 paths through the watches. Review the other 732 separately. 11 of 100 observations changed: Mesh, Material and Zone twice each, Foliage, WaterMesh, TerrainLayers, N14 (pending to killed) and Y3 (review to as built). 20 of the 46 primary rows changed text: A4, A7, A8, A10, A11, A22, C1, F4, N14, P1, P2, P3, T17a, T17b, U12, U13, W10, W19, Y2 and Y3. 17 supporting rows changed: G3, G4b, H6b, N7, N8, V14a, V14b, V6, V6b, W1b, W7, W11, W15, W20, Y1, Y6 and Y7. |
| Since line 47 | 1,446 | `line77.groups` assigns every path to one primary package and scenario in [71 groups](tools/m7_line77.py): 48 source groups with 638 paths and 23 image groups with 808. The watches cover 830 paths and leave 616. Use the listed check and trace indirect consumers with [impact reports](m7-checks.md#impact-reports). |

The two comparisons overlap. For a later candidate use `--since-line77` as well and review its own changes, including reversions.

## Schema migrations

**Five of 42 cooked formats advanced since line 47.** Wire tags and extensions are unchanged. No planned M7 writer below collides with an M6 version at line 77. Retain the 43–63 gap.

| Kind | Line 47 → line 77 | First M7 writer | Required checks |
|---|---|---|---|
| 1 `.smesh` | 18 → [19](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_assets/src/mesh/mod.rs#L182) | **20** at `L1` | S16. Version 19 embeds Material 20 blocks, with the skin fields below. Keep the embedded importer layout frozen at 20 (`EMBEDDED_MATERIAL_VERSION`). Carry byte 5 of the foliage stream (hang depth). Mesh v20 reads neither 18 nor 19: rebuild from source. |
| 3 `.smat` | 19 → [20](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_assets/src/material/mod.rs#L439) | **21** at `VX4` | S28. Version 20 adds [`wet_skin`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_assets/src/material/character.rs#L787-L792) and [`MergedSkin`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_assets/src/material/character.rs#L850-L868), one bit a tile for at most 24 tiles. Read v18–20. |
| 13 `.szone` | 31 → [33](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_zone/src/cooked.rs#L107-L110) | **34** at `I9` | S38. Version 32 lists far dressing. Version 33 names [one far-tree set a zone](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_zone/src/cooked.rs#L304-L307). Read v8–33 and carry both fields. A far instance is backdrop without a collider. |
| 34 `.sfoliage` | 8 | **9** at `BI3` | S28. No change. |
| 36 `.swater` | 2 → [5](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_zone/src/water/drawn.rs#L191-L194) | **6** at `BI1` | S28. The info texture holds metres as `Rgba16Float`: depth, shore distance and flow, 8 B a texel. Falls curve past their lip. Version 4 never shipped. Read v5 only and recook v2–4. |
| 39 `.sterrainlayers` | 4 → [5](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_zone/src/terrain.rs#L483-L486) | none, retain **5** | S28, S38. Each layer holds a linear RGB albedo [`mean`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_zone/src/terrain.rs#L516-L519), every channel in `[0, 1]`. The cook derives it from the albedo source before compression. It is never authored. Recook v3 and v4 from the v1 source. A later writer takes 6. |

Assert the Mesh / standalone Material pair [19/20](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_assets/src/mesh/mod.rs#L190-L193) at entry, 20/20 at `L1` and 20/21 at `VX4`.

**Unchanged versions.** Skeleton 1, Clip 2, GraphProgram 8, MoveSet 12, Enemy 2, Timeline 4, Ui 2, Sound 2, Cue 4, Scatter 1, TerrainTile 2, Shelter 1, NavMesh 2, Script 1, `PACK_VERSION` [6](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_assets/src/pack/mod.rs#L125), LiveLink [9](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_livelink/src/protocol.rs#L61), replay file format [4](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_gameplay/src/replay/file.rs#L52) and checksum layout [10](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_gameplay/src/checksum.rs#L52).

An unchanged version can still carry new content:

- A `CueTable` v1 row may name a [side](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_assets/src/cue_table.rs#L162-L186) (`CueRow.on`: `Ours` or `Theirs`; omitted means either). The most exact row fires: side and weight, then side, then weight, then name. A line 47 reader refuses the newer file. `EffectPlace::Striker` is new too.
- Bits 24–31 of a Scatter v1 instance hold an [impostor sink bound](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_zone/src/foliage.rs#L1307). They were zero. `Scatter v2` drops the byte when `BI3`'s height snap replaces it.
- `.svariant` v1 draws its `attached` parts on their joints.

<a id="cook-stages"></a>**Cook stages.** When M7 changes a stage's output, bump it above its version after the [later repairs](m7-architecture.md#m6-repairs). The repairs also moved stages missing from this table, such as the zone, clip and glTF stages. Read those at the tag.

| Stage | Line 47 → line 77 | [Repairs](m7-architecture.md#m6-repairs) | Next |
|---|---|---:|---:|
| [Mesh cooker](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/cook.rs#L338) | 8 | 12 | 13 |
| [Content check](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/check.rs#L173) | 6 → 9 | 18 | 19 |
| [Texture cooker](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/texture.rs#L143) | 6 → 7 | 7 | 8 |
| [FBX importer](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/import/fbx.rs#L155) | 4 → 5 | 15 | 16 |
| [FBX clips](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/import/fbx/clips.rs#L61) | 4 → 5 | 10 | 11 |
| [BVH importer](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/import/bvh.rs#L86) | 1 → 2 | 2 | 3 |
| [Merge material](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/merge.rs#L101) | 1 → 2 | 2 | 3 |
| [Foliage impostor](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/foliage.rs#L104) | 2 → 3 | 6 | 7 |
| [Scatter cooker](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/zone/scatter.rs#L60) | 6 → 7 | 8 | 9 |
| [Water cooker](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/zone/water.rs#L81) | 2 → 6 | 8 | 9 |
| [Zone proxy](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/zone/proxy.rs#L42) | base `7 << 28` → `8 << 28` | `10 << 28` | `11 << 28` |
| Proxy palette | new at 1 | 2 | 3 |
| [Output record](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/cache.rs#L673-L674) | new at 1 | 1 | 2 |
| Mesh slots | new at 1 | 3 | 4 |

## Changes by package

Each row says what M6 changed and what the named M7 package must do. The [owner map](tools/m7_line77.py) lists the files.

### Rendering and world

| M6 change | M7 packages | Required action |
|---|---|---|
| **Main depth.** On integrated Metal GPUs both desktop tiers take the main pass's depth from the scene prepass ([`by_gpu`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/tiers.ron#L508)), nature frames included. Other GPUs and phones keep `Own`. | `AN0`, `WL11`, `BI3` | Do not count overdraw removed on a Mac as an M7 saving. Keep the coverage of main and prepass identical. |
| **One pass after the resolve.** The froxel composite, effects, precipitation and beams [share it](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/src/after_resolve.rs#L38), in that order, and all read the fog volumes. | `VX1`, `BI5`, `BI6` | Treat its end as the last reader of fog and scene depth. Apply volume fog once. |
| **Fog volumes.** A ray skips a volume it cannot reach, and the main view keeps [a mask of the volumes in its frustum](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/src/gpu_types.rs#L205-L208) (W28b). The picture is the same to the byte. | `BI5`, `WL11` | Keep the mask for each view, as [D15](subsystems/02-rendering-and-world/m7-d15-biomes-weather-procedural-worlds.md#fog-control) requires. Do not count the skips as an M7 saving. |
| **Grass edge colour.** The CPU packs one [ground word](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/src/foliage_field.rs#L1134) a chunk. The field no longer binds terrain views or the terrain uniform. | `BI3`, `BI4`, `WL8` | Carry the word through instance replacement and inline runs. |
| **Field draw block.** All 80 B are used. Bytes 64, 68, 72 and 76 hold the palette, [sink grid, bucket table and wind mask](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/src/foliage_field.rs#L859-L866). | `BI3`, `BI5` | Grow the block for inline runs. Keep the table, the mask and the merge rule (light list and last word equal). |
| **Far trees and dressing.** Each cell's trees pass between its streamed set and the far set. Trees over the draw cap become impostors. ML leaves far dressing out. | `BI3`, `I9`, `HI5` | Draw each tree once. Retire `place_far` in the revision that brings clusters. |
| **Grass density** is 100/100/75/50% on DH/DL/MH/ML. Chunks crossing the ring edge draw as sub-runs. Coarser grass levels exist and are off. | `BI3`, `WL8` | Use these as the baseline. |
| **Terrain.** Wet ground darkens under roofs on all four tiers (`wet_open: true`, `wet: false`). ML terrain reads no per-object lights. Lights fade over 2 m of rank before the cap drops them. The layer blend moves its point in metres before it picks a square. | `BI4`, `BI6`, `HI1`, `WL12` | Preserve for `G1`. Prewarm covered wet only where M7 turns it on. Read layer weights 0.5 m past a tile. |
| **Snow press.** Trenches read a storage buffer at [`G0 @26`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/shaders/trench.wgsl#L38) that `cs_snow_press` refills in place. There is no press texture. | `WL8`, `HI8`, `CC0` | Retire the buffer, refill, stamps and readers together before `CC` takes `@26`. |
| **Water.** M6 has generated caustics, a wet bank and curved falls with foam at the foot. The ring buffer is 1,056 B, with the disc that holds its events. | `BI1`, `BI2`, `HI3` | Keep one caustics owner (`HI3`). Extend the fall sheet instead of adding a second. Recompute the disc after merging contacts. |
| **Water query.** [`water_column`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_zone/src/water.rs#L276) also returns a fall's sheet and foot to the presentation. The simulation query is unchanged. | `BI1`, `M12`, `M2` | Port both queries and keep them apart. |
| **Rain and snow at water.** Precipitation ends at the rest surface through a second height map. Height fog holds its base density below the base. | `BI1`, `BI5`, `BI6`, `M12` | Keep the map and give it its own decoder when the shelter encoding changes. |
| **Shelter.** The cook also makes shelter for a zone whose weather [covers the ground without falling](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/zone.rs#L1188-L1202), such as a mist that leaves frost. The format stays at 1. | `BI6`, `WL12` | Use the same rule for M7 shelter tiles, ash and sand included. |
| **Shadows.** DH draws a held cascade refit over two turns. DL draws it whole. Cloud shadow reads 80 lattice values from a 320 B table. Foliage and terrain edits restale only what they reach. | `HI1`, `HI6`, `WL4`, `BI3` | Carry the table. Give shadow pages the same bounds for each change. |
| **Far cells as proxies** are built and switched off on every tier. | `WL4` | Finish and qualify them on phones. Until then ML draws the cell's instances. |
| **Effects.** Placed effects are seeded from their placement and the world clock. Combat takes the shared cap first. | `VX1`, `VX2`, `VX3`, `BI6` | Keep the seeds, the clock and the order through migration. |
| **Post.** The temporal resolve's depth margin is 0.25. Glare taps are weighed by their footprint on screen. | `AN1`, `AN4`, `HI2` | Start tuning from these. Include the grass specks in the comparison. |
| **Sky and probes.** DH draws a sky-cube face every other frame. Layers under a whole storm deck are skipped. The weather's share of the key light scales the [probe grid's bounce](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/src/ambient.rs#L403) and the probes' baked scene. | `HI1`, `HI4`, `HI6`, `BI6` | Allow 12 frames for a full DH refresh. Never apply the share to light gathered from the current sun. |
| **Pipelines.** [Twelve load constants](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/src/pipeline_builds.rs#L247-L260) are known before the first build, and [`expect_zone`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_stage/src/content.rs#L3074) declares the zone. | `AN0`, `VX0`, `L6` | Declare the zone before prewarm. Build each pipeline once a load. |
| **Draw list.** An instance added, removed, remeshed or fading [patches the kept list](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/src/scene/patch.rs#L242-L250) in place (J6b, the same at line 47). A material change, meshes moved in the pool or a change of more than a quarter of the records still rebuilds it whole. | `WL11`, `HI9` | Measure the GPU-driven lists against the patched list, not against a rebuild each time. M6 still owes its timed rows, so take them with `kept-draw-list-fight` and `kept-draw-list-tour`. |

### Weather, cues, audio and photo mode

| M6 change | M7 packages | Required action |
|---|---|---|
| A clock jump over 0.05 game hours is an arrival: the weather switches at once and its shares re-warm. A [restarted run](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_world/src/weather.rs#L812) starts without the last run's soaking or breath. | `BI6`, `WL3`, `WL9` | Reproduce both in `G1`. Restore canonical state without re-warming over it. |
| Lightning asks the fight's [flash limiter](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_cues/src/dispatch.rs#L814). Speed lines count as flashes and edge tints have a limit of their own. | `BI6`, `VX3`, `VX7`, `AN5`, `UX5` | Send every strike, line and tint through one limiter. |
| A zone that can storm declares its bolt and thunder as it loads. A coming zone's ambience cues are asked for early and unused ones leave the mixer. | `BI6`, `WL9`, `UX5` | Include them in the zone's load declaration. |
| A voice line that will not load falls back alone, to the base language or its caption. A starved line's playhead holds with its sound. | `UX5`, `UX6`, `ED3` | Keep the fallback. M7 replaces the held playhead with a logical clock ([D19](subsystems/05-ux-studio-and-liveops/m7-d19-motion-ui-interactive-audio-loc.md)). |
| Photo mode keeps the weather in flight and restores it on exit. A held frame still prepares a changed world. | `PX4`, `BI6` | Keep both. |

### Characters and motion

| M6 change | M7 packages | Required action |
|---|---|---|
| After a cut, strands inside clothes solve one a tick, deepest first. The [clearance search](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_anim/src/springs.rs#L302-L352) is bounded and gives the same turns bit for bit. | `R1`, `R2`, `R3`, `R13`, `AK1`, `AK2` | Keep the order while M6 springs remain, with `stale_reads` and `search_misses` at 0. Use the exit 4 figures below as the baseline. |
| A worn look draws its attached parts. Party members, cut-in stands and insets do not get them. | `L2`, `L3`, `FM1` | Extend the parts to every dressed entity. Keep `lookdev-look-hip-blade`. |
| Skin soaks by half and takes less sheen. A merged body marks its skin tiles. | `O5`, `O13`, `VX4`, `CC1`, `L1` | Apply the same skin share to later film. Keep the M6 character block apart from the M7 one. |
| FBX data sets are read by name. A source may carry [authored detail levels](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_pipeline/src/authored_levels.rs#L1-L35). BVH refuses two joints of one name. | `ST5`, `L1`, `L6`, `AK2` | Never simplify authored levels. Cluster each alone and switch the whole mesh at once. |

### Core, cooker, editor and patches

| M6 change | M7 packages | Required action |
|---|---|---|
| A scope holds a task's panic until all its tasks finish. [`scope_each`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_jobs/src/lib.rs#L532) and `threads_here` are new. | `D1`, `D3`, `I5` | Keep the contract in `sapphire_jobs v2`. |
| The warm-up pool has users after boot. A fight's restart is prepared on it, and a counting walk [waits for it](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/game/game_combat/src/fight.rs#L272-L283). | `D1`, `ED5` | Keep the pool available after boot ([D20](subsystems/05-ux-studio-and-liveops/m7-d20-studio-editor-hotreload-hardening.md#4-production-hardening-recovery-vulkan-compliance--store-seam-ed5ed6)). Never wait on it in a timed or shipped frame. |
| The texture streamer [lowers textures for the pool only](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_stage/src/texture_levels.rs#L240-L256) (J4c). Against the old schedule this took 1.028 ms off the DH fight's GPU frame at p95. J4's idle skip is gone. | `PX7`, `ED5` | Lower textures for the pool only in any new streamer. Do not bring back the idle skip without a measurement. |
| A round is void when its slow frames read their display lock with a [chance under 0.01](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_testkit/src/scale/report/verdict.rs#L489-L494). The fixed 0.10 applies only to a log with no slow-frame count. A round over the load bound is void too, CPU rows included. | `ED5`, `ED14` | Calibrate by the rule in [acceptance](m7-acceptance.md#m6-evidence). |
| `nature-encounter` is stamped again on reshaped land. The other 51 recordings are byte-identical. | `D0`, `D3` | Pin both trail files at line 77. Its tables hash is `0xe593f3cd63eea93b`. |
| A no-op cook reads one output record. A source is held to the first version read, two cooks into one folder take turns, and keys name every input. Stored textures stop at 8,192 texels a side on desktop and 4,096 on mobile. | `ED3`, `VX4`, `I9` | Keep all of them. Hold the M7 no-op cook to M6's 2× target (0.450 s for `budget` against 0.234 s for `content/`). |
| The editor's browser is virtual, a gizmo edits its literal in place, and the look at the roots runs off the frame's thread. | `ED1`, `ED2`, `ST2` | Keep them and time the last one. Land nothing during a gesture or typing. |
| The editor's zone pane draws terrain, plants and grass, and [a stroke's tiles before any cook](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tools/sapphire_editor/src/viewport.rs#L1944-L1963) (W14c). | `ST2`, `BI9` | Keep the comparison with a game capture and extend it as [D41](subsystems/05-ux-studio-and-liveops/m7-d41-aaa-studio-pipeline-debugger-accessibility.md#forest-authoring) says. |
| An install clones the current part and writes changed blocks, one claim decides whether it is installed, and one full [manifest flush](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_platform/src/durable.rs#L91) commits it. | `NW5` | Keep the claim and the flush order, or prove the replacement at the same fault cuts. |
| On `Apple Paravirtual device` the executor [waits between passes](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_rhi/src/caps.rs#L93). | `ED14` | Keep the rule in the M7 frame graph. |
| Captures, benches and contact sheets open no LiveLink without `--live-link`. | `ED2`, `ED3`, `ED14` | Pass the flag where a test needs a link. |

**No change since line 47.** `sapphire_physics`, `sapphire_colliders`, `sapphire_script`, `sapphire_save`, `sapphire_moves`, `sapphire_nav`, `sapphire_navmesh`, `sapphire_ecs`, `sapphire_time`, `sapphire_controls`, `sapphire_body_pose`, `sapphire_timeline`, `sapphire_ui`, `sapphire_dialogue`, `sapphire_input`, `sapphire_text` and `sapphire_strings`.

## Playback and release

The sixth [playback](m7-optimization.md#m6-playback) runner uses line 77 with the same 52 recordings. Match the scenario tables to the revision. The headless run cannot check images, effects or device cost.

### Faults still open in M6

| Fault at line 77 | Owner and action |
|---|---|
| The [A5c test](tools/graph_v2/README.md) hashes a [printed state name](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_body_pose/src/graph/v2_tests.rs#L138). Dev passes. Release matches all seven fixed digests and none of the seven presentation digests. | M6, before the `v0.3.0` tag. Land [`state-label.patch`](tools/graph_v2/state-label.patch). `D0` requires all seven original pairs in both profiles. |
| Luau threads are reset with a [cloned hook](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_script/src/vm.rs#L510-L518). | `ED12`, `SC0` |
| [`bind_conditions`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_script/src/host.rs#L212) compiles at run time. | `ED12`, `SC0`. Move it to the cook before the compiler is stripped. |
| `sapphire_math` has no `DVec3` or `WorldPos`. | `D1` adds them before its bridge. `D3` uses them. |
| [`link_env()`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/xtask/src/platforms/symbols.rs#L143-L146) replaces `CXXFLAGS_<triple>`, so shipping C++ on AArch64 macOS and Linux loses `-ffp-contract=off`. Link flags survive. | `ED12`. Add the flag there for every target not built with MSVC. |
| The froxel composite [clamps to the sea before it compares character depth](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_render/shaders/froxels.wgsl#L349-L377), and its uniform can be written twice a frame. | `BI5` |
| Physics allocation tests [return early](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_physics/tests/allocations.rs#L25) where counts are not kept for each thread, as on Android. | `D3`. Run each test alone in its process. |
| Reopening a release [does not check](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/crates/sapphire_patch/src/install.rs#L721) the minimum app build. | `NW5` |

<a id="exit-status"></a>
### M6 exit tests

The final run is `3c48a7fb6`. Several verdicts stand at a later commit. The [exit record](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/docs/m6-exit-run.md#L9-L25) and its addenda hold the details.

| Test | Status | Read at | Figures |
|---|---|---|---|
| 1, the measurement | Met | `3731a8f1a`, reference `099a17c91` | 339 of 339 figures on two valid rounds or more |
| 2, the DH district fight | Met | `3c48a7fb6` | 3.338 and 3.539 ms against 3.556 |
| 3, the shipped fight | Met | `3731a8f1a` | DH 3.673 and 3.702 against 3.918, DL 2.774 against 4.410, MH 1.851 against 4.771, ML 1.526 against 9.528 ms |
| 4, CPU tails | Met on timed rows | `528f1b474` | Worst secondary motion: DL 0.384 and 0.388 against 0.479, ML 0.546 and 0.550 against 0.925 ms. Streaming: DL 0.303 against 0.452, ML 0.182 against 0.954 ms |
| 5, the phones' frames | Met on the Mac. The phone session is owed | `3c48a7fb6` | MH 1.396 and 1.399 against 1.411, ML 1.149 and 1.148 against 1.232 ms |
| 6, the look holds | **Not met as written** | `3c48a7fb6` | 98 Metal scenes moved, all inside their gates. M6 later traced them to nine packages, but the Metal references were not taken again. 269 of 558 differ from the MacBook's references inside their gates |
| 7, hitches and boot | Met. Owed: the cold boots on the Simulator and the emulator, the replays lane on Metal, the load and trip tests, and the recipes | `60bb83213`, confirmed at `4bd4d85f1` | Cold boots 3,040.6, 3,028.4, 2,800.2 and 2,409.8 ms on DH, DL, MH and ML |
| 8, patches at boot | Met | line 76 | Holds of 115.3 and 112.2 ms against 175.6 |
| 9, the editor | Met on timed rows | `43dee61e0` and later | At rest 0.605 ms and gizmo drag 6.513 ms at p95. The roots' move off the frame's thread is not timed |
| 10, an authored character | Met on desktop. The Simulator's half and the cache host are owed | `3c48a7fb6` | Edit to screen 0.872 s median |
| 11, the world's look | **Not met on DH**, and one MH probe is over | `3731a8f1a` | See the table below. MH `night-lamps` 0.038 against 0.017 ms |
| 12, 13, motion and sound | Met on timed rows | the final run | |
| 14, effects | Met on timed rows. A simulator's frame beside the golden is owed | `3731a8f1a` | |
| 15, a day of weather | **Not met on DH** | `528f1b474` | Storm +0.263 against 0.233, snowy night +0.300 against 0.279 ms. Met on the other tiers |

**Exit 11 on DH.** The lines are `11.4 ms` times a factor from the line 77 `bench/reference.ron`: 3.214 ms from `nature-walk` (0.2819) and 3.402 ms from `nature-fight` (0.2984).

| Unit | GPU frame p95 (ms) | Line (ms) | Over (ms) |
|---|---:|---:|---:|
| Walk | 4.333 | 3.214 | 1.119 |
| Storm | 4.522 | 3.214 | 1.308 |
| Blizzard | 4.575 | 3.214 | 1.361 |
| Sandstorm | 4.434 | 3.214 | 1.220 |
| Forest overlook | 4.270 | 3.214 | 1.056 |
| Forest walk | 4.912 | 3.214 | 1.698 |
| Coast dive | 3.827 | 3.214 | 0.613 |
| Coast walk | 3.266 | 3.214 | 0.052 |
| Fight | 4.341 | 3.402 | 0.939 |

M6's record used 3.226 ms for the walk and 3.402 ms for the other units, so it calls the coast walk met. By M6's own estimate the forest walk cannot reach its line without a lower render scale.

**Accepted debt.** `D0` accepts exits 6, 11 and 15 as recorded M6 debt. `ED14` owns 6. `BI0` repeats the baseline for 11, and `BI3`, `O1` and `FM4` bring the replacements under the line, or `D0` records the excess. `BI6` and `HI6` own 15. On the tag, rerun the tests whose inputs changed after their commit and take the items marked owed.

### Kill lines M6 ends over

Figures are multiples of the factored line unless marked. Each package must beat the M6 result on the same probe or keep the M6 path.

| Row | Over by | Owner |
|---|---|---|
| Weather on foliage (G4e), DH | 8.2 in snow, 7.5 in rain | `BI3`, `WL8` |
| Land past the edge (W22c, W22d) | 6.5 on DH, 1.6 on ML | `WL4`, `BI4` |
| Falls (H8d) | 3.8 on DH, 1.1 on MH at p50 only | `BI1`, `BI2` |
| Ground cover (V5c) | 3.2 on DH, about 2 on DL and MH | `WL8` |
| Caustics under water (H4c), DH | 2.2, though met as written | `HI3`, `BI1` |
| Froxel fog at night (V14d), DH | 1.32 | `BI5`, `HI6` |
| Meadow grass (G11c), MH | 1.28 | `BI3` |
| Far trees (W16e), DH | 1.17 at p50, 1.15 at p95 | `BI3` |
| Wet rim (W24b), DH | +0.009 ms, where no rise was allowed | `BI6` |
| Screen-space reflections (W10), DH | not timed against 0.6 ms | `BI1`, `AN0` |

M6 killed or left unbuilt N14, W28d, G4f, P4, P5, P6, K3, S2, F2 and J5. J4b removed the idle skip that J4 had added.

M6 also killed [W17a](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/docs/m6-plan.md#L632), MetalFX's temporal scaler, and keeps it as a dev arm. It failed the outline test: a moving line trails at 1.256 of 4× MSAA's darkness against a cap of 1.25. At 4K on DH it added 1.846 ms at p50 and 7.309 ms at p95 to the GPU frame against temporal AA. `HI2` must pass both the outline test and the cost test (at least 0.5 ms faster than temporal AA at 4K) before it ships a temporal MetalFX route.

### Checklist before M7-A

1. **A5c.** Land the patch before `v0.3.0` is cut. On the tag pass all seven fixed and presentation digest pairs in dev and release.
2. **W10 and N14.** [N14](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/docs/m6-plan.md#L850) is closed: M6 killed it unbuilt, so `VX0` and `VX3` use the stateless `N8b + N9` path. Qualify that path on the storm workload. [W10](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/docs/m6-plan.md#L614) is as built but untimed. Time `ssr`, `ssr-lake` and `ssr-coast`, on against `--ssr off`, on DH and DL. Read each through the factor of its lender: `ssr` borrows `tour-dusk`, and the other two borrow `nature-walk` (0.6 × 0.2819 = 0.169 ms on DH). Scale by the pixels of `counted-wet-tour`, `counted-lake` and `counted-beach`. Keep `BI1a`'s rest-depth fallback until `AN1` retires `G0 @25`.
3. **Schema guards.** `L1` carries the hang byte and Mesh 19's embedded Material 20 fields into Mesh v20. `BI6` reads WeatherDocument v1–4 with white tint and zero shadow fade by default.
4. **Tag and lock.** The maintainer cuts the tag. The M7 lead then builds `m6_0_3_0_contract.lock` and the verifier as a [handoff task](m7-plan.md#m6-handoff) and runs `cargo --locked xtask --locked verify-m6-handoff --tag v0.3.0`.

## Images and CI

**Roster.** 734 scenes use the desktop cook on Metal, lavapipe and WARP. Eight use the mobile cook on Metal alone: the [seven of line 47](m7-line47.md#seven-metal-scenes-use-the-mobile-cook) and `cook-deform-trench-mobile-high`. At S17 compare all of them. `ED14` captures both revisions on one Mac for a byte comparison, because the Metal references are MacBook captures.

| Lane | Line 77 |
|---|---|
| lavapipe images | [14 shards](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/.github/workflows/ci.yml#L425-L430), 45 minutes each |
| WARP images | [22 shards](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/.github/workflows/ci.yml#L591-L596), 60 minutes each |
| Metal images | [2 shards](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/.github/workflows/ci.yml#L652-L656), 90 minutes each. The last draws the eight mobile-cook scenes |
| Nightly Metal GPU tests | [180 minutes](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/.github/workflows/ci.yml#L1457-L1461) |

**Counts.** The [count table](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/tests/counts/district-ci.txt) has 24 walks, 22 with 441 rows and two with 433. Eight walks and 28 counters are new since line 47. Keep the separate lavapipe table. `BI10` and `ED5` take new controls from these files.

**Ignored tests.** Every ignored test names the lane that runs it in [`.github/ignored-tests.txt`](https://github.com/nameless525/sapphire/blob/08a7245043f33f74bcdf5e78e7fb7412a2870211/.github/ignored-tests.txt). `ED14` lists M7's there too.

<a id="deferred-list"></a>
## Owners of M6's deferred work

These owners are proposals until `D0` accepts them. `D0` refuses its receipt while a row has neither an owner nor "not in M7".

| Item M6 leaves open | M7 owner |
|---|---|
| Physical phones: heat, touch and haptics | M7-A sign-off |
| Memory warnings and `onTrimMemory` on a device | `PX7` |
| Dynamic resolution, off by default on every tier | `PX2` |
| Patchable content that changes simulation state | `NW5` |
| A reverb of the engine's own | `UX5`, `PX2` |
| The texture streamer, never on in `game_app` | `PX7` |
| Streamed reflection keys | `BI5` |
| Coverage kept in the mips of `Mask` hair, lashes and cloth | `AN6` |
| ASTC block size by class and a smaller phone colour target | `ED3`, `PX7` |
| Timing on discrete GPUs, and exclusive pass times on Vulkan and DX12 | `ED5` |
| Android pre-rotation | `PX7` |
| A nightly run on devices | `D0` |
| The phones' active-enemies row (6, against 12 fielded) and a budget share for screen effects | `D0` |
| A shared cook cache | `ED3` |
| Content roots and the repository split | `CC4`, or not in M7: `D0` chooses |
| The in-app licences page and C header notices | `UX5`, with the inventory from `G10` |
| Saving a photo to the phone's library | `PX4` |
| The boot screen's "no room" message, and finishing a killed launch's install before the first picture | `NW5` |
| Three older patch paths | `NW5` |
| wgpu 31 | not in M7: `D0` records 30.0.2 |
| The dive outruns the swim rig | `HI3` |
| The climb has no entry phase | `AK5` |
| Image ramp rows have no interpolation | `VX4` |
| DH look trades: render scale 0.85, far cascades at 1024, thinned casters and grass to 45 m | `BI3`, `O1`, `FM4` |
| Commit pairs never run: W28f, W16f, W22d and foliage weather | `ED5` |
| The script heap in replays, boards for each script, and a save across zones | `CC1`, `SC0` |
| The windowed editor and Voice sessions, never held with a person | `ST0`, `UX6` |
| Metal references taken on a MacBook | `ED14` |

## Recheck at the tag

Repeat this when the maintainer cuts `v0.3.0`.

1. **Resolve the tag** to a commit and check that the tree is clean. Run the release review with `--candidate v0.3.0 --since-line77`.
2. **Versions.** Compare every cooked version, cook stage, `PACK_VERSION`, LiveLink, checksum layout and replay format with the tables above and the [later repairs](m7-architecture.md#m6-repairs). Move an M7 writer only if the tag's version is equal to or above it.
3. **Handoff documents.** Read `docs/m7-handoff.md`, the engine spec's M6 status, the 0.3.0 changelog and the workspace version. `docs/m7-handoff.md` does not exist at line 77.
4. **Open faults.** Run A5c in both profiles and check each fault listed above in the source.
5. **Evidence.** Time W10 and qualify `N8b + N9`. Rerun the exit tests whose inputs changed and every item marked owed in the [exit table](#exit-status), or record why an item cannot run. Record the phone results.
6. **Playback.** Compare the 52 recordings, both trail files and the `nature-encounter` tables hash.
7. **Images and counts.** Count the scenes, shards and walks again. Compare `bench/reference.ron` and recompute the exit 11 and 15 lines if a factor moved.
8. **Deferred work.** Give every row above an accepted owner or "not in M7".
9. **Lock.** Build the lock and verifier, pass the command in the checklist, then refresh the pins in the review tools.
