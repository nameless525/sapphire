# M7 handoff notes

What milestone 7 inherits from M6, for whoever starts it cold. It's a map: each item gets a line or two and a pointer to where the detail lives, which is the spec ([engine-spec.md](engine-spec.md)) by section, M6's plan ([m6-plan.md](m6-plan.md)) by package ID, its exit run ([m6-exit-run.md](m6-exit-run.md)) or the code.

**Written on 2026-12-28** (M6 Z4), as M6 closed. Versions and settings here were read from the code on that day. Timed figures were read earlier, at the commits named beside them.

- [Where things stand](#where-things-stand)
- [What M6 built](#what-m6-built)
- [What M7 builds on](#what-m7-builds-on), with the [table of versions](#versions)
- [The exit tests](#the-exit-tests)
- [What was settled from M6's handoff](#what-was-settled-from-m6s-handoff)
- [Decisions the maintainer can overturn](#decisions-the-maintainer-can-overturn)
- [Budget rows and gates the code doesn't meet as written](#budget-rows-and-gates-the-code-doesnt-meet-as-written)
- [How M7 starts](#how-m7-starts)
- [Checks only a device, a store or a person can make](#checks-only-a-device-a-store-or-a-person-can-make)
- [Known limits and risks](#known-limits-and-risks)

## Where things stand

- **M6, performance and production, closed on 2026-12-28 as release 0.3.0** ([CHANGELOG.md](../CHANGELOG.md)), with exit tests 6, 11 and 15 not met in full. The maintainer accepted the three.
- **The plan for M7 is [m7/README.md](m7/README.md)**: the way into the plan, the designs of its subsystems, and the tools that check them.
- **What M6 left open is in [m7/designs/m7-m6-carryover.md](m7/designs/m7-m6-carryover.md)**, each item with its owner in M7. That list is the one to keep up to date. This page doesn't repeat it.
- **Five packages of M6 were not built:** the first session at the editor's window (T0), the late acquire of the window's frame (F8), wgpu 31 (X5), the shared cook cache (C10) and content outside plain git (C15). Each waited on a person, a host or another crate.
- **A bug audit of the whole engine closed the milestone:** pull requests #859 to #896, merged on 2026-12-28. It repaired what it found and ran the engine on a physical phone for the first time.
- **The game is still one slice, the Lantern Ward.** M6 made the engine able to do more than the game shows: the forests, seas, terrain and storms are in the benchmark's generated zone, which never ships.
- **To add something,** follow [how-to-add.md](how-to-add.md). The recipes and the rules the reviews made live there now, and no longer in a milestone's handoff.

## What M6 built

By track, with where the design is and which rows of [m6-plan.md](m6-plan.md) §4 say how each part was built.

| Area | What there is now | Spec | Rows |
|---|---|---|---|
| Measurement | A report that judges valid rounds only, reference factors between two Macs, a generated nature zone beside the district, probes that price one feature against another, a one-command phone session | §3.8, §3.9, §3.11 | B, X3 |
| Frame and shadows | Depth reused by the main pass on Apple GPUs, one draw for both character prepasses, a held cascade's redraw split over two frames, casters culled to the receivers in view, a held picture behind menus | §5.12 | S, P, F, E |
| CPU | The benchmark's and the test arena's restarts off the frame, levels streaming staged on IO workers, steadier secondary motion | §3.2, §5.5 | J |
| Cooking and patches | Packs in parts of at most 128 MiB, a cooked cache, cook on save, small patches that no longer hold the boot screen | §5.26, §5.27 | K |
| Editor | Named commands and scripts, undo across documents, a crash journal, a zone made from nothing, panes for every document kind | §3.10, §5.28 | T |
| Artist's pipeline | The Blender add-on, `check` and `new-character`, variants, authored levels, FBX and BVH motion | §5.27, [blender-addon.md](blender-addon.md) | C |
| World's look | Terrain, screen-space reflections, impostors and far land, photo mode, the wardrobe, new menus | §5.12, §5.17, §5.21 | W |
| Animation and traversal | Animation graph documents version 2, feet that fit, mantling, climbing, gliding, grappling and swimming, ragdolls, eyes and faces | §5.13, §5.14, §5.22 | A |
| Audio | A mix with ducks and snapshots, rooms, voice priorities, streamed sounds, segmented music, voice languages | §5.15 | U |
| Foliage | Placement rules cooked to a field of instances, a grass ring, tree levels and shadow proxies, generated plants | §5.12, §5.21 | G |
| Water | Ocean, shore, rivers and falls, under water, caustics, floating props, rain and wading rings | §5.12, §5.21 | H |
| Weather | One wind, scheduled weather by region, precipitation, lightning, wetness and frost | §5.21 | Y |
| Environment effects | Fog volumes, froxel fog, caves, eye adaptation, beams, sky effects, snow, sand and ice | §5.12, §5.21 | V |
| Particles | Effect libraries as assets, painted sheets, events, ribbons, mesh particles, stateless GPU particles, lights, 24 presets | §5.16 | N |

## What M7 builds on

### Crates

At v0.3.0, 66 packages in the workspace: 51 in `crates/`, four in `game/`, nine in `tools/`, the sandbox and `xtask`. [xtask/layers.toml](../xtask/layers.toml) places each, and `cargo xtask check-layers` enforces it. Formats that used to sit in `sapphire_assets` for skeletons, clips, rigs and graphs are in `sapphire_pose_formats`, and what plays them on a body is in `sapphire_body_pose`.

### Versions

Read from the code on 2026-12-28. A raised version moves its kind's packs, so the plan's reserved numbers have to stay above these.

| Format | Version | Defined in |
|---|---|---|
| Asset kinds | 1 to 42, `Ambience` the last; `Rig` is 4, `TerrainLayers` 39, and 43 is the next free number | [kind.rs](../crates/sapphire_assets/src/kind.rs) |
| Cooked mesh | 19 | [mesh/mod.rs](../crates/sapphire_assets/src/mesh/mod.rs) |
| Cooked material | 20 | [material/mod.rs](../crates/sapphire_assets/src/material/mod.rs) |
| Cooked zone | 33, its simulation half 5; the document is 2 | [cooked.rs](../crates/sapphire_zone/src/cooked.rs), [document.rs](../crates/sapphire_zone/src/document.rs) |
| Foliage | 8 cooked; the document is 5 | [foliage.rs](../crates/sapphire_zone/src/foliage.rs) |
| Water mesh | 5 | [water/drawn.rs](../crates/sapphire_zone/src/water/drawn.rs) |
| Terrain layers | 5 cooked | [terrain.rs](../crates/sapphire_zone/src/terrain.rs) |
| Terrain tile | 2 cooked; the source file is 1 | [terrain/tile.rs](../crates/sapphire_zone/src/terrain/tile.rs) |
| Skeleton, clip, rig | 1, 2, 2 | [skeleton.rs](../crates/sapphire_pose_formats/src/skeleton.rs), [clip.rs](../crates/sapphire_pose_formats/src/clip.rs), [rig.rs](../crates/sapphire_pose_formats/src/rig.rs) |
| Animation graph | 8 cooked; the document is 2 | [program.rs](../crates/sapphire_pose_formats/src/graph/v2/program.rs), [v2.rs](../crates/sapphire_pose_formats/src/graph/v2.rs) |
| Move set, enemy, playable kind | 12, 2, 4, all cooked | [set.rs](../crates/sapphire_moves/src/set.rs), [enemy.rs](../crates/sapphire_moves/src/enemy.rs), [playable.rs](../crates/sapphire_moves/src/playable.rs) |
| Timeline, dialogue | 4 and 4 cooked; the documents are 4 and 2 | `cooked.rs` and `document.rs` in [sapphire_timeline](../crates/sapphire_timeline/src/) and [sapphire_dialogue](../crates/sapphire_dialogue/src/) |
| Effects library, mix, sound cue | 5, 4, 4 | [document.rs](../crates/sapphire_vfx/src/document.rs), [mix.rs](../crates/sapphire_assets/src/mix.rs), [cue.rs](../crates/sapphire_assets/src/cue.rs) |
| Pack (`PACK_VERSION`) | 6 | [pack/mod.rs](../crates/sapphire_assets/src/pack/mod.rs) |
| Release manifest | 2 | [manifest/mod.rs](../crates/sapphire_assets/src/manifest/mod.rs) |
| Live link (`PROTOCOL_VERSION`) | 10 | [protocol.rs](../crates/sapphire_livelink/src/protocol.rs) |
| Replay file | 5; formats 1 to 4 still read | [replay/file.rs](../crates/sapphire_gameplay/src/replay/file.rs) |
| Input layout | 1 | [actions.rs](../crates/sapphire_simulation/src/actions.rs) |
| Checksum layout | 10, or 11 for a run with an assist setting that isn't the default | [checksum.rs](../crates/sapphire_simulation/src/checksum.rs) |
| Save slot (`slot::FORMAT`) | 1 | [slot.rs](../crates/sapphire_save/src/slot.rs) |
| Progress in a save | 2 | [progress.rs](../game/game_flow/src/progress.rs) |
| Player's settings | 4 | [settings.rs](../game/game_ui/src/menus/settings.rs) |

The repository holds 52 replays and 742 golden scenes.

### The benchmark and its machine

- **`bench/`** ([bench/README.md](../bench/README.md)) holds the generated district, the nature zone, the cast and the probes ([probes.ron](../bench/probes.ron)). `cargo xtask bench-content` cooks it, and `cargo xtask bench-scale` runs and judges the timed batch.
- **The reference machine is one Mac Studio (Apple M5 Max),** since 2026-12-09. M6's lines were set on a MacBook (Apple M5), so each is judged through its factor in [bench/reference.ron](../bench/reference.ron) (spec §3.11). Neither is one of §3.1's reference devices.
- **A round can be void:** the display's 60 Hz beat locks onto the GPU's clock. "Before anything" in [m6-exit-run.md](m6-exit-run.md#before-anything) has the rule and how to prepare the machine.
- **`cargo xtask counts`** holds 26 walks' counts row by row, and moves when a draw, a cull, a level or a texture's size does.

### The draw path

- The CPU builds the draws. Every view culls, sorts and draws runs of equal neighbours as one call (spec §5.12). There is no render thread and no GPU-driven culling.
- What differs by tier is data in [tiers.ron](../crates/sapphire_render/tiers.ron): four tiers, their ladders, shadows, water, terrain, weather and particle caps.
- Every pipeline goes through `PipelineBuilds`, is declared before a zone needs it and joins the warm-up. On an Adreno 6xx GPU they are created one at a time.
- Dynamic resolution starts on for phones and off for desktops. A phone lowers its picture only for frames the GPU makes late, and tries it again later.

### Memory and streaming

- Each tier has a texture pool: 2,560 MiB on both desktop tiers, 600 on Mobile-High, 400 on Mobile-Low.
- The streamer plans texture levels from what the views read (spec §5.10, §5.12). **It runs in the sandbox only.** The game draws whole textures, since nothing in `game/` turns streaming on.
- Captures and goldens always draw whole textures.

### Characters

- Three playable kinds (the heroine, Aster and Wren), found by ID as documents, and enemies the same way.
- Graphs run twice: for the picture, and for the few bodies the fixed step binds. The cook compiles every graph for the fixed step (spec §5.13).
- At v0.3.0 collision and character movement ran on `parry3d` through `sapphire_physics`, and ragdolls and cloth on our own solvers. Collision and ragdolls run on Jolt since ([ADR 0005](adr/0005-jolt-physics-core.md)).

### Tools and CI

- The editor, the pipeline, live link, the Blender add-on and the figure, motion and sound generators ([getting-started.md](getting-started.md)).
- Three backends compare goldens on every pull request: Metal, lavapipe and WARP. The last two are software and time nothing.
- A replay's checksum that moves costs two CI rounds, since no machine here runs x86-64.

## The exit tests

The last verdict on each, with the commit it was read at. [m6-exit-run.md](m6-exit-run.md) has the procedure, the figures and the addendum. Milliseconds are the Mac Studio's at p95, against the line carried to it by its factor. **No exit test was timed after a2f33b9ec (2026-12-23), so no figure in this table is of the code 0.3.0 ships:** the bug audit's #859 to #896 came later. Four of the commits named, 60bb83213, 528f1b474, b15d1d324 and a2f33b9ec, were the timing machine's own and aren't in this repository: lines 77 and 78 landed as 08a724504 and 0d3897b42.

| Test | Verdict | Read at |
|---|---|---|
| 1. The measurement judges the work | Met | 3731a8f1a |
| 2. Desktop-High's district fight holds with headroom | Met: 3.338 and 3.539 ms against 3.556 | 3c48a7fb6 |
| 3. The fight that ships is measured, and holds | Met: 3.702 ms against 3.918 on Desktop-High | 3731a8f1a |
| 4. The CPU tails sit under their rows | Met on the timed rows | 528f1b474 |
| 5. The phones' frames fall | Met on this Mac: 1.399 and 1.149 ms at p50 against 1.411 and 1.232; the phone session is owed | 3c48a7fb6 |
| 6. The look holds | **Not met as written:** every golden is inside its gate, but 98 Metal scenes moved with no row naming the change. They were traced to nine packages afterwards, and the test wasn't read again | The final run, 5443519e1 against v0.2.0 |
| 7. No hitches and no pipeline growth | Met on this Mac, a cold boot on every tier under its line; the Simulator's is owed | 60bb83213, 4bd4d85f1 |
| 8. Patches stop holding the boot screen | Met: 0.115 and 0.112 s against 0.176 | K2d's head, 2026-12-22 |
| 9. A zone is built and previewed in the editor | Met on the timed rows; nobody has done it at the window | 8919d020c, with T12b and T12d |
| 10. An authored character reaches the screen | Met on the desktop; the Simulator's half wasn't timed | 43dee61e0 |
| 11. The world's look holds its rows | **Not met on Desktop-High:** about 30% over at the median, 44% on the forest walk (4.912 ms against 3.402); only the coast walk meets its line. The other three tiers' frames met. On Mobile-High one probe, `night-lamps`, adds 0.038 ms against 0.017 | 3731a8f1a; `night-lamps` at 3c48a7fb6 |
| 12. Motion, traversal, reactions and faces | Met on the timed rows | 3c48a7fb6 |
| 13. The mix, and a line in a second language | Met on the timed rows; nobody has listened | 3c48a7fb6 |
| 14. Effects at scale | Met on the timed rows | 3731a8f1a; the phones' fights at 3c48a7fb6 |
| 15. A day of weather | **Not met on Desktop-High:** the storm adds 0.238 ms against 0.233, the snowy night 0.352 on its worst round (about 0.30 over six) against 0.279. The other tiers met their lines where judged | a2f33b9ec |

## What was settled from M6's handoff

[m6-handoff.md](m6-handoff.md#everything-deferred)'s "Everything deferred" is M6's record. These parts of it are done, so don't pick them up from there:

- **Packs have a size cap:** parts of at most 128 MiB (K2). The booted game takes updates again (K2c, K2d), and a small patch no longer holds the boot screen.
- **Raising a texture** is staged on an IO worker, so it no longer costs the frame its copy (J4).
- **Void rounds** are judged by how unlikely their lock is, and no longer by a fixed figure (B0).
- **The crowd at a cell's edge** has hysteresis, and `bench-scale device` no longer loses a launch on the emulator (X4).
- **Binding a painted map** has a command, `new-character --bind` (C17), and the figure generator's maps no longer bleed at coarse levels (K4).
- **MetalFX was tried and killed:** outlines trail in motion (W17a). It stays as an arm for development.
- **From M5's waiting list, built:** screen-space reflections, froxel fog, GPU particles, water, terrain, traversal, ragdolls and FBX motion.
- **From the recipes' Rust steps:** a kind with its own weapon keeps it after a lost device, and a sprite can bend the picture by data alone (N13).

What wasn't settled is in [the carryover](m7/designs/m7-m6-carryover.md).

## Decisions the maintainer can overturn

Each was made to close M6, and each can be turned back.

- **Exit test 11's cuts on Desktop-High were not taken,** since each costs the look: render scale 0.85, the far cascades at 1024, fewer shadow casters, the grass ring at 45 m ([m6-handoff.md](m6-handoff.md#kill-lines-m6-ends-over-and-the-steps-held)).
- **Three tier steps were taken in `tiers.ron`,** each a part of a feature: ground under a roof darkens in the rain too on the three upper tiers (W24b), Mobile-Low's terrain takes no lamp light (W13e), and Mobile-High's water draws without the bank's copy (H8c).
- **Arms that are built and off:** the baked storm deck (`deck: Baked`, Y4b), grass levels (`--grass-levels`, G11c), the streak table (`--sheet-streaks table`, Y5e), the cover's lattice window (`--cover-lattice window`, V5e; on for Mobile-High) and the snow press's rectangle (`--press-refill rect`, V8d). The last would take about 0.05 ms off the snowy night on Desktop-High.
- **No Metal golden was taken again for exit test 6.** The scenes pass their gates as they are.
- **G4f was killed** because it wasn't exact: 22 nature scenes moved by a few codes, the cause not found. Its row in [m6-plan.md](m6-plan.md) says what to check first.
- **From the audit:** a gamepad or keyboard still can't skip a cutscene, as which button is a design choice (#884). A jump is refused while the stick is held into a pit's faces, by design (#886). `platform/ios/PrivacyInfo.xcprivacy` may need reason 85F4.1, now that the title shows how much space to free (#896): decide before an iOS submission.
- **M5's calls still stand:** Metal's pass rows are read by a stated deviation, an arrival waits at most 300 updates, and the 30-frame rule is judged on paced runs only ([m6-handoff.md](m6-handoff.md#decisions-taken-in-m5-that-the-maintainer-can-overturn)).

## Budget rows and gates the code doesn't meet as written

- **Gate 5 runs nowhere** (spec §9): there is no nightly device run.
- **The phones' active enemies row is 6** (spec §3.4), and the benchmark's fights field 12 on every tier.
- **The screen effects have no share of their own** in the GPU table (spec §3.3).
- **The GPU frame column is a budget and not a deadline on a desktop,** where dynamic resolution starts off (spec §3.1).
- **Lines M6 ended over,** each with the next step held for it: foliage's weather, the froxel fog, the wet rim, the land past the edge, the cover, Mobile-High's meadow, the caustics and the falls against their translated lines, and the far trees ([m6-handoff.md](m6-handoff.md#kill-lines-m6-ends-over-and-the-steps-held)).
- **Screen-space reflections were never timed against their 0.6 ms kill line** on Desktop-High (W10). The probes `ssr`, `ssr-lake` and `ssr-coast` are ready in `bench/probes.ron`, each with and without `--ssr off`.

## How M7 starts

[m7-plan.md's "M6 handoff"](m7/designs/m7-plan.md#m6-handoff) is the authority. In order:

1. **Resolve the tag.** The maintainer cuts `v0.3.0` on `main`. Work from that commit, clean.
2. **Run the inventory** against it, from `docs/m7`. It reads Git only, and gives no verdict:

   ```sh
   python3 -ISB designs/tools/m7_release_review.py --engine ../.. --since-line77 --since-line78
   ```

   A rehearsal on 2026-12-28, before the tag, showed Mesh 19, Material 20, Zone 33, Foliage 8, WaterMesh 5, TerrainLayers 5 and live link 10, as the plan expects, with no reserved version taken. Live link's step from 9 to 10 is the only value that moved since line 77. Read the rows of A1, A8, A13, A15 and W12b in M6's plan again: they were edited since.
3. **Clear the inherited gates.**
   - *The frozen graphs' test (A5c)* passes in dev and in release since 4e9b7f709. It was run again in both profiles for this page: `cargo test -p sapphire_body_pose --locked`, then with `--release`; the test is `every_frozen_graph_plays_what_version_1_played`. Both passed on the tag on 2026-12-28, and so did the probe of [version 8's archives](m7/designs/tools/graph_v2/README.md#at-the-tag).
   - *W10* needs its Desktop-High timing (above). It is deferred, and nothing retires or replaces W10 before it. *W11's* mirror on Mobile-High is looked at on its own.
   - *N8b and N9* stand in for N14, which was killed unbuilt, and need qualifying on matching workloads. That is deferred to VX0's comparison.
   - *Exit tests 6, 11 and 15* are accepted as M6's debt, and the plan names who owns each.
4. **Time the tag. This is M7's first measuring job, and it is deferred:** on 2026-12-28 the maintainer put long timing work off until they are back at the timing machine. It stops no code from merging. It's owed because no benchmark timing was read on the code 0.3.0 ships. Run the exit tests' timed units on the Mac Studio by [m6-exit-run.md](m6-exit-run.md)'s procedure, exit tests 2, 3, 11 and 15 before the rest. Take W10's probes in the same sittings. Until then, don't compare a branch of M7 with a figure on this page.
5. **Write down the kill lines nobody judged.** 36 M6 packages have a kill line in milliseconds with no written verdict. The final run's raw report should hold their figures: read it before you time them again. It is on the timing machine, so this is deferred too. The carryover names them ([C101](m7/designs/m7-m6-carryover.md#c101)).
6. **Run the verifier.** `cargo --locked xtask --locked verify-m6-handoff --tag v0.3.0` holds the tag and your checkout to [`xtask/m6_0_3_0_contract.lock`](../xtask/m6_0_3_0_contract.lock): the versions above, a decision on each of the 46 inputs, and the gates of this list with what each deferred one stops. CI runs it on every pull request. Nothing of M7-A merges while it fails.
7. **Answer every row of the carryover:** accept its owner in M7, name another, or write "not in M7".
8. **Then D0,** [the physics decision and contracts](m7/designs/m7-plan.md#pkg-d0), and the packages after it.

**What's already decided:** Jolt becomes the core physics backend in M7, the maintainer's decision of 2026-12-27. It is package [D3](m7/designs/m7-plan.md#pkg-d3), designed in [D7](m7/designs/subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md). The first of it, collision and ragdolls on Jolt, came right after the tag ([what the branches found](m7/designs/m7-optimization.md#jolt-branches)), and D1 to D4 stay open. The replays are recorded again twice: with the collision, which is done, and once more with the rest of D3, after the old and new traces are kept ([replay compatibility](m7/designs/m7-plan.md#replay-compatibility)).

## Checks only a device, a store or a person can make

- **Phones.** One Android phone, a Galaxy S10e (Snapdragon 855, Android 12), has run the game, all 742 golden scenes and all 866 GPU tests (#895), and all 52 replays reach their checksums on it. Text in older documents that says nothing has run on a phone is out of date. Still owed: the full phone session (`cargo xtask phone-session`), a phone at or above Mobile-Low's floor (a Snapdragon 865), and any iPhone.
- **Desktops.** No discrete GPU, Windows or Linux PC, or Steam Deck has run the game.
- **People.** Nobody has playtested any of it, played the audit's changes to movement (#886), worked at the editor's window, or listened to the mix. An artist, an animator, a sound designer, a level designer, voice actors and a reader of Japanese are each owed a session. [playtest.md](playtest.md) says how to run one with players.
- **Stores.** The identity, the release keys and the patch host are placeholders, and no store has seen a build. [m5-handoff.md](m5-handoff.md#before-a-first-upload) has what to do before a first upload, and [m6-handoff.md](m6-handoff.md#stores-and-the-first-upload) what M5 and M6 added.
- **The full lists** are [m6-handoff.md](m6-handoff.md#device-checks-still-owed)'s "Device checks still owed" and [m6-exit-run.md](m6-exit-run.md#what-stays-owed)'s "What stays owed". The carryover has their owners.

## Known limits and risks

- **Feel is unknown.** Six milestones of combat and movement have been judged by replays, tests and captures. A bad answer from a playtest may reach into the controller M7 is about to replace, so play it before D3 if you can.
- **The phone misses its frame at full resolution.** The Galaxy S10e draws the ward's first view at 24 fps at Mobile-Low, whose cap is 30, and at 27 to 30 with dynamic resolution on, at 0.75 of the tier's scale. It is older than the tier's floor.
- **The Adreno findings come from one phone.** Its driver had five faults in its shader compiler and one in building pipelines on several threads. Tests refuse the three shader forms that a test can see, and the one-at-a-time rule covers every Adreno 6xx by caution. New shaders in M7 need a run on such a phone.
- **Every timed figure is a Mac's.** Both Macs are far faster than either phone tier's reference device.
- **The benchmark flatters.** Generated shapes and textures lack an artist's overdraw and variety, so a real zone will cost more.
- **The stock arena's simulated bodies read their animation from packs,** and a patch that changes it is refused: by the release tool, the updater and the installer. Nothing tests yet that the release tool's list of it is all that the arena binds ([C042](m7/designs/m7-m6-carryover.md#c042)).
- **Cooks differ across architectures** in textures, so where a release is cooked decides what a patch moves.
- **A player's recording from before 0.3.0** may play differently or be refused.
- **The fight's flashes and the ultimate's sit at the limit** of WCAG 2.3.1, six transitions in the worst second. A flash added to either fails its test.
- **A shader edit can move pixels far from it** on Apple GPUs. An override constant is the exact switch, not a uniform branch.
