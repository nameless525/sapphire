# The M6 exit run

M6 ends when its fifteen exit tests are answered ([m6-plan.md](m6-plan.md) §1): the performance tests 1 to 8, then the production tests 9 to 15. This file is the procedure for all fifteen, for someone coming back to it cold: for each test, what is run, which line or report row is read, and the rule that passes or fails it on each tier, with the budget from [engine-spec.md](engine-spec.md) §3 beside it; where each step runs (this Mac, counted or timed; the iOS Simulator; the Android emulator; CI); and what stays owed in §1's terms.

**Z1 completes it.** Z1 writes this header's table, "Before anything", exit tests 1 to 8, X3's phone session, the rehearsal of the whole and the final run; a production track's exit-proof package writes its test's section where its row says so (T21, A21, U16, N11 and Y9: exit tests 9, 12, 13, 14 and 15), and Z1 writes the rest, exit tests 10 and 11 among them. Until then a section that isn't written says whose it is. Exit test 13's, audio's, is written (M6 U16), with its own rehearsal.

The run has one machine, an Apple M5, which is none of §3.1's reference devices. It has no phone, no Windows or Linux GPU of its own, no headphones, no sound designer and no voice actor, and it may not open a window, play sound aloud or download content. Every clause below that needs one of those is owed, and says so. A time read on this Mac compares commits and tiers; it is never a phone's budget met. **Nobody has listened to anything:** every audio clause proved here is a meter's, a counter's or a checksum's.

| Exit test | Who answers it | Section written by | Where it stands |
|---|---|---|---|
| 1. The measurement judges the work | This Mac | Z1 | Not written |
| 2. Desktop-High's district fight holds with headroom | This Mac | Z1 | Not written |
| 3. The fight that ships is measured, and holds | This Mac | Z1 | Not written |
| 4. The CPU tails sit under their rows | This Mac | Z1 | Not written |
| 5. The phones' frames fall | This Mac, the Simulator, the emulator; X3's phone session | Z1, with X3's session | Not written |
| 6. The look holds | Metal here, lavapipe and WARP in CI | Z1 | Not written |
| 7. No hitches and no pipeline growth | This Mac cold and warm, CI by counts | Z1 | Not written |
| 8. Patches stop holding the boot screen | This Mac, from a loopback host | Z1 | Not written |
| 9. A zone is built and previewed in the editor | This Mac, the editor's tests; CI on three OSes | T21 | Written; the probe grid owed to T21b |
| 10. An authored character goes from a modelling tool to the screen | This Mac, the simulators | Z1 (C16 landed without it) | Not written |
| 11. The world's look holds its rows and stays presentation | This Mac, CI | Z1 | Not written |
| 12. Motion comes in clean, traversal holds, reactions and faces read | This Mac, CI on three OSes | A21 | Written; the timed rows owed (its section's "Owed") |
| 13. The fight is heard through its mix, and a line in a second language | This Mac, offline renders and counters; a loopback host | U16 | Written; rehearsed (its section's "Rehearsed"); the timed rows owed |
| 14. Effects at scale hold their rows and stay presentation | This Mac, the simulators | N11 | Not written |
| 15. A day of weather and atmosphere is presentation | This Mac | Y9 | Not written |

## Before anything

To come: Z1.

## Exit test 1: the measurement judges the work

To come: Z1.

## Exit test 2: Desktop-High's district fight holds with headroom

To come: Z1.

## Exit test 3: the fight that ships is measured, and holds

To come: Z1.

## Exit test 4: the CPU tails sit under their rows

To come: Z1.

## Exit test 5: the phones' frames fall

To come: Z1, with X3's phone session.

## Exit test 6: the look holds

To come: Z1.

## Exit test 7: no hitches and no pipeline growth

To come: Z1.

## Exit test 8: patches stop holding the boot screen

To come: Z1.

## Exit test 9: a zone is built and previewed in the editor

The test (§1): "A committed command script (T1), run headless, creates a zone with its colliders and probes, places 20 prefabs snapped to the ground, adds lights, a reflection probe, a spawner, a trigger, a checkpoint, an exit and an encounter, cooks, plays it in the game child (T19) and saves: the cook refuses nothing, the child's replay reaches its checksum on three OSes, `git diff` holds only documents and their sidecars, and undoing every step gives back the empty zone's bytes. The effects, look (four tiers), sequencer (a zone cutscene in its zone) and graph panes each differ from a stage capture by 0 pixels after a scripted edit (the renderer's known one-code flicker allowed), undo gives back the bytes and the pixels, no edit or tier change builds a pipeline on first use, and the editor's rows (T12) are measured."

Every command runs from a checkout's root, on this Mac through `q`. Nothing here opens a window: the editor runs `--run`, and the game child is the dev sandbox `--offscreen`. Nothing but T12's rows needs the machine to itself.

**The script.** [tools/sapphire_editor/walks/zone_from_nothing.commands.ron](../tools/sapphire_editor/walks/zone_from_nothing.commands.ron) (M6 T21) makes every document of [content/zones/editor_zone/](../content/zones/editor_zone/) and the scenario `editor-zone` from no file, with `NewAs`, which writes a kind's blank and its sidecar with the ID the script names, so a second run writes the same bytes. It sets the colliders (the ground and two walls), the encounter (the yard's trigger starts it, two warriors, one token), the zone's colliders, encounter, spawners, navigation, triggers (the yard's and the exit's), checkpoint, exit, two lights and a reflection probe, places 20 of the proving ground's prefabs with `PlaceAtAs` on a 0.5 m grid (each lands on the colliders' top, which is what "snapped to the ground" asks), saves (a save cooks), makes the scenario binding the zone, its colliders and its encounter, plays it in the game child with `into-the-yard`'s inputs and a recording, stops the game keeping that recording at `target/editor_zone/play.sreplay`, and saves. Its paths are from its own folder.

**Why a scenario, not packs.** The game child replays a run from a scenario this build holds: `sapphire_gameplay`'s `build.rs` compiles in every `content/scenarios/*.scenario.ron` and what it names. Reading the simulation's data from packs instead is outside M6 ([m6-plan.md](m6-plan.md) §3, "From m6-handoff's 'Everything deferred'": it's the milestone that builds game systems). So the zone is committed under a fixed name with the scenario that plays it, and "from nothing" is proved by the script making those committed bytes again. The order the first time was: the script made the documents, they were committed, then the build held the scenario, and the replay was recorded. After any change to the script or a kind's blank, it's the same: `SAPPHIRE_UPDATE_EDITOR_ZONE=1` on the test below writes the documents, a build takes the scenario in, and `cargo xtask replay --record editor-zone --scenario editor-zone --script into-the-yard` records the replay again.

| Clause | What proves it | Command | Line to read | Rule | Owed, and to whom |
|---|---|---|---|---|---|
| Run headless, from nothing; `git diff` holds only documents and their sidecars | `zone_from_nothing.rs`'s `the_script_makes_the_committed_zone_from_nothing`: the script run in a scratch repository holding only the prefabs, with a stand-in cook and game | `cargo test -p sapphire_editor --test zone_from_nothing` | `test result: ok` | Every file the run wrote is a document of a kind or its sidecar, beside the kept recording; each is byte for byte the committed one; the committed zone folder holds nothing else | Nothing: CI's Test job runs it on three OSes |
| Undoing every step gives back the empty zone's bytes | The same test: 29 undos on the zone (nine fields set and twenty placements) give back `Kind::Zone`'s blank, saved to the byte; one more undo deletes the file and its sidecar | as above | as above | The zone's text equals its blank's, then no file | Nothing |
| `New`'s refusals and its recording | `new_refuses_what_it_cant_make`, `a_session_records_new_with_its_id`; `sapphire_document`'s `a_blank_made_with_an_id_is_deleted_with_its_sidecar` and `a_blank_of_each_kind_reads_back_or_says_why_not` | `cargo test -p sapphire_editor --test zone_from_nothing`, `cargo test -p sapphire_document` | `test result: ok` | as named | Nothing |
| The cook refuses nothing | The real run below: `--run` fails if the last cook its saves asked for was refused (M6 T21; `cook_verdict`, tested by `a_refused_cook_fails_the_run`), its log says `the editor's cook landed` with `editor.cooks_failed=0` (a run with no cook to ask exits 0 too, so the line is what says one was made), and `cargo xtask content` cooks the committed zone with everything else | `cargo xtask content` | its exit code, 0 | No refusal; `zone_editor_zone.spack` written | Nothing |
| The child's replay reaches its checksum | The committed replay `editor-zone` (`tests/replays/`), recorded on the committed scenario, in `cargo xtask replay`; and the recording the real run's game child kept, played headless against the committed checksums at every tick it holds (`the_kept_recording_reaches_the_committed_checksums`) | `cargo xtask replay`; the real run below | `replays reach their checksums`; `the kept recording reaches the committed checksums over its N ticks` | No divergence; the kept recording has a tick or more | x86_64's checksums come from CI's Replays artifact, owed to the orchestrator at the line's merge ([development-iteration.md](development-iteration.md), "Filling in x86-64's checksums"); the kept recording is checked on this Mac only, since the real run needs a GPU and a cook |
| Probes | The zone gets its reflection probe; the probe grid (`probes`, a `.probes.ron`) is **owed to T21b**, whose step goes where the script's comment marks | | | | T21b: the grid made and baked by a command, and the script's step |
| The effects pane differs from a stage capture by 0 pixels after a scripted edit, at each tier; undo gives back the bytes and the pixels; no first-use build | T14's `the_effects_pane_draws_a_capture_of_the_saved_library_at_every_tier` and `a_tier_refused_on_the_effects_pane_goes_back_there` | `cargo xtask content --cook editor`, then `cargo test -p sapphire_editor --test viewport_stage -- --ignored --test-threads=1 effects_pane` | `test result: ok` | Within the look pane's bound (0 to 3 pixels by at most one code, the renderer's flicker); `(0, 0, 0)` builds | Runs on a real GPU only: this Mac, at the final run (Z1) |
| The look pane, four tiers | T15a's `the_look_pane_draws_a_look_dev_capture_after_each_live_change_at_every_tier` and `the_look_pane_draws_a_capture_after_a_rig_edit_and_over_a_partial_day`; `a_tier_picked_back_or_refused_leaves_the_one_that_draws` | as above, filter `look_pane` and `a_tier_picked_back` | `test result: ok` | as above | as above |
| The sequencer, a zone cutscene in its zone | T16b's `a_zones_cutscene_plays_in_its_zone_as_a_capture_does` and `an_edited_zone_cutscene_shows_what_a_capture_of_it_saved_does` | as above, filter `zone_cutscene` and `zones_cutscene` | `test result: ok` | as above | as above |
| The graph pane | T17b's `the_graph_pane_rings_the_stock_fighters_fixed_step_state` (`viewport_stage`) and `the_graph_pane_rings_the_state_the_heroine_plays_tick_for_tick` (`graph_debug.rs`): an edit writes the inspector's bytes and the live state follows a run tick for tick | as above, filter `graph_pane`; `cargo test -p sapphire_editor --test graph_debug` | `test result: ok` | as named | The graph pane draws no stage of its own, so its clause is held by bytes and live state, not pixels: Z1 judges that reading at the final run |
| The editor's rows (T12) | `walks/district.commands.ron` and `walks/save_to_pixel.commands.ron`, spec §3.10's six rows | spec §3.10's invocations, through `slot --all --load 8` | each measure's p50, p95 and worst | §3.10's rows | Timed in a quiet window by the orchestrator, at the final run (Z1) |

**The real run** (this Mac; a GPU and a cook, so not CI). The script can't run from nothing over the committed documents (`NewAs` refuses a path something's at, and an ID a sidecar holds), so it runs over a checkout without them, with the editor, the pipeline and the sandbox built while they were there, since the sandbox holds the scenario from its build:

```bash
cargo xtask content --cook editor
cargo build -p sapphire_editor --profile tools
cargo build -p sapphire_sandbox --features dev --profile tools
rm -r content/zones/editor_zone content/scenarios/editor-zone.scenario.ron content/scenarios/editor-zone.scenario.ron.meta
target/tools/sapphire_editor --content target/content/editor --pipeline target/tools/sapphire_pipeline \
    --game target/tools/sapphire_sandbox --run tools/sapphire_editor/walks/zone_from_nothing.commands.ron
git status --porcelain
cargo test -p sapphire_editor --test zone_from_nothing -- --ignored the_kept_recording
```

Read: the editor exits 0 (no refused command, no refused cook) and its log holds `the editor's cook landed` with `editor.cooks_failed=0`, since a run with no cook to ask exits 0 as well; `git status` prints nothing anywhere in the tree, since what the script wrote is byte for byte what's committed and the kept recording is under `target/`; the last test prints how many ticks the kept recording holds and passes. A kept recording of 0 ticks (the game quit before its first step) fails that test: run the script again. The game child runs from when it answers the live link to `StopGame`, so its recording is as long as that took, and every tick of it is held to the committed run's.

**Run at T21** (2026-12-07, this Mac, a tools build): the editor exited 0, its cook landed, `git status` printed nothing, and the kept recording reached the committed checksums over its 56 ticks. The first try found the cook refused reading the code in an empty path: a relative `--content` named no repository, fixed in the same change.

**Passes when** the editor's tests, `cargo xtask replay` (this Mac, then CI on three OSes) and the real run above all pass, with T21b's grid and the GPU panes' runs owed as the table says.

## Exit test 10: an authored character goes from a modelling tool to the screen

To come: Z1 (owed from C16).

## Exit test 11: the world's look holds its rows and stays presentation

To come: Z1.

## Exit test 12: motion comes in clean, traversal holds, and reactions and faces read

The test (§1): "A synthetic BVH (an A-pose rest, 30 fps, noise, an injected slide) and a Blender-written FBX cook onto two characters with slide under 5 mm on planted ticks, the same bytes on three OSes, and an FBX-sourced move bakes pinned tables (A1 to A4); the shipped graphs run on v2 with every golden and replay unmoved (A5c); locomotion from 0.5 to 6 m/s slides under 2 cm a stride (A7, A7b, A7c; feet_fit's `HELD` strafes between ahead and the diagonal and its sideways walks wait on the maintainer's clip cap, §3's "Graph v2's cap on clips sampled"). The `course` zone's replays (mantle, climb, glide, grapple and swim) reach their checksums on three OSes with no allocation in a step. A burst of enemy defeats in B5's fight stays inside the Physical animation row on four tiers with its caps holding; a hit from behind plays its variant; a texture-swap expression and a colour bind draw on four tiers with every other golden unmoved; a Japanese and an English line move one face's mouth by their phonemes."

Every command runs from a checkout's root, on this Mac through `q`. Nothing here needs the machine to itself except clause 5's timed rows. Clauses 1 to 4 need no GPU and no cook, and CI runs them on Linux, Windows and macOS on every pull request (the `test` jobs run `cargo test --workspace --locked`, the `replay-checksums-*` jobs `cargo xtask replay`). Clauses 6 to 8 are goldens and need Metal here, lavapipe and WARP in CI.

**What proves it, clause by clause:**

1. **The BVH and a Blender-written FBX cook onto two characters, slide under 5 mm on planted ticks, the same bytes on three OSes; an FBX-sourced move bakes pinned tables.**
   - **The BVH:** `q cargo test -q -p sapphire_pipeline --lib --locked import::bvh::tests -- --nocapture`. `the_synthetic_walks_slide_is_reported_on_the_injected_frames_and_locked_on_a_retarget` retargets `fixtures/bvh/synthetic_walk.bvh` (from `tools/motion/capture.py`) onto the look-dev character and the enemy's warrior, foot-locked as the cook does (A4), and holds every planted run under 5 mm (read each `  <foot> ticks <a>..=<b>: <slide> m` line under "the character" and "the warrior"); on the capture's own rig the injected slide stands out on its frames. `the_synthetic_walk_and_its_clips_hash_the_same_on_every_architecture` pins the file, its skeleton and its three clips by BLAKE3, so CI's three OSes passing it is the same bytes. `cook::animation_tests::a_bvh_cooks_its_skeleton_and_clip_and_retargets_by_its_sidecars_map` is the same through a cook.
   - **The Blender-written FBX:** `fixtures/fbx/humanoid_walk.fbx`, written headless by `tools/blender/fbx_fixtures.py` from numbers (the synthetic capture's hierarchy and walk, `tools/motion/capture.py`'s, as Blender bones, its legs solved by the capture's inverse kinematics, no injected slide), exported on a frame where every bone holds its rest, so its node defaults are the reference pose. `q cargo test -q -p sapphire_pipeline --lib --locked import::fbx::clips::tests -- --nocapture`: `a_blender_walk_cooks_onto_two_characters_with_its_feet_planted` imports it, takes its humanoid map and root motion as a sidecar would give them (the capture's, since the bones are), retargets it onto the look-dev character and the enemy's warrior with their feet locked, and holds every planted run under 5 mm on its own rig and on both (the worst 0.7 mm, on the character, at A21; the runs print with `--nocapture`); `the_blender_walk_and_its_clips_hash_the_same_on_every_architecture` pins the file's, its skeleton's and its three clips' bytes, which CI's three OSes check. Beneath it: the FBX curves are evaluated in Rust step for step with ufbx's and sample to their glTF twin's (`import::fbx`: `an_fbx_samples_to_what_its_gltf_twin_does`, A2's spike in `curves::tests`), and every shipped retarget holds its planted feet under 5 mm (`clip::retarget::tests::every_shipped_retarget_holds_its_planted_feet`). (The plan's row named `animated_clips.fbx`, a three-joint rig with no feet; the walk is the humanoid the clause needs.)
   - **An FBX-sourced move bakes pinned tables:** `q cargo test -q -p sapphire_pipeline --lib --locked moves::tests` (the fixture's stride pins a table and a clip) and `cook::move_tests` (its spin, a cooked set with the root's half turn), on CI's three OSes.
2. **The shipped graphs run on v2, every golden and replay unmoved.** `q cargo test -q -p sapphire_pipeline --lib --locked every_shipped_graph_converts_and_compiles`; every shipped graph is a version 2 document since A5c. The unmoved goldens and replays are exit test 6's full Metal run and `q cargo xtask replay` (every committed replay at its checksums), with CI's lavapipe, WARP and replay jobs.
3. **Locomotion from 0.5 to 6 m/s slides under 2 cm a stride.** `q cargo test -q -p sapphire_pipeline --locked --test feet_fit -- --nocapture`: `the_heroines_planted_feet_keep_pace_with_the_controller` runs the heroine's cooked clips through the real controller and foot IK, and holds each case's worst planted slide under 2 cm (its table prints each case's worst and median before the fit and after). `HELD`'s strafes between ahead and the diagonal hold; its sideways walks wait on the maintainer's clip cap (m6-plan §3, "Graph v2's cap on clips sampled"), so they're read and not judged.
4. **The `course` replays reach their checksums on three OSes, with no allocation in a step.** `q cargo xtask replay` (every `course-*` among them, on this architecture's lines); CI's `replay-checksums-*` jobs check both architectures' lines on Linux, Windows and macOS. What each run does: `q cargo test -q -p sapphire_replay --locked --test course --test course_mantle --test course_climb --test course_glide --test course_grapple --test course_swim --test course_paths`. The allocation: the replay runner counts the heap in every step (`cargo xtask replay` fails a step that allocates), so the same run proves it.
5. **A burst of defeats in B5's fight stays inside the Physical animation row on four tiers, its caps holding.** By count, any slot: `q cargo test -q -p game_combat --lib --locked fight::falls_tests` (`a_burst_drops_the_tiers_cap_and_refuses_the_rest`: past the tier's cap a fall is refused and counted, never stepped; `a_fall_come_to_rest_lies_there_and_frees_its_slot_for_the_next`), `q cargo test -q -p sapphire_stage --lib --locked a_ragdoll_drop_holds_the_tiers_cap_and_a_frozen_clock`, and the solver's own (`q cargo test -q -p sapphire_anim --locked ragdoll`: settling, sleeping and staying finite). **Timed (the orchestrator's quiet window):** the district fight, `bench/scale.ron`'s `district-fight` from a `cargo xtask bench-scale prepare` folder, one tier a call as exit test 13's script runs it (without `--cues`); read the `fight row` line `row="physical animation"`'s p95 against its proposed row (0.3, 0.2, 0.2 and 0.4 ms down the tiers, `fight_bench.rs`) on each tier, and the `ragdolls` count group: "ragdolls held" at most the tier's cap, "ragdoll ground dropped" 0. With it, `cargo run --release -p sapphire_anim --example ragdoll_bench` against the 80 µs kill line on Desktop-Low (A10's owed row).
6. **A hit from behind plays its variant.** `q cargo test -q -p game_combat --lib --locked fight::side_tests` (`a_warrior_staggered_from_behind_plays_its_rows_behind_clip`: a hit cue's side, read in its target's frame, chooses the row's `_behind` clip), and the Metal golden `lookdev-hit-behind`.
7. **A texture-swap expression and a colour bind draw on four tiers, every other golden unmoved.** The Metal goldens `face-eyes-swap-<tier>` (the look-dev character's `starEyes`, its irises the eye atlas's star) and `face-blush-<tier>` (its `blush`, the face's base colour moved), each on `desktop-high`, `desktop-low`, `mobile-high` and `mobile-low`: `q cargo xtask golden --scene face-eyes-swap-desktop-high` and so on, or all with the full run. Every other golden byte-identical is the full Metal run's captures compared by their hashes with a reference set captured on the commit before A21's; a scene a pixel or few apart at one value is captured again alone, twice, since Metal's run-to-run wobble can move one. On the GPU: `q cargo test -p sapphire_render --test gpu --locked -q -- --ignored --test-threads=1 face::` (`expression_binds_move_their_slot_by_weight_each_character_alone`: no binds, a bind on no slot and one at weight 0 draw byte for byte alike; a colour bind by weight; a UV transform; another character untouched). Without a GPU: `q cargo test -q -p sapphire_anim --lib --locked face::` and `-p sapphire_assets --lib rig::` (the binds by weight, binary snapping, two on one slot, a slot past the cap refused by name).
8. **A Japanese and an English line move one face's mouth by their phonemes.** The Metal goldens `lookdev-face-said-en` and `lookdev-face-said-ja` (one face at 300 ms of each language's `perfect-dodge`, each mouth by its language's viseme table and smoothing), and `q cargo test -q -p sapphire_pipeline --lib --locked vo::` with `q cargo test -q -p sapphire_assets --lib --locked phonemes` (the tables and the curves' pins).

**Passes when:**

| | Desktop-High | Desktop-Low | Mobile-High | Mobile-Low |
|---|---|---|---|---|
| Planted slide, BVH on two characters | < 5 mm | the same (the cook is per platform's bytes, not per tier) | the same | the same |
| Clips' bytes | pinned, CI's three OSes | the same | the same | the same |
| Locomotion, 0.5 to 6 m/s | < 2 cm a stride | the same | the same | the same |
| `course-*` replays | their checksums, no heap in a step | the same | the same | the same |
| Physical animation row, timed (proposed) | ≤ 0.3 ms | ≤ 0.2 ms | ≤ 0.2 ms | ≤ 0.4 ms |
| Ragdolls held / ground dropped | ≤ the tier's cap / 0 | the same | the same | the same |
| `face-eyes-swap`, `face-blush` | their Metal goldens | theirs | theirs | theirs |
| Every other golden | unmoved | unmoved | unmoved | unmoved |

Clauses 1 to 4 and 6 are the simulation's or the cook's and the same on every tier; 5 and 7 are per tier.

**Can't prove here:** real capture (agents download none) and a person's eye on the stride, the falls and the swapped eyes; the eye atlas is a placeholder painted in code (real eye art is m6-plan §7's item 8); a phone's GPU drawing the binds (the Mobile goldens are Metal on this Mac at the phone tiers' settings).

**Owed:** the timed rows (clause 5), in the orchestrator's quiet window; the lavapipe and WARP goldens of clause 7's eight scenes, from the first CI run.

## Exit test 13: the fight is heard through its mix, and a line is heard in a second language

The test (§1): "Offline renders of `arena-boss`, the ward's walk with its conversation and the district fight with `--cues`, at the Home and Portable profiles: within ±2 LU of the target with sample peak at or under −1 dBFS; music and effects at least the mix's rule under every voice line; under a 200-request storm, dialogue and the top priorities play and every other request is counted; a room change and a virtual voice's revival make no click; occlusion closes a voice behind a block; the audio update, mix load and decoded PCM under their rows; nothing allocated per frame or on the audio thread; every replay's checksum unchanged with audio on and off. From a loopback host, an install with `vo_en` switches its voice to `ja`, fetches only `vo_ja`, plays the guide's greeting in Japanese with its mouth curve and a caption lasting its length, deletes `vo_ja` and falls back to `en`, counted; the recording script lists every voiced key in both languages."

Every command below runs from a checkout's root (on this Mac through `q`, which queues it for a gate slot). Nothing but the timed rows needs the machine to itself. Two lanes need the desktop cook first, `cargo xtask content`: the sandbox's replays tests and `voice_packs`; the sandbox's also need a GPU, which Metal is here and lavapipe in CI. Nothing here opens an audio device or plays a sound aloud: every render is kira's offline output.

**The renders: how they're made.** `crates/sapphire_cues/tests/loudness.rs` plays a committed replay through the shipped cue table, mix, score and voice lines on the real mixer with no device, as the game hears it, and meters the whole render by BS.1770. Its harness has no GPU and no app:

- The score plays the phase the game asks (`game_combat::cues`' rule, copied: `running` while an encounter runs or in a duel, `cleared` once every one has, `waiting` before and between, a boss's named phase, `tolling` for the Knell Colossus, in place of `running`). The listener stands where the camera does, 4 m behind the player and 1.6 m up. A footstep is the move's `step` cue, as for a fighter whose graph presentation doesn't play: the app's graphs' contact markers need their poses.
- **`arena-boss`** is the committed replay, the boss's fight in the arena.
- **The ward's walk with its conversation** is `ward-whole-walk`, the Lantern Ward's whole walk as the game's flow plays it (`zero_hitches` and `wins_the_ward` play the same file): four encounters and the guide's conversation. The court's gate cutscene is left out: it runs on the real clock and takes no steps, and the render holds only for the conversation (exit test 13 doesn't name the cutscene). The replay records the conversation's choice as a dialogue effect at one tick boundary, since the game holds its steps while a conversation is open; the render holds the steps there, asks the guide's greeting (`guide_greet`, the conversation's one voiced line) every frame until it's been heard to its end, then reads the conversation's other three lines for 6 s with no voice, over the score, and goes on. Nothing authors how long a line stays on screen, so the 6 s is the harness's (the orchestrator's open item 1, its default).
- **The district fight** is `district-encounter`, `bench/scale.ron`'s `district-fight`, with `district-ultimate` beside it, the same fight with the heroine's ultimate, which `fight-ships` benches with `--cues`. The district is the zone code builds (`sapphire_synthetic_zone`, which the replay runner hands its scenarios too), so it needs no cook and no test is ignored (open item 2's default). The fight's sounds are its cues' as `--cues` plays them, through the same table.

**What proves it, clause by clause:**

1. **Each render within ±2 LU of its profile, sample peak at or under −1 dBFS.** `q cargo test -q -p sapphire_cues --test loudness --locked -- --nocapture`. Three tests: `each_fight_plays_at_its_profiles_loudness` (`arena-boss`, with U10's `fight`, `dodge-counter` and `melee-play`), `the_wards_walk_with_its_conversation_plays_at_its_profiles_loudness` and `the_district_fight_plays_at_its_profiles_loudness`. Each renders every replay through `Home` and `Portable` under each dynamic range (`Wide`, the mix as authored, `Standard` and `Night`). Read each line `<replay>, <profile>, <range>, volume 1: <L> LUFS, range <R> LU, true peak <P> dBTP, <s> s`. The rule: `L` within 2 of −24 at `Home` and −18 at `Portable`, and `P` at or under −1. The meter's peak is the true peak (4× oversampled), never under the sample peak, so `P ≤ −1` holds the sample peak at or under −1 dBFS too. A miss is fixed in the profile's `volume_db` in `content/audio/game.mix.ron`, never in the test's tolerance, and that's a content change for the orchestrator to decide.
2. **Music and effects at least the mix's rule under every voice line.** In the same run, `under_every_line_the_music_and_effects_duck_by_the_rule`: `arena-boss`, `ward-whole-walk`, `district-encounter` and `district-ultimate`, each rendered twice at `Home` under `Wide`, as shipped and with the mix's ducking rule taken out, the same frames either way. Each bus's meter reads before the bus's gain, and the gain sent is added to it, so a frame's difference between the two renders is the duck the mixer sent the bus: a sent gain, not the output measured; that kira applies a sent gain is `sapphire_audio`'s `tests/desk.rs`. The lines are each fight's (`AudioSystem::heard_lines`) and the ward's conversation's greeting, from the frame it's first heard to the frame it ends. Two readings a line, each bus. First, over its length, the deepest duck of the music and of the effects bus, against the rule (`game.mix.ron`'s `ducking`: music −9 dB, effects −4 dB, full from the mouth envelope's 0.5 up) scaled by how far the line's mouth opens at most. Second, the hold: every frame whose mouth (the widest of the lines playing, as the mixer works out the rule's drive) has been past `full_at` for six updates, that frame's and the five before it, held at the full rule. Six is the attack's lag: each update takes the duck 0.565 of the way (the rule's 0.02 s time constant at 60 Hz), so the music comes within 0.1 dB of its 9 dB after six and the effects within 0.1 dB of their 4 dB after five. Where a bus is heard under a line whose mouth reaches `full_at`, the hold must read at least one frame. A frame whose mouth is between nothing and `full_at` is held only by the line's deepest reading: holding it frame by frame would mean modelling the mixer's own approach to its drive, a copy of the controller under test. Read `<replay>: <a line | the guide's greeting> of <s> s from frame <f>, its mouth <o> open at most: Music <d> dB against the rule's <w> dB; <n> frames past full_at, the shallowest <h> dB against -9.00`, and the same for `Sfx`. The rule: `d ≤ w + 0.1` and `h ≤ full + 0.1`, two of the mixer's 0.05 dB gain steps (a moving bus gain is sent again once it's a step from the last sent, and the render with no rule sends its gain at rest, exactly); an effects bus with nothing on it under a line reads "silent under it", which says nothing of the duck and fails nothing. The profiles and ranges act after the buses, on the master, so a duck is the same through both profiles. Each render must hear a line, and the ward's walk the guide's greeting.
3. **Under a 200-request storm, dialogue and the top priorities play, and every other request is counted.** `q cargo test -q -p sapphire_audio --test voices --locked`: `a_storm_keeps_the_conversation_and_the_top_priorities_on_every_tier_and_counts_the_rest`, on each tier's caps (`sapphire_stage::audio::voice_caps`: 64, 48, 40 and 24 real; 256, 256, 192 and 128 virtual), 196 footsteps and four roars of the top priority in one frame beside the conversation's line: the line is spoken and heard, each roar is a real voice, the real voices are the cap's, and every request is a voice started (real or virtual) or one the caps ended (`dropped_voice_limit`), 201 with the line's start, none unknown. With it, `a_storm_of_footsteps_keeps_the_bosss_roar` (the same file) and `q cargo test -q -p sapphire_cues --test storm --locked` (the storm through the cue table, allocating nothing).
4. **A room change and a virtual voice's revival make no click.** `q cargo test -q -p sapphire_audio --test rooms --test voices --test occlusion --locked`: `walking_into_a_shelter_crosses_its_reverb_in_without_a_click` and `on_one_reverb_walking_into_a_shelter_glides_without_a_click` (no step in the reverb over the room alone's), `a_virtual_loop_comes_back_in_place_without_a_click` (going and coming back, no step bigger than the sweep's own), and `a_ray_flipping_closes_and_opens_with_no_click`.
5. **Occlusion closes a voice behind a block.** `q cargo test -q -p sapphire_stage --lib --locked audio::occlusion`: `a_hit_behind_a_block_closes_its_low_pass_by_the_curve` (a ray from the listener meets a block, and the voice's low-pass and gain close by the mix's curve) and `a_virtual_voice_behind_a_wall_comes_back_real_once_the_wall_is_gone`.
6. **The audio update, the mix's load and the decoded PCM under their rows.**
   - **Decoded PCM, by count (any slot):** the loudness test's renders hold the most decoded audio the mixer held after any frame, every sound the shipped table plays added as the game holds it (the stems and long lines streamed, their rings counted): `under_every_line_the_music_and_effects_duck_by_the_rule` over exit test 13's renders and `every_render_is_its_committed_run` over every committed replay, each held to Mobile-Low's row, the least: 24 MiB (engine-spec §3.4's "Decoded audio the mixer holds": 96, 64, 40 and 24 MiB down the tiers). Read `<n> bytes decoded at most`.
   - **The audio update and the mix's load, timed** (the orchestrator's quiet window): the district fight with `--cues` on each tier, by the script under "Owed: the timed rows" below. Read the `fight row` line `row="audio update"`'s p95 against §3.2's row, 0.2 ms on Desktop-Low and 0.3 ms on Mobile-Low (no figure on the High tiers, so not judged there); the `fight phase` line's `mix_us_p50`, the mix's time a frame outside the frame's CPU time, as a phone pays it on its callback, over the frame's 16.7 ms of sound (33.3 ms on Mobile-Low's two steps a frame); and the `zone memory` line's `audio_decoded_mib` and `audio_encoded_mib`, each `start/most@tick/end`, the most against the same row by tier. **The mix's load is judged against engine-spec §3.2's proposed row** (since the audit of 12-07: 4%, 4%, 6% and 8% of a core down the tiers), a proposal until the maintainer adopts it.
7. **Nothing allocated per frame or on the audio thread.** `q cargo test -q -p sapphire_audio --test allocations --locked` (every update, start, stream, room, occlusion, music move and the master, and the mix itself, `every_voice_filtering_mixes_with_no_allocation`, rendered on the test's thread where the counter sees it) and `q cargo test -q -p sapphire_cues --test allocations --locked` (a fight's cues fired with none once warmed).
8. **Every replay's checksum unchanged with audio on and off.** Off: `q cargo xtask replay`, every committed replay headless with no sound. On: the simulation takes nothing from the sound. `xtask/layers.toml`'s `[simulation]` forbids the mixer (`sapphire_audio`, kira and cpal) in its crates' trees, and the cue dispatcher and the stage are a layer above them, and a step takes only its commands, so no mixer, dispatcher or conversation hold can reach a checksum. `every_render_is_its_committed_run` in the loudness run renders every committed replay as the renders above are made (its cues fired through the shipped table into the real mixer each step, the ward's conversation held and spoken) and holds each to this architecture's committed checksums, every tick: it proves the renders are of the runs recorded, not that sound left a run alone, which can't fail in that harness. That sound changes nothing in the app is the app's `--cues` runs, five of them. In the app, on Metal, after `q cargo xtask bench-content --preset ci --with-content` (the `ci` district beside the content, a couple of minutes): `q cargo test -p sapphire_sandbox --features dev --locked --test replays -- --ignored --test-threads=1 --skip district --skip nature`, whose `--cues` runs (`offscreen_runs_mobile_low_at_its_own_rate`, `a_wave_comes_on_in_a_bench_with_no_heap_in_its_steps`, `an_encounter_walked_into_is_warm_before_its_trigger_fires`, `a_bench_of_a_fight_with_no_file_starts_it_over_between_phases`) mix a fight's sound through `OfflineAudio` and reach the headless checksums. `the_fight_that_ships_draws_its_effects_and_its_cut_in_with_no_hitch` is the district fight with `--cues` in the app, `district-ultimate` on the `ci` district, and the reason for the cook. The district's and the nature zone's lanes need their benchmark cooks, and are exit tests 7's and 11's.
9. **A second language from a loopback host.** `q cargo xtask content`, then `q cargo test -p game_app --test voice_packs --locked -- --ignored` (its own `main`; exit 0 is a pass): an install of the cooked release without `vo_ja` fetches that group's packs alone from a host on this machine, mounts them while the stage runs, speaks the Japanese `guide_greet` through the real mixer with its mouth curve, heard for its take's length (its caption's), deletes the group (the stage unmounting it first) and speaks the next line in English, counted in `lines_in_base`. With it: `q cargo test -q -p sapphire_patch --test install --locked` (a group fetched alone from the host and installed beside the release, refused while the host has a newer release, updated by a patch only where it's held, refused when it won't fit) and `q cargo test -q -p sapphire_livelink --test loopback --locked` (a device's audio round trip, protocol 8, and a peer before it refused).
10. **The recording script lists every voiced key in both languages.** `q cargo test -q -p sapphire_pipeline --lib --locked vo::tests` (`each_recording_script_lists_every_voiced_key`, and the committed tree current).

**Passes when:**

| | Desktop-High | Desktop-Low | Mobile-High | Mobile-Low |
|---|---|---|---|---|
| Profile (`sapphire_stage::audio::output_profile`, by form factor) | `Home`, −24 ±2 LUFS | `Home`, −24 ±2 LUFS | `Portable`, −18 ±2 LUFS | `Portable`, −18 ±2 LUFS |
| Every render's true peak, every range | ≤ −1 dBTP | ≤ −1 dBTP | ≤ −1 dBTP | ≤ −1 dBTP |
| Under every line, deepest duck | music ≤ −9 × share + 0.1 dB, effects ≤ −4 × share + 0.1 dB | the same | the same | the same |
| The storm on the tier's caps | the line, four roars, 64 real, every request counted | 48 real | 40 real | 24 real |
| `audio update` p95, timed | not judged (no column) | ≤ 0.2 ms | not judged | ≤ 0.3 ms |
| Decoded PCM (count; the timed run's `audio_decoded_mib`) | ≤ 96 MiB | ≤ 64 MiB | ≤ 40 MiB | ≤ 24 MiB |
| The mix's load, timed (`mix_us_p50` over the frame's sound; §3.2's proposal) | ≤ 4% of a core | ≤ 4% | ≤ 6% | ≤ 8% |
| The tests and lanes above | pass | pass | pass | pass |

The tests are the same on every tier: a render is the mix's, before any tier, and a tier changes only the voice caps (the storm's), the reverb slots (Mobile-Low's one) and the occlusion rays a frame. The renders are offline on one machine, deterministic run to run.

**Can't prove here:** a person listening, and a sound designer's judgement of the mix, the rooms, the ducks and the loudness itself; recorded voices in two languages (both are `sapphire_soundgen`'s generated lines); a phone's speaker, wired headphones and Bluetooth, and whether U15's latency estimate is what's heard on each; a real call's ring and end on a phone (U15's are the emulator's modem); a real network and a store's policy on fetched voice packs (m6-plan §7, item 15). Owed to the device session and to a person with headphones.

**Owed: the timed rows** (alone on the machine, one tier a call, about five minutes on a desktop tier): the district's fight with `--cues`, `district-fight`'s arguments from `bench/scale.ron` with `--cues` added, from a `cargo xtask bench-scale prepare` folder's release `dev` sandbox (`bin/sapphire_sandbox`), its `budget` content for the tier's cook (`content/budget/desktop/` or `mobile/`) and its `replays/`:

```bash
SAPPHIRE_CONTENT_DIR=<content dir> <sandbox> --bench 1600 --tier <tier> --size <size> \
  --arena --replay <replays>/district-encounter.sreplay --party --time-of-day 23 --mount zone_proving_hub \
  --ambient on --hud live --cues --no-hot-reload --live-link off --no-probe-grid --no-reflection-probes
```

with `<size>` the manifest's for the tier (2560x1440 on Desktop-High, 1920x1080 on Desktop-Low, 2532x1170 on the phones). Read `row="audio update"` on the `fight row` lines, `mix_us_p50` on the `fight phase` lines and `audio_decoded_mib` and `audio_encoded_mib` on the `zone memory` lines (each `start/most@tick/end`: read the most). `fight-ships`'s sittings (`district-ultimate` at 13:00, `--cues` on) log the same rows, and stand in for it if they ran at the commit measured.

### Rehearsed

U16's rehearsal, on 2026-12-01 from 20:08 to 21:21 UTC, every lane above in turn through `q`, on U16's branch before its re-pick (the `sapphire_cues` and replay rows also read their reruns after the reviews, whose fixes didn't touch the other lanes). The `sapphire_cues` and replay lanes ran again at `149a443ef`, the commit before this section's, with U16's tests and code as they land, on 2026-12-02 at 08:17 UTC, with the same readings. Each lane shared the machine with other packages' builds (the load is the 1-, 5- and 15-minute average at its end); nothing timed was read, so the load moved nothing judged. Nobody listened.

| Lane | Clauses | Exit code | What it read | Load at its end |
|---|---|---|---|---|
| `cargo test -q -p sapphire_cues --locked -- --nocapture` (the loudness run among them) | 1, 2, 3's cues storm, 6's count, 7's cues, 8's on | 0 (70 passed) | Every render within 1.3 LU of its profile: `arena-boss` −23.67 to −24.80 LUFS at `Home`, −17.85 to −18.68 at `Portable`; the ward's walk −24.08 to −25.21 and −18.51 to −18.97; `district-encounter` −23.80 to −24.98 and −18.28 to −18.73; `district-ultimate` −23.70 to −25.01 and −18.26 to −18.76. Every true peak at or under −1.10 dBTP (`Night`'s limiter; `arena-boss` at `Portable` `Wide` −1.19, the ward's −1.55). The lines and ducks are this lane's run on U16's branch after its second review (70 passed; the renders unchanged, every loudness the same as before it); the first run, before the reviews, heard 40 lines and not the greeting. 41 voice lines heard (1, 29, 5 and 6), each with its mouth fully open: the deepest duck music −9.0 dB against −9.0 and effects −4.0 against −4.0, every one; every frame past `full_at` for six updates (24 or 33 a fight's line) held within 0.1 dB of the full rule (the shallowest −8.9 and −3.9). The guide's greeting, 3.20 s from frame 8,924: music −9.0 dB at its deepest, held to −8.9 (−8.95) on its 144 frames past `full_at`; nothing on the effects bus under it. All 51 replays rendered are their committed runs, none unrecorded on aarch64; 5,312,172 bytes (5.07 MiB) decoded at most, against 24 MiB. | 14.5, 12.6, 12.8 |
| `cargo test -q -p sapphire_audio --locked` | 3, 4, 7's audio | 0 (244 passed, 8 ignored: one opens the device, seven print costs by hand) | The storm on each tier's caps; no click at a room or a revival; nothing allocated | 15.7, 13.2, 13.0 |
| `cargo test -q -p sapphire_stage --lib --locked audio::occlusion` | 5 | 0 (10 passed, 1 ignored: prints the rays' cost by hand) | A voice behind a block closes by the curve | 20.1, 17.8, 15.2 |
| `cargo test -q -p sapphire_pipeline --lib --locked vo::tests` | 10 | 0 (11 passed) | Each recording script lists every voiced key, both languages | 20.4, 18.0, 16.2 |
| `cargo test -q -p sapphire_patch --test install --locked` | 9 | 0 (17 passed) | | 14.1, 15.9, 15.6 |
| `cargo test -q -p sapphire_livelink --test loopback --locked` | 9 | 0 (23 passed) | | 25.4, 20.3, 17.6 |
| `cargo xtask replay` | 8's off | 0, and 0 again after the review | 51 replays reach their checksums on aarch64, both times | 17.1, 17.1, 16.9 |
| `cargo xtask content` | 9's cook | 0 | | 19.1, 17.4, 17.1 |
| `cargo test -p game_app --test voice_packs --locked -- --ignored` | 9 | 0 | `vo_ja` fetched alone, 32,464 bytes in one pack, in 37 ms; its lines joined after 4 frames, the longest frame's share 57 µs; `ja` heard 2.34 s, the group deleted, then `en` 3.20 s from the base | 11.6, 13.0, 14.1 |
| `cargo test -p sapphire_sandbox --features dev --locked --test replays -- --ignored --test-threads=1 --skip district --skip nature` | 8's app | 101 (26 passed, 1 failed) | The four `--cues` runs passed. `the_fight_that_ships_draws_its_effects_and_its_cut_in_with_no_hitch` failed before it ran: the `ci` district wasn't cooked in this checkout (its name has no `district` for the skip). It plays `district-ultimate` with `--cues` in the app, so it belongs to this test: cooked and run on its own, the next two rows | 10.7, 11.2, 12.5 |
| `cargo xtask bench-content --preset ci --with-content` | 8's app | 0 | The `ci` district beside the content, 107 s | — |
| the same sandbox command, filtered to `the_fight_that_ships` | 8's app | 0 (1 passed) | `district-ultimate` with `--cues` and its cut-in, in the app, reaching its checksums | 12.0, 13.6, 13.0 |

**Found:** the sandbox lane needs `cargo xtask bench-content --preset ci --with-content` (a couple of minutes) before it, which clause 8 now says. **Owed:** the timed rows, by the script above, in the orchestrator's quiet window; the mix's load is judged against §3.2's proposed row.

## Exit test 14: effects at scale hold their rows and stay presentation

To come: N11.

## Exit test 15: a day of weather and atmosphere is presentation and holds its rows

To come: Y9.

## What stays owed

To come: Z1. Exit test 13's is under its "Can't prove here" and "Owed: the timed rows".
