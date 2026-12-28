# Luau type diagnostic for Knell and the HUD

This offline [D35 T4](../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md) experiment checks [Knell](../../luau/knell.luau), its [atomic form](../../luau/knell_atomic.luau) and the [HUD](../../luau/hud.luau) directly. It also checks the optional `Actor.citizen` and `Social.actor` bridge and two quest signals. The two hand-written definition files describe just these tests. Only the planned SC3 IDL owns the production API.

## Reproduce offline

Use a trusted, clean Git checkout of full Luau 0.740 at `c0e346edd89066b44dca174c9f54ce84c746a540`. The VM crate lacks Analysis. Configure from the repository root with CMake 3.22+, Ninja, C++17, Git and Python 3.9+. The configure step verifies the revision and Git status. Keep the checkout unchanged through the build.

```sh
build=$(mktemp -d)
cmake -S designs/tools/luau_types -B "$build" -G Ninja \
    -DLUAU_SOURCE=/path/to/luau -DCMAKE_BUILD_TYPE=Release
cmake --build "$build" --target type_probe --parallel 4
ctest --test-dir "$build" -V
```

Use trusted examples only. Keep this checkout in place because the executable reads both definitions from the configured source directory. To see a diagnostic against the original line numbers, run these two checks in the same shell. The second should report a missing `heath` field at `example:5:34`.

```sh
"$build/type_probe" stage < designs/luau/hud.luau
sed 's/ev.health/ev.heath/' designs/luau/knell.luau | "$build/type_probe" sim
```

The first argument selects the definition files. `sim` and `stage` use the two hand-written files above. `v5_sim`, `v5_stage`, `v5_cook` and `v5_test` each load the matching generated `v5_*.d.luau` file and check a v5 starter, for example `"$build/type_probe" v5_sim < designs/luau/v5/combat_boss.luau`. Set `LUAU_TYPE_PROBE` to the built program to run that check over all 34 v5 starters in [the showcase tests](../test_m7_luau_v5.py). Without it the test is skipped and says so.

The process returns 0 for acceptance, 1 for a script diagnostic and 2 for invalid input headers, usage or definition errors. Locations use one-based lines and columns. Definition errors identify the offending `.d.luau` file separately.

## Standard library of the v5 modes

The v5 modes keep the types of exactly the value globals that `open_v5_minimal_stdlib` in [the script host](../luau_runner.cpp) registers. Stage has `next`, `pairs`, `pcall`, `math.cos`, `math.fmod`, `math.sin`, `string.format` and `utf8` on top of the Sim names. Neither mode has `os`, `coroutine`, `setmetatable` or `math.random`. `v5Library` in [probe.h](probe.h) lists the names, and [a native test](../test_m7_luau_v5_native.py) compares that list with the runner. A name that the host does not have is therefore a type error, not a script that passes here and stops at run time. `v5_cook` and `v5_test` use the Sim list. `luau-analyze` loads the whole Luau library and no Sapphire definitions, so it checks the [harness and suites](../../luau/tests/v5_harness.luau) and this probe checks the starters.

## What the controls establish

[The driver](frontend.cpp) and the timing experiment share a [frontend setup](probe.h) with pinned CLI flag defaults and the new solver. The driver loads [Sim](sim.d.luau) and [Stage](stage.d.luau) into distinct environments with `loadDefinitionFile`, checks both results and freezes the global type arena. Only these files get declaration syntax. In the `sim` and `stage` modes standard-library value globals are omitted. The resolver serves one in-memory script and resolves no imports. The caller chooses the mode and the script must start with `--!strict` and the matching `--@sim` or `--@stage` on separate LF-terminated lines. The script cannot select a path or a different environment. The probe performs analysis only. Keep the C++ target and its dependencies out of shipping builds.

[The controls](controls.py) assert six accepted inputs, 30 refusals with specific reasons and four known gaps in these two modes, and five accepted inputs, 21 refusals and four known gaps in the v5 modes. The v5 gaps are misspelled payload fields in `Rule.on` and `Stage.events.when`: Luau accepts one that is only tested, compared with `==`, passed to an optional or untyped parameter, or typed as optional. `Rule.when(signal):run(handler)` refuses each of them. Empty `declare extern type` declarations distinguish an `Actor` from a `CitizenId` even though neither exposes fields. The bridge requires nil narrowing. A fabricated table, a number, a direct cast, a field read and arithmetic all fail. The same process loads both environments before each check, so wrong-mode type and value references test actual visibility.

One generic `Rule.when` signature covers `phase`, `quest_started` and `quest_failed` without rewriting calls. The two quest signals share the same optional filter and payload. Swapping their keys fails, and using `ev.quest` as an actor reports the inferred `QuestId`. Luau's built-in type functions provide the `setmetatable` type constructor for [the signal declaration](sim.d.luau). Both `setmetatable` and `getmetatable` are unknown as value globals.

The Sim declaration carries the event payload through any ordered subset of `:where`, `:cooldown`, `:priority`, `:confirmed_only` and `:atomic`, then `:run`. See the [catalogue checks](../test_m7_catalogue_scheduling.py). The solver omits disallowed methods on each returned state. The semantic pass still has to verify the original receiver, direct invocation, ranges, registration and result handling.

Strict Luau still accepts `77 :: any` as an actor, an ignored outer `Tx.run` error, an extra filter key and an extra `hp_foo` key beside valid HUD fields. Those cases must fail the SDK semantic checks. Never use a passing type result to authorize code or establish handle provenance. The host still checks issuance, lifetime and access. Manifest validation, approved value globals, capability checks, transaction lowering, exact descriptors and the other three environments remain outside this trial.

## Optional cost of rechecking one edited file

To reproduce the table from [the first capture](paired.csv) and [the repeat](repeat.csv), use Python 3.9+ alone. This checks each file's SHA-256 digest, header, 144 rows, site counts, trial numbers, method order and finite positive timings. It then recomputes the medians, paired savings and win counts.

```sh
python3 -B designs/tools/luau_types/cost.py --check-captures
```

With the Release build above, run the correctness checks alone or add `--csv` for paired timings. Keep other builds and benchmarks idle during measurement.

```sh
cmake --build "$build" --target type_cost
python3 -B designs/tools/luau_types/cost.py "$build/type_cost"
python3 -B designs/tools/luau_types/cost.py "$build/type_cost" --csv "$build/paired.csv"
```

The archived measurements use the earlier three-method builder, pinned by a fixture digest. The expanded scheduling form in the current Sim shard has separate results. Keep these series distinct when comparing solver cost.

[The generator](cost.py) uses the trusted [signal fixture](../m7_api.py) to make three temporary Sim definition files. Each has the same 256 keys, payloads and filter shapes. The one-call case checks Knell. Six calls cover the four D35 examples together. The 32, 64, 128 and 256 cases extend those six with distinct one-line payload reads. These larger files test scaling with many registrations. Their synthetic handlers do little work.

| CSV order digit | Declaration and call form |
| --- | --- |
| 0 · grouped | Three overloads, grouped by filter shape. Authored `Rule.when` calls stay intact. |
| 1 · pack | One public generic signature with the argument type pack. Same authored calls. |
| 2 · private | One private signature per event. The generator substitutes the private name at each known literal call site in these fixtures. This comparison excludes the cost of resolving, rewriting and mapping that code back to the editor. |

[The measurement process](cost.cpp) loads each definition once in a separate frontend. For each size all three must accept the file, reject `ev.heath` and, where present, reject a missing field on the last synthetic payload. Each sample marks the file dirty, clears counters, then times only `Frontend::check` with a monotonic clock. That includes fetching the source from memory, parsing and solving. Require one parsed file, one strict check and positive checking time on every pass. A cache hit or an unexpected diagnostic invalidates the run.

Each size gets six warm-up rounds and 24 measured rounds. Each round checks all three methods in succession. All six orders occur once in warm-up and four times in the sample. The CSV records microseconds. The summary shows per-method medians in milliseconds and counts how often the pack took less time than each comparison. For savings, compute `1 − pack / comparison` within each round, then take the median of those 24 values. Negative savings mean the pack took longer.

Use the first two sizes to judge warm analysis work on these short examples. A user also waits for scheduling, document synchronization, dependency checks, semantic validation, completions and diagnostic delivery. Those costs, cold startup, incremental dependency updates and runtime dispatch are outside this measurement. It sets no editor latency target.

### Local observation

Two separate Release runs on arm64 macOS 27.0.1 with Apple Clang 17.0.0 and the pinned Luau revision used 125 published Sim event names and 131 padding keys. Each cell shows the first run and the repeat. Times are warm medians in milliseconds. The last column gives median paired savings for the pack relative to grouped.

| Calls | Grouped | Pack | Private | Pack savings vs grouped |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 0.427 / 0.436 | 0.296 / 0.310 | 0.410 / 0.393 | 30.8% / 28.7% |
| 6 | 2.124 / 2.164 | 1.289 / 1.332 | 1.000 / 1.028 | 38.9% / 38.3% |
| 32 | 8.420 / 8.475 | 4.081 / 4.179 | 1.917 / 1.949 | 51.1% / 51.6% |
| 64 | 16.162 / 16.026 | 7.446 / 7.495 | 2.979 / 3.022 | 53.8% / 53.2% |
| 128 | 31.571 / 32.493 | 14.386 / 14.771 | 5.197 / 5.364 | 54.5% / 54.4% |
| 256 | 62.490 / 64.517 | 28.257 / 29.049 | 9.809 / 10.084 | 54.8% / 55.0% |

The public pack took less time than grouped in all 288 paired rounds. On Knell the difference between their medians was about 0.13 ms in each run. The pack also beat the private form in 47 of 48 Knell rounds. The exception was trial 19 of the repeat. From six calls onward the private form took less time in all 240 rounds. At six calls its median lead over the pack was 0.290 / 0.304 ms before accounting for rewriting. Measure the full edit path before choosing a specialization threshold. These captures describe one machine and one fixture. New timings can vary, and the archived digests apply only to the original CSV files.

## Full scheduling declarations

The [Sim definition](sim.d.luau) shares one named terminal signature across builder states. The receiver of `Run<T>` is `Atomic<T>`. Each modifier inspects the callback through `InspectRun<T>` with a `never` receiver. Preserve all 32 legal subsets, field immutability, ordering errors, inferred payloads and the semantic diagnostic for borrowing a method. Keep branchable builders immutable.

Compare [one run](scheduler-1.csv) and [its repeat](scheduler-2.csv) on the same Luau 0.740 driver. The scheduler mode substitutes the same public scripts at every call count in **all** columns. Narrow is the historical limited builder. Repeated and shared have the same full method set and differ only in signature sharing. The generator checks both reference digests and that the current declaration appears in the actual exercise. The saved column names identify these inputs separately from the original experiment. Each row reports warm full-file median ms and median paired savings against the repeated declaration. Each arm has 24 measured trials per run.

| Sites | Narrow | Repeated | Shared | Paired saving | Wins |
|---:|---:|---:|---:|---:|---:|
| 1 | 0.306 / 0.312 | 0.306 / 0.304 | 0.282 / 0.283 | 7.1% / 7.2% | 23/24 / 22/24 |
| 6 | 1.318 / 1.323 | 1.339 / 1.367 | 1.243 / 1.251 | 7.1% / 8.0% | 24/24 / 24/24 |
| 32 | 4.328 / 4.249 | 4.075 / 3.985 | 3.523 / 3.428 | 13.0% / 14.2% | 24/24 / 24/24 |
| 64 | 7.886 / 7.890 | 7.211 / 7.187 | 6.181 / 6.070 | 14.6% / 15.4% | 23/24 / 24/24 |
| 128 | 15.131 / 15.505 | 13.533 / 14.013 | 11.383 / 11.762 | 15.8% / 16.2% | 23/24 / 23/24 |
| 256 | 29.742 / 29.504 | 26.623 / 26.399 | 22.490 / 21.973 | 15.4% / 17.0% | 24/24 / 24/24 |

Run the following from the handoff root with the same Release build. The first command only requires Python.

```sh
python3 -ISB designs/tools/luau_types/cost.py --scheduler --check-captures
python3 -ISB designs/tools/luau_types/cost.py "$build/type_cost" --scheduler
python3 -ISB designs/tools/luau_types/cost.py "$build/type_cost" --scheduler --csv "$build/schedule.csv"
```

These timings exclude process startup, declaration loading, authoring wrappers, the preview and game dispatch. Concurrent compiles can reverse a raw median. An additional contended six-site sample moved from 2.872 to 3.026 ms despite a median paired improvement of 8.2% in the same sample. Use the paired captures for this isolated compiler question. Require end-to-end interactive checks separately.

## Repeated registrations in the current catalogue

Keep the shared declaration for the pilot. Binding the builder to each signal saved about 9 ms at 256 registrations on this machine, but cost about 0.08 ms for Knell alone. The crossover depends on the workload. The two earlier experiments use distinct signal names and the original three filter shapes. Even the full scheduling comparison above has no calls to `:cooldown`, `:priority` or `:confirmed_only`. Its results alone cannot establish how these methods perform together.

The mixed trial loads the current 256-key Sim catalogue, including the two required request filters. Knell and the six original sites stay intact. Beyond six sites, it cycles through phase, fact, field, three quest keys and the two request results. The quests have the same payload and optional filter. Both optional filter shapes alternate between present and omitted. The two request results still carry synthetic payload tags. The 250 added handlers in the largest file collectively cover all 32 legal scheduling subsets. These are generated typed reads, and their frequency does not estimate a game workload.

All three columns check identical public source. **Repeated** and **shared** use the two full scheduling declarations above. **Bound** uses shared and moves `Builder<T>` from the return expression of `Rule.when` to the first type argument of each signal. A quest key then carries `Signal<Builder<QuestEvent>, "quest_started", {key: "harbor_watch"}?>`, and `when` returns the inferred builder through `<B, K, F...>(Signal<B, K, F...>, F...) -> B`. This changes the internal type shown in a key mismatch. It preserves the authored spelling and needs no call rewriting.

Before timing 256 sites, the driver appends eleven invalid lines. All three declarations must report exactly one expected diagnostic per added line and no others. Checks include swapping equal-shaped quest keys, invalid or omitted filters, forbidden modifier order, payload inference in predicates and handlers, read-only fields, a fabricated signal and the hidden signature. The driver restores and checks the valid source before warm-up. Run these commands from the handoff root with a freshly built `type_cost`. The first command requires only Python.

```sh
python3 -ISB designs/tools/luau_types/cost.py --mixed --check-captures
python3 -ISB designs/tools/luau_types/cost.py "$build/type_cost" --mixed
python3 -ISB designs/tools/luau_types/cost.py "$build/type_cost" --mixed --csv "$build/mixed.csv"
```

[First run](mixed-1.csv) and [repeat](mixed-2.csv) used Release Luau 0.740 on arm64 macOS 27.0.1 with Apple Clang 17. Each cell shows both runs. Times are warm full-file medians in milliseconds. The last columns compare bound with shared over 24 paired rounds per run. Startup, definition loading, memory, editor feedback and runtime remain unmeasured.

| Sites | Repeated | Shared | Bound | Paired saving | Wins |
|---:|---:|---:|---:|---:|---:|
| 1 | 0.362 / 0.339 | 0.336 / 0.317 | 0.418 / 0.395 | -24.8% / -24.6% | 0/24 / 1/24 |
| 6 | 1.511 / 1.474 | 1.391 / 1.351 | 1.323 / 1.307 | 4.6% / 3.8% | 21/24 / 21/24 |
| 32 | 7.248 / 7.192 | 6.381 / 6.359 | 5.514 / 5.443 | 13.8% / 14.6% | 24/24 / 24/24 |
| 64 | 14.198 / 14.163 | 12.551 / 12.680 | 10.518 / 10.524 | 16.6% / 16.1% | 24/24 / 24/24 |
| 128 | 28.555 / 28.463 | 25.183 / 25.213 | 21.085 / 20.966 | 16.1% / 16.7% | 24/24 / 24/24 |
| 256 | 59.333 / 59.543 | 52.255 / 52.913 | 43.521 / 43.789 | 16.6% / 17.2% | 24/24 / 24/24 |

## Batch cost and diagnostics

Reproduce the [grouped parser and parallel recheck measurements](../../m7-integrated-review.md#parse-and-check-batches) with [batch_parser.py](batch_parser.py). The [capture](batch_parser_arm64.json) includes elapsed nanoseconds in fixed column order for the three arms in each table, paired ratios and host allocation peaks. It does not set a machine-independent timing requirement.

## Published references in strict edit batches

Run [batch_edits.py](batch_edits.py) twice with the same trusted Release `luau-analyze` from Luau 0.740. The [offline parser](../luau_check.py) also needs a POSIX C++17 compiler and Sapphire’s cached `luau0-src` crate. Add `--check-only` to skip the timed pairs.

```sh
python3 -ISB designs/tools/luau_types/batch_edits.py --analyzer /path/to/luau-analyze
```

Each call to [batch](../m7_needs.py) starts a fresh session. The control reads each published starter and reparses its reference on every changed file. The other arm uses session reuse. Both run the same edit checks and analyzer. The driver compares complete ordered results before measurement and after each call. Controls include single edits, all published starters, and every starter shifted by one line so each requires a different reference tree. Six 16-file batches cover repeated Surge and Knell edits, interleaved Sim and Stage edits, pilot errors, strict errors and mixed outcomes.

The script prints median wall time per batch, median paired savings (`1 − cached / uncached`) and the number of faster cached calls. Eight measured pairs alternate order by default. Fixture creation, result comparisons and memory tracing are outside the timer. The final estimate counts traced Python bytes released when a separate session holding all published references is dropped. It excludes analyzer processes and does not measure peak memory.
