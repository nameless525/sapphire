# Architecture overview

A short map of how Sapphire fits together. It isn't the spec: each claim links to the spec section or the code that holds it, and those are what to read before changing anything. [AGENTS.md](../AGENTS.md) has the crate table, the gates and the glossary.

## Crate layers

Crates sit in layers ([spec §4.1](engine-spec.md#41-layer-map), [ADR 0001](adr/0001-crate-layering.md)). A crate depends only on lower layers, plus the same-layer edges [xtask/layers.toml](../xtask/layers.toml) lists under `[allow]`, and `cargo xtask check-layers` enforces it from `cargo metadata` ([xtask/src/layers.rs](../xtask/src/layers.rs)). It also keeps the crates in `[solvers]` from reaching each other, lists which workspace crates a crate with many may name, and holds how long the scene, its content and the renderer's main file may be. The diagram shows the layers and a few edges that explain the shape, not every dependency.

```mermaid
flowchart TB
    subgraph TOOLS["Tools (never shipped)"]
        pipeline[sapphire_pipeline]
        replay[sapphire_replay]
        testkit[sapphire_testkit]
        editor[sapphire_editor]
        link_cli[sapphire_livelink_cli]
        xtask[xtask]
    end
    subgraph APPS["Apps"]
        game_app[game_app]
        sandbox[sapphire_sandbox]
    end
    subgraph DEV["Dev-only (dev builds)"]
        debug[sapphire_debug]
        livelink[sapphire_livelink]
        hot[sapphire_hot_reload]
    end
    subgraph L6["L6 game"]
        game_flow[game_flow]
        game_combat[game_combat]
        game_ui[game_ui]
    end
    subgraph L5["L5 stage"]
        stage[sapphire_stage]
        controls[sapphire_controls]
        cues[sapphire_cues]
        interaction[sapphire_interaction]
    end
    subgraph L4["L4 framework"]
        gameplay[sapphire_gameplay]
        simulation[sapphire_simulation]
        world[sapphire_world]
        camera[sapphire_camera]
        ground[sapphire_ground]
        script[sapphire_script]
        ragdoll[sapphire_ragdoll]
        response[sapphire_response]
        save_patch["sapphire_save, sapphire_patch, sapphire_sequencer"]
    end
    subgraph L3["L3 subsystems"]
        render[sapphire_render]
        physics[sapphire_physics]
        anim[sapphire_anim]
        body_pose[sapphire_body_pose]
        solver[sapphire_contact_solver]
        others3["sapphire_tod, sapphire_audio, sapphire_vfx, sapphire_ui, sapphire_text, sapphire_input, sapphire_nav"]
    end
    subgraph L2["L2 services"]
        assets[sapphire_assets]
        rhi[sapphire_rhi]
        body[sapphire_body]
        contact[sapphire_contact]
        ecs[sapphire_ecs]
        look[sapphire_look]
        data2["plain data: moves, pose formats, colliders, zone, scenario, navmesh, timeline, dialogue, bytecode, strings"]
        jolt["sapphire_jolt_sys (Jolt Physics)"]
    end
    subgraph L1["L1 platform and system"]
        platform["sapphire_platform (SDL3)"]
        sys1["sapphire_jobs, sapphire_time, sapphire_crash"]
    end
    subgraph L0["L0 foundation"]
        core["sapphire_core, sapphire_math"]
    end

    game_app --> game_flow
    sandbox --> stage
    game_flow --> game_combat
    game_flow --> game_ui
    game_ui --> game_combat
    game_combat --> stage
    stage --> render
    stage --> world
    stage --> gameplay
    stage --> ragdoll
    stage --> interaction
    interaction --> solver
    solver --> contact
    contact --> body
    ragdoll --> body
    stage --> ground
    camera --> ground
    cues --> ground
    ground --> physics
    ragdoll --> physics
    ragdoll --> body_pose
    anim --> body_pose
    physics --> jolt
    game_combat --> cues
    controls --> gameplay
    gameplay --> simulation
    simulation --> physics
    render --> look
    render --> rhi
    pipeline --> assets
    assets --> body
    contact --> body
    interaction --> solver
    solver --> contact
    solver --> body
    pipeline --> look
    replay --> gameplay
    link_cli --> livelink
    editor --> livelink
    sandbox -. "dev feature" .-> debug
```

What the shape buys:

- **The renderer sees plain values** (rule R4, [spec §4.6](engine-spec.md#46-the-extract-boundary)). `sapphire_render` has no edge to gameplay, the world or time of day. They meet in `sapphire_look`'s plain types, which the renderer draws and time of day resolves into.
- **The simulation is headless.** The crates in `[simulation]` (gameplay, physics, moves, nav, timeline, script and their plain data) may never reach SDL, wgpu, the renderer, the world, animation, input or the platform, so a replay builds fast and runs with no window or GPU ([m2-plan.md](m2-plan.md) §3).
- **The pipeline links no renderer.** `[cooker]` forbids render, world, physics and the mixers in `sapphire_pipeline`'s tree, so a shader edit doesn't rebuild the cooker and a cook reads only plain cooked formats ([spec §4.1's A8 note](engine-spec.md#41-layer-map)).
- **Dev tools enter only through apps.** Dev-only crates (the overlay, hot reload, live link, the playtest recorder) are reached through an app's `dev` or `playtest` feature, so a store build can't link them (rule R8, [spec §1.4](engine-spec.md#14-engine-rules-enforced-in-review-and-ci)).
- **Solvers never see each other** ([ADR 0006](adr/0006-how-subsystems-join.md)). A crate that solves one thing takes plain data and gives plain data, and what needs two of them sits above both. `check-layers` refuses any path between two crates in `[solvers]`. `sapphire_ragdoll`, `sapphire_response` and `sapphire_contact_solver` are there so far.
- **Presentation asks one ground.** Feet, ragdolls, the camera, footsteps, floaters and sound ask `sapphire_ground`, which the scene owns, and each question says what it's for. The simulation asks its own world, and `check-layers` keeps it and the solvers from this one.
- **Nothing depends on a tool** (rule R1). Tools run each other as processes: xtask runs the pipeline, the replay runner and the testkit.

## A frame

[Spec §4.2](engine-spec.md#42-frame-lifecycle) is the design; [§4.3](engine-spec.md#43-threading) the threads; [§4.5](engine-spec.md#45-clock-domains) the clocks.

```mermaid
flowchart LR
    A["SDL main callbacks<br/>sapphire_platform::App"] --> B["Input snapshot<br/>sapphire_input, sapphire_controls"]
    B --> C["0 to 4 fixed 60 Hz steps<br/>sapphire_time::FixedStepDriver"]
    C --> D["Presentation, interpolated by alpha<br/>animation, camera director, VFX, cues"]
    D --> E["Extract: FramePacket<br/>plain data"]
    E --> F["Renderer::prepare<br/>apply the packet's deltas"]
    F --> G["Renderer::record<br/>passes into a FrameGraph"]
    G --> H["GraphExecutor<br/>one submit, present"]
```

1. **Entry.** SDL's main callbacks drive the app on every platform: an app implements `sapphire_platform::App` ([ADR 0002](adr/0002-platform-entry-and-packaging.md), [crates/sapphire_platform/src/lib.rs](../crates/sapphire_platform/src/lib.rs)). On iOS (a display link) and Android (the choreographer) the engine paces frames to the display itself ([ADR 0003](adr/0003-ios-frame-pacing.md), [ADR 0004](adr/0004-android-frame-pacing.md)).
2. **Fixed steps.** An accumulator turns frame time into 0 to 4 steps at 60 Hz ([crates/sapphire_time/src/lib.rs](../crates/sapphire_time/src/lib.rs)). Time is integer ticks and sub-ticks; each entity reads its owner's clock, which carries hitstop and slow motion.
3. **The stage steps.** A `sapphire_stage::Stage` holds a GPU, cooked content and a `Scene` (the ECS world and its fixed-step systems) ([crates/sapphire_stage/src/lib.rs](../crates/sapphire_stage/src/lib.rs)). What plays on it is the caller's `SceneShow` ([crates/sapphire_stage/src/show.rs](../crates/sapphire_stage/src/show.rs)): the game's `GameShow` (`game_flow`), or a fight (`game_combat::fight::Fight`), which steps the headless `sapphire_gameplay::Simulation` once per fixed step.
4. **Presentation** runs at the frame rate between the last two steps: poses, secondary motion, the camera director, effects, and the cues the step queued, each on its owner's clock.
5. **Extract.** Systems write the frame's `FramePacket`: views, instance deltas, poses, lights, characters' resolved lighting, the resolved look, post values, UI quads, debug lines. It's the only sync point between simulation and rendering, reused from a ring of three ([spec §4.6](engine-spec.md#46-the-extract-boundary)).
6. **Render.** `Renderer::prepare` applies the packet to the persistent GPU scene, `Renderer::record` adds the frame's passes to a `FrameGraph`, and the app runs the graph, which culls unread passes, pools transient textures, records in parallel and submits once ([crates/sapphire_render/src/lib.rs](../crates/sapphire_render/src/lib.rs), [graph.rs](../crates/sapphire_render/src/graph.rs), [spec §5.12](engine-spec.md#512-sapphire_render-l3)).

**Threads** ([spec §4.3](engine-spec.md#43-threading)): the main thread (SDL), one worker pool shared by `bevy_ecs` and the engine (`sapphire_jobs`), a warm-up pool that builds pipelines no frame waits on, an IO thread, the audio backend's callback, and, in a desktop build with crash capture (development and named QA builds of the game), a separate crash-monitor process.

**Quality** ([spec §3.1](engine-spec.md#31-tiers)): the device picks a tier from [tiers.ron](../crates/sapphire_render/tiers.ron), capped per GPU family by [gpus.ron](../crates/sapphire_render/gpus.ron). Dynamic resolution moves the render scale down to the tier's floor, and a ladder of rungs sheds work in place when the device runs hot.

### Where M7 takes the frame

Of this the rules `check-layers` holds are built, the contact solver, the groups and the stage's frame around them, and the two crates of plain data that the rest stands on: `sapphire_body` (L2, what a body is: its segments' and anchors' ids, sizes, masses and limits, and the way from joints to segments and back) and `sapphire_contact` (L2, what touches what). [ADR 0006](adr/0006-how-subsystems-join.md) has the design and its order of work. M7 has characters that touch, so one module, `sapphire_stage::bodies`, holds the order for everyone: list who's there, settle who joins or leaves a group, pose, solve each group, finish (springs, palette), and only then read the final pose for footsteps, blades and trails. A character in no group is one job from start to finish. A group is one job more, which solves it and finishes its members. So far timelines' holds, people who greet the player and two scenes to look at (`--graph handshake` and `--graph embrace`) use one. Three crates arrive with it, and two are begun:

| Crate | Layer | Will hold |
|---|---|---|
| `sapphire_contact_solver` | L3 | From contacts to poses. Built so far: contacts, joint limits, what keeps bodies out of each other and of obstacles, going on from the last tick's pose, and lanes |
| `sapphire_response` | L4 | How a body in contact answers a push, on the physics crate. Built so far: whoever is struck gives way and comes back, and so does whoever holds them or is held by them |
| `sapphire_interaction` | L5 | Groups: who's in one, its clock, its order and its events. The only crate that knows both solvers. Built so far: members, clock, contacts, judging, events, poses that never jump, a blow for whoever is struck and whoever they hold, and one more solve that closes again what it opens |

## The content pipeline

[Spec §5.27](engine-spec.md#527-sapphire_pipeline-tools) is the pipeline, [§5.10](engine-spec.md#510-sapphire_assets-l2) the runtime side.

```mermaid
flowchart LR
    S["content/<br/>sources + .meta sidecars"] --> X["cargo xtask content<br/>(--cook desktop | mobile | editor)"]
    X --> P["sapphire_pipeline cook<br/>import, bake, cook"]
    P <--> K[("target/content/cache<br/>content-hash cache")]
    P --> L["target/content/loose/&lt;cook&gt;/<br/>cooked files"]
    L --> Q["packer<br/>shared.spack, zone packs,<br/>release.smanifest"]
    Q --> T["target/content/&lt;cook&gt;/"]
    T --> R["sapphire_assets::AssetServer<br/>mount packs, load by AssetId"]
```

- **Sources and sidecars.** Everything under `content/` is a source: glTF, FBX and VRM models, images, sounds, fonts, and RON documents (moves, enemies, zones, encounters, scenarios, timelines, dialogues, screens, the game's flow). Each has a `.meta` sidecar holding its asset ID (a GUID) and importer settings ([crates/sapphire_assets/src/lib.rs](../crates/sapphire_assets/src/lib.rs)). Documents name each other by ID or by path under `content/`.
- **Cooking.** `cargo xtask content` builds the pipeline in the `tools` profile and runs its `cook` ([xtask/src/content.rs](../xtask/src/content.rs)). Only assets whose inputs changed cook again. Cooks are per platform: `desktop`, `mobile` (ASTC textures, lighter meshes) and `editor` (the desktop cook plus what only the editor reads). With `--locked`, as CI runs it, a source without a committed sidecar fails the cook.
- **The benchmark's content** is generated, not committed: [bench/](../bench/README.md) holds documents only, and `cargo xtask bench-content --preset ci|budget|double` writes the sources they describe, with their sidecars, into `target/bench/<preset>/sources/` (the phones' into `sources-mobile/`, their cells carrying fewer materials) and cooks them there by the same route ([tools/sapphire_pipeline/src/bench.rs](../tools/sapphire_pipeline/src/bench.rs)). Procedural textures (`.ptex.ron`) are rasterized at cook, so a 2K texture set costs a few lines in git. Nothing under `target/bench/` ships.
- **Packs.** Cooked files are packed into `.spack` files, a `shared` pack and one per zone (a pack over 128 MiB in parts, so a patch rewrites only the parts it touches), with a release manifest that a shipping build checks before it mounts a pack ([tools/sapphire_pipeline/src/pack.rs](../tools/sapphire_pipeline/src/pack.rs)).
- **Runtime.** `sapphire_assets` mounts packs and loads assets by ID: a mount reads a pack's header and table, each asset is one ranged read of its blocks, decoded into an aligned buffer and read in place (rkyv archives in `sapphire_serialize`'s envelope). Packs aren't memory-mapped ([engine-spec.md](engine-spec.md) §5.1, "File system"). No runtime code names a file path (rule R5). Dev builds swap assets live through hot reload or live link.
- **Reproducible.** A cook gives the same bytes on every machine of one architecture; x86-64 and AArch64 differ only in textures, their levels and the assets that hold their encoded bytes (effect sheets, a terrain's layer table). CI's Cooks agree jobs compare the cooks of Linux, Windows and macOS. The cooker's [clippy.toml](../tools/sapphire_pipeline/clippy.toml) bans `std`'s transcendentals in favour of `sapphire_math::det`.
- **Patches.** A later release carries only what the simulation doesn't read: `sapphire_patch` fetches missing blocks by hash and installs beside the current release ([m4-plan.md](m4-plan.md) §3, [how-to-add.md "A patch"](how-to-add.md#a-patch)).

## Determinism and replays

`sapphire_simulation` builds without the game content tree. `sapphire_gameplay` re-exports it and adds the arena, named scenarios and replays. Its build script owns the project registry.

The simulation gives one checksum for one set of inputs, per architecture ([spec §5.22](engine-spec.md#522-sapphire_gameplay-l4), [crates/sapphire_simulation/src/lib.rs](../crates/sapphire_simulation/src/lib.rs)).

- **Inputs are plain data.** A tick's input is `TickActions`, with a stable byte layout. Live input maps to it through `sapphire_controls`; a replay stores it.
- **What keeps it deterministic:** owner clocks in integer ticks, never the OS clock; `sapphire_math::det` for transcendental math; a seeded `SimRng`; actors walked in `ActorId` order; no `HashMap` or `RandomState`; side effects through fixed queues. Each simulation crate's `clippy.toml` bans the alternatives ([crates/sapphire_gameplay/clippy.toml](../crates/sapphire_gameplay/clippy.toml), [conventions.md](conventions.md)). Luau is built with `-ffp-contract=off` ([.cargo/config.toml](../.cargo/config.toml)).
- **No heap in a step** (rule R6, gate 4). The replay runner installs a counting allocator and fails any step that allocates, naming the tick.
- **Checksums** hash floats by their bits, in ID order, with the tick, the clocks and the RNG. `tests/replays/checksums.aarch64.txt` and `checksums.x86_64.txt` hold what each replay must reach; Linux and Windows share the x86-64 file, which is what proves they agree.
- **Tables.** Each replay stores the `tables_hash` of what it ran on: moves, navmeshes, timelines, scripts, tuning. Those cooked tables must be byte-identical on every OS, since one file holds one hash.
- **A replay** is a scenario (`content/scenarios/*.scenario.ron`) plus an inputs document (`content/inputs/*.inputs.ron`), recorded with `cargo xtask replay --record` into `tests/replays/<name>.sreplay`. `cargo xtask replay` plays every one with no GPU ([tools/sapphire_replay](../tools/sapphire_replay/src/main.rs), [development-iteration.md "Replays"](development-iteration.md#replays)).
- **Outside the checksum:** the camera director, the sequencer's presentation half, cues' effects, sound, and every player setting but the two a step reads (auto-target strength and the timing assist, recorded as replay commands).

## The test pyramid

| Layer | What runs | What it catches | Where |
|---|---|---|---|
| Unit and integration tests | `cargo test --workspace` (`cargo test-fast` locally); GPU or window tests are `#[ignore]`d | Logic, formats, document checks, layering and scan tests | CI Test on Linux, macOS, Windows |
| Replays | `cargo xtask replay` through `sapphire_replay`, no GPU | Any change to simulated state; a step that allocates; OS or architecture divergence | CI Replays on three OSes |
| Golden images | `cargo xtask golden`: the sandbox's offscreen `--capture` per scene in [tests/golden/scenes.ron](../tests/golden/scenes.ron), compared by FLIP (mean, 99th percentile, worst 16×16 tile) | Visual regressions in the renderer, content, UI and the game's screens, per backend | CI Golden images on Metal (2 shards, the last drawing the mobile cook's scenes too), lavapipe (14 shards) and WARP (22 shards) |
| GPU tests | `cargo test -p sapphire_render --test gpu -- --ignored`, plus rhi, world, debug and the game's `dev` lib tests | Pass-level GPU behaviour measured from readbacks: cutouts, outlines, shadows, pipelines | CI GPU tests on lavapipe per PR; WARP on `main` and on a PR whose change against `main` touches what it tests (ci.yml's `pr-gates`) |
| App tests | The offscreen `dev` sandbox and `game_app` integration tests cover replays beside the renderer, live tuning, live link, the editor's viewport, `zero_hitches`, `declares_every_setting`, `follows_the_ladder` and zone trips | First-use pipeline builds, hitches, the game's flow, tiers and settings, dev tooling | CI App tests on lavapipe, eleven lanes plus the selected flash checks |
| Scale lane | `cargo xtask counts`: the benchmark's `ci` preset in 26 walks, one frame in seven drawn: the district at each tier's settings, dusk and night (8); the nature zone (M6 W1) down its rail and over all of it, at dusk on each tier (8); exit test 15's day and the fight with effects at their caps on Desktop-High and Mobile-Low (4); the nature zone's moonlit walk at night on each tier (4); and a yard of props on Desktop-High and Mobile-Low (2); its count rows held exactly to [tests/counts/district-ci.txt](../tests/counts/district-ci.txt) | What the district submits at scale: draws, instances, triangles, culling, levels, lights, pools, the load's pipelines | CI on every PR and push, a job a walk on lavapipe: seven walks (the district's four on the desktops, the nature zone's walk down its rail on both desktops, its moonlit walk on Desktop-High), and nightly an eighth, `nature-all-desktop-low-dusk` (each held to the table plus [lavapipe's differences](../tests/counts/district-ci-vulkan-lavapipe.txt)); [district images by zone](../bench/README.md) on every PR |
| Benches at scale | `cargo xtask bench-scale`: every run in [bench/scale.ron](../bench/scale.ron) on the `budget` district at each tier, in sittings, reported beside the spec's budgets and B4's baseline ([development-iteration.md](development-iteration.md#the-benches-at-scale)) | Time, memory, streaming and counts at the spec's scale, and what each package's on/off pair costs | By hand on a quiet machine, never in CI |
| Flash tests | `sapphire_testkit flashes` (a WCAG 2.3.1 analyser) over captured fights in default and reduced flashes | Screen effects that flash too much | CI nightly and on dispatch, every lane; on a PR whose change against `main` can reach a judged frame, the default setting's (ci.yml's `pr-gates`); two walks with a hand on the camera nightly and on dispatch alone (`nightly-hand-on-camera`) |
| Packages | `cargo xtask package` for all five platforms, with offline store checks; each desktop package draws its title | Packaging, signing layout, symbols, store validators | `packages.yml` nightly and on packaging PRs |

[spec §9](engine-spec.md#9-quality-gates) lists the gates a change can't merge without; [development-iteration.md](development-iteration.md) the smallest local check for each kind of edit.

## CI workflows

All in [.github/workflows/](../.github/workflows/); [spec §8](engine-spec.md#8-ci) has the history. Only runs on `main` write the Rust caches; pull requests read them.

| Workflow | Runs on | Jobs |
|---|---|---|
| [ci.yml](../.github/workflows/ci.yml) | Every PR, pushes to `main`, nightly on `main` (09:17 UTC), dispatch | **Lint** (fmt, clippy both ways, rustdoc with warnings denied, with and without `sapphire_sandbox/dev`, `check-layers`, cargo-deny, the CI scripts' own tests); **Test** on Linux, macOS, Windows (`cargo test --workspace --locked`); **Replays** on all three; **Prepare golden inputs** (lavapipe, WARP) then **Golden images** (lavapipe 14 shards, WARP 22, Metal 2); **Cooks agree** (Linux and Windows; Linux and macOS); **Prepare GPU tests** then **GPU tests** (lavapipe, 2 shards, read as one check, `GPU tests (vulkan-lavapipe)`); **Prepare app tests** (the build, the desktop cook and the `ci` district beside it) then **App tests** (lanes `walk-desktop-low`, `walk-mobile-low`, `walk-mobile-high`, `wave-bench`, `district-play`, `nature-desktop-high`, `nature-mobile-low`, `exit-day-desktop-high`, `exit-day-mobile-low`, `app-replays`, `the-rest`); **Mobile build** (iOS device and simulator with `dev`; Android APKs of the sandbox, the game and a `dev` sandbox). **Scale lane** (lavapipe, seven jobs covering four district walks, two dusk nature walks and the moonlit Desktop-High walk. Scheduled and dispatched runs add Desktop-Low’s every-feature walk); **PR gates** (what the change against `main` touches) choosing **App tests (flashes)** (every lane nightly and on dispatch, the default setting's on a PR that can change a judged frame) and **WARP** (`gpu-tests-warp.yml`, called on a PR that changes what it tests); nightly and dispatch add **Nightly GPU tests (metal)** (the ignored tests no other lane runs: the editor's stage, photo mode, the ward won, the long CPU runs; [.github/ignored-tests.txt](../.github/ignored-tests.txt) places the rest) |
| [gpu-tests-warp.yml](../.github/workflows/gpu-tests-warp.yml) | Pushes to `main` that are not docs-only, weekly cache refresh, dispatch, and called by ci.yml on a PR whose change against `main` touches what it tests | The GPU tests on WARP (D3D12): built once, run in eight shards, read as one check, `GPU tests (dx12-warp)` |
| [packages.yml](../.github/workflows/packages.yml) | Nightly (11:43 UTC), dispatch, PRs touching what packaging reads | Package macOS, iOS, Android, Windows, Linux (Steam Linux Runtime 3.0); draw the Linux package's title on lavapipe; SteamPipe scripts from the desktop packages |
| [privacy.yml](../.github/workflows/privacy.yml) | Every PR, pushes to `main`, tags, dispatch | The privacy guard over the proposed tree, every new commit and the merge commit ([privacy.md](privacy.md)) |
| [capture-experiment.yml](../.github/workflows/capture-experiment.yml) | Dispatch; PRs that edit it | A diagnostic experiment on a CI run's golden inputs; not a gate |
