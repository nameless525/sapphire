# Changelog

Sapphire's releases. Each release is tagged `v<version>` on `main`, and its version is the workspace's (`[workspace.package]` in [Cargo.toml](Cargo.toml)), which every package and app carries. Until 1.0, each milestone that lands is a minor release.

## [0.3.0] - 2026-12-28

Milestone M6, performance and production. It asks two questions. Can the engine hold its frame with headroom in the fight that ships, and say where each millisecond goes? And can a content team make a zone that looks, moves and sounds like the reference games without writing Rust? The performance work measures first and cuts what the measurement prices. The production work adds an editor, an artist's pipeline, and the nature, weather, effects, motion and sound a zone needs. It adds no level to the game: the Lantern Ward keeps its shape, with new menus, combat feedback and sound. A bug audit of the whole engine closed the milestone. [The M6 plan](docs/m6-plan.md) has every package's "As built" note, and [M7's plan](docs/m7/README.md) takes what M6 left open.

### Measurement
- The benchmark report judges valid rounds only, times passes alone on Metal, and judges each line through a factor measured between two Macs.
- A fight as it ships: the district's fight with combat effects, a cut-in, probes and daylight, on every tier.
- A generated nature zone beside the district, with forest, coast, river, cave and frozen pond, for the benchmark only.
- Committed probes that price one feature against another, and a scale lane of 24 counted walks, some on every pull request.
- `cargo xtask phone-session` takes a phone's readings in one command and says what each decides. It has run on the simulators, not yet on a phone.

### Performance
- On a Mac Studio, the fight that ships reads 3.70 ms of GPU frame at p95 on Desktop-High, against a line of 3.92. It first read 4.33.
- On Apple GPUs the desktop tiers' main pass reuses the prepass's depth. On every tier but Mobile-Low, characters draw once for both prepasses.
- Shadows: the key light is latched between steps, a held cascade's redraw is split over two frames on Desktop-High, and casters are culled to the receivers in view.
- A menu over the paused game holds the scene behind it instead of drawing it again.
- The benchmark's and the test arena's fights start over off the frame, as the game's already did: about 7.5 ms on one frame before, about 0.02 now. Secondary motion's worst frames and texture streaming are under their rows on the Low tiers.
- A cold boot builds its pipelines in one batch, and was under 0.2.0's time on every tier when last timed.

### Cooking, packs and memory
- A pack over 128 MiB is cut into parts, so a patch rewrites only the parts it touches. A small patch to the benchmark's district holds the boot screen 0.12 s, where 0.2.0 took 1.62.
- Cooks report where their time goes (`--report`), cook on save (`--watch`), and skip what hasn't changed without opening it. With an empty cache, the repository's desktop content cooks in about 13 s on an Apple silicon Mac.
- Texture levels are lowered only when the pool needs the room.
- `cargo xtask test-parallel` runs the native test suites side by side.

### The editor
- Everything the window does is a named command: a palette lists them, and a script of them runs without a window. Bulk edits and checks can be Luau scripts.
- Undo across documents, a journal that recovers unsaved work after a crash, and a merge driver that merges documents by property.
- A zone made from nothing: place prefabs with snapping, and edit colliders, lights, probes, triggers, spawners, water, terrain, foliage and weather. The editor cooks and starts the game on the result.
- Panes for effects, the day and light rigs, materials, the sequencer, animation graphs and audio, a browser with thumbnails, and a list of problems.
- A zone's objects have stable IDs, and a zone can be split into layer files, so people can work on its parts apart.

### The content pipeline
- A Blender add-on paints material IDs and masks, checks a model against the rules and exports it.
- `sapphire_pipeline check` holds sources to their role's budget, and `new-character` sets up a character's documents from a model.
- Costume and skin variants as documents, ramps painted as images, authored levels of detail, and face maps an artist can judge.
- FBX motion is read in deterministic Rust, and BVH motion is imported, with planted feet kept through retargeting.

### The world's look
- Terrain in tiles, with layers, holes, collision and navigation.
- Screen-space reflections on the desktops, and characters mirrored in still water on Mobile-High.
- Tree impostors, far trees and land past the zone's edge.
- Photo mode with looks, hours and weather, which saves pictures, and a wardrobe that changes a character's look.
- Menus and the HUD in a new style, and combat feedback that tells a blow taken from a blow landed.

### Foliage and water
- Forests, grass and ground cover cooked from placement rules into a field of instances, with shadow proxies and grass that bends where someone walks.
- Trees and plants generated from species documents, hanging vines, and falling leaves and petals.
- Oceans with waves, shores and swash; lakes, rivers, rapids and falls; a view under water, caustics, ripples, wakes and floating props that collide.

### Weather and environment
- One wind for foliage, cloth, hair, rain and particles, and weather that is scheduled, blended and placed by region.
- Rain, snow, hail and sandstorms, kept out from under roofs; lightning, and storm skies that shade the ground.
- Wetness, snow, sand and ice that build up and go again, footprints and trenches, and ice that can be walked on.
- Fog volumes on every tier, lit volumetric fog on the desktops, dark caves with carried light, and eye adaptation.
- Light beams, moon shafts, flares, rainbows, halos, auroras, moon phases and cloud shadows, with motes and fireflies.

### Particles
- Effects as assets, with painted sheets, forces, collision, child effects, ribbons, beams, mesh particles and lights.
- A path with no state for many cheap particles, which every tier runs.
- Effects placed in the world with a budget of their own, apart from combat's, and a library of presets to start from.

### Animation and traversal
- Animation graphs are documents on a new version, with nested states, blend spaces, layers and live debugging.
- Feet keep up with the character's speed through walks, starts, stops and turns, and footsteps and prints follow the surface.
- Mantling, vaulting, climbing, gliding, grappling and swimming, all in the deterministic simulation.
- Defeated enemies fall as ragdolls and heavy blows knock them down, in presentation only. Hit reactions follow the blow's direction.
- Eyes that look and blink, expressions that change textures and colours, face lanes in timelines, and mouths that follow each language's sounds.

### Audio
- A mix document with ducking and snapshots, a limiter, profiles for speakers and portables, and a dynamic range setting.
- Voice priorities and virtual voices, layered cues with parameters, rooms with reverb, muffling behind walls, and ambience by hour and weather.
- Streamed sounds, and music in segments that change on the bar.
- Voice languages of their own, fetched from Settings, with recording scripts and imports for the voice files.
- An audio delay setting for Bluetooth, and captions that last as long as the line is heard.

### Platforms and patches
- The game has run on a physical phone for the first time: a Galaxy S10e on Android 12. The shaders keep clear of five faults in its driver's compiler, and pipelines are created one at a time on Adreno 6xx GPUs.
- Dynamic resolution starts on for phones, lowers the picture only for frames the GPU makes late, and wins the quality back.
- The title says how much space an update lacks. An interrupted, damaged or out-of-order download is tried again or refused.
- Every package carries the notices of the code it ships, which Settings shows offline.

### Fixes
The audit's repairs are in pull requests #859 to #896. Among them:
- **Progress and settings** survive full disks, network drives, damaged files, failed writes and a lost graphics device.
- **The editor** keeps unsaved work through crashes, renames and links, and its views follow the files on disk.
- **Movement:** characters no longer hang on edges, stay stuck in pits (a few rare shapes aside), or get thrown up faces too steep to stand on. Rays no longer slip through flat ground.
- **Fights and cutscenes** no longer hang or cut each other short, and restarts, waves and swaps start clean.
- **Input and menus:** held buttons don't stick through a focus loss, buttons have the right names, and text fits its widgets.
- **The picture:** stale caches, shadows and reflections, rain under roofs, jumping ripples and clouds, and clothes across cuts and swaps.
- **Sound:** music, voices and effects that ended early, drifted or played on.
- **Cooking and tools:** broken models are refused by name, caches are keyed by everything they're made from, and tests and CI jobs that couldn't fail now can.
- **Speed:** draw preparation, streaming, cloth contacts and cooking do less work for the same result.

### Upgrading from 0.2.0

- Cook your content again (`cargo xtask content`): the pack format is 6, and this build reads no older one.
- Ship a new app build. A 0.2.0 build refuses a 0.3.0 release's manifest, so no patch reaches it.
- Saves and settings carry over. A settings file from 0.2.0 keeps its dynamic resolution setting, so a phone that had it off stays off, where a new install starts with it on.
- Version 1 zone documents and older timelines are still read. Two older sources are refused, and the message says what to change: a `game.documents.ron` that names `effects` (an effects library is a cooked asset now, named by the cue table's `effect_library`), and a music score with `duck_db` (the mix's ducking rules do that now). If you changed the engine's `default_camera.ron` or `tiers.ron`, carry your changes into 0.3.0's copies.
- Live link needs the same version at both ends.
- The simulation, the pose formats and the scenarios have crates of their own: `sapphire_simulation`, `sapphire_pose_formats` and `sapphire_scenario`. `sapphire_gameplay` and `sapphire_assets` still re-export what moved.

### Known at release
- Three of M6's fifteen exit tests are not met in full, and the maintainer accepted that. [The exit run](docs/m6-exit-run.md) has every verdict, and [what M6 left to M7](docs/m7/designs/m7-m6-carryover.md) lists everything still open.
  - **Exit test 6, the look holds:** every golden image passes its limits. But 98 Metal scenes had moved a little inside them with no package naming the change when the final run read them. They were traced to nine packages afterwards; one later move has no name yet.
  - **Exit test 11, the world's look:** the nature zone's GPU frame is over its line on Desktop-High, by about 30% at the median of its units and 44% on the forest walk. The coast walk meets the line. So do the other three tiers at every unit judged, but for the cost of the lamps at night on Mobile-High. The cuts that are left would change the look.
  - **Exit test 15, a day of weather:** on Desktop-High the storm adds 0.235 and 0.238 ms over its two rounds against a line of 0.233, and the snowy night 0.352 and 0.261 against 0.279. The storm meets its line on the other tiers.
- No benchmark timing was read on the code this release ships: the newest is from 23 December, before #859 to #896 changed the renderer, the tiers and streaming. The timing run on the release's code is M7's first measuring job.
- Nobody has playtested the game, and that includes the audit's changes to movement. The replays and tests hold how it behaves, not how it feels.
- One phone has run the game, a Galaxy S10e, older than the slowest phone the Mobile tiers are meant for. It draws every golden scene, passes every GPU test and played for twenty minutes without a fault. But it misses 30 frames a second at full resolution, with 24 to 28. With dynamic resolution, on by default, it holds 27 to 30 at three quarters of the tier's scale. Its pipelines are built one at a time, so a first launch takes about half as long again to build them.
- The full phone session hasn't run, so no phone tier's budget is proved. The game has not run on an iPhone, a newer Android phone, a Steam Deck, a discrete GPU, or a Windows or Linux PC. CI covers Windows and Linux with software rasterizers.
- A player's recording from before this release may play differently or be refused. The repository's 52 replays reach their checksums.

### Known limitations
- Every benchmark figure here is one Mac's. An artist's zone will cost more than the generated ones.
- The Lantern Ward uses only part of this. The oceans, forests, terrain and storms are in the benchmark's generated zone, which never ships, and no level in the game has a wall to climb, an anchor or water to swim in.
- Texture streaming runs in the sandbox and the benchmark only: the game still draws whole textures.
- A lost graphics device can, rarely, freeze the game. wgpu 30.0.2 can deadlock when a texture is written on one thread while another frees a lost device's resources. It has been seen only with a test tool that destroys devices, and the fix belongs in wgpu.
- Nobody has worked in the editor's window yet. Its panes are proved by scripts, captures and tests.
- The figures, motion, voices and most sounds are generated or placeholders, and no Japanese reader has checked the text.
- The game's identity, release keys and patch host are still placeholders, and no store has seen a build.
- Not built: a shared cook cache, which needs a host; content outside plain git; the move to wgpu 31; and acquiring the window's frame late. MetalFX was tried and stays off, since its outlines trail in motion.

## [0.2.0] - 2026-11-17

Milestone M5, fidelity at scale. It asks whether the engine can hold the reference games' picture at their density on every tier: it builds a generated benchmark at the spec's content budgets, measures 0.1.0 on it, then builds what the measurement and the look ask for. It adds no game and tunes no fight; the Lantern Ward is as 0.1.0 left it. [The M5 plan](docs/m5-plan.md) has every package's "As built" note, and [the M6 handoff](docs/m6-handoff.md) what is deferred and owed.

### The benchmark
- `bench/` holds a generated district and cast as documents only, and `cargo xtask bench-content` cooks them into `target/`: never committed cooked, never shipped, and repeated byte for byte.
- The `budget` district: 8 × 8 cells of 32 m, 469 buildings of 40 variants, about 7,000 merged props, 518 lights, and textures at twice the desktop's pool. A cast at the spec's rows: heroes of 80,000 triangles and 200 joints, enemies of 8,000, and ambient figures.
- Counters for what each pass submits, the levels drawn, culling, instances, skinned vertices and the asset pools, and a baseline of 0.1.0 on the district in spec §3.8.
- A committed scenario and replay walk a party of three kinds up the district's avenue into a fight of twelve.
- `cargo xtask bench-scale` prepares, runs and judges the exit tests' walks, counted or timed, on this Mac and on the iOS Simulator and the Android emulator.

### Draws and culling
- A sorted draw list per view, and runs of equal draws as one instanced call, on every backend with one path.
- Culling in every view, exact against no culling.
- Levels of detail chosen by their cooked error in pixels, with hysteresis, for static meshes, zone cells (whose borders the cook locks) and characters a scene lets draw coarser; a level-of-detail bias as a rung of the thermal ladder.
- Shadow cascades kept while nothing in them moves, and a mesh pool that gives memory back under a trip's wipe.

### Memory and streaming
- Loads admitted against a cap on bytes decoded and waiting, and texture pools as budgets by tier.
- Textures cooked as a tail and one asset a level, raised and lowered in place, and a streamer that keeps each texture at the level the views need inside a hard pool.
- A hard texture pool, held by the asset server's own count, built so a surface newly in view reaches its level inside 30 frames; a zone's arrival holds its wipe until the first view's textures are at their plan, for 300 updates at most, and each wait is counted under what held it.
- The streamer's update makes the same decisions for less work: each texture's shape and its bytes from every top kept between passes, the lowering ranked only when the plan is over the pool, and passes that would do nothing skipped.
- Texture sizes capped per cook.
- Zones bring their own day, light rigs, probes, sky, wind, weather and fog, on opening and after a trip.

### The look
- Reflection probes baked per time of day and blended by the hour, and wet surfaces with puddles under a zone's weather.
- Effect meshes with scrolling patterns, erosion and flipbooks; distortion; ground decals for telegraphs and scorches.
- Depth of field from a timeline's focus keys, an effects pack (halftone, CRT, glitch, a flash and a desaturation that keeps characters in colour), and cut-ins.
- Dissolves, driven emission, per-region opacity and glass on characters; characters shadowing each other; cached spot-light shadows; light shafts; a denser sky.
- An edge-adaptive upscaler and sharpen for the phones, after FSR 1; merged character materials; character capsules binned by light cluster.

### Characters
- A playable kind is a document, with its own mesh, skeleton, graph, springs and weapon; a party of three kinds, and the party on the HUD.
- Animation evaluated in jobs, with levels by distance, and secondary motion's budget shared across characters.
- Chain cloth: XPBD links between a rig's neighbouring spring chains, authored per kind and solved per tier.
- Faces driven by timeline keys and conversation lines, and voiced conversations whose mouths follow curves cooked from each voice sound.
- Ambient characters who stand about a zone and walk its streets, sixty on the desktops and thirty on the phones, presentation only.

### Tools and CI
- Debug views for the level drawn, a texture's wanted and resident levels, culling, instanced runs and overdraw, and a counts panel against the spec's budgets.
- A scale lane that walks the small district's desktop tiers on lavapipe on every pull request and holds every count row, with lavapipe's few differences and their reasons beside the table, and keeps each walk's counts frame by frame, with the pipelines each mesh pass set.
- The cold boot's long frames traced, frame by frame: the stand no longer reads its zone's look on the frame's thread, and what is left is a frame waiting on its own GPU work while the warm-up compiles.
- When each frame's GPU work ended, on the GPU's clock, in the timed trace.
- The benchmark report's rules for Metal, which overlaps its passes: the prepasses and shadows judged as one row, a pass read on frames with no upload in flight, and a round with the display's 60 Hz lock void for its GPU rows; exit test 2 judged by each wait's frames and what held it, its 30 frames only on runs paced at the tier's rate, and failed by an arrival held to its bound; exit test 6 judged on the crowd's walk, with the held crowd shown.
- WARP's GPU tests in eight shards in CI.
- "How to add" recipes, with no Rust step, for a playable kind, cloth, a reflection probe, a zone's weather, ambient characters, a level-of-detail setting, a face track, a focus key, an effect mesh and a decal.

### Known at release
- Exit test 1 is not met on Desktop-High: the district fight's GPU frame read p95 12.03 ms against its 12.00 ms row on the final run's one valid round. Every other verdict the run judged passes. Some units on Desktop-High, Mobile-High and Mobile-Low have no valid round, because the display's 60 Hz lock voided each, so they are not judged. The maintainer finished M5 there; [the M6 handoff](docs/m6-handoff.md) carries both, and [the exit run](docs/m5-exit-run.md) has the verdicts.

### Known limitations
- Nobody has played anything yet, and nothing has run on a physical phone, a Steam Deck, or Windows or Linux hardware. Every figure at scale is this Mac's.
- The benchmark is generated, so it proves cost, not beauty: an artist's district will cost more.
- D7 (cooked visibility) and D11 (a GPU-driven spike) were cut, and a MetalFX spike waits on its crate. [The M6 handoff](docs/m6-handoff.md) lists the rest of what is deferred, with what would reopen each.

## [0.1.0] - 2026-11-13

The first release: milestones M0 to M4, from bring-up to ship readiness. The renderer, the content pipeline, combat, the world and the tools are all built. The game is the **Lantern Ward**, a slice from the title to its boss, in English and Japanese. It runs on macOS, the iOS Simulator and the Android emulator. Windows and Linux build, pass their tests and render the golden images in CI. [The M5 handoff](docs/m5-handoff.md) says what each milestone left owed.

### M0: Bring-up
- A workspace whose crate layers `cargo xtask check-layers` enforces. CI on three operating systems.
- `sapphire_platform` on SDL3 and `sapphire_rhi` on `wgpu` (Metal, Vulkan, DX12), on all five platforms.
- Tracy profiling, and crash reports with minidumps on desktop.

### M1: Data path
- Content: `bevy_ecs`, reflection and versioned serialization. An asset runtime that loads by ID from packs.
- The pipeline cooks glTF, VRM 1.0 and FBX per platform (BC7 or ASTC) through a content-hash cache.
- The renderer: a frame graph, compute skinning, forward lighting, shadows, ambient probes and AO, HDR, bloom, a diffusion glow and a custom grade.
- Anime character shading: authored ramps and ILM maps, SDF face shadows, layered eyes, hair highlights, depth-offset rims and stable inverted-hull outlines, under the character's own light rig.
- One time-of-day key that drives the sky, fog, ambient light, shadow tint, the character's light and the grade together.
- Iteration: hot reload, live link to any device, and the debug overlay.
- Golden images on Metal, Vulkan (lavapipe) and DX12 (WARP).

### M2: Combat slice
- Animation: our own runtime with inertialization, IK and spring bones.
- Physics, and a deterministic fixed 60 Hz simulation whose replays are checked tick by tick.
- The combat core: moves as data, hit windows, hitstop, perfect-dodge slow motion, cancels and party swaps.
- The camera director, enemy AI, and audio on `kira`.
- Visual effects and combat screen effects, with live tuning.
- Touch controls and the timeline editor.

### M3: World and tools
- Zones and their transitions, navigation, the sequencer, dialogue and subtitles.
- Luau scripting for encounters.
- The UI with its HUD and menus, saves with migrations, and localization in English and Japanese.
- The editor's document model with undo and play-in-editor.
- Content as documents: a new enemy, encounter, boss or cutscene needs no Rust.
- The Lantern Ward, from the title to the boss.

### M4: Ship readiness
- Pipelines warm off the frame, behind a boot screen, so a scripted playthrough draws with zero shader hitches.
- Signed releases that patch themselves by downloading only the blocks that changed.
- Four quality tiers, with dynamic resolution and a ladder that steps down under heat.
- Crash symbols, so a crash in a shipping build names its function, file and line.
- Accessibility settings: remapping, subtitles, reduced flashes and larger text.
- `cargo xtask package` builds store packages for all five platforms, nightly in CI.
- Playtest builds that bring sessions back as replays.

### Known limitations
- Nobody has played the game yet, and nothing has run on a physical phone, a Steam Deck, or Windows or Linux hardware.
- The game's identity is a placeholder (`com.example.sapphire.game` in [platform/identity.toml](platform/identity.toml)). The release keys and patch host in `platform/patch.toml` are the maintainer's to set. No store has seen a build.
- [The M5 handoff](docs/m5-handoff.md) and the spec's [milestones](docs/engine-spec.md#10-milestones) list what each exit test still needs from a device, an account or a person.

[0.3.0]: https://github.com/nameless525/sapphire/releases/tag/v0.3.0
[0.2.0]: https://github.com/nameless525/sapphire/releases/tag/v0.2.0
[0.1.0]: https://github.com/nameless525/sapphire/releases/tag/v0.1.0
