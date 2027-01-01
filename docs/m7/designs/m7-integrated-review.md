# M7 integrated optimization and defect review

[Development handoff](m7-results.md) · [Installation and verification](../README.md#verification--tooling) · [M6 source review](m7-m6-update.md) · [Admission decisions](m7-admission.md) · [Luau examples](luau/README.md)

**Use the reference path until the candidate wins on the intended inputs with all its costs included.** Keep the same quality, eligibility, ordering, publication dates, grants and replay results. The new references target specific costs. They do not establish a 70% improvement in frame time, game memory or battery life.

[The combined cost ledger](m7-systems.md) includes `252` comparisons across 49 reference modules in four groups (original, follow-up, options and systems), with all ties, increases and adverse controls retained. A 70% saving is a target that only sets a label. [Choose a path by workload](m7-systems.md#choosing-a-path-for-a-specific-workload) for recovery, deformation, grid streaming, booking, rollback, field rebuilds, diplomacy, payroll, Luau, footstep queues or lesson eligibility. Cross-pillar architectural unifications (`FM-01`–`FM-10`) live in [architecture §12](m7-architecture.md#universal-living-world). The Round 6 decisions (label `ADR-M7-R6`, no separate file) are in [follow-up reviews](m7-five-rounds.md#round-6).

**Native suites.** Each suite pins its tests, exact counts and digest. Each kernel’s measurements, baseline and label are in the linked scorecard. `RenderCore v2` runs `R1`–`R12` (`92` Rust tests, digest `0xc492c69fcb506a98`; [scorecard](m7-kernel-evidence.md#render-core-v2)). **`WorldRenderCore v2`** runs `G1`–`G18` (`287` Rust tests, digest `0x78caec93678cf852`; [scorecard](m7-kernel-evidence.md#world-render-core-v2)). `AnimCore v2` runs `K1`–`K8` (`114` Rust tests, digest `0x4ce524f15155165d`; [scorecard](m7-kernel-evidence.md#anim-core-v2)). `PhysicsCore v2` runs `P1`–`P16` against reference kernels, not M6 (`123` Rust tests, digest `0xa1b5b0aedaeff61a`; [scorecard](m7-kernel-evidence.md#physics-core-v2)). The Jolt 5.7.0 [`jolt_v2/`](tools/jolt_v2/README.md) suite runs `J1`–`J6`; all six passed on 2026-12-22 on an Apple M5 (arm64), digest `0x1c3332814eaabd14`. Its historical figures were measured on an earlier version of the suite and no run was kept. `J1` and `J2` are elapsed time, `J4` has no fair baseline and `J5` compared different work. **`WorldSimCore v2`** runs `W1`–`W18` (`239` Rust tests, digest `0x89188b34fc6063a0`; [scorecard](m7-kernel-evidence.md#world-sim-core-v2)). **`OpsStudioCore v2`** runs `O1`–`O18` (`238` Rust tests, digest `0x14640506b7e1ec49`; [scorecard](m7-kernel-evidence.md#ops-studio-core-v2)). **`ProcGenCore v2`** runs `P1`–`P12` (`140` Rust tests, digest `0xe68200c7a6e8fdf8`; [scorecard](m7-kernel-evidence.md#procgen-core-v2)). `SimKernelVM v1.1` runs `K1`–`K6` (`53` Rust tests, digest `0x5776907a2bfd2081`; [scorecard](m7-kernel-evidence.md#sim-kernel-vm-v1)). The Rust kernels use safe Rust, `0` FMA and `0` `libm`.

**Shared budgets.** The WebGPU Core Uber-PSO target is `45 (51 ext) / 41 / 35 / 30` for DH / DL / MH / ML (`W0 18/17/13/11`, `W1 27(33)/24/22/19`; ML `4×∪1×` union `36 <= 45`), with strictly `1` ML/MH compute PSO `L6_SKINNING` and no ML/MH compute glyph blits or gameplay compute morphs ([capacity §7.2](m7-capacity.md#pipeline-inventory)). Pool 3 takes `109p` ML / `115–120p` MH / `427p` DA. Pool 5 takes `688.0 KiB` (`43/244p`) ML / `5,568.0 KiB` (`348p`, `354p` with the opt-in dense storm bank) DA / `7,744.0 KiB` (`484p`, `490p` with that bank) UltraCarve. `DirtyStripeTrackerV3` splits its clear (`1,024 / 4,096 B` for `8/32 MiB`). `L6 v4.1` skinning is split by tier (Desktop/MH `SkinnedVtx12`; ML `6 B` `SkinnedPlanar6` + demand-paged `PackedVel16`). `ColumnarReceiptRingV2` takes `96/128 KiB` with `meta_stream <= 5,120 B/tick`. Its eight slots hold 8 co-op ticks at ordinary load, and peak bursts limit the depth to 4. `NetRollbackRingV3` takes `96.0 KiB` (`84,992 B` Undo / `12,288 B` Transport / `1,024 B` Host). `DeltaRingV4` takes `81,920 B` of it as the first part of one byte pool for gameplay logs and physics deltas. `SZV-512 v2.1` uses Mode-4 for zero-run RLE and Mode-5 for the reversible occupancy-masked age rebase.

**Luau surface.** `SapphireHostApi v5.9` / `WorldHostAbi v5.9` is [described below](#luau-authoring-and-validation) and owned by [D35](subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md).

The [geometry and transfer study](m7-grid-transfer.md), [thermal standby study](m7-thermal-floor.md), [cooked mobile inventory](tools/mesh_census/README.md) and [human booking model](#book-the-human-trials) cover independent decisions.

## Compare the costs related to a package

```sh
python3 -ISB designs/tools/m7_experiments.py --work AK16
python3 -ISB designs/tools/m7_experiments.py --work R3.mobile R3 UX5a ED3.schema --json
```

Resolve each ID through the [work index](tools/m7_work.py). For each owning design see `modules` for the first visible link to each reference module and `check_sources` for the related test files. Line numbers there refer to the design. For tests linked in a participating acceptance row, see `receipt_checks` with line numbers in [the register](m7-acceptance.md). For example, the NV5 handoff to gameplay has guest quest checks in S71 and S77. A link in the register adds no cost rows. All 44 designs link to both checks and comparisons. All 49 reference modules are reachable. For example, L22 belongs to D5. D5 and D4 both link the rigid alternative. The `D3` package belongs to D7 and selects the physics collector controls. The `R3.mobile` handoff belongs to design D3. A future empty selection means there is no cost evidence here for that design.

Run every metric of each selected module exactly once across a request, including unrelated companion rows and higher costs. Match the selected rows against the published tables. Invalid IDs reject the batch before execution. Test links are references only. Use [impact review](../README.md#trace-a-change) for downstream effects and [full verification](../README.md#verification--tooling) for acceptance.

For example, `--work AK16 R3.mobile` selects 18 comparisons. The separate selections of ten and eleven share three [recovery controls](tools/test_m7_recovery_cut.py) for visits and key checks. For the separate compact replay peaks run `python3 -ISB designs/tools/test_m7_recovery_cut.py --benchmark-indexed`.

| Work IDs | Rows | Median ms | Paired elapsed reduction |
|---|---:|---:|---:|
| All four groups | 239 | 5,535 | Reference |
| D3 | 5 | 220 | 96.01% |
| AK16 | 9 | 611 | 88.97% |
| AN4 | 26 | 405 | 92.68% |
| R3.mobile R3 R3.mobile | 11 | 570 | 89.65% |
| UX5a ED3.schema | 31 | 799 | 85.50% |
| SL2 MD0 | 20 | 1,400 | 74.58% |
| LC9 PX1 PL3 | 9 | 389 | 93.00% |
| UX3 UX6 NV3 | 34 | 613 | 88.89% |

This table records the selection at measurement time. The two rows that use D19 now select 32 and 39 comparisons respectively, `LC9 PX1 PL3` selects 15, AK16 selects 10 and AN4 selects 28. Rerun the current selection before applying timings to it. After one warm-up, rotate the nine workloads for seven repetitions. Time each `--json` CLI from launch through output capture with CPython 3.9 on macOS ARM64. Compare with running `--all --json` and selecting the same modules from its results. Exact ordered rows agreed. Inspecting existing results without recomputation can be cheaper still. These are iteration times only.

For a separate same-input check on an earlier 3,505-test snapshot (the current offline suite also covers the Luau v5.9 IDL, migration, native `ProcGenCore v2`, `OpsStudioCore v2`, `WorldSimCore v2`, `SimKernelVM v1.1`, and DAG lockstep controls; `m7_experiments.py --all --jobs 6` also parallelizes experiment modules), one worker took 216.887 s in tests and six took 52.880 s (75.62% less). Running the entire checker with M6 source checks, analyzer, native controls and the original three playback binaries took 256.00 s and 90.30 s. These timings exclude the [fourth and fifth playbacks](m7-checks.md#native-checks). Total user CPU grew from 228.11 to 309.16 s. This single sequential pair includes other host activity. Choose `--jobs` according to available resources. All tests ran with both settings.

On the same earlier inputs, starting the independent report checks together and overlapping the pilot with the engine audit after the suite took 87.03 → 74.45 s with six workers and 82.30 → 70.96 s with eight. One pair per count, in opposite orders, gave the same 151 nonempty result lines after removing times, temporary paths and report order. Those runs preceded the fourth group. One worker reached 630 MiB. Do not add isolated process peaks. Account for buffered output and concurrent working sets on the CI host. A failing fourth group that emits 250,000 B still reports its error and prevents the test and pilot stages.

**Run the additional native checks independently.** The [native runner](tools/m7_native.py) builds the Rust and C++ controls in separate directories with bounded concurrency. A shared ARM64 host with Rust 1.99 and Clang 17 took median 10.302 s with one worker, 5.048 s with six and 4.173 s with eight for a full rebuild and replay. Three repetitions of the order 1, 6, 1, 8 gave the same stdout as the original sequential run. The default remains serial. Include compiler peaks when sizing the build host. These times cover the additional checks only.

**Validate recurring dates.** The [day-ordered reference](tools/experiments/society.py) preflights every occurrence before mutating its private calendar. A single occurrence needs no repeated search. For a shared first date, preserve original slot order through the final day. Otherwise merge first dates with a queue of successors. Adding one common positive period preserves day and slot order. Compare against a [separate day-by-day scan](tools/test_m7_society_dates.py) across 51,840 small calendars and clock combinations plus capacity edges. Test both the ordered journal and final dates.

In eight alternating forward and reverse comparisons on ARM64 CPython 3.9.6 after warm-up, median process time for the complete society report fell from 1,098.58 to 903.35 ms. A synthetic jump from 1,280 initial dates numbered 0–1,279 through day 12,799 at period 1,280 took 586.73 → 23.91 ms. Returning all 12,800 payments across ten shared days instead took 23.27 → 22.89 ms. Those two traces included the extra date sweep. The intermediate version without a common-date path took 23.46 ms for the ties. The 239 published cost rows at that snapshot stayed identical (the current ledger holds `252` across 49 modules). These changes accelerate the offline checker only.

## Run a focused test set

```sh
python3 -ISB designs/tools/m7_focus.py D3 --json
python3 -ISB designs/tools/m7_focus.py --design D3 --run --jobs 4
python3 -ISB designs/tools/m7_focus.py SC1 NV5 --run --jobs 4 --analyzer /path/to/luau-analyze
```

[The selector](tools/m7_focus.py) takes the union of the owning designs’ linked test sources, reviewed groups of related tests, the [package implementation checks](m7-integration.md) and links in the requested work’s own acceptance rows. In the JSON, check `work` for the resolved packages and designs, `designs` for each selection reason and `modules` for the ordered list used to run tests. An interface inherits its design, without inheriting its parent’s acceptance claims. A slice resolves to its package. In the example above, the D3 package and design D3 exercise different tests. Repeat `--design` to combine designs.

Choose `--tools` for plan, schedule, lookup, evidence and checker tests. Repeat `--suite` for exact named modules, for example `--suite needs --suite test_m7_impact_bulk.py`. The command resolves names without wildcards and de-duplicates them across all selection methods. A suite-only request can run without loading the plan graph. `--run` executes each selected module once. Pass `--analyzer` or `--cxx` together with `--run` for environment-dependent cases. The command rejects unknown work before execution, requires a registered suite with a passing test for each selected name and checks the source snapshot again at the end. A default or JSON listing runs no tests. [The reachability check](tools/test_m7_focus.py) compares the full union across 44 designs and tooling to the complete Python inventory. A focused pass can still miss a downstream consumer, native experiment, optional environment, device fault or publication conflict. Use the [impact report](../README.md#trace-a-change) and [full checker](../README.md#verification--tooling) before acceptance.

When a selected design, package assignment or acceptance row links to a registered suite whose file is missing, the focused runner names the suite and stops before discovery. A passing subset requires the whole selection. In D5, removing the cloth test or the linked S31 motion check independently must fail.

## Luau authoring and validation

**`SapphireHostApi v5.9` / `WorldHostAbi v5.9` surface (`FM-05`, `SC7`–`SC11`).** It stays compatible with `v5.8`/`v5.7`/`v5.6`/`v5.5`/`v5.4`/`v5.3`/`v5.2`/`v5.1`/`v5.0`/`v4.0`. The canonical IDL (`designs/tools/luau_api_idl.toml`) defines:

- **Domains.** `56` domain rows (`32 --@sim` + `24 --@stage`). `Stage.{light,post,mesh,decal}` are Stage rows. `Stage.jobs.*` sits in `Stage.render` bit `7`, `Stage.a11y.*` on `Stage.platform` bit `17`, `Stage.studio.*` on `Stage.debug` bit `8` `IS_DEV` and `LiveOps.*` on `sapphire.save`/`sapphire.ugc`. Every Sim and Stage runtime member declares its grants.
- **Entries.** `1,739` canonical IDL entries (`1,528` non-event members + `211` events = `182` Sim + `29` Stage), `2,219` discovery keys and `789` unique `wire_cmd_id`s with `0` collisions. `67` frozen `[[wire_buffers]]` include `SimCmd32`, `StageCmd32` and `SkernelHeader64` (`61` `align(16)`, `4` `align(8)`, `2` `align(4)`). `294` contiguous logical fastcalls span `0..=293`. The `133..=199` table range stays untouched for upstream Luau.
- **Types.** `11` handle tags `LUTAG 0..=10`. `Handle64` index and generation reject `LUTAG=5` `QueryBuffer64`, `LUTAG=8` `BitMask64<T>`, `LUTAG=9` `StructRef64` and `LUTAG=10` `KernelHandle64`. Stage resource kinds are `132`, `133` and `139..=157`. Sim and Wasm reject the Stage-only kinds `155..=157`. `v5_{sim,stage,cook,test}.d.luau` use `33` nominal units and `92` closed enums with zero `any` and zero `PodMap`. The runtime adds unified 35-bit-generation `FactToken64`, `BitMask64<T>`, `BatchView` + `ChunkSoA64`, constant-time 4-slot `DisclosureMapV2` and `EventRouter256V2`.
- **Interpreters.** `PredOp8 v2.2` has `24` ops with ASIMD and AVX2 paths (`sapphire_pred_vm`). `SimKernelVM v1.1` runs `K1`–`K6` with `53` tests and digest `0x5776907a2bfd2081`, `0` FMA, `0` `libm` and `0` mobile JIT. `ProcGenCore v2` has `140` tests and digest `0xe68200c7a6e8fdf8`, with `size_of` ABI layouts checked by `--check-abi` ([scorecard](m7-kernel-evidence.md#procgen-core-v2)).
- **Authoring.** `55` example modules (`21` v4 + `34` v5), `72` SARIF rules (`SAP001`–`SAP072`), `18` AI packs of at most `16,384 B` each that cover all `55` non-legacy domains, and AST-backed v4→v5 migration (`m7_migrate_v5.py`). `v4`, `v5.0`–`v5.8` and `G1` scripts keep working.
- **Gates.** `v5_bench.py` runs Gates 1–15 on real Luau `0.740`, and `test_m7_luau_v5_native.py` has `86` tests. Counted host calls fall as follows. CPU times and their labels are in the [gate table](m7-optimization.md#round-6).

| Gate | Host calls | Cut | Digest |
|---|---:|---:|---|
| 10 | 400 → 3 | −99.25% | `0xf17226eeede56208` |
| 11 `sim_jobs_value_structs_and_kernel_dispatch` | 1,026 → 8 | −99.22% | `0x3d3ec696132d9905` |
| 12 `living_world_batch_sim_and_query`, synthetic with different query outputs | 896 → 7 | −99.22% | `0x73bfbc82c686eef6` |
| 12 district preview, identical `LivingCmd32` output | 1 → 1 | 0% | `0x835518c5660dbfa5` |
| 13 `ui_audio_debug_coop_batch` | 400 → 6 | −98.50% | `0xabcc405b44f85a59` |
| 14 `procgen_mesh_tex_noise_wfc_batch` | 512 → 6 | −98.83% | `0x03fcfb25f7f43933` |
| 15 `pillar02_nav_ai_swarm_env_stage_batch` | 576 → 9 (`18,000` fastcall hits) | −98.44% | `0x87cb0e8b0b604bd9` |

The Gate 15 CPU time is `21.94 → 3.75 µs` (`−82.9%`). Check IDL parity with `python3 -ISB designs/tools/m7_api.py --check-idl`.

**Check the control flow as well as the types.** For the [transaction lessons](luau/README.md#read-a-failed-edit-check) use one classification of known conditions and forced iterations for reservation, checked errors, Ward Order, transaction count and listener reachability. Check a literal zero step in both directions, a rounded counter that cannot advance, a return inside a guaranteed first trip and a `continue` that still reaches a command in the `until` test. For an unconditional loop only actual exits carry facts to following code. A known non-terminating installer cannot register a later listener. For a direct conditional expression, follow the selected arm of a known guard and reject forced exits in the guard itself. With an unknown guard, require at least one arm that can continue. Check nested choices, parentheses and casts as well. Runtime reservations remain authoritative. The [control cases](tools/test_m7_needs_commands.py) include both valid and rejected requests. The measured batch comparisons below precede these extra loop checks.

### Parse and check batches

Use [one invocation per edit batch](luau/README.md#review-several-edits). The parser reads up to 16 independent sources with one fresh allocator, table and visitor per file. Send a count, then a four-byte big-endian length and the UTF-8 snapshot for each file. Normalize CRLF to LF on read. The strict edit path also strips trailing line feeds from the example body. The Python driver sends at most 64 KiB of input payload per group. The helper independently limits each frame and the entire serialized reply to 64 KiB. A small input can generate a much larger tree. The output cap prevents those dense trees accumulating across 16 files. The helper publishes complete ordered rows or none. On a group rejection, malformed response, timeout or overflow, parse the original snapshots individually. A syntax error never assigns the group’s diagnosis to an unrelated file.

Both `--preview-many` and repeated `--check` use this path. Only strict edits get the typed visitor and separate reference pass. Each occurrence rereads the file. Only missing, unchanged-by-the-user **reference** trees may be prepared together and retained within that session. Validate the exact original again if it changes. Never reuse a user tree, grant estimate or analyzer verdict across requests. Successful files keep their own estimates in the batch report even when another file fails. For 17 distinct shifted starters this reduced the parser work from 34 single invocations to two grouped and two single invocations, excluding helper verification. Analyzer invocations fell from 34 to four.

[Raw measurements](tools/luau_types/batch_parser_arm64.json) used the [balanced comparison](tools/luau_types/batch_parser.py) with a warm helper and Luau 0.740 on macOS ARM64. Each arm creates one session, reads every input and runs the complete checks. The middle arm groups the analyzer only. The last groups both the parser and the analyzer. Run all six orders twice, compare the full results to individual checks on every run and discard the warm-up. Times are independent medians in ms. Both percentage columns report the median paired time saved by the last arm. Exclude CLI startup, JSON emission, comparison and VM execution.

| Case | Files | Individual | Analyzer only | Both | vs individual | vs analyzer only |
|---|---:|---:|---:|---:|---:|---:|
| First two | 2 | 58.426 | 44.059 | 41.836 | 27.94% | 4.84% |
| First four | 4 | 110.687 | 61.015 | 52.996 | 51.78% | 12.96% |
| Original set | 14 | 356.295 | 109.866 | 78.192 | 77.61% | 29.97% |
| All runtime starters | 17 | 409.332 | 140.713 | 100.667 | 75.14% | 27.84% |
| All runtime starters shifted one line | 17 | 453.749 | 184.407 | 109.531 | 76.04% | 40.54% |
| Last file fails strict analysis | 14 | 351.982 | 176.764 | 142.784 | 59.41% | 19.17% |
| Same strict failure throughout | 14 | 375.427 | 419.532 | 383.788 | −3.49% | 8.30% |
| Last file has invalid syntax | 14 | 339.169 | 113.857 | 116.106 | 65.58% | −2.09% |

**When many files need diagnostics**, add `--jobs 4` or `--jobs 8` to a repeated `--check`. Only the individual rechecks run concurrently. Every retry uses its own negative control, wrapper, temporary directory and exact captured source. Workers return diagnostics in request order. One worker remains the default. For zero or one recheck the pool never starts. The 14-error case still launches 30 analyzer processes in total, including the failed group attempt. Reserve memory for up to eight concurrent analyzers before enabling eight workers. A missing worker pool falls back to serial retries.

| 14 files in a separate measurement | 1 worker | 4 workers | 8 workers | Paired saving, 8 vs 1 | Wins |
|---|---:|---:|---:|---:|---:|
| Clean | 81.898 | 82.071 | 81.090 | 0.73% | 7/12 |
| One error | 145.833 | 146.621 | 146.604 | 0.77% | 7/12 |
| Seven distinct errors | 268.342 | 166.306 | 154.391 | 42.56% | 12/12 |
| Fourteen distinct errors | 390.892 | 177.351 | 156.806 | 59.85% | 12/12 |
| One error repeated fourteen times | 398.999 | 186.817 | 166.963 | 57.92% | 12/12 |

For the diagnostic runs take the median of `100 × (1 − time₈/time₁)` over the 12 rounds. With one error, eight workers won seven rounds despite a 0.53% higher independent median. Neither the clean nor the one-error case starts a pool. Treat those small differences as noise.

For valid dense groups with 2, 8 and 16 files, the largest traced Python peaks across four pairs were 16,058,199 / 4,844,555 / 3,013,450 B with separate parsing and 16,053,673 / 4,843,926 / 3,012,284 B with the capped path. Both used the real analyzer. These counts exclude child processes, native buffers and untraced allocations. Treat these as comparable memory use. See [protocol tests](tools/test_m7_edit_frames.py), [snapshot and fallback tests](tools/test_m7_needs_batch.py) and [analyzer controls](tools/test_m7_strict_group.py).

```sh
python3 -ISB designs/tools/luau_types/batch_parser.py --analyzer /path/to/luau-analyze
python3 -ISB designs/tools/luau_types/batch_parser.py --analyzer /path/to/luau-analyze --diagnostics
python3 -ISB designs/tools/luau_types/batch_parser.py --analyzer /path/to/luau-analyze --memory
```

### Strict checks across several Luau files

Use the existing `m7_needs.py --check STARTER FILE` option once per input with a single trusted Luau 0.740 `--analyzer`. The [checker](tools/m7_needs.py) validates all options before opening files. It reads each occurrence once, checks its own Sim or Stage header, parses and checks the starter constraints and keeps its grant estimate private until strict success. The [strict driver](tools/m7_edit.py) groups up to 16 inputs. It writes separate guarded modules with flat generated names in a fresh working directory. It never combines scripts, exposes the caller’s project directory to Luau or shares a script’s local environment. The original 64 KiB source limit still applies to each file.

For two or more strict inputs the first analyzer process must return one distinct read-only control failure per module with the expected line and column. The second checks the actual wrappers. Only a successful process with empty stdout and stderr clears any file. For location-bearing diagnostics, including recognized property mismatch continuations, try the remaining modules together once more if at least two remain. A location can only choose the retry set. The retry must independently finish silently. For every uncleared file, including any warning, use the original isolated probe and analyzer to produce exact diagnostics on the same snapshot. Missing or malformed probes, timeouts and unrecognized output fall back to individual checks. Each optional analyzer invocation has a 5-second timeout, at most three per group. Each optional parser group has its own 5-second timeout, one for the inputs and at most one for the references. Individual analyzer checks retain their two 30-second subprocess limits. Single-file checks and VM execution are unchanged.

Before parser grouping, observed on arm64 macOS with the pinned analyzer over seven warm alternating rounds of the existing parser and D35 checks plus strict analysis. Both arms use one fresh shared parser and inventory session per round. Inputs and analyzer binaries were local, with the helper already built. Times include reading the edited sources, wrapper preparation and subprocess startup. They exclude Python CLI startup, JSON serialization and any VM execution. Each row reports independent medians and median paired time saved, calculated before rounding.

| Workload | Individual checks | Grouped checks | Paired savings | Analyzer processes |
| --- | ---: | ---: | ---: | ---: |
| First 2 runtime starters | 57.704 ms | 43.972 ms | 23.71% | 4 to 2 |
| First 4 | 102.798 ms | 55.692 ms | 45.64% | 8 to 2 |
| Original 14 runtime starters | 330.509 ms | 108.538 ms | 67.13% | 28 to 2 |
| First 13 followed by Knell with `ev.heath` | 339.527 ms | 172.257 ms | 49.77% | 28 to 5 |
| 14 occurrences of that invalid Knell file | 387.958 ms | 433.376 ms | −12.20% | 28 to 30 |

The clean 14-file run averaged 7.753 ms per file at the batch median. A group with errors throughout pays for both the group attempt and individual checks. No one-file or runtime speedup follows from this comparison. On the three 14-file inputs, the real CLI returned exactly the same ordered JSON data as the individual checks, including diagnostics, failure phases and grants withheld. The [controls](tools/test_m7_strict_group.py) also check repeated paths, wrong module access, disabled imports and globals, malformed probe identity, timeouts, warning-only output and a singleton remainder.

To reproduce the correctness checks from the kit root, set `LUAU_ANALYZER` to the trusted analyzer path and run `python3 -ISB designs/tools/test_m7_strict_group.py`. For the comparison, use this fixed order, `sim stage witness scene quest surge atomic signal_hud consent receipts beacon whistle_input whistle saddle`. Export each `m7_api.starter(name)` to a separate temporary UTF-8 file. Pass the same ordered list of `(name, path)` pairs and analyzer path to arms 0 and 1 of [`batch_parser.timed`](tools/luau_types/batch_parser.py). Arm 0 loops over `m7_needs.check_example` with one fresh session. Arm 1 disables `_group_trees` for the analyzer-only comparison. Calling `m7_needs.batch` directly now groups both stages. For the failing control, change `ev.health` to `ev.heath` in a second temporary copy of `sim`. Supply it after the first thirteen inputs or as all fourteen inputs. Compare the full individual result list with the batch’s `results` before accepting a timing.

Comparisons of 304 reports over 48 sources matched the corresponding single-file CLI results. Another 228 raw diagnostic comparisons matched the stock analyzer. Replacing an on-disk edit while the first probe ran left the current strict batch on its captured bytes. The next batch saw the change. These tests cover Luau 0.740 on this host.

### Repeated edits and normalized examples

For recognized Luau 0.740 property mismatch continuations, including two multiline table types, use the primary location to select a possible retry group. Only an independent silent retry can clear the remaining modules. Keep individual checks for every uncleared input and for unfamiliar output. Reject even whitespace-only output on an otherwise silent one-file check.

Across seven alternating warm pairs on macOS arm64 using those 14 inputs followed by `ward` and a final Knell `sim` edit, a five-line property mismatch took 449.481 → 186.582 ms (57.88% median paired savings) and 34 → 5 analyzer processes. Append `local function _f(x:{y:{z:string}}):{y:{z:number}} return x end` on a new line. Reversing the edit to return `{y:{z:string}}` at that same path kept two processes (1.33% median paired regression). Repeating the invalid path 16 times kept 34 processes (1.37% regression). Full ordered results agreed. Times include fresh sessions, reads, parsing, grants and strict subprocesses, excluding Python CLI startup and serialization.

The [formatter review](tools/m7_format.py) now uses private copies of the pinned config and eight complete bodies. Require distinct per-file verification messages and exact output against the archived captures on both passes with StyLua 2.6.0. Use `--separate` alongside `--stylua PATH` to replay individual stdin checks if the verbose output differs. Fifteen alternating warm pairs of `review(source, path, separate=True)` against `review(source, path)` took 59.072 → 18.013 ms (69.65% median paired savings), including the version check, verification, temporary files and cleanup. The process count fell from 17 to 3. Reports matched byte for byte. D35 source text was in memory before timing. The archived classifications, score and qualification limits are unchanged.

### Reuse only unchanged reference examples

[The edit session](tools/m7_needs.py) reads the trusted source for each check. Reuse fence extraction only when the complete design text matches, and retain just the last published syntax tree for each starter, keyed by exact selected text. Continue reading, parsing, checking grants and strictly analyzing each edit. The [tests](tools/test_m7_needs_batch.py) cover same-length changes, malformed refreshes, reordered duplicates and return to a previous source.

[The 132-request comparison](tools/luau_types/batch_edits.py) checked the complete ordered results against the uncached version. On two runs of eight alternating pairs per workload the median paired savings were 25.2/26.3% for 16 Surge edits, 22.4/23.1% for Knell and 21.0/22.0% for mixed Sim and Stage. Sixteen pilot errors saved 45.6/41.1%. Single requests and distinct examples showed little change. A full session with two documents and 17 reference trees retained about 1,154 KiB in traced Python allocations. Release the session after each batch. See [the procedure](tools/luau_types/README.md) before comparing other hosts.

### Linked projects and discovery

Preflight shares a parser and catalogue with EditSession and detaches reports, including nested event producers. Sim option records are checked against the selected starter. The Ward pair uses its already verified lesson AST. Cook and Stage retain project-specific schemas. Missing schemas are reported. Harbor checks module control flow for returns or loops ahead of required registrations.

Linked Ward and Signal edits and trusted Harbor, Signal and Echo installers queue the precise source body, path and wrapper already inspected. After linking, submit wrappers together for strict analysis. Require the existing negative control for every file and a silent clean group. Replay unconfirmed modules individually in authored order with the one-file path mapper. Invalid links never reach strict analysis. Neither a mutable report nor a changed file can alter the queued snapshots.

Require all registrations to be reachable. Resolve an aliased or replaced function to the body installed by that call. Apply the same transaction, role and reservation checks as for an inline handler. The public Ward files are digest-pinned independently of the edited copy. Update the two `PUBLISHED` hashes in [the lesson driver](tools/m7_ward.py) only after reviewing intended changes and rerunning both trusted hosts. A write-only answer rename needs fixes in the predicate and HUD. Run [the check on the whole pair](luau/README.md#connect-a-named-character-to-the-hud).

| Case | Before (ms) | After (ms) | Strict child processes |
| --- | ---: | ---: | ---: |
| Edited Ward answer key, 2 modules | 60.83 | 46.15 | 4 to 2 |
| Edited Signal quest key, 4 modules | 91.57 | 48.21 | 8 to 2 |
| Signal and Echo combined assembly, 6 installs | 128.20 | 55.12 | 12 to 2 |
| Harbor assembly, 5 modules | 132.03 | 71.05 | 10 to 2 |

The first three rows used 14 warm repetitions, Harbor 10. Times include a new parser check, catalogue, project preflight and strict subprocesses on ARM64 macOS with Python 3.9 and Luau 0.740. Compare individual strict checks with the grouped path on the same linked sources. Exclude CLI startup and VM execution. Sorted JSON and first diagnostics agreed. A final mixed-error replay cut Signal’s last-file failure from 86.94 to 70.97 ms. First and simultaneous failures took about 69 ms against 41–43 ms. Keep the individual path when diagnosing failures.

The [scope tests](tools/test_m7_context_suggestions.py) check an optional player guard and seven nonempty ordered subsets of `:cooldown(3)`, `:priority(1)` and `:confirmed_only()` for both Knell forms. All 15 passed strict analysis. Check the edited source before reading grants. Suggestions retire on a changed wrapper or starter. In a 17-query missed-lookup set, five returned an edit and ten supplied constraints. A fresh snapshot plus these queries took 5.38 → 5.44 ms median over nine warm trials. The [scheduling declarations](tools/luau_types/README.md#full-scheduling-declarations) separately reduced warm type-check cost by 15.4% and 17.0% at 256 sites. Neither measurement includes game dispatch.

### Combine the three lessons

[Check ownership across lessons](luau/README.md#check-several-lessons-in-one-game) before running any strict analyzer. The [regression cases](tools/test_m7_compose.py) find three conflicts in a pair of separately valid projects once Harbor and the M6 Ward convention are selected, including decimal escapes. The same spelling across independent registries passes. Each edit is read once. All nine unique modules use their own pilot wrappers. No estimate is returned after any failure.

On the published files, checking the three separately took 161.61 ms and the combined check took 86.11 ms (46.99% median paired reduction). With Night Watch, 162.00 → 85.69 ms (47.09%). The first arm calls `m7_ward.check`, `m7_signal.check` and `m7_harbor._preflight` on the published Harbor setup and exports. The second calls `m7_compose.check` with all three projects, adding cross-registry checks and removing a second copy of the input pair. Both arms used the pinned analyzer on macOS ARM64, six analyzer launches vs two. One warm-up and 11 alternating elapsed-time pairs per case, excluding Python launch and printing. For Night Watch use the quest `night_watch`, objective `recover_lens`, count 3 and HUD `night_meter`.

Producer browsing links all 125 Sim and eight Stage legacy D35 catalogue events in [the catalogue](tools/test_m7_event_discovery.py) (the canonical `SapphireHostApi v5.9` IDL holds `182` Sim and `29` Stage events = `211` total). Seventeen direct sites and 122 unassigned Sim bits are retained. Of 258 distinct producer-qualified spellings, 249 get a new exact hint on a miss. The others already resolve. A differential check matched 1,991 ordered lookup results and 2,210 grant outcomes. Across 41 warm alternating host CPU pairs, 249 text suggestions took 2,134 → 966 µs. Quest browsing gained four signals at a paired cost of 7 µs and grew from 1,230 to 5,768 JSON bytes. All 86 owner spellings grew from 149,827 to 377,812 B. Limit the request to the owners you need. Timings exclude startup and serialization.

### Scope a bundle or repair a link

Use [selected bundles](luau/README.md#put-a-small-reference-alongside-an-edit) with exact starter names. The full scoped edit bundle was 81,814 UTF-8 bytes with its final newline. Ward needed 8,177 B (90.0% less), Signal 13,427 B (83.6%) and Harbor 21,032 B (74.3%). Across nine rotating warm repetitions, selected bundles took 134, 140 and 139 ms against 268, 558 and 701 ms for two, four and five separate process launches. The full bundle took 134–141 ms. All paths still check the full publication. For a single raw edit use `--edit` to avoid JSON overhead.

Caching immutable lookup metadata per inventory reduced median in-process time for 376 hits plus 750 misses from 6.669 to 4.058 ms over 30 alternating pairs. It retained about 6.4 KB more. A fresh single hit stayed at 6.539 and 6.567 ms. The [eight repaired references](tools/test_m7_link_repairs.py) include escaped strings, a multiline key and signed hex. Re-encoding the parsed value matched only one original token. All eight source-range replacements passed the strict project checks. Failed Ward and Signal reports grew by 277 and 461 unindented bytes in those examples. Successful output stayed unchanged.

Six prior combinations of installation calls, typed aliases and predicate mutation could pass static checks yet fail in the VM. Check directly resolved helper chains, typed callback assignments and predicate aliases to libraries before reporting grants. Retain the VM test for unresolved effects and termination.

Across 1,126 runtime singleton and pair queries, the [project hint](luau/README.md#when-no-starter-uses-every-name) linked 64 of 750 misses to a unique project, 63 Harbor and one Signal. It adds 375–378 B on the matched responses. A warm sweep of the 750 misses took 2.83 → 3.05 ms in process. It leaves status, warnings and grants unchanged. The largest scoped singleton or pair in that set was 6,375 B.

The [command checks](tools/test_m7_needs_commands.py) follow comparisons, argument evaluation, short-circuit arms, literal helper bindings and the order of submissions. They caught an extra atomic submission inside a comparison and an order to an inactive guard. The valid guarded comparison also passes. Keep the [linked and VM checks](luau/README.md#read-a-failed-edit-check). A syntactically valid branch can still omit its intended result. For malformed source, the first 0.740 parser error now retains bounded, printable advice and the original source location. All twelve tested syntax errors gained context.

## Rebuilding saved state

### D24 private resident restore

[Carry the sift parent](tools/residents/README.md#heap-sift-trial) during private heapsort. Promote child slots into the hole. Compare at each level for 16-bit entries. For 18-bit entries, after a child wins the first comparison, descend to a leaf and repair upward below that first winner. Count d child levels inspected, including the final comparison even if the parent stays put. Reserve up to 3d bucket reads, 3d owner reads and 2d writes. The native trials assume validated bindings and R = C. Preflight physical limits separately. Keep the complete binding checks, canonical unsigned tie order, H2, cyclic run and exact search limit. Preserve the original physical reservation including the packed destination and neighboring-bit updates.

In two 32-pair host Rust trials at each of 18 size and distribution combinations, full random heap medians fell 4.9–5.4% MC and 7.6–7.9% DA. Collision medians fell 4.2–4.6% and 15.3–15.8% respectively. Some individual pairs regressed. These are heap comparisons only. The faster existing cursor and radix routes retain their independent conditions. There is no gameplay or device credit.

### Restore checks and limits

- The unpatched resident.rs, radix.rs and captured records remain unchanged. The optional source patch applies to a fresh copy and compiled under Rust 1.99.0 with `-O -Dwarnings`. Both checks passed at MC and DA. The 1,152 timed pairs compared every output byte and exact probe count against the independent scalar or inverse-hash reference. Wins were 567/576 and 562/576. The first warmup of each case checks P−1 denial.
- Python 3.9.6 process CPU medians for three alternating attempts each, with fixtures and comparison excluded, fell 890.655 → 323.138 ms MC (63.7%) and 4052.021 → 1547.771 ms DA (61.8%) on the full collision cases. Packed hashes matched and exact logical charges stayed 312,512,500 / 4,999,816,593. Bucket reads fell 1,111,037 → 831,629 and 5,031,679 → 3,856,443. Owner reads fell 1,025,625 → 746,217 and 4,690,017 → 3,514,781. Writes fell 768,794 → 492,205 and 3,457,364 → 2,206,615.
- Initializing the poisoned private image directly eliminated the temporary fill list and old slice contents. One tracemalloc run on 1/16 occupancy measured 727,104 → 321,949 B MC, 2,902,080 → 1,300,756 B DA. These are Python high-water results. No native allocation credit.
- Correctness controls reject boolean and floating-point slot aliases plus malformed synthetic homes, test each counter one short after preflight and cover full or partial deep heaps, sparse slots and cyclic ties. The original 79-WU D25 incident remains independent and fails both original physical-step caps.

## Optional earlier engineering inputs for the long soaks

Run `python3 -ISB designs/tools/m7_soak_window.py` for the [8/30/4 schedule](m7-delivery.md). Use `--json` for 486 jobs with 39 nested helper assignments in working days. WS4 supplies the last direct Q input on day 110.5. NW2 supplies the last R input on day 126.5. Ordered engineering readiness comes on day 133 for Q and on day 164 for R. This leaves 22.5 working days for Q diagnostics and 37.5 for R, 31 of them after Q readiness. Use early builds for diagnostics. Repeat invalidated evidence and verify the complete roster on matching builds. Start the ten-year S47 cohort only from sealed S.

**Five-owner comparisons.** Run the same command with `--five-owner`, `--price-interfaces` or `--positive` to reproduce the three earlier models below. Add `--json` for 488 assignments in half-days. The default within each comparison keeps assignments on their original owners. Use `--cross-trained` to test reassignments. Reproduce the independent checks with `python3 -ISB designs/tools/test_m7_soak_window.py`. These comparisons leave the active schedule unchanged.

Days count from the assumed external M6 handoff and include D0. This comparison can't verify the handoff: [`verify-m6-handoff`](m7-plan.md#m6-handoff) does. Each arrow shows the last required engineering input finishing under the existing order and the trial order. Q joins the registered S44.Q and S47.Q providers. R joins S47.R and S86.R including the S47.R rerun, live NW2 and NW4, NW0 and ST8.

| Interface accounting | Q inputs | Q receipt | R inputs | R receipt | Elapsed | Earlier / later assignments | Largest delay |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Parent | 355 → 331.5 | 385.5 | 507 → 443.5 | 663.5 | 703 | 6 / 16 | +12.0 |
| Fixed prices | 357.5 → 336 | 384.5 | 508.5 → 444.5 | 663.5 | 704 | 10 / 23 | +12.0 |
| Positive split witness | 357.5 → 336 | 385.5 | 509 → 444 | 663.5 | 703.5 | 7 / 21 | +12.0 |

Try moving each Q provider or its charged interfaces earlier in contiguous slots on the same owner’s queue. Preserve each Q soak provider's deadline. From the first active R prerequisite, try earlier same-owner slots for the required R jobs and their R prerequisites. Where a dependency blocks a move, try up to two further rotations, each within three places. Replay immediate handoffs and reject infeasible moves. This bounded search supplies examples. It proves no minimum for either input date.

The separate `--cross-trained` sensitivity allows reassignment only from the R cut, preserving work already underway. It redispatches the suffix with the providers first, then exchanges one pair of priorities at a time until every receipt holds again. R inputs finish on days 442.5 / 444 / 442.5 at the cost of 99 / 100 / 97 owner changes in table order. Earlier/later counts are 18/40, 28/61 and 22/61. Worst delays are +12, +12 and +13.5 days. Charge retraining, transitions, coordination and any extra idle or device waits separately before relying on this alternative. Even the fixed-owner order requires confirming displaced work with owners.

All six trials preserve the 3,301.5 owner-days, individual half-day durations, A and H barriers, D3 finish reserve, campaign join, 20 integration finishes and 20 ordered receipt dates. The earlier dates allow planning of independent runs on matched builds. They grant no qualification or signed-build credit. Repeat invalidated evidence, retain fixture realms and overlays at R, require the full live and signed S86.S run, run one serial S47 year at P, Q and R, and run the ten-year S47 cohort only from the sealed S build.

The [independent check](tools/test_m7_soak_window.py) proves a minimum for R inputs conditional on each frozen start. The chain `BS0 → BS2.volume_handle → BS2 → HI8 → NW2` requires 119 half-days even with unlimited staff. From the R cuts at days 383 / 384.5 / 383, the cross-trained assignments reach the respective earliest possible dates of 442.5 / 444 / 442.5. All five owners are busy in the first half-day of each cut. Four jobs cross each cut at day 383. None crosses the one at day 384.5. Personal time off there requires a new plan.

Validate every duty before sharing an input date. NW2 and NW4 are both direct S86.R owners and participants in the S47.R rerun. With fixed interface prices LC9 finishes on day 669.5, half a day before CR5, or a day before it with reassigned staff. In the other two models they finish together, on day 669.5. Wait for all non-H work at `H.ready`, when the model would start L32. LC9 still requires the S108 rehearsal for acceptance. The engineering model budgets zero time for S108 play, delayed recalls, review and signatures. Sign S125 only after both S108 decisions and independent animation review. Keep the [58 human histories](m7-life-trials.md) separate, including the 4 S rehearsals (adding `("merchant", "selective")` on `MH Android`) and 24 H independent 100-hour campaigns. Both S arms and the animation sign-off gate L32. The final H cohort starts on the release candidate, strictly after all S recalls.

### Book the human trials

Start with the [qualification plan](m7-qualification.md) and [LC9 brief](m7-plan.md#pkg-lc9). The [8/30/4 schedule](m7-delivery.md) reaches S engineering readiness on day 174.5 after LC9 integration and the AK20 harness. Start the [20 checkpoints](m7-qualification.md#checkpoints) with PREP for resources and PACE for the common calendar. After sealing S, follow the [study order](m7-campaign.md#study-start). Obtain all non-H approvals, both S108 decisions and signed S125 before starting the remaining 25.5 engineering days. Seal the final build after L36 and repeat with fresh H participants. Keep the full [release sequence](m7-schedule.md#release-sequence) and [independent animation review](m7-animation.md#ak20) at both gates.

```sh
python3 -ISB designs/tools/m7_work.py LC9
python3 -ISB designs/tools/m7_qualification.py --json
python3 -ISB designs/tools/m7_qualification.py --assignments
python3 -ISB designs/tools/m7_qualification.py --appointments 15
```

The last command shows the first pacing alternative. Use 10 for the default or 20, 24 and 25 separately to inspect the other conditional calendars. [Verify saved plans](m7-checks.md#trial-calendars) before making real bookings. These commands allocate roles and time. Only witnessed runs and independent decisions can qualify a build.

#### Assign the readers

Reserve four hours per person per working day, up to 20 per week, separately from engineering, observation, interviews and animation. Check training, language, accessibility, conflicts, leave and relief against actual names. Calibrate with unrelated examples before enrollment. Choose the primary or weekly relief roster **before dispatch** in each wave.

| Wave | Scripts · readers × days | Human histories | Human review hours | Human readers × days | Peak human hours per reader over the window | Total hours reserved |
|---|---:|---:|---:|---:|---:|---:|
| S | 12 × 2 | 14 | 156 | 12 × 4 | 13 | 288 |
| H | 24 × 1 | 44 | 664 | 28 × 6 | 24 | 768 |

1. **After the 24 references and before enrollment**, each assigned reader takes two complete four-hour script comparisons in S or one in H. Exclude each script reader from the corresponding human route and magic policy. Check exposures again if staffing changes.
2. **After the last recall and joint packet admission**, each member of the assigned pair independently reads the whole history. Budget per reader 11 hours for a campaign, 13 for Continuity, five for One town and two for a short study. Assign the two H replicates of each life study to different pairs and keep variants of a route apart. Hide ratings for recall matching and record judgments before reconciliation. Leave unresolved cells open.
3. **If a campaign read crosses a week**, keep both readers and private notes. A replacement restarts their full read. Check availability again and add time for backlog, disputes or coverage gaps. Never change allocations mid-read.

The four windows take **13 working days**. Reserve **1,280 reader-hours** for **1,012 hours** of work (252 S + 760 H). The primary windows reserve 1,056 hours, leaving 44 spare within the windows. Protect the remaining 224 separately for relief and extensions. Add training, breaks, languages and adjudication.

**Weekly relief.** If daily dispatch cannot be staffed, recheck all conflicts. Book six script readers per affected wave for one week, four scripts each. For human review reserve 10 readers for one week in S or 18 for two weeks in H. This moves S by four working days (0.8 week) or H by eight (1.6 weeks). Using both adds 2.4 weeks. Recalculate the affected dates before booking participants.

#### Book the participants and equipment

Keep **ten active hours per week** in both waves unless a [separate representative comparison](m7-life-trials.md#continuity-pace) supports a faster pace. Test feasibility at 15 first. Each faster calendar requires its own independent approval before recruitment and the common lock. Check sustained enjoyment, agency, delayed recall, access, fatigue and withdrawals against prespecified limits. Keep participation voluntary. No pilot participant, exposure or hour counts toward qualification. If evidence is late or inconclusive, retain ten. Never switch a live cohort.

Only the one S and two H 300-hour Continuity players can exceed ten. The two H histories run concurrently. The other 55 players keep at most two one-hour sessions a day and ten a week. Each row includes 40 engineering weeks, 2.6 weeks of review, both waves of play and one to two weeks of recall per wave. The range varies only the recall delay. Add [script execution and uncovered waits](m7-acceleration.md#protect-the-remaining-dates), including any blocking validation time. Interviewer counts include the maximum across the modeled backup schedules where applicable.

| Continuity h/week | Play weeks per wave | Peak starts/week S / H | Observers S / H | Interviewers to reserve S / H | Physical units S / H | Of those, ML Android S / H | Weeks from handoff |
|---|---:|---:|---:|---:|---:|---:|---:|
| **10** | 30 | 30 / 112 | 2 / 5 | 2 / 3 | 10 / 17 | 2 / 4 | **104.6–106.6** |
| 15 if approved | 20 | 44 / 168 | 2 / 7 | 2 / 3 | 10 / 21 | 2 / 4 | 84.6–86.6 |
| 20 if approved | 15 | 64 / 230 | 5 / 14 | 3 / 8 | 14 / 44 | 2 / 7 | 74.6–76.6 |
| 24 if approved | 13 | 74 / 270 | 6 / 18 | 3 / 7 | 14 / 44 | 2 / 7 | 70.6–72.6 |
| 25 if approved | 12 | 77 / 284 | 5 / 16 | 3 / 6 | 14 / 44 | 2 / 7 | 68.6–70.6 |

**Check each appointment.** Across five weekdays, allow two, three or four Continuity starts a day at 10, 15 or 20 hours respectively. At 10 and 15 hours, keep at least 90 minutes between starts for a returning player or observer that day and cap each observer at 24 starts a week. At 15 hours the seven H observers have just two spare starts over 20 weeks (`7 × 24 × 20 − 3,358`). For 20, 24 and 25 keep 30 minutes for the player after each session and any checkpoint interview before another start. Allow 15 minutes of observer turnover per start and staff at most five days each week per person. Reserve qualified relief. Add real setup, access, loads, pauses and excluded time.

**Compare the two shorter calendars.** At 24 hours, four starts Monday–Saturday for twelve full weeks leave twelve hours for Monday–Wednesday of week 13. Hold Thursday–Saturday for up to three missed days per player and book a separate Saturday shift. At 25 hours, five starts Monday–Friday fill twelve weeks. Offer an optional reserve week per wave for missed days. Charge actual extensions. Rebuild any affected appointments around active seconds without overtime or extra daily starts. Check [attendance and access risks](release-study/continuity/README.md) before selecting either.

**Protect recall.** Reserve interviewers separately from observers for 15-minute checkpoints and 30-minute follow-ups. The calendar tests seven and fourteen days. Collect one private uncued recall per player 168–336 hours after the actual last active second. Check holidays and alternative times inside that window. For 20, 24 and 25 the separate protected calendars reserve first and backup slots. These cost 29 extra interviewer-hours across the 58 histories (7 S + 22 H). Use a backup only for a miss before contact. Never repeat a question or replace the first answer. A missed recall stays open.

**Time the device reset.** At 10 and 15 hours, keep a physical unit of the assigned tier and OS per history through its last play week. Time the witnessed archive, privacy reset, reinstall, verification and isolation before reuse. Add devices or rebook if needed. At 20, 24 and 25 reserve a dedicated unit for every history. Budget spares and independent controls separately.

**Count labor once.** The [two arms](m7-life-trials.md#additional-production-and-elapsed-time) take 4,237 active player hours (879 S + 3,358 H), equal observation, interviews on both sides and 1,012 hours of review, totaling **9,650 person-hours**. Add 15 minutes of observer turnaround per start, including the last (1,059.25 hours). This gives 10,709.25 before observer breaks and spare reader capacity. At 20 hours, for example, add 730 hours of minimum observer breaks if paid separately, 268 extra booked reader-hours and 29 interviewer-hours for backups. That reserves **11,736.25 person-hours** before longer gaps, training, additional relief, administration and repeats.

**Allow for reruns.** The [rating limits](m7-campaign.md#observe-a-life) allow at most one of 88 ratings in S and six of 336 in H below 3. Retain every per-run and checkpoint rule. In the [independent 1% low-rating example](release-study/README.md), about 95% of H waves meet the pooled count and only about 36% meet all modeled rating rules. These figures assume all other ratings are at least four. Preserve first failures and follow the [repair and sampling rules](m7-campaign.md#record-and-decide). A same-lock fix affecting one H campaign requires six additional sampled cells. At ten hours, allow 11–12 weeks through recall for a campaign or 31–32 if a Continuity history repeats, before controls, reads and approvals. Never add respondents to dilute a failure.

<details>
<summary>Reproduce the earlier four-reader comparison</summary>

Run `python3 -ISB designs/tools/m7_trial_calendar.py --stagger --review-hours 20 --json`. Four readers at 20 hours each need two weeks for scripts per stage. Balancing the pairs brings S human review from three weeks to two and H from fourteen to nine. This earlier calendar allows four H observers with up to 28 starts apiece. Use [its tests](tools/test_m7_trial_calendar.py) for blocked weeks, a single interviewer or the three-phone comparison. Those allocations use different session and break assumptions. Keep their dates separate from the active plan.

</details>

## Replaying the follow-up comparisons

Run these commands from the kit root. Use `--json` to inspect the underlying integers. Use `--write` only to regenerate the corresponding table after reviewing a deliberate fixture change.

```sh
python3 -ISB designs/tools/m7_experiments.py
python3 -ISB designs/tools/m7_experiments.py --follow-up
python3 -ISB designs/tools/m7_experiments.py --follow-up --json
```

The [original 92 comparisons](m7-optimization.md#workload-results) stay synchronized with the reference suites. The table below replays a separate set of dense, sparse, adverse and secondary costs. Its last column defines the reference and the scope of each change. A new charge with a zero baseline is marked **Added**. Each linked fixture checks the underlying behavior. Compare only like units within a row.

<!-- m7-workloads:start -->
The 12 reference modules produced **61 comparisons**. 51 reduced the named cost, including **48 by at least 70%**. 9 were unchanged and 1 increased it. These rows include negative controls and secondary costs on the same workload. They are neither independent trials nor a measure of game speed.

| Kernel | Cost | Reference | Candidate | Change | Workload and limits |
|---|---|---:|---:|---:|---|
| [D2 AK19 occupied search refusal](tools/test_m7_animation_admission.py) | candidate probes | 254 | 0 | −100.00% | Pair table vs search screen. A retained 16 MiB page and another 17 MiB exceed the bank. Screen all 14 options before refusing. |
| [D2 AK19 occupied search acceptance](tools/test_m7_animation_admission.py) | candidate probes | 254 | 13 | −94.88% | Pair table vs search screen. Both 16 MiB pages fit the bank but only one fits the scene. Check 14 options and keep the original clip rank. |
| [D2 AK19 last search in prefix](tools/test_m7_animation_admission.py) | candidate probes | 134 | 8 | −94.03% | Pair table vs conditional page unions. The first choice takes the last search. Charge two passes over 14 options and an extra bank test. |
| [D2 AK19 spare search](tools/test_m7_animation_admission.py) | candidate probes | 7 | 7 | 0% | Pair table vs conditional page unions. A search remains free until the last choice. The screen adds two passes and saves no probes. |
| [D3 coherent rows](tools/test_m7_contact_dense.py) | bound comparisons | 62,352 | 5,514 | −91.16% | 8-query packets vs Morton-sorted 64-query blocks & 4-wide SoA SAP on 384 sweeps and 192 parents. Includes hull builds, center-bbox Morton pass, and fallback. Excludes masks and candidate visits. |
| [D3 full overlap](tools/test_m7_contact_dense.py) | bound comparisons | 443,562 | 16,920 | −96.19% | 8-query packets vs Morton-sorted 64-query blocks & 4-wide SoA SAP on 384 sweeps and 192 parents. Includes hull builds, center-bbox Morton pass, and fallback. Excludes masks and candidate visits. |
| [D3 short batch](tools/test_m7_contact_dense.py) | bound comparisons | 1,386 | 341 | −75.40% | 8-query packets vs Morton-sorted 64-query blocks & 4-wide SoA SAP on 8 sweeps and 192 parents. Includes hull builds, center-bbox Morton pass, and fallback. Excludes masks and candidate visits. |
| [D3 disjoint points](tools/test_m7_contact_dense.py) | bound comparisons | 443,562 | 8,394 | −98.11% | 8-query packets vs Morton-sorted 64-query blocks & 4-wide SoA SAP on 384 sweeps and 192 parents. Includes hull builds, center-bbox Morton pass, and fallback. Excludes masks and candidate visits. |
| [D4 L22 continuous placement](tools/test_m7_deform_dense.py) | reserved bytes | 3,390,040 | 584,312 | −82.76% | All materialized deformed planes vs unadopted GPU-pull experiment (welded cloth planes + SkinWord4V2 TRS bone palettes for 122 non-cloth spans, alignment and pressure). |
| [D4 L22 four pose pairs](tools/test_m7_deform_dense.py) | plane bytes written | 3,251,840 | 440,096 | −86.47% | Materialized deformed planes vs unadopted GPU-pull experiment (welded cloth planes + TRS bone palettes across all 128 spans; dense cut verified at 2,391,680 B with 80 key checks). |
| [D4 L22 distinct histories](tools/test_m7_deform_dense.py) | plane bytes written | 3,251,840 | 3,251,840 | 0% | Adverse distinct-history CPU-fallback control (all 128 actors unique, 0 cross-actor plane aliases; 86 key checks). |
| [D6 O7 full plateau](tools/test_m7_deform_dense.py) | mark visits | 4,096 | 17 | −99.58% | Dense scan vs hierarchical 4×(8×8)→4×(4×4) sub-quadrant ub/lb dominance pruning on a 16×16 single-proxy tile. Includes rank and sub-block bound probes. |
| [D6 O7 localized ties](tools/test_m7_deform_dense.py) | mark visits | 4,096 | 553 | −86.50% | Dense scan vs hierarchical 4×(8×8)→4×(4×4) sub-quadrant ub/lb dominance pruning on a 16×16 single-proxy tile. Includes rank and sub-block bound probes. |
| [D6 O7 broad ties](tools/test_m7_deform_dense.py) | mark visits | 4,096 | 681 | −83.37% | Dense scan vs hierarchical 4×(8×8)→4×(4×4) sub-quadrant ub/lb dominance pruning on a 16×16 single-proxy tile. Includes rank and sub-block bound probes. |
| [D12 prepared G1](tools/test_m7_an4_lifetime.py) | texture groups created | 64 | 1 | −98.44% | M6 two entries vs WebGPU-Core BindlessTableV2 G1 over 64 draws cycling four frozen eight-view sets. Static texture_2d_array table indexed via FrameUniformRing 256 B dynamic-offset UBO. |
| [D12 prepared G1](tools/test_m7_an4_lifetime.py) | retained view references | 16 | 7 | −56.25% | M6 two entries vs BindlessTableV2 G1 after the four-set queue drains. Views of one size and format share an array, which leaves seven. Exclude host keys and producer records. |
| [D12 split bindings](tools/test_m7_an4_lifetime.py) | peak live view references | 32 | 7 | −78.12% | Prepared G1 vs BindlessTableV2 G1 over 64 draws with four prior submissions pending. Views of one size and format share array layers. BindlessTableV2 retains seven deduplicated views. |
| [D12 split bindings](tools/test_m7_an4_lifetime.py) | group binds | 128 | 2 | −98.44% | Prepared G1 per-pass vs single-pass multi-draw BindlessTableV2 static G0+G1 group objects (FrameUniformRing 256 B dynamic-offset UBO, zero push constants). Uses one warm pipeline key. |
| [D12 duplicate roster](tools/test_m7_an4_lifetime.py) | view comparisons | 221 | 32 | −85.52% | M6 two entries vs BindlessTableV2 G1 on A B C C repeated 16 times. Charges all 32 build-time view-dedup checks; duplicate slots alias FrameUniformRing layer indices. |
| [D12 five sets](tools/test_m7_an4_lifetime.py) | texture groups created | 80 | 1 | −98.75% | M6 two entries vs BindlessTableV2 G1 over 80 draws. All five sets pack into seven views inside one static WebGPU-Core bind group. |
| [D14 coincident actors](tools/test_m7_spatial_dense.py) | actor record visits | 65,536 | 512 | −99.22% | Flat neighbor scan vs rank sums for 256 axial observers without foes. Includes stack validation and observer reads. Diagonal turns retain ordered additions. |
| [D15 boundary](tools/test_m7_spatial_dense.py) | plane support tests | 31,250 | 10 | −99.97% | Flat scan vs 4-way spatial BVH with 6-bit plane in_mask for 6,250 chunks. Two tests per node plane. Cook-time BVH build outside metric. |
| [D15 ordered forest](tools/test_m7_spatial_dense.py) | plane support tests | 3,556 | 879 | −75.28% | Three-vector blocks vs 4-way spatial BVH with 6-bit plane in_mask for 6,250 chunks. Two tests per node plane. Cook-time BVH build outside metric. |
| [D15 interleaved](tools/test_m7_spatial_dense.py) | plane support tests | 6,250 | 6 | −99.90% | Flat scan vs 4-way spatial BVH with 6-bit plane in_mask for 6,250 chunks. Two tests per node plane. Cook-time BVH build outside metric. |
| [D16 AK12 alternating signs](tools/test_m7_gait_search.py) | row filters | 18,000 | 9 | −99.95% | Ordered boxes vs 64-cluster quantized int8 BVH on 18,000 rows cycling nine sets. Shift-invariant feature clusters with no row penalties or seed. |
| [D16 AK12 alternating signs](tools/test_m7_gait_search.py) | full scores | 2,000 | 1 | −99.95% | Ordered boxes vs 64-cluster quantized int8 BVH on 18,000 rows cycling nine sets. Shift-invariant feature clusters with no row penalties or seed. |
| [D16 AK12 alternating signs](tools/test_m7_gait_search.py) | additional bound axes | 0 | 0 | Equal | Ordered boxes vs 64-cluster quantized int8 BVH. Shift-invariant cluster bounds replace the global 16-axis bound (0 extra axes). |
| [D16 AK12 shifted query](tools/test_m7_gait_search.py) | row filters | 18,000 | 9 | −99.95% | Ordered boxes vs 64-cluster quantized int8 BVH on 18,000 rows cycling nine sets. Shift-invariant feature clusters with no row penalties or seed. |
| [D16 AK12 shifted query](tools/test_m7_gait_search.py) | full scores | 2,000 | 1 | −99.95% | Ordered boxes vs 64-cluster quantized int8 BVH on 18,000 rows cycling nine sets. Shift-invariant feature clusters with no row penalties or seed. |
| [D16 AK12 shifted query](tools/test_m7_gait_search.py) | additional bound axes | 0 | 0 | Equal | Ordered boxes vs 64-cluster quantized int8 BVH. Shift-invariant cluster bounds replace the global 16-axis bound (0 extra axes). |
| [D16 AK12 diverse 16D mocap](tools/test_m7_gait_search.py) | full scores | 1,736 | 33 | −98.10% | Ordered boxes vs 64-cluster quantized int8 BVH on 18,000 distinct high-entropy 16D gait vectors (64 true clusters). |
| [D18 12 m patios](tools/test_m7_spatial_dense.py) | squared distance evaluations | 900 | 225 | −75.00% | Edge walk vs certified clamp after ownership at 7 m reach. Both keep 225 outline queries. Add 256 vertex checks, 8 B flags and a guard per query. |
| [D18 2 m patios](tools/test_m7_spatial_dense.py) | squared distance evaluations | 256 | 64 | −75.00% | Edge walk vs certified clamp after ownership at 2 m reach. Both keep 64 outline queries. Add 256 vertex checks, 8 B flags and a guard per query. |
| [D19 distinct cues](tools/test_m7_cues_dense.py) | name probes | 34,848 | 0 | −100.00% | One scan vs cook-time dense u16 CueId interning (direct LUT) for 192 occurrences. 0 name probes on distinct cues and first-row hits alike. |
| [D19 first-row hits](tools/test_m7_cues_dense.py) | name probes | 192 | 0 | −100.00% | One scan vs cook-time dense u16 CueId interning (direct LUT) for 192 occurrences. 0 name probes on distinct cues and first-row hits alike. |
| [D19 distinct cues](tools/test_m7_cues_dense.py) | retained index bytes | 0 | 0 | Equal | One scan vs direct 12-slot cooked cue table indexed by cook-time u16 CueId (0 B separate runtime index). |
| [D19 distinct cues](tools/test_m7_cues_dense.py) | active page bytes | 13,856 | 4,656 | −66.40% | 72 B flat rows vs full-field 24 B SoA cue payload (48 B base-clock header, u32 clock deltas, all 13 hit fields quantized, flat fallback). |
| [D19 bump-shelf 512 glyphs](tools/test_m7_studio_gaps.py) | atlas writes | 512 | 1 | −99.80% | 512 scattered 8×16 WebGPU copies (bytes_per_row=256) vs UiAtlasBatchV2 generational bump-shelf copy_buffer_to_texture (1 legal bytes_per_row=512 copy, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm). |
| [D19 bump-shelf 512 glyphs](tools/test_m7_studio_gaps.py) | staging bytes | 2,097,152 | 65,536 | −96.88% | 512 scattered 8×16 WebGPU copies (bytes_per_row=256) vs UiAtlasBatchV2 generational bump-shelf copy_buffer_to_texture (1 legal bytes_per_row=512 copy, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm). |
| [D19 occupied-gap overwrite](tools/test_m7_studio_gaps.py) | atlas writes | 512 | 512 | 0% | Checkerboard 8×16 in-place overwrites with live occupied gaps: legal bytes_per_row=256 copies remain 512 -> 512 (0 cross-gap clobber, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm). |
| [D19 dense shelves](tools/test_m7_studio_gaps.py) | atlas writes | 16 | 2 | −87.50% | M6 horizontal bands vs legal bytes_per_row=512 vertical-folded copy_buffer_to_texture on 1,000 dense 8×16 R8 glyphs (16 -> 2 GPU copies, 0 compute PSOs, 0 RENDER_ATTACHMENT on R8Unorm). |
| [D26 local](tools/test_m7_field_dense.py) | eight-lane stencil packets | 225 | 64 | −71.56% | Slot packing vs 2-bit brick-header magnitude-band skip (occ/m1>=2/m2>=4/lmax in 28 B <= 32 B header, same 8-lane unit) over 96 slots. Zero extra reads; exact scalar parity. |
| [D26 local](tools/test_m7_field_dense.py) | additional occupancy mask reads | 0 | 0 | Equal | Inline occ + m1 + m2 + layer_max (28 B <= 32 B) reside in the loaded brick header (0 additional occupancy reads). |
| [D28 dense](tools/test_m7_field_dense.py) | crossing offsets evaluated | 3,072 | 866 | −71.81% | Direct refresh vs 256-entry sign-byte LUT + stateless axis-separated edge-first streaming with equal-mag skip over 12 dense edits. |
| [D28 dense](tools/test_m7_field_dense.py) | edge scratch bytes accessed | 0 | 12,696 | Added | Whole-brick crossing masks and accumulators, 14 B per active cell plus 2 B per edge, summed over 12 edits. |
| [D33 ordered dates](tools/test_m7_society_dates.py) | u32 accesses | 2,287 | 674 | −70.53% | Directory vs 64-day HH-TW, one of 160 due daily for 64 days. Includes build, rearm and one pair write and read per occurrence. Excludes sort and settlement. |
| [D33 scattered dates](tools/test_m7_society_dates.py) | u32 accesses | 2,263 | 674 | −70.22% | Directory vs permutation-invariant 64-day HH-TW on stride-37 dates. Includes build, rearm and one pair write and read per occurrence. Excludes sort and settlement. |
| [D33 uniform payroll](tools/test_m7_society_dates.py) | u32 accesses | 6,594 | 6,578 | −0.24% | Equality control vs 64-day HH-TW uniform cohort, all 160 due daily for eight days. Includes build, rearm and one pair write and read per occurrence. Excludes sort and settlement. |
| [D33 four-day jumps](tools/test_m7_society_dates.py) | u32 accesses | 28,193 | 8,454 | −70.01% | Fused flat vs 64-day HH-TW tzcnt jump wheel, 80 live among 1,280 over 16 jumps. Includes build, rearm and one pair write and read per occurrence. Excludes sort and settlement. |
| [D36 shared targets ×8](tools/test_m7_gameplay_dense.py) | bytes written | 4,672 | 576 | −87.67% | Cheaper of streaming and eight-lane batching vs lazy on-demand SoA placement + register u64 masks. Builds placements only for repeated targets (0 B mask scratch). |
| [D36 disjoint targets ×1](tools/test_m7_gameplay_dense.py) | bytes written | 4,096 | 128 | −96.88% | Cheaper of streaming and eight-lane batching vs lazy on-demand SoA placement + register u64 masks. Builds placements only for repeated targets (0 B mask scratch). |
| [D36 disjoint targets ×8](tools/test_m7_gameplay_dense.py) | bytes written | 32,768 | 4,608 | −85.94% | Cheaper of streaming and eight-lane batching vs lazy on-demand SoA placement + register u64 masks. Builds placements only for repeated targets (0 B mask scratch). |
| [D40 unchanged axes](tools/test_m7_coop.py) | rANS state updates | 9 | 0 | −100.00% | Exhaustive rANS encoder vs fixed-bit 9-bit mask + 4-bit nibble codec on one nine-symbol tail. 0 rANS state updates, strictly smaller lossless wire bytes on all supported tails. |
| [D40 raw tie](tools/test_m7_coop.py) | rANS state updates | 9 | 0 | −100.00% | Exhaustive rANS encoder vs fixed-bit 9-bit mask + 4-bit nibble codec on one nine-symbol tail. 0 rANS state updates, strictly smaller lossless wire bytes on all supported tails. |
| [D40 one byte saved](tools/test_m7_coop.py) | rANS state updates | 9 | 0 | −100.00% | Exhaustive rANS encoder vs fixed-bit 9-bit mask + 4-bit nibble codec on one nine-symbol tail. 0 rANS state updates, strictly smaller lossless wire bytes on all supported tails. |
| [D40 unsupported residual](tools/test_m7_coop.py) | rANS state updates | 0 | 0 | Equal | Exhaustive rANS encoder vs fixed-bit 9-bit mask + 4-bit nibble codec on one nine-symbol tail. 0 rANS state updates, strictly smaller lossless wire bytes on all supported tails. |
| [D41 aligned edits](tools/test_m7_studio_gaps.py) | new digest slots | 5,461 | 33 | −99.40% | Flat 4-ary vs chunked 16-ary 4×4-block snapshot with prior generation pinned. First 64 cells change. Counts retained digest references only, excluding directory and scratch costs. |
| [D41 entire shard](tools/test_m7_studio_gaps.py) | new digest slots | 5,461 | 273 | −95.00% | Flat 4-ary vs chunked 16-ary 4×4-block snapshot with prior generation pinned. First 4096 cells change. Counts retained digest references only, excluding directory and scratch costs. |
| [D42 ascending coverage](tools/test_m7_gameplay_dense.py) | containment tests | 32 | 32 | 0% | Ordered scale pruning vs rate-sorted SpatialTimeVolumeSoA + union AABB quick-reject for 32 actors (sorted once at volume publish). |
| [D42 descending coverage](tools/test_m7_gameplay_dense.py) | containment tests | 512 | 32 | −93.75% | Ordered scale pruning vs rate-sorted SpatialTimeVolumeSoA + union AABB quick-reject for 32 actors (sorted once at volume publish). |
| [D42 descending misses](tools/test_m7_gameplay_dense.py) | containment tests | 512 | 32 | −93.75% | Ordered scale pruning vs rate-sorted SpatialTimeVolumeSoA + union AABB quick-reject for 32 actors (sorted once at volume publish). |
<!-- m7-workloads:end -->
