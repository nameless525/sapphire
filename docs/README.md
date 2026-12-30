# Sapphire docs

Every doc in `docs/`, grouped by what you'd read it for. New here? Start with [AGENTS.md](../AGENTS.md) at the repository root, then the first group below.

## Start here

| Doc | What it holds | Read it when |
|---|---|---|
| [../AGENTS.md](../AGENTS.md) | The repository's map: crates by layer, the gates a change passes, the rules CI enforces, common tasks, gotchas, a glossary | First, always |
| [getting-started.md](getting-started.md) | Requirements, running on each platform, the sandbox's controls, the debug overlay, hot reload and live link, offscreen captures, everyday commands, troubleshooting | Before building or running anything |
| [architecture.md](architecture.md) | How it fits together: the layers, a frame, the content pipeline, determinism, the test pyramid, CI | Before your first change |
| [conventions.md](conventions.md) | How code reads: workspace rules, docs, errors, unsafe, time, platform code, logging, GPU structs, tests | Before writing code |
| [../CHANGELOG.md](../CHANGELOG.md) | Each release: what it holds, what was known at release, and its known limitations | To see what a version is, or before cutting a release |
| [development-iteration.md](development-iteration.md) | The smallest useful check for each kind of edit; replays and their checksums; tuning a fight; the timeline editor; build profiles | Whenever you need to prove a change |

## Architecture and spec

| Doc | What it holds | Read it when |
|---|---|---|
| [engine-spec.md](engine-spec.md) | The design reference: scope and engine rules (§1), platforms (§2), tiers and budgets (§3), architecture (§4), a section per crate with "As built" notes (§5), the cross-platform checklist (§6), layout, profiles and xtask commands (§7), CI (§8), quality gates (§9), milestones (§10), open questions (§11) | Before changing a crate: read its §5 section, not the whole file |
| [adr/0001-crate-layering.md](adr/0001-crate-layering.md) | Why the layers are numbered as they are, and crate naming | Before adding a crate or moving code between layers |
| [adr/0002-platform-entry-and-packaging.md](adr/0002-platform-entry-and-packaging.md) | SDL3 main callbacks everywhere, iOS as a plain executable, Android as a cdylib, the portable draw path, headless verification | Touching platform entry, bundling or the draw path |
| [adr/0003-ios-frame-pacing.md](adr/0003-ios-frame-pacing.md) | The engine's display link driving SDL's callbacks on iOS | Touching iOS pacing or frame timing |
| [adr/0004-android-frame-pacing.md](adr/0004-android-frame-pacing.md) | The choreographer on SDL's thread for Android pacing | Touching Android pacing or frame timing |
| [adr/0005-jolt-physics-core.md](adr/0005-jolt-physics-core.md) | Jolt Physics as the core physics backend: how it's kept, patched, built and called | Touching `third_party/jolt`, `sapphire_jolt_sys` or a physics backend |
| [adr/0006-how-subsystems-join.md](adr/0006-how-subsystems-join.md) | How M7's subsystems join without knowing each other: solvers, groups, one order for a frame, one description of a body, props, cues | Adding a subsystem, a solver or a stage of the frame, or changing a list or a ceiling in `xtask/layers.toml` |

## Working in the code

| Doc | What it holds | Read it when |
|---|---|---|
| [m7-handoff.md](m7-handoff.md) | Where things stand after 0.3.0: what M7 inherits, what is owed to a device, a person or an account, and the known risks | First, when you pick up the work; before starting on M7 |
| [how-to-add.md](how-to-add.md) | "How to add" recipes (a move, enemy, playable kind, authored character, cloth, boss, encounter, zone by hand or in the editor, traversal station, terrain, plant, forest, a zone's look and weather, water body, reflection probe, ambient life and characters, levels of detail, dialogue, cutscene, face track, voiced line, effect, effect mesh, decal, bend, focus key, light shafts, cut-in, screen, music, golden, patch, GPU, tier, setting), and the rules the reviews made | Adding content or a feature |
| [blender-addon.md](blender-addon.md) | The Blender add-on: painting material IDs, the data color and outline normals, the material extras, export, a mesh's foliage bake, masks and Check | Authoring a character or a plant in Blender |
| [blender-mask-bake.md](blender-mask-bake.md) | Baking the anime character shader's SDF face map, ramps and ILM map, from documents or headless Blender | Authoring a character's masks |
| [playtest.md](playtest.md) | Watching someone play a playtest build and turning the session into answers that point at a file | Running or reading a playtest |
| [privacy.md](privacy.md) | Keeping private data out of the repository; the privacy guard and its hooks | Before your first commit |

## The next milestone

| Doc | What it holds | Read it when |
|---|---|---|
| [m7/README.md](m7/README.md) | M7's plan and the way into its kit: the work packages, the subsystem designs, the decisions and what is still open, and how to check the kit itself | Before starting on M7, or when a design question touches it |
| [m7/designs/](m7/designs/) | The kit: the [master plan](m7/designs/m7-plan.md), [acceptance](m7/designs/m7-acceptance.md), [architecture](m7/designs/m7-architecture.md), the subsystem designs, the studies and the tools that check them | From the guide above |

## Shipping and stores

| Doc | What it holds | Read it when |
|---|---|---|
| [store/apple.md](store/apple.md) | The App Store checklist and store text for the iOS archive | Preparing an App Store submission |
| [store/google-play.md](store/google-play.md) | The Google Play checklist and store text for the AAB | Preparing a Play submission |
| [store/steam.md](store/steam.md) | The Steam checklist, store text and Steam Deck self-check for the desktop packages | Preparing a Steam release |
| [store/privacy-policy.md](store/privacy-policy.md) | The game's privacy policy, a draft in English and Japanese | Changing what the game collects, or the in-game privacy page |

## Milestone history

Each milestone has a plan (work packages and their "As built" notes), an exit run (the runbook for its exit tests) and a handoff (what the next milestone inherits). Read them for why something is the way it is. They are records and aren't kept up to date; [m7-handoff.md](m7-handoff.md) is the current map.

| Doc | What it holds |
|---|---|
| [m1-plan.md](m1-plan.md) | M1, the data path and the anime look: the look's pillars (§2), third-party content rules (§3), work packages |
| [m1-exit-run.md](m1-exit-run.md) | M1's exit-test runbook: desktop, simulator, emulator and phones |
| [m2-plan.md](m2-plan.md) | M2, the combat slice: the headless simulation's crate rules (§3), work packages |
| [m2-exit-run.md](m2-exit-run.md) | M2's exit-test runbook, with the feel reviews |
| [m2-go-no-go.md](m2-go-no-go.md) | The go/no-go report at M2's end: carry on in Rust or take the off-ramp |
| [m2-handoff.md](m2-handoff.md) | What M2 inherited from M1 |
| [m3-plan.md](m3-plan.md) | M3, world and tools: zones, navigation, sequencer, Luau, UI, saves, localization, the editor |
| [m3-exit-run.md](m3-exit-run.md) | M3's exit-test runbook |
| [m3-handoff.md](m3-handoff.md) | What M3 inherited from M2 |
| [m4-plan.md](m4-plan.md) | M4, ship readiness: exit tests (§1), decisions (§3, patches among them), work packages by track (§4), what's owed to the maintainer (§7) |
| [m4-exit-run.md](m4-exit-run.md) | M4's exit-test runbook: what to measure, and what only a device or an account proves |
| [m4-handoff.md](m4-handoff.md) | What M4 inherited from M3, with the first "How to add" recipes |
| [m5-handoff.md](m5-handoff.md) | What M5 inherited from M4 |
| [m5-plan.md](m5-plan.md) | M5, fidelity at scale, finished as 0.2.0 with exit test 1 not met on Desktop-High: a benchmark at the content budgets, exit tests (§1), decisions (§3), work packages by track (§4), what's needed from the maintainer (§7) |
| [m5-exit-run.md](m5-exit-run.md) | M5's exit-test runbook: for each test, what is run (counted, timed or in CI), the line read and the rule that passes it on each tier, and what only a device proves |
| [m6-handoff.md](m6-handoff.md) | What M6 inherited from M5, kept up to date through M6. Its recipes and the reviews' rules are now in [how-to-add.md](how-to-add.md) |
| [m6-plan.md](m6-plan.md) | M6, performance and production, finished as 0.3.0: where the frame goes at 0.2.0, what the production tracks add and the exit tests (§1), decisions and what waits on a trigger (§3), work packages by track (§4), their order (§5), what's needed from the maintainer (§7) |
| [m6-exit-run.md](m6-exit-run.md) | M6's exit-test runbook: all fifteen tests with their commands and limits by tier, the final run and its addendum, and what stays owed. Tests 6, 11 and 15 ended not met in full |

`docs/media/` holds screenshots the older docs show.

## Research

Background reading behind the packages: web research, with each claim marked unverified where it is. Read the folder of the area you're working in before redesigning it.

| Folder | What it covers |
|---|---|
| [../reports/](../reports/) | The original report on a Rust engine for anime action games |
| [../research_notes/Rust anime action game engine/](../research_notes/Rust%20anime%20action%20game%20engine/) | The first round: architecture, rendering and GPU, gameplay libraries, Rust's viability, tooling and platform libraries |
| [../research_notes/Anime look for M1/](../research_notes/Anime%20look%20for%20M1/) | Character rendering, world lighting and post, content and CI crates |
| [../research_notes/Combat slice for M2/](../research_notes/Combat%20slice%20for%20M2/) | The animation runtime, content and audio |
| [../research_notes/World and tools for M3/](../research_notes/World%20and%20tools%20for%20M3/) | The editor, navigation, scripting, text, zones |
| [../research_notes/Ship readiness for M4/](../research_notes/Ship%20readiness%20for%20M4/) | Accessibility, the three stores, patching, symbols, thermal, and M4's spikes' findings (H0, P0, S0, T0) |
| [../research_notes/Fidelity at scale for M5/](../research_notes/Fidelity%20at%20scale%20for%20M5/) | Four surveys of the code at 0.1.0 (the renderer's scale machinery, the rendering features the look lacks, assets and world data, characters and animation), and M5's four spikes' findings (D0, L0, M0, M7) |
| [../research_notes/M6/](../research_notes/M6/) | M6's spikes' findings: FBX curves and fixed maths for animation, ragdolls, voices on `kira`, characters mirrored in water, the depth-equal main pass, and MetalFX |
