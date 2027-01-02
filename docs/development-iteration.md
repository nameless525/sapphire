# Development iteration

Keep each checkout's Cargo target directory separate. Copying a source tree while reusing another
checkout's target directory can retain path-dependent artifacts; never point two worktrees at the
same `CARGO_TARGET_DIR`.

## Choose the smallest useful check

- While editing one crate: `cargo test -p <crate> --lib --locked`.
- Before handing off a change: `cargo test-fast --locked` runs workspace unit and integration tests.
- For an unfiltered native run, `cargo --locked xtask --locked test-parallel` builds the same test targets
  and runs up to four packages at once. Each package runs its executables in sequence. The command
  launches binaries directly and divides the available cores among them unless you set
  `RUST_TEST_THREADS` per binary. Use `test-fast` for Cargo target runners, filters or package-specific
  runtime environment variables.
- Full CPU coverage: `cargo test --workspace --locked --no-fail-fast`, including doctests. CI keeps this gate.
- Moves, their documents and the simulation's determinism and allocation tests: `cargo test -p sapphire_moves -p sapphire_simulation -p sapphire_gameplay --locked`. They need no GPU. Its cost: `cargo run --release -p sapphire_gameplay --example step_bench`.
- The recorded combat replays: `cargo xtask replay [--replay <name>]`. They need no GPU, and the suite itself takes under 0.2 s. See [Replays](#replays).
- The same replays beside the renderer: `cargo xtask content`, then `cargo test -p sapphire_sandbox --test replays -- --ignored --test-threads=1`.
- A stage from outside its crate, with only its public surface: `cargo xtask content`, then `cargo test -p sapphire_stage --test outside_caller -- --ignored`. The game, from its title to a fight going by: `cargo test -p game_app --test reaches_the_fight -- --ignored`; a conversation in it, `--test opens_the_guide` (M3 Q2b); a trip to the background and a lost device in it, `--test comes_back` (M4 S6).
- The combat views and the overlay's recorder: `cargo test -p game_combat -p sapphire_sandbox --lib combat`, and with `--features dev -- --include-ignored` for what the panel is shown. The panel itself, clicks included: `cargo test -p sapphire_debug --lib combat::`.
- Scripts: `cargo test -p sapphire_script` and `cargo test -p sapphire_replay --test scripted_fight`. A change to `crates/sapphire_script/api.toml` needs `cargo xtask script-api`, and a hook's cost reads from `cargo run --release -p sapphire_script --example hook_cost`. A script's edit needs no rebuild in a dev build: `link push` or `link watch` on its `.luau` reloads it into the running fight from the next step, board kept, and the next fight starts on it.
- Live tuning: `cargo test -p sapphire_gameplay --lib replay::tuning`, and through a real sandbox `cargo xtask content`, then `cargo test -p sapphire_sandbox --features dev --test live_tuning -- --ignored --test-threads=1`. See [Tuning a fight](#tuning-a-fight).
- Saves and settings, with fault injection, migrations' fixtures and a real kill loop (about 10 s): `cargo test -p sapphire_save --locked`. On a real filesystem, with a write's cost: `cargo run --release -p sapphire_save --example save_smoke -- <writable directory>`, which also builds for `aarch64-apple-ios-sim` and `aarch64-linux-android` and runs under `simctl spawn` and `adb shell`.
- The editor's documents: `cargo test -p sapphire_document --locked`. A sidecar's bytes and rules against a cook's: `cargo test -p sapphire_pipeline --test document_sidecars`. To run the fuzzes over every property: `SAPPHIRE_DOCUMENT_FUZZ=full cargo test -p sapphire_document --locked -- --nocapture`, which takes minutes and says what it did. Run `cargo test -p sapphire_editor --test scripts` for scripted commands and interface results, and `cargo test -p sapphire_document --test fuzz` for property edits and undo.
- For document sets, use `cargo test -p sapphire_document --test document_set --locked`. Append `set::`, `set_steps::`, `zone_ids::` or `journal::` to select a module.
- A character against its role's budget, or any source against the content rules (M6 C1), with nothing cooked to disk: `cargo run -p sapphire_pipeline -- check content` (about 2 s; `--json` for tools), as `cargo test -p sapphire_pipeline --test content_check` runs it; the rules' own fixtures are `cargo test -p sapphire_pipeline --lib check::`.
- An asset, seen in a running app as you save it (M6 C4): `cargo xtask content --watch [--cook mobile]` cooks `content/` again on each save, only what the save reaches, and prints each cook's time; a dev app's hot reload remounts the packs it rewrites, and `cargo xtask link watch` pushes them to a device. A failed cook prints why and the watch goes on. The Blender add-on's Send exports into the tree ([The Blender add-on](blender-addon.md#send-from-blender-to-the-running-game)). Its tests: `cargo test -p xtask content::watch` (a save is one cook naming that source, and a folder made after the watch began is watched, each on the platform's own events, up to a minute; dropped events alone cook again) and `cargo test -p sapphire_pipeline --test cook_on_save` (a re-exported character recooks alone, and only its pack is written again).
- A tree species (`bench/trees/species/*.tree.ron`, M6 G6a): `cargo test -p sapphire_pipeline --lib tree::` grows every species at every age, holds each to the tree row of the check on both cooks, and its bytes to the same from two checkouts; `cargo test -p sapphire_pipeline --lib bench::tests::the_ci_preset` pins them across machines (a change to a spec moves its folder's digest: update it then). To look at one, `cargo run -p sapphire_pipeline -- gen-bench --bench bench --preset ci --out <dir>` writes `<dir>/trees/<species>/` as ordinary sources.
- A ground-cover species (`bench/cover/species/*.cover.ron`, M6 G6b): `cargo test -p sapphire_pipeline --lib tree::cover::` builds every species at every variant, holds each to the cover row of the check on both cooks, and its bytes to the same from two checkouts and on eight threads at once; the same `bench::tests::the_ci_preset` pins them (each species its folder, `cover/<species>`), and `gen-bench` writes them to `<dir>/cover/<species>/`.
- The editor, with no window: `cargo test -p sapphire_editor --locked`, its panes in `tests/docking.rs` and `tests/panes.rs` a viewport's views on a GPU with `cargo test -p sapphire_editor --test viewport -- --ignored --test-threads=1` and the real renderer in one, after a cook (and `cargo xtask content --cook editor` for the zone panel's), with `--test viewport_stage`, whose whole file runs only on a real GPU (CI runs four of its tests), so run it on a Mac when the viewport or the game's screens change, against a cook `cargo test -p sapphire_editor --test preview -- --ignored`, and through a real fight `cargo build -p sapphire_sandbox --features dev`, then `cargo test -p sapphire_editor --test sandbox_push -- --ignored`, and Play in game's session with `cargo test -p sapphire_editor --test play_in_game -- --ignored` after both. See [The timeline editor](#the-timeline-editor).
- Headless zone editing runs with `cargo test -p sapphire_editor --test zone_editing --locked`. Select one module with `cargo test -p sapphire_editor --test zone_editing --locked gizmo::`, or use `district_walk::`, `place::` or `zone_layers::`.
- Localized strings: `cargo test -p sapphire_strings -p sapphire_loc --locked`, and the cook's side `cargo test -p sapphire_pipeline --lib loc::`. After changing the fixture's sources or the format: `SAPPHIRE_UPDATE_LOC_FIXTURES=1 cargo test -p sapphire_pipeline --lib loc::tests::the_committed`. Its cost: `cargo test -p sapphire_loc --release --test costs -- --ignored --nocapture --test-threads=1`.
- Timelines, and a skip against a watch: `cargo test -p sapphire_timeline -p sapphire_sequencer --locked`, `cargo test -p sapphire_gameplay --test timelines --locked` and `cargo xtask replay --replay cutscene-skipped`. A frame's cost: `cargo run --release -p sapphire_sequencer --example sequencer_bench`.
- A placeholder sound's spec (`tools/sounds/`): `cargo test -p sapphire_soundgen` holds every spec to its committed `.ogg` (a stem) or `.wav` master (a line) and its `SOURCE.md` row, and refuses a bad field by name. `cargo run -p sapphire_soundgen` from the workspace root writes what's missing (`--force` replaces what differs), then `cargo xtask content` cooks it.
- Voice over (`content/vo/`, M6 U11): after a master or `script.ron` changes, `cargo run -p sapphire_pipeline -- vo --content content` imports it; `cargo test -p sapphire_pipeline --lib vo::` holds the committed tree to what an import writes (`vo --check` does the same) and pins the `vo_en` and `vo_ja` packs' bytes.
- Combat's controls, driven by synthetic input: `cargo test -p sapphire_input -p sapphire_controls --locked`. Their cost: `cargo run --release -p sapphire_controls --example update_bench`.
- A screen: `cargo test -p sapphire_ui --test tree`; its motion and scrolling, `--test motion`; its focus and hit tests, `--test focus`, and from each device, `cargo test -p sapphire_controls --test menu`; its cook, what fonts it needs and every refusal, `cargo test -p sapphire_pipeline --test ui_cook`; a save reaching a running app, `cargo test -p sapphire_sandbox --features dev --test live_tuning -- --ignored a_screen_on_show`. Its cost: `cargo test -p sapphire_ui --release --test tree_costs -- --ignored --nocapture --test-threads=1`.
- A string the game shows: `cargo test -p game_ui --test strings` (both languages, its key reachable, its characters in the fonts' set), then `--test menus` to walk the screens; `content/loc/en/game_ui.ftl`'s header says how one is added.
- The game's menus: `cargo test -p game_ui --test menus` walks every one by every device; what the game does with them, `cargo test -p game_app --lib`; a document's look, `cargo xtask golden --scene game-<screen>-<tablet|wide|ultrawide>-<en|ja>`. Their cost: `cargo test -p game_ui --release --test menu_costs -- --ignored --nocapture`.
- The debug views: `cargo test -p sapphire_render --lib debug_view`, on a GPU `cargo test -p sapphire_render --test gpu debug_view:: -- --ignored --test-threads=1` and, for the scale views (`levels`, `textures`, `culling`, `runs`), `render::scale_views::`; their look, `cargo xtask golden --scene debug-<view>-district`. The overlay's counts panel: `cargo test -p sapphire_debug --lib counts::`, and its colors on a GPU `cargo test -p sapphire_debug --test overlay -- --ignored a_count_row`.
- What the benchmark district and nature zone submit at scale: `cargo xtask counts` (26 walks: the district's eight, the nature zone's four down its rail and four over all of it, exit test 15's day and the fight with effects at their caps on Desktop-High and Mobile-Low, the nature zone's moonlit leg's four at 21:00, the one walk whose shafts stream from the moon, and a yard of props on Desktop-High and Mobile-Low), or one walk with `--walk <tier>-<dusk|night>`, `--walk nature-<tier>-dusk`, `--walk nature-all-<tier>-dusk`, `--walk exit-<tier>-day`, `--walk fight-effects-heavy-<tier>-noon`, `--walk nature-moon-<tier>-night` or `--walk props-<tier>-noon`. `--update` prints every row it moves, and apart from them the rows a walk stopped exercising. See [The scale lane](#the-scale-lane).
- Kept and held shadow cascades (M5 D8): `cargo test -p sapphire_render --lib shadows::plan` (what leaves a map stale, lost frames, held fits and what they cover), and on a GPU `cargo test -p sapphire_render --test gpu shadows::kept --locked -- --ignored --test-threads=1`, which reads the maps back and holds them to drawing in turns texel for texel. Counts: a district walk with `--draw-every 1` beside itself with `--shadow-cache turns` (the sandbox's switch; the tiers hold); the timed pair is `bench/scale.ron`'s `shadow-cache`.
- The district's fight (M5 B5), the party up the avenue into the plaza's wave of twelve, with no GPU: `cargo test -p sapphire_synthetic_zone` (its colliders and navmesh), `cargo test -p sapphire_gameplay --lib replay::document` (the party in the zone), `cargo test -p sapphire_replay --test district` (what the replay plays) and `cargo xtask replay --replay district-encounter`. Its builder is handed over only by the replay runner and a `dev` build's fight, so a game's build refuses `district-encounter` by name: `cargo test -p game_combat --lib arena::tests::the_district`. On a stage, after `cargo xtask bench-content --preset ci --with-content`: `cargo test -p sapphire_sandbox --features dev --test replays -- --ignored the_district`, which plays it under `--draw-every` cold and warm, fails on any first use, pipeline built on the frame's thread or frame that waited, and counts the twelve, the one on the field and the HUD drawn (no golden plays it: the golden runner draws with a shipping build, which can't, unless a scene says `dev: true` in `tests/golden/scenes.ron`, which plays it in the development sandbox `cargo xtask golden` then builds as well, as the traversal course's `traverse-*` scenes do, M6 A16b). A change to the input document is `cargo xtask replay --record district-encounter --scenario district-encounter --script district-encounter` again, with the x86_64 line from CI's `replay-checksums-ubuntu-24.04`.
- The nature zone's fight (M6 W1), the party of three against the clearing's six, with no GPU: `cargo test -p sapphire_synthetic_zone nature` (its clearing, water and navmesh), `cargo test -p sapphire_replay --test nature` (what the replay plays) and `cargo xtask replay --replay nature-encounter`; its generated look is `cargo test -p sapphire_pipeline --lib bench::nature` and the pin `bench::tests::the_nature_zone`. A change to its input document is `cargo xtask replay --record nature-encounter --scenario nature-encounter --script nature-encounter` again (delete the file first), with the x86_64 line from CI's `replay-checksums-ubuntu-24.04`.
- Crates and barrels in the simulation's tick (M7 D3b), with no GPU: `cargo test -p sapphire_simulation --lib props::` (pushing, kicking, stacks, hits, zones and slow motion), `cargo test -p sapphire_physics --test rigid` (the solver under them), `cargo test -p sapphire_gameplay --test prop_yard` (what the replay plays, leg by leg) and `cargo xtask replay --replay prop-yard`. A change that moves a prop moves that replay's lines from the first tick the player touches one, and `--update` writes this machine's. The room a world with props has (`sapphire_zone::props::MAX_PROPS`) is in its `tables_hash`, since how a pile settles depends on it: changing it refuses every recording with a prop, and no other.
- What a step with bodies costs (M7 D1, D2): `cargo test -p sapphire_gameplay --example bodies_bench` holds the counts of a pile of 256 that never sleeps, a heap of six people who hold on to each other, and the two yards' recordings: bodies awake, pairs, contacts, the bytes a checksum reads, and no allocation. CI runs it with the workspace's tests. Counts that change mean the bench now times something else, so its times can't be compared with older ones. Its times come from one command, on a machine with nothing else running: `cargo run --release -p sapphire_gameplay --example bodies_bench > bodies.txt`. Two runs' tables have the same rows in the same order, so `diff` or two columns side by side compare them. Each step is printed beside the line M7's plan has for it, and nothing judges it. Ten minutes of the pile and of the six, as a soak: the same with `-- 1 36000`. Stirring packs the pile closer all the while (a third more contacts in a step, over the ten minutes, than in the default round), so a soak's times compare with another soak's and never with a default run's.
- People who hold each other (M7 I7), the contact solver or a group: `cargo test -p sapphire_contact_solver -p sapphire_interaction` and `cargo test -p sapphire_pipeline --test contact_poses --test group_counts`, no GPU. `contact_poses` holds shipped bodies to where they end, and `group_counts` counts what rings of four and of six have to do. If `group_counts` fails because a solve costs more on purpose, take its new bounds from `cargo test -p sapphire_pipeline --test group_counts -- --ignored --nocapture how_far_the_counts_go`, then run `each_try_passes` the same way: each ring with everybody up to a micrometre off, 20 times over, in some four minutes. It says in how many tries each case misses something: one or two are chance, more are a worse solver. So if `group_counts` fails after a change that costs nothing, run that one before you touch a bound.
- A zone's props, from its document (M7 D3b): `cargo test -p sapphire_zone props` (what a document and a cooked zone may say), `cargo test -p sapphire_pipeline prop` (what starts inside something, over nothing, or doesn't fit its mesh) and `cargo test -p sapphire_gameplay --test coopers_yard` with `cargo xtask replay --replay coopers-yard` (a zone that has some, walked). Drawn, stood on and heard: `cargo test -p sapphire_stage --lib props::`, `cargo test -p sapphire_ground --test props`, `cargo test -p sapphire_cues --test props`, and on a GPU, over a trip and a restart, `cargo xtask content` and then `cargo test -p game_app --features dev --test zone_trip -- --ignored`. The pictures are `props-*`.
- The traversal course (M6 A14), ledges, a vault, a climbing wall, the glide drop and a pool, with no GPU: `cargo test -p sapphire_synthetic_zone course` (its colliders, water and pinned digest), `cargo test -p sapphire_replay --test course` (the walk on foot, every traversal mode `None`) and `cargo xtask replay --replay course-walk`. A change to its input document, or a mode that changes the walk, is `cargo xtask replay --record course-walk --scenario course --script course-walk` again (delete the file first), with the x86_64 line from CI's `replay-checksums-ubuntu-24.04`. Its mantles and vault (M6 A15): `cargo test -p sapphire_gameplay --test traversal` (the ledges, approaches, refusals and clock speeds on flat ground), `cargo test -p sapphire_replay --test course_mantle` and `cargo xtask replay --replay course-mantle`; a change to the traversal moves' tables in `player.moves.ron` is the rebake (`SAPPHIRE_BAKE_MOVES=1 cargo test -p sapphire_pipeline --test player_moves the_simulations_copy`), then `cargo xtask replay --update`, and `--record course-mantle --scenario course --script course-mantle` again if the run moved. Its climb (M6 A16a): `cargo test -p sapphire_gameplay --test climbing` (a grab, up, sideways, both corners, the top-out, a let-go, an untagged wall, stamina and the party's swap, each with its casts), `cargo test -p sapphire_replay --test course_climb` and `cargo xtask replay --replay course-climb`; a change to the wing or the climbing wall moves every `course-*` replay's lines from tick 0 (the statics' digest is in `tables_hash`), so re-stamp with `--update`, name the station's blocks in `course::NEWEST` and add the replays before it to `course_paths`' `OLDER`: `cargo test -p sapphire_replay --test course_paths` holds their paths still. Its glide (M6 A17): `cargo test -p sapphire_gameplay --test gliding` (opening high and refused low, the sink, steering, landing, a drop, stamina and the party's swap), `cargo test -p sapphire_replay --test course_glide` and `cargo xtask replay --replay course-glide`, which climbs the wall as `course-climb` does to reach the drop, so a change to the climb moves its run too. Its grapple (M6 A18): `cargo test -p sapphire_gameplay --test grappling` (found, out of reach and of sight, the cone, a running move, the swing's release and landing, a defeat mid-swing and the swap), `cargo test -p sapphire_replay --test course_grapple` and `cargo xtask replay --replay course-grapple`; the hands on its anchor and on the mantles' ledges are `cargo test -p sapphire_pipeline --test move_hands`. Its swim (M6 A19): `cargo test -p sapphire_gameplay --test swimming` (in by depth and not in shallows, the surface held, a dive and its return, a glide or a fall into water, a sloping bed, a climb out, stamina, the swap and a defeat, each with its casts), `cargo test -p sapphire_replay --test course_swim` and `cargo xtask replay --replay course-swim`; a change to its run moves `sapphire_camera`'s swim frames too, which `SAPPHIRE_UPDATE_FRAMES=1 cargo test -p sapphire_replay --test course_swim` writes again for `tests/rigs.rs`. `course-walk` falls into the pool and swims, so a change to the swim moves its last lines.
- The fight that ships (M6 B5): `district-ultimate` is that fight with the heroine's ultimate pressed at tick 410 (`content/inputs/district-ultimate.inputs.ron`, `like` the encounter's), so its cinematic plays its cut-in, read by `bench/scale.ron`'s `fight-ships`, `fight-ships-cutin` (`--bench-ticks`, the cut-in's ticks) and `counted-ships`. On a stage, after the `ci` district's cook: `cargo test -p sapphire_sandbox --features dev --test replays -- --ignored the_fight_that_ships`, which plays it with `--cues` under `--draw-every`, fails on any pipeline its load didn't build, and holds the cut-in to those ticks and the effects to the same with it cut off. A change to either input document, or to the encounter's, is `cargo xtask replay --record district-ultimate --scenario district-encounter --script district-ultimate` again (delete the file first), and the pair's ticks moved with it.
- Renderer GPU fixtures: `cargo test -p sapphire_render --test gpu --locked -- --ignored --test-threads=1`.
- One renderer fixture family: `cargo test -p sapphire_render --test gpu ambient:: --locked -- --ignored --test-threads=1`.
- All runtime GPU tests: `cargo test -p sapphire_render -p sapphire_rhi -p sapphire_world -p sapphire_debug --tests --locked -- --ignored --test-threads=1`.

The renderer's integration tests live in `crates/sapphire_render/tests/gpu/`, with one module per
fixture family. One integration executable links the renderer once instead of once per family.
The GPU tests stay ignored by ordinary CPU runs and execute serially in the GPU gate.
For example, the former `--test ambient` selection is now `--test gpu ambient::`.

A deterministic channel handshake replaces one 200 ms delay in the live-link shutdown regression.
Timeout and rate-limit tests retain the timing behavior they are intended to check.

## Contact sheets

To read a clip's motion, run the desktop launcher. It cooks the content and locates the sandbox even with a custom Cargo target directory.

```text
cargo xtask run --platform desktop -- --contact-sheet <clip> sheet.png
```

Replace `<clip>` with the name the source gives the clip or its cooked asset ID from the sidecar. Once you have a debug sandbox, content-only changes need just `cargo xtask content` before a direct repeat. With the default target directory on macOS or Linux, run `SAPPHIRE_CONTENT_DIR="$PWD/target/content/desktop" target/debug/sapphire_sandbox --contact-sheet <clip> sheet.png` with the same substitution. A sheet takes about half a second and opens no window. The top row is the front and the bottom row the character's left side, each cell labelled with the clip's tick, over a red ground line with a mark every half meter, or further apart where a large zoom would run those together (the log says how far). The camera holds still, so root motion shows as travel: `--zoom 1.6` keeps a dodge in frame, up to 1000, and `--clip-in-place` leaves it out. For a close look at a few ticks, `--sheet-cells 3 --size 400x500`. Eight 192-pixel cells across fit what an image reader shows whole. A sheet may hold a gibibyte of image, and any offscreen `--size` must fit the device's largest target: past either the run fails, naming the size, before it allocates or draws.

## Replays

`tests/replays/` holds the combat regression suite (spec §9, gates 2 and 4): `<name>.sreplay` files of per-tick actions, and one `checksums.<architecture>.txt` per architecture (`aarch64`, `x86_64`) of what each must reach. CI's `Replays` job plays them on Linux, Windows and macOS with no GPU.

- **Run them:** `cargo xtask replay`, or one with `--replay <name>`. A failure names the first tick that differs, counted as steps run, and a step that allocated fails its replay too.
- **A change moved one on purpose:** `cargo xtask replay --update`, then read the diff, as with a golden. It rewrites this architecture's file alone and prints what moved from which tick. When only the code changed, it takes the new checksums whatever they show, and names as `CHANGED` each replay that gives another fight now, with the first tick that differs, or that has none kept from before. **When the tables changed** (moves, controllers, collision, a navmesh, whatever `tables_hash` covers), it stamps the new hash into a recording only if that's shown to give the same fight. Either it still reaches every checksum it's recorded with, or its fight is the one it gave on the old tables: each cue on its tick, from the same actor, on the same target, with the same numbers and outcome, and at each second everyone with the same health within 5 cm of where they stood, and every prop within 5 cm and 15 degrees of how it lay. So **run `cargo xtask replay` before the change**: a run that passes keeps each replay's fight in `target/replays/fights/`, and the update after it holds the new one to that. (Too late? Check out the commit before the change, run it there with the same `target`, and come back. If its files there begin with another `fight` number than yours, this run can't read them.)
  - One that doesn't pass is named as `LEFT`, with the first tick that differs and what both have there, and stays as it was; the rest is written. Both fights are in `target/replays/fights/`, `<name>.txt` and `<name>.new.txt`. Look at what it shows now, then record it again from its input: delete the file and `cargo xtask replay --record <name> --scenario <scenario> --script <script> --ticks <n>` (`--list` has the scenarios and ticks).
  - A recording that says an app set it up further than its scenario does is refused: only that app can play it.
- **See what there is:** `cargo xtask replay --list`.

### Adding a replay

1. **A starting world**, if none fits: write `content/scenarios/<name>.scenario.ron`, which takes no Rust (`crates/sapphire_gameplay/src/replay/document.rs` says what it holds, and a zone and its encounters go in the same way). One with a script on it goes in `SCRIPTED`, in `crates/sapphire_script/src/scenarios.rs`, and only the replay runner plays those. A world only code can say gets a setup function and a row in `CODE_SCENARIOS` in `scenario.rs`: it loads move sets and then spawns, in a fixed order, and returns the actors input drives, the player first.
2. **Its actions:** write `content/inputs/<name>.inputs.ron`, which takes no Rust: buttons on a schedule, a stick's legs, and commands at a tick, such as a `PlayTimeline` (`crates/sapphire_gameplay/src/replay/inputs.rs` says what it holds, and `like` starts it from another's). The build compiles every one in, so the headless runner reads no files. A session someone plays comes from the app's `--record` instead (below).
3. **Record it:** `cargo xtask replay --record <name> --scenario <scenario> --script <script> [--ticks <n>] [--seed <n>]`. This writes `tests/replays/<name>.sreplay`, and adds it to this architecture's checksums. It refuses a name that's taken: delete the file to replace it.
4. **Commit both files.** The PR's first CI run fails `Replays` on Linux and Windows, because nothing is recorded for x86-64 yet. Fill that in as below.

### Filling in x86-64's checksums

No machine here runs x86-64, so its values come from CI, whenever a replay is added or a move changes:

1. Find the failed run: `gh run list --branch <branch> --workflow CI`.
2. Download what the Linux job uploaded: `gh run download <run> -n replay-checksums-ubuntu-24.04 -D <dir>`. It holds the whole file as it should be.
3. Copy `<dir>/checksums.x86_64.txt` over `tests/replays/checksums.x86_64.txt`, and commit it.
4. If you stamped replays for new tables, hold x86-64's fights to this machine's too: `<dir>/fights/<name>.new.txt` against `target/replays/fights/<name>.txt`. The `cue` lines should be the same.

The next run's Linux and Windows jobs compare against that one file, which is what proves they agree. If Windows then fails, it names the first tick where it differs from Linux: that's a determinism bug to fix, not a value to update.

### In the app

`--replay <file>` and `--record <file> --scenario <name> --script <name>` go with `--capture` or `--bench`: the simulation takes a tick with each fixed step, beside the renderer. A replay is held to the recorded checksums beside its file, and a capture of one that has left them isn't written. A capture stops at the replay's end unless `--capture-ticks` picks an earlier tick.

`--bench <frames>` with `--replay`, or `--fight --script`, measures a whole fight (`fight_bench.rs`, M2 Z1): three phases, as it first plays, warm for CPU times and allocations, and with GPU timing on, each playing whole fights until it has `<frames>` frames, so `--bench 1` plays one fight three times. Frames take the tier's own steps, two on Mobile-Low. It logs a `fight row` for each row of spec §3, with its 50th and 99th percentile, its worst, the tick that fell on and the tier's budget, and `--bench-trace <csv>` writes every frame. For the real load: `--arena --replay tests/replays/arena-fight-won.sreplay --cues --hud live --blade on --tier <tier> --size <its resolution>`, with `SAPPHIRE_CONTENT_DIR` on `target/content/mobile/` for the phone tiers. A bench of a `--record` stays a plain one: warm-up, its frames, then 240 timed.

`--record <file> --scenario <name>`, with no `--script`, `--capture` or `--bench`, records a fight someone plays: the windowed app's simulation takes each fixed step's input from combat's bindings (`sapphire_controls::ControlsSource`, through `combat::action_source` in the sandbox), turned by the camera's yaw, so the file carries world directions and no camera. A pause records nothing, since no steps run. The file is written when the app quits, and as far as it's got each time the app goes to the background, because a phone kills what's there with no word, so a killed process loses only what came after the last of those. Each write goes to a `<name>.partial` of its own (`<name>.1.partial` if one's there already) and is renamed, so a kill in the middle of one leaves the last whole file standing, and it replaces only what the session itself put at that name. No run touches a part it didn't make: one left beside a recording is what a kill interrupted, and if the recording is empty, it's the session, whole. If its file can't be written, or something else has appeared at the name, the session goes to one `<name>-unsaved-<n>.sreplay` in the temp directory, and the log or the error says so; reaching its own name again removes that file. If that fails too, the error says which file still holds the last of it, if any does. On Android the temp directory is `/data/local/tmp` unless `TMPDIR` says otherwise, which an app can't write, so nothing there rescues a session. On a phone a path with no directory of its own goes under the app's cache: on Android, fetch it with `adb exec-out run-as dev.sapphire.sandbox cat cache/<name>.sreplay`.

`--arena --fight` is a fight with no file, player against the enemy's brain, on the graphs, cues, HUD and sword a game would have: in a window it's played on combat's bindings alone, by pad, keyboard or touch ([m2-exit-run.md](m2-exit-run.md) has a phone's run), and it starts over 4 s after someone falls, or on `R` or the d-pad's down. Nothing's written. With `--script <name>` and `--capture`, `--bench` or `--offscreen`, a script plays it down the same path, which is how to run one here, where no window may open. A script plays it in a window too, which is how a phone fights unattended for exit test 4: `cargo xtask run --platform ios|android --release -- --arena --fight --party --script fight-back --tier mobile-low`. It's the party's fight, because a phone refuses the one without `--party` until [C046](m7/designs/m7-m6-carryover.md#c046). Each fight logs a line when it ends, with its ticks, who fell, both healths, its checksum and its allocations; the checksum is the one a headless run of that script reaches at that tick.

The player's moves reach the simulation as a cooked copy, `crates/sapphire_gameplay/baked/player.smoves`. After changing `content/combat/player/` or `MoveSet`'s layout, rewrite it and the fight's replays, whose fights a run from before the change keeps ([Replays](#replays)):

```
SAPPHIRE_BAKE_MOVES=1 cargo test -p sapphire_pipeline --test player_moves the_simulations_copy
cargo xtask replay --update
```

The arena's navmesh reaches it the same way, `crates/sapphire_gameplay/baked/arena.snav`. After moving a collider or a spawn point in `content/arena/`, rewrite it and the replays:

```
SAPPHIRE_BAKE_NAV=1 cargo test -p sapphire_pipeline --test nav_baked
cargo xtask replay --update
```

## Tuning a fight

Check `cargo xtask link status` first. The ordinary two-fighter windowed `--arena --fight` with the stock character and rig keeps its active moves, fighter graphs and shared pack fixed. It skips even a newer cook of the moves at startup. Camera tuning stays available when enabled, and moves for a future fight can still be saved. To tune the active arena moves, run `cargo xtask run --platform desktop --features dev -- --offscreen --arena --fight --script attempts`.

In a `dev` fight that accepts the edit, save the file. `crates/sapphire_moves/test_content/slice.moves.ron`, a fight's other `.moves.ron`, `default_camera.ron`, its fighters' `.animgraph.ron` and, with `--cues`, `default_cues.ron` are watched already, and `--watch-document <path>` adds a copy elsewhere. [m2-exit-run.md](m2-exit-run.md), "What changes what", has every route. On a phone, `cargo xtask link push <file>`, or `cargo xtask link watch`, which watches what the app's status lists.

- A move in progress finishes on what it started with, and the next start reads the edit. The log says `the next attempt plays the new moves`, and `cargo xtask link status` shows each fighter's revision and windows.
- A fighter's `movement` needs no press: the next step moves by it, and the log says `the next step moves by the new numbers`. An edit moves nobody by itself, and a character in the air finishes that arc. `sapphire_moves::MOVEMENT_LIMITS` says what each number may be, and `--script laps` runs up and down while you try.
- A bad document changes nothing, and its issues name the move and the track. The next good one works.
- A move that names a clip takes new windows and phases with no cook. Its length is its clip's, and a change to the `clip` block needs `cargo xtask content`, then hot reload's remount or `cargo xtask link push`. A cook reads a document when it starts, so where the app has the file, one that started before your last save leaves that save playing, over the cook's tables.
- A graph takes edits where something plays it: `character.animgraph.ron` on the graph show's character or a fight's player, and `warrior.animgraph.ron` on a fight's enemy. A push of any other is refused by name, and a clip it names must already be cooked for that character. While a new version of that fighter is still landing, a push is refused for that reason: push again once it has. A push that binds where nothing but a graph was holding the new version up starts the fighter on it. A save a cook finds on disk that can't bind for good, on a rig's missing bone or expression or another rig's clip, gives way to the cook's graph with a warning; the next save or push is taken as usual.
- A recording ends its file at the first edit that changes something, and the fight goes on: a replay can only answer for what it recorded. A fight started afterwards starts from the edit, and its file says so through its hash.
- A fight with no file takes edits too, and starts over from them.
- To try it with no window: `--offscreen --record <file> --scenario duel --script attempts`, which presses LIGHT every half second, or on the real moves `--offscreen --arena --fight --script attempts`.
- The simulation's copy of the player's moves stays what it was until it's rewritten (above), so after tuning `player.moves.ron`, rewrite it and commit it with the document. An unconfigured `dev` fight with no file can start from a newer cook.

No offscreen run can show B3's frame rows around a real surface's acquire (M6 F8): an offscreen bench has no surface, so F8's wait moved out of the frame is read in a window, by a person.

## The timeline editor

`tools/sapphire_editor` opens a `.moves.ron`: a move's windows on a timeline of 60 Hz ticks, the real simulation at the playhead, and save and push to a running fight. It's for a person at the machine, because it opens a window. Agents never launch it and use `--capture` or the tests.

To use it, with a fight running in another terminal:

```
cargo xtask run --platform desktop --features dev -- --offscreen --record target/fight.sreplay --scenario duel --script attempts
cargo xtask editor crates/sapphire_moves/test_content/slice.moves.ron
```

That fight presses LIGHT every half second with no window, and a dev build listens on 127.0.0.1:7811 unless told otherwise. To play the fight yourself, drop `--offscreen` and `--script attempts`. `cargo xtask editor` cooks, builds in the `tools` profile and passes `--content`. Its address field and `--link <address:port>` name the device; the window's is 127.0.0.1:7811 unless told. A capture, a bench or a contact sheet never listens there, and the editor's `--capture` and `--run` never dial it, unless told (M6 line 51): a golden scene or a test can't take another run's pushes.

- **Editing:** drag a window's ends or body, a cue, or a phase's edge, tick by tick. `[` and `]` put a window's ends at the playhead, Alt+arrows nudge what's selected, Delete removes it, `+` on a row adds to it at the playhead. Cmd+Z and Cmd+Shift+Z (Ctrl on other systems) undo and redo a whole drag at a time. Rows a move doesn't use appear with **All tracks**. A name typed in the inspector goes in when its field lets go or with a save, as one step of undo, and shows as unsaved until then. Text the file couldn't read stays in its field and stops a save, and the top bar has **Show it** and **Drop it**.
- **Scrubbing:** click or drag the ruler, or use the arrows, `,`, `.`, Home and End. Space plays from the frame you're on and comes back to it at the end; a stop stays where it stopped. The preview simulates the move, with a dummy at the distance you set: its hit marks and hitstop are the fight's own, so a hit shows as ticks that repeat.
- **What's wrong:** the document's own check, as you drag, naming the move and the track, in the row and under the timeline. Nothing stops you going there. Saving is allowed, because the file is yours and a device refuses what it can't take.
- **Save and push:** Cmd+S writes the file and pushes it. The side panel shows what it replaced, or what the device refused, with your edit still there, and the attempts the fight is playing now. A save won't write over a file that changed on disk, stopped being text or can't be read: the top bar asks, or the notice says why. An answer that comes back after the text, the file or the device changed shows as an earlier save's, and marks nothing on the timeline. Saves behind a slow or missing device wait as the newest of each file: one replaced never goes, and shows as an earlier save's too.

A push goes to the file names a running build knows: a fight that accepts the edit and plays the file uses it on its next attempt (`--offscreen --arena --fight` lists `player.moves.ron` and `warrior.moves.ron`, the older scenarios `slice.moves.ron` and `show.moves.ron`), a name the build cooks but no running fight plays is kept for the next fight and the reply says so, and any other name is refused. `player.moves.ron`'s numbers are tuned in the file: `tools/motion`'s `moves.py --write` leaves it alone, and `--write-numbers` won't replace an edited file unless forced, which the editor's banner says. An edit that reaches a cook owes the simulation's copy a rewrite (`tools/motion/README.md`), and `the_simulations_copy_of_the_set_is_what_a_cook_makes` fails saying how.

The window is docked panes, each with a tab to drag elsewhere or close. The Panes menu brings a closed one back, and the layout lasts in `target/editor_layout.ron`. Assets lists what's under the repository, and a click opens any document: the timeline shows moves, and Properties edits any kind by its fields, as RON where it's typed. Other documents keep their edits while you look elsewhere, marked `*` in Assets, and Cmd+S and Cmd+Z act on the one named in the top bar, which a timeline edit brings back. Cvars lists what a running build has, and sets it as you drag.

To see it with no window: `cargo run -p sapphire_editor -- <file> --capture <png> [--move <name>] [--tick <n>] [--size <w>x<h>] [--content target/content/desktop]`, with `SDKROOT` set on a Mac. It draws on the CPU, with no SDL and no GPU.

Everything the window does is a named command (`sapphire_editor::commands`, spec §5.28 "As built (M6 T1)"): Cmd+P lists them, and a script of them, a `.commands.ron` file, runs with no window: `cargo run -p sapphire_editor -- [<file>] --run <script.commands.ron> [--capture <png> [--size <w>x<h>]]`. A refused command stops the run, naming it and why. To make one, do it by hand once: `cargo xtask editor <file> --record target/<name>.commands.ron` keeps every command the session runs, with its documents named from the script's folder, and `--run` plays it back. `tests/scripts.rs` has a script for each of the interface's kittests.

A bulk edit or a check is an editor script in Luau, a `.edit.luau` file (spec §5.28 "As built (M6 T20)"), which the same `--run` takes: `cargo run -p sapphire_editor -- [<file>] --run <name>.edit.luau`. It acts through the commands (`editor.run('Open("a.zone.ron")')`), reads a document by the paths `SetProperty` takes (`editor.get(path, 'spawners["boss"].name')`, `editor.keys`, `editor.documents("Encounter")`), and `editor.step(label, function() ... end)` makes its edits one step of undo, or none if it raises; an error fails the run, naming the script's line. The cook passes `.edit.luau` over, so one may sit anywhere. `tools/sapphire_editor/tests/luau/` has two: a spawner renamed across its zone, its encounters and every exit arriving at it, and a check that every spawner an encounter names is its zone's (run it from the repository's root to check the shipped content).

What isn't saved is kept after each command in a journal, `target/editor_journal/` (spec §5.28 "As built (M6 T3)"), so a crash or a kill loses none of it: the next editor's top bar offers each document an editor that stopped without saving had, to take back (`Recover`), unsaved and with its steps to undo, or let go (`DropRecovered`). One whose file someone saved meanwhile comes back in conflict with it, and the top bar's three answers settle it as any other; nothing writes a source until you save. Quitting with nothing unsaved, or choosing to lose it, leaves nothing behind. `--journal <folder>` keeps it somewhere else, and a script keeps one only when told, so `--run` can take and let go of offers too.

If several stopped sessions edited the same file, choose by the time and edit shown on each row. Hover for the offer key. The recorder uses `RecoverOffer("key")` and `DropRecoveredOffer("key")` to select that exact copy. The older path commands require one matching offer. Run these commands outside a Luau step. When a script finishes or fails, the journal keeps unsaved recoveries and clears edits made solely by the script.

A save cooks (spec §5.28 "As built (M6 T5)"): 300 ms after the last save of a document under `content/`, the editor runs the pipeline `cargo xtask content` built into the cook it reads, one cook at a time, and the viewport takes the new packs with no other step. The top bar says how the last went, and a refused cook names the document and the field there and in Properties; `<cook>.cook.log` beside the cook's folder has the pipeline's output. `--pipeline <binary>` names another pipeline, and a `--run` script waits for its cooks before it ends.

Play in game (spec §5.28 "As built (M6 T19)"): the Device pane's Play buttons, or `PlayInGame(Zone("<stem>"))`, `PlayInGame(Scenario(name: "duel", script: "attempts"))` and `PlayInGame(Arena(script: "attempts"))` (the fight whose graphs take edits) in a script, start the dev sandbox as a child process with no window, on the editor's cook, and the link goes to it. While it plays, a save sends each moves, graph, effects, cue table, screen, day or light rig document to it, and a save's cook sends the packs it rewrote once it lands; the Device pane says what each file came to. `StopGame` kills it and the link goes back. A game that stops by itself shows its status and the end of its log there, and nothing of the editor's changes. It listens on a port the OS picks, which the Device pane names, so `cargo xtask link capture --addr <it>` reaches it too. `cargo xtask editor` builds the sandbox it starts; `--game <binary>` names another. A `--run` script waits for the game after each command, and stops at a push the game refused. The game quits when the editor goes, by the end of its standard input.

No test can show:

- that the window opens at all, on any OS: `window.rs` is the one part nothing runs, with its surface, device loss, resizing, HiDPI scale and text input;
- dragging tabs and splitting panes with a real mouse: the drop preview, a drag past the window's edge, resizing shares, and a closed tab back from Panes (each is driven by events here, but not seen);
- that the layout comes back after a real restart, on a Retina scale;
- that keyboard focus stays where it should between panes: Space and the arrows reach the timeline, and never a text field;
- dragging a cvar against a running build: how soon a change shows, and whether the value holds still under the pointer;
- how a drag feels at speed, whether handles are easy to grab at a real pointer's precision, and whether tick snapping reads as steady;
- whether playback looks right at 60 Hz (its timing is tested on a synthetic clock, not seen);
- the real keyboard and mouse: each key's translation from SDL is tested, but on a real layout (a non-US one's `[`, say) it hasn't been pressed;
- the system's own Close and Quit, which should ask first with edits unsaved, and save instead while a lost GPU leaves the window black;
- the journal's offer after a real crash of the window: a child process killed mid-drag is what the tests stop, and the window's own `target/editor_journal/` has never been offered back in a window;
- the figure against the game's own look: it's flat clay for reading a pose, with no materials, outlines, springs or IK;
- the viewport on a real surface: its first frame on the window's own device and format, its tab bringing up a stage without a hitch that matters, its drag and scroll at a real pointer's rate, a resize by the window's corner, and a Retina scale, all of which are driven by events or drawn into a texture here;
- a real device loss under the viewport (a driver reset, a GPU switch): `Device::destroy` and `Recovery` stand in for one, and a surface's own report of it has never run;
- Play in game from a window: the Device pane's buttons with a real mouse, the game's start while the window stays responsive, and Stop and Quit leaving no sandbox behind (the tests drive the commands and a stand-in process);
- playing in the viewport: pressing Play and Stop with a real mouse, the hitch of standing a stage, the keys and a pad reaching the fight from `window.rs`'s events, focus lost and back, and how it feels at a real frame rate, which a run's tests step by a synthetic clock;
- the zone panel (M3 E5), after `cargo xtask editor content/zones/proving_ground/proving_ground.zone.ron`, which cooks the editor's cook: that every placement draws, with no note in the viewport's corner; that a click on a placement's foot selects it, and a click on empty ground selects nothing; that the arrows stay under the pointer through a drag, from near and far and at a steep angle, and an arrow pointing at the eye can't be dragged (it holds still, which is meant); that the Zone pane's numbers move in 5 cm steps as you drag, and Cmd+Z takes the whole drag back; that a drag off an arrow still turns the view, and a turn never moves a placement; and the town (`content/zones/town/town.zone.ron`), whose split placement leaves a note and nothing drawn;
- the sequencer panel (M3 E5), on `content/sequences/square_look.timeline.ron`: that dragging the playhead or the tracks moves the shot steadily forward, that a drag backward keeps up (each step back stands a stage, and the tests time it), that Play reaches the end at the timeline's pace and stops, that an edit in Properties shows at the playhead, and that the view can't be turned while a timeline's open unless Pilot is ticked; and, on `content/zones/lantern_ward/court_gate.timeline.ron` (M6 T16b), that it plays in the Lantern Ward with the hero and the warden, that a piloted view turns and dollies smoothly and Camera key from view lands it on the playhead's key, that the selected key's look-at and focus arrows and its distance ball stay under the pointer through a drag, and that the safe frames are the pane's full height, a narrower one showing where its screen crops the sides and a wider one clipped at the pane's sides and labelled as reaching past them.
- what M6's panes left to a window (each proved headless by commands and captures): Cmd- and Shift-click and box select in the viewport (M6 T2, T9a), the gizmo's modes (T9b), a drag from the browser to place (T10), a click in the problems pane (T6), a save's cook while the window stays responsive (T5), and the effects, look, graph, audio, weather and foliage panes with a real pointer (T14, T15a, T17a and T17b, T18 and U12, Y8, G7); M6 T0's session walks them;
- the UI panel (M3 E5), on `content/ui/settings.ui.ron` and `content/ui/character.ui.ron`: that each aspect fills the pane with bars and isn't stretched, that the character stands in the character screen's inset, and stays sharp at the window's scale; that Japanese and English each show their own strings and fonts; that a number dragged or a box ticked in the Screen pane shows at once; that an edit in Properties shows on the next frame, and a path the model lacks leaves the screen as it was, with a note; and that the view can't be turned while a screen's open.

## Build profiles and content

`cargo xtask --locked content --cook desktop` builds the cooker with the `tools` profile. That profile
inherits release optimization, disables cross-crate LTO and enables incremental compilation for local
importer edits. CI explicitly retains `CARGO_INCREMENTAL=0`. It has its own `target/tools` output,
so cooker iteration does not invalidate release app builds. The existing `--release` app switch and
shipping profile retain their previous optimization and symbol policies.

For a direct cooker invocation, use `cargo run -p sapphire_pipeline --profile tools -- <arguments>`.
The first use compiles this profile's dependencies. A fresh profile is not a warm-cache speedup.
xtask reads the executable from Cargo's artifact messages, so custom target directories work too. In the measured five-edit experiment, incremental compilation
added about 558 MiB of unique logical file storage (hardlinks counted once); this is a local disk
tradeoff, not an increase in CI caches where incremental compilation is disabled.

**An app you're tuning:** `cargo xtask run --platform desktop --incremental --features dev` (or `--platform macos`) builds the app in this same profile. A one-line edit takes 1.4–5.5 s where `--release`, with thin LTO and no incremental compilation, takes 76–152 s, and a fight's CPU frame reads 0.82 ms against 0.54, with the same GPU frame and the same checksums (spec §7.2). It isn't for numbers: bench on `--release`. A plain debug build rebuilds as quickly at 1.44 ms and 1.6× the GPU frame, and adds debug checks such as R6's per-thread count.

Build the development sandbox and live-link CLI in one graph when both are needed:

```sh
cargo build -p sapphire_sandbox -p sapphire_livelink_cli --features sapphire_sandbox/dev --locked
```

The sandbox and CLI share the desktop file watcher. The CLI package builds the `sapphire_livelink` binary.
The editor and stage use the library alone, so building either separately skips the watcher.

## Golden comparisons

By default, `SAPPHIRE_CAPTURE_HISTORY_ONLY=on` lets eligible warmup frames skip unused bloom and
compositing while updating temporal history. Set it to `off` to render full warmup frames with the
same executable. Both modes render the final capture in full.

To compare the modes on one Vulkan runner, dispatch [Capture experiment](../.github/workflows/capture-experiment.yml)
with the CI run ID (`producer_run_id`) and the exact 40-character commit the Linux golden producer
checked out (`source_sha`). For a pull request this can be the merge commit. The input artifact expires
after seven days.

Exact RGB matches skip FLIP's perceptual calculation. The result still uses the same metric pooling
and colorized error-map path, and alpha remains ignored as before. Any changed RGB channel takes
the original FLIP path. Captures, scene isolation, thresholds, golden references and sharding are
unchanged. This optimization helps the comparison stage; it does not accelerate scene rendering.

Two cooks feed the goldens. A phone tier's scene draws the desktop cook, on every family, unless its row says
`cook: mobile`: the eight `cook-` scenes (M6 C18; V8b's trench since line 50) draw the mobile cook, on Metal alone, each another scene's frame so
the two images side by side show what the cook does. **A look change on terrain, water or foliage is judged on both
cooks:** `cargo xtask golden --scene cook-falls-mobile-high`, `cook-falls-mobile-low` and `cook-pit-mobile-low` beside
their twins `water-falls-mobile-high`, `water-falls-mobile-low` and `terrain-hole-mobile-low`; and one on snow, rain or
their shelter by `cook-snow-shelter-mobile-low` beside `cover-snow-shelter-mobile-low`. `--update --scene <twin>` names
the `cook-` scene to re-take with it. The first run cooks the mobile content and the benchmark's `ci` district for it,
minutes when cold and seconds after.

## The scale lane

CI's scale lane (M5 X4) walks the benchmark district's `ci` preset, the tour at each tier's settings at
dusk and at night, and holds what each walk counted to [`tests/counts/district-ci.txt`](../tests/counts/district-ci.txt):
draws and instances, triangles, each pass's draws, the pipelines, materials and vertex buffers the mesh passes
set, the ambient pass's dispatches, what animation posed, held and thinned, what was looked at and culled, the levels drawn, lights kept
and dropped, the pools, the load's pipelines and what the zone placed. Since M6 B4 the district has a probe grid
and reflection probes, and the walks pin `--no-probe-grid --no-reflection-probes`, so they count the frame M5
counted (the table's `walks:` line names the flags). Since M6 W1 the nature zone's walk joins them
(`nature-<tier>-dusk`, its 7,980-frame `walk` rail at each tier at dusk, in the rain its plan has from 19:00, under
its probe grid and reflection probes; the `nature-walks:` line), and CI walks its two desktop walks beside the
district's four, and nightly Desktop-Low's every-feature walk (`nature-all-desktop-low-dusk`, M6 W1b, Z3). Two
local walks count what no rail reaches (M6 Z3): exit test 15's day (`exit-<tier>-day`, the `day` rail under
`bench/nature/day.weather_plan.ron`: the storm, a strike it lays at noon with `--strike`, the snow and the aurora)
and the fight that ships with
combat's effects at their caps (`fight-effects-heavy-<tier>-noon`, `bench/scale.ron`'s `fight-effects-heavy`, which
needs the sandbox's dev build, so `cargo xtask counts` builds it too), each on Desktop-High and Mobile-Low.
A third, on the same two tiers, plays `coopers-yard`'s recording (`props-<tier>-noon`, M7 D3b), the only one with props.
Since M6 V16b CI walks one more, `nature-moon-desktop-high-night` (the `nature-moon-walks:` line: the walk's first
half at 21:00 under a broken deck, with shafts asked), its one guard on `moon shafts` and `cloud shafts`, which no
other walk draws. The materials and vertex buffers bound
are in each walk's counts but not held: they follow the order cells arrive in, which is timing (the table's
header says so). Every row held is exact, so a count that goes
down fails as surely as one that goes up. No time is read, so any machine reproduces it: the walk draws whole
textures, and since the counting-stream fix (M6) its zone streams by steps, to its entities a frame whatever the
clock, with what a frame asked for landed by the next while it fits the tier's upload budget a frame, so a cell
lands on the same frame on lavapipe as here (so do bench-scale's `counted`, `counted-night` and `counted-fight`).
A walk's frames whose streaming took longer than its time budget are said in a note, never held. To walk them:

```sh
cargo xtask counts                          # every walk against the table
cargo xtask counts --walk desktop-high-dusk # one
```

A failure prints a line for each row that moved, with the table's reading, the walk's and which way:

```text
desktop-high-dusk | draw calls: total 720479 -> 720483 (up), worst 1758 -> 1762 (up)
```

**When a count moves on purpose** (the draw lists, culling, levels, a new pass, the district itself):
`cargo xtask counts --update`, then read the table's diff, which shows only what moved, and say in the change
why each row did; a row that moved and shouldn't have is the bug. The table's header names the district's
sources by digest, so a change to the generator or to `bench/` fails `cargo xtask counts` until the table is rewritten
with it (`bench/README.md` lists what else such a change moves). Each walk's log is `target/counts/<walk>.log`,
its trace `target/counts/<walk>.csv` (`--bench-trace`: every frame measured, `drawn` 1 or 0, then its counts,
ending with the pipelines each mesh pass set, `pipelines_<pass>`; a frame the walk doesn't draw reads 0 in
what its passes count, the draws and the pipelines among them), and what every walk counted is
`target/counts/counts.txt`; CI uploads all three from each job, so two families' walks can be compared frame by
frame.

**On CI** the lane runs on every pull request and push, a job for each desktop walk on lavapipe (the phones'
ASTC textures can't load there; they are walked here and by `bench-scale device`). Every walk runs with three
compute threads, so its animation jobs are the scene's, not the machine's. lavapipe on x86-64 can count a row
differently from this table, which an M5's Metal takes (results identical across architectures are a non-goal:
until M6 X4 the crowd's own cell on the tour's edge made most of them, and since X4 none is left), so CI
holds each walk to the table plus
[`tests/counts/district-ci-vulkan-lavapipe.txt`](../tests/counts/district-ci-vulkan-lavapipe.txt): each
difference with its reason. A change that moves a row the same on both needs only the table. When the CI job
fails on a row the table holds here, the difference moved: refresh the file from the jobs' artifacts
(`scale-lane-<walk>`), walking nothing, and give any new line its reason:

```sh
gh run download <run> -n scale-lane-desktop-high-dusk -D target/lane/desktop-high-dusk  # and the other three
cargo run -p sapphire_testkit -- counts --table tests/counts/district-ci.txt \
  --differences tests/counts/district-ci-vulkan-lavapipe.txt --refresh target/lane/desktop-high-dusk ...
```

## CI setup and cache identity

The local setup action reads the exact compiler pin from `rust-toolchain.toml`. Each job installs
only its host and required cross-compilation targets: host for lint/test/goldens, iOS device and
simulator for iOS, and Android arm64 for Android. Lint alone needs the manifest's lint components.
`RUSTUP_TOOLCHAIN` keeps subsequent Cargo calls from reinstalling every target in the manifest.

The pinned rust-cache action hashes every installed Rust toolchain. Different preinstalled compiler
versions on otherwise identical hosted images therefore produce different cache keys. The setup
helper removes unused toolchains only after installing and verifying the pinned compiler, and only
on disposable GitHub-hosted runners. It refuses local and self-hosted environments before mutation.
Do not invoke it as a local setup script. Unit tests mock every rustup command.

Only runs on `main` write rust-cache's caches (`save-if`, from `SAVE_RUST_CACHE`), and never a failed
or cancelled job; pull requests and other branches only read them, and CI runs nightly on `main` so
they exist (M4 I1). A cache that a pull request writes serves only that pull request, and a run's
caches nearly fill the repository's 10 GB, so pull requests' caches evicted `main`'s; and a cancelled
job's cache holds little but the registry under the exact key, which later runs take as up to date.
Name no new workflow-level variable `CARGO*`, `CC*`, `CXX*`, `CMAKE*` or `RUST*` unless it should
split the caches: rust-cache hashes those into every key. To start every cache afresh, raise
`prefix-key` (`v1-rust`) in both workflows. Read a job's restore line ("Restored from cache key …
full match") and `gh api repos/<owner>/<repo>/actions/cache/usage` before blaming a slow build on code.

See the `golden-linux`, `golden-windows` and `golden-metal` job matrices in
[ci.yml](../.github/workflows/ci.yml) for the current shard counts. Compare the first cold run
with subsequent warm runs. Check cache restores, compilation time, critical-path wall time and
failed or retried jobs separately.

## Stack use

A release build's inlining decides what a frame holds, so read a release binary's prologues on arm64: `otool -tv target/release/sapphire_sandbox` shows `sub sp, sp, #N` for a small frame and, for a large one, `sub x9, sp, #N, lsl #12` with a probing loop after it; the NDK's `llvm-objdump -d` reads the Android library (`target/aarch64-linux-android/release/libsapphire_sandbox.so`) the same way, and a tombstone's backtrace names the frames to add. Add the frames down a call chain. Then `RUSTC_BOOTSTRAP=1 CARGO_TARGET_DIR=target/typesizes cargo rustc -p sapphire_render --lib --locked -- -Zprint-type-sizes` lists every type's size and fields; it rebuilds everything, so it gets a target directory of its own, to delete afterwards.

SDL's thread on Android is a Java thread made without a stack size, so ART gives it its default: 1,052 KiB on the emulator (API 36), its TLS included. In M6 the sandbox's `--bench` start overflowed it on both phone tiers, in naga's parse of the post program, which takes only about 24 KiB: the release library's frames from `SDL_main` to `PostProcess::new` came to 1,018 KiB (`app_init` 163, `OffscreenApp::init` 232, `bench::run` 163, `offscreen::stage` 240, `Stage::new_with_content` 83, `Renderer::create` 69, `PostProcess::new` 65), with the jobs' `join`, wgpu and naga about 50 more below them. v0.2.0's were 970 KiB, the same frames a little smaller, so M5's device walks passed by a few tens of KiB. The frames held copies of the stage, 73 KiB by value; with its renderer, content, scene, show and hooks boxed, a stage is about 2 KiB and the same frames come to 395 KiB. A `--capture` start lacks `bench::run`. The windowed app's start was 609 KiB (`app_init` 166, `SandboxApp::init` 248 and `create_renderer` 59, then the renderer's 136), because `SandboxApp` held its renderer, content, scene and show by value (80 KiB) and `create_renderer` handed its renderer back by value; both are boxed now, and a size test holds `SandboxApp`. Its audio, options and dev tools are boxed too, the parts packages keep growing: with `dev` they took it from 19.5 KiB to 24.2 KiB in a few days, unseen, because no job ran its library tests with `dev` (CI's GPU build runs that test with `dev` now). Now 5.1 KiB, it is held to 8 KiB, about 3 KiB of room, so the next few KiB of growth trip the test. iOS's main thread has 1 MiB too, and the driver's pipeline creation runs below all of it.

A release the boot installs makes the game's show again from inside the boot's frames (M4 H4): `GameApp::iterate`, `Boot::frame`, `Boot::stand_on` (since M4 Z3e `Boot::remake_part`), `GameShow::from_content` and `GameShow::new` held about 580 KiB on an M5 with the show (31 KiB) and the stage in the boot by value (116 KiB), and overflowed the Android emulator's main thread. With the show's fight and menus and the boot's show, renderer and stage boxed, and `Boot::make_stage` kept out of `Boot::frame`, that chain is about 110 KiB. Size tests hold `Boot` to 16 KiB and `GameShow` to 8 KiB beside `Renderer`, `Scene`, `Stage` (4 KiB, whatever its show and hooks) and `SandboxApp` (8 KiB); `Stage::new_with_renderer` and `Stage::with_boxed_show` take what the boot holds boxed, so `Boot::make_stage` never unboxes them, and `every_program_parses_within_its_share_of_a_phone_thread` parses and validates every program on a thread of 128 KiB.

## The benches at scale

M5's batch (Z1) measures every row exit tests 1, 2, 5, 6 and 7 ask for, on each tier, at any commit, with the
packages' costs on and off beside exit test 3: B4's
eight walks of the budget district by their exact flags, exit test 1's walk under a running day with the
crowd about, the night held wet against dry, the streamer under a binding pool, the crowd held at its
densest and walked, the cast, each package's on/off pair and the counting walks: the tour at dusk, at
night dry and wet, under the binding pool, and the district's fight (M5 Z2). A counting walk's end closes
the district and logs the mesh pool against its floor (`zone closed`), exit test 2's floor where the district
has no exit. The runs are data,
[`bench/scale.ron`](../bench/scale.ron), whose header says what each field means; adding a run is one more
entry there. The phone tiers draw onto a phone's panel, 2532x1170, their scenes capped at 740 and 590 rows
and upscaled, as they ship (B4's baseline drew them at the scenes' size, which the report says beside it), and
exit test 2's `streaming` and `counted-streaming` give every tier a pool of half what its cook's walk holds
whole, so the district's textures come to twice it. Everything goes under `target/bench-scale/<commit>/` (with `-dirty` for a tree with changes),
which is never committed:

```sh
cargo xtask bench-scale prepare            # both cooks with the kinds, the budget district with and without its cells' levels; build; replays
cargo xtask bench-scale plan               # the sittings, the minutes by tier, what is left
cargo xtask bench-scale run --counts       # the counting walks, in any slot: no time is read
cargo xtask bench-scale run                # the next timed sitting, with nothing else running
cargo xtask bench-scale report --baseline <dir>   # report.md beside the logs
```

`prepare` takes gigabytes and most of an hour cold (two budget cooks of about 1.1 GB each, beside
`target/bench/`'s cache, and each again with the cells cooked at one level for D6's pair, which only the
zone's cell meshes tell apart): check the disk first. It also wants the machine to itself: its cooks and
builds keep every core busy for much of it, so start it with no other build or test running, and time nothing
beside it. Past `ci` its content is the kinds part's (M5 C12b,
[bench/README.md](../bench/README.md)'s "The kinds"): `content/` with the party's kinds and the wave's made
again at the preset's rows under their shipped IDs, about 20 s a cook beside a warm content cache, and
0.8 GB of loose files and packs. `cargo xtask bench-content --preset budget --with-content [--cook mobile]`
makes the same root by itself, in `target/bench/budget/with-content/<cook>/`, for a run outside the batch.
Each sitting plans at most ten minutes by its units' stated
lengths, so one quiet stretch of the machine covers it; a pair's two sides run in the same sitting, their order turned
each round, and the rounds are sittings apart. The first host run writes `preparation.ron` beside its logs.
A run, plan or report over those logs verifies the preset, manifest, smoke settings, binaries, replays and
mounted cooks. Keep incompatible batches in separate directories. `run` skips a completed unit only if its
log still matches its status. To repeat a valid unit, move its files aside before `--sitting <n>`.
A timed reading records the load at its start and end, and the report marks one above the manifest's bound (8) rather than dropping it.

`--smoke` requests up to 200 frames at 320x180 per phase. A replay finishes a whole lap even
when that takes longer. The planner and deadlines use `replay_ticks` and the tier's steps per frame.
Read the actual requested frames, laps, simulation steps and measured draws by phase in the log.
Use `prepare --preset ci` and an ordinary slot. The report in `smoke/` checks launch results and the log format. It skips performance thresholds and reference judging.

**M6's probes (M6 B9)** are [`bench/probes.ron`](../bench/probes.ron): the same fields, plus `settles` on
each run (the packages of [m6-plan.md](m6-plan.md) its reading decides), on the batch's tiers and preset.
`--probes` on `plan`, `run` and `report` takes them in place of the batch, from the same `prepare`, into
`probes/` (`probes-smoke/` with `--smoke`), so no sitting mixes the two. The report lists what each run
settles. Use `--reference bench/reference.ron` for the probe lines of exit tests 11, 14 and 15. Regenerate
the plan after changing either manifest, since earlier sitting numbers can move.

**Judged on the Mac Studio (M6 B10).** `report --reference bench/reference.ron` (with or without
`--probes`) adds a section judging every budgeted row at its line times its factor, the Mac Studio's
reading at an anchor commit over the MacBook's ([m6-plan.md](m6-plan.md) §1, "Judged on the Mac Studio"),
and fails on a row over it. A factor whose Mac Studio side [`bench/reference.ron`](../bench/reference.ron)
doesn't hold yet reads "factor not measured" and judges nothing; a row that passes its translated line by
less than its rounds' spread reads "below this Mac's floor" and judges nothing (an over is always an over).
The section ends with a tally of its verdicts. B0's sittings fill the Mac Studio's side: a figure is the median
of the unit's valid rounds at the anchor, void rounds out on every row, the CPU's too, as the MacBook's are.
`sapphire_testkit scale studio --manifest bench/scale.ron --out <the anchor's logs> --commit <anchor>
--reference bench/reference.ron` reads them (M6 B0): a table of every figure at that anchor with its valid and
void rounds, and with `--write` the medians written into the file's `studio` fields, a figure with no valid
round left as it was.

**On a device (M5 Z2).** A run that names `devices` in the manifest walks there instead of on the Mac:
`cargo xtask bench-scale device --platform ios-sim|android [--tier <name>] [--smoke]` needs no `prepare`. It puts
the mobile cook and the device's preset's district together (the manifest's `devices` say `ci`: the budget's is
too big to bundle), bundles the release `dev` sandbox with them, boots its own device headless (a private
simulator, deleted after, or the emulator, killed after), installs, walks each unit through `bench-scale
launch` into `logs/<run>.<tier>.<device>.r<n>.log` and prints the device's verdicts, by counts alone. One device
is up at a time on the machine, so run it under the device slot, after `--dry-run` has built the bundle. On the
emulator (M6 X4) each launch first stops the last one's app and waits for its process and activity to be gone, a
launch whose app gets no surface (SDL runs no main function) within a minute is launched again, once, and a lock
left in the AVD's folder by an emulator that was killed (`hardware-qemu.ini.lock`, `snapshot.lock.lock`) is
deleted once the process it names is gone or isn't an emulator (its ID taken since).
[m5-exit-run.md](m5-exit-run.md)'s exit test 2 says what it reads. Each device and tier walks
`device-nature` first (M6 Z1), W1's every-feature walk: an invocation's first tier boots from an empty pipeline
cache, so that log's boot and warm-up lines are a cold boot's, and one `--tier` at a time keeps each cold
([m6-exit-run.md](m6-exit-run.md), exit test 7).

**Reading the report.** First the verdicts (M5 Z2): one line for each exit test and tier, pass, fail, or
not judged here with why, by [m5-exit-run.md](m5-exit-run.md)'s rules, which say each one; the report exits
non-zero on any fail. Then one section a tier: CPU rows against spec §3.2, GPU rows against §3.3, counts against
§3.4 (its draws on `main draws`, the main view's calls after culling, as m5-plan §3 decided; `draw calls`, every
pass's, has no budget), memory on both laps against §3.1 (the manifest's tiers hold its figures), streaming against exit test 2, load
times and trips. A timed walk's
streaming rows, its 30-frame bound and its trips read both laps, the cold one (`first`) and the warm one (`cpu`),
each labelled, and judge the worse: the cold lap is where surfaces come into view from their tails. The 30-frame
line's bound is the trace column's worst frame, since the column is each frame's longest debt and its worst
bounds every surface's wait; the frames' 99th percentile stands beside it, named as that. A time is the least of the
rounds at p50 and p95 with the worst and where along the walk it fell; a count must be the same in every round
of a run that counts exactly, or the report says it differs and fails; a timed walk's counts follow what
streaming landed when and may differ, each round's shown and any round over its budget still marked. A row over its budget says by how much;
a row the log doesn't have reads "missing", never zero. With `--baseline` (a folder of B4's logs named
`<run>.<tier>.r<n>.log`), each row stands beside its baseline reading. A stand-in's rows say what they stand in
for and are never read as a pass, and the gaps the batch can't measure yet are listed at the top. Metal's
passes overlap, so of its GPU rows only the frame's is exact. The GPU frame is its passes' timestamps and
leaves out the streamer's copies, so beside it the report prints the wait past the GPU frame on frames that
raised a texture level against frames that raised none, where a copy's cost would show. The Mac is none of §3.1's devices: its readings
compare commits and tiers, not a phone's budget.
