# M7 · Verification guide

[Developer guide](../README.md) · [Impact](#impact-reports) · [Full check](#full-check) · [Native checks](#native-checks) · [Release review](#release-review) · [Targeted checks](#targeted-checks) · [Trial calendars](#trial-calendars) · [Kit abbreviations](#kit-abbreviations)

Run these commands from the kit root, `docs/m7` in the engine's repository, with Python 3.9+. From there the engine checkout is `../..`. Replace `/path/to/…` with local paths. Start with the [plan and link checks](../README.md#verification--tooling). Without a write option these commands do not change the kit. [`m7.py --write`](#targeted-checks) updates the [delivery schedule](m7-delivery.md), [qualification plan](m7-qualification.md), estimates, integration order, implementation register and manifest, `m7_experiments.py --write` the comparison tables, `m7_api.py --write-surface` and `--generate-types` the Luau surface digests and types, and `luau_runner_names.py --write` the runner name table.

## Impact reports

```sh
python3 -ISB designs/tools/m7_work.py D0 I20.capture UX5a WS5 --json
python3 -ISB designs/tools/m7.py --impact AK16 R3.mobile --json
python3 -ISB designs/tools/m7.py --impact G4b V14b W15 --json
python3 -ISB designs/tools/m7.py --impact-each G4b V14b W15 --json
python3 -ISB designs/tools/m7_experiments.py --work AK16 AN4 --json
```

- **Briefs.** One ID gives one JSON object. A batch returns an array in request order, including repeats. Open plan and design files under `designs/`. Follow links in quoted text from the file it came from. The [manifest](m7-manifest.json) maps work slices to scheduled packages in `work_slices`. For example, `UX5a` resolves to `UX5`, `WS5` to `WS3`, `AK11` to `ST4` and `ED11` to `PX6`. For creature work use `D4b` and `R3b` for `CR1`, `WL1c` for `CR3` and `O15b` for `CR4`. For unlisted subparts, look up the owning package, such as `D3` for `D3a`.
- **Changes.** `--impact` combines all IDs into one retest. `--impact-each` requires `--json` and returns one report per request in order, including repeats. Both resolve slices to parents. Include [supporting inputs](m7-schedule.md#supporting-inputs) such as W11 alongside W10. An invalid ID rejects the whole brief or impact request.
- **Comparisons.** [Work lookup](m7-integrated-review.md#compare-the-costs-related-to-a-package) runs each directly linked module once. Give it packages, interfaces or slices. For example, package `D3` belongs to design D7. Use `R3.mobile` for a handoff in design D3.

| Report field or checkpoint | Action |
|---|---|
| `invalidate_consumers_first`, `retest_producers_first` | Withdraw affected evidence in the first order and rebuild in the second. |
| `finish_joins`, `campaign_receipt` | Reconfirm unchanged inputs at each join. For S107.Q, confirm LC0, ED7 and GK0 together. |
| `A.receipt`, `H.ready` | Check the [release sequence](m7-schedule.md#release-sequence). Require A evidence before later merges. Before L32, also require both signed S108 rehearsals and signed S125 after Exits 63–64. |
| `scenario_phases`, `scenario_reruns`, `fixture_runs` | Schedule each phase, repeat the direct fixtures and follow each nested fixture at its own phase. In the [acceptance register](m7-acceptance.md), check additional owners after `+` and delayed starts after `@`. |
| `exit_evidence` | Execute `checkpoints`, inspect prior `reviews` and verify global invariants and final sign-off. |

**Example.** A `WL10` change affects the S27 shelter checks at E. Repeat them in S28 at F and R. S20 also uses the F version of S28. Use the [retest cases](tools/test_m7_dag.py) to distinguish repeated checks from new scheduling dependencies.

## Full check

Use a POSIX host with Git supporting `--no-lazy-fetch`, a C++17 compiler, `rustc` on `PATH` or in `~/.cargo/bin` for the eight native kernel suites, and the [pinned Luau source cache](luau/README.md#run-and-type-check). The full check fails without `rustc`. Keep temporary builds outside the kit. Set `TMPDIR` if needed. The repository's `rust-toolchain.toml` selects Rust 1.99.0 for a rustup `rustc` or `cargo` started in the kit. The default run works offline and needs no Git history.

```sh
python3 -ISB designs/tools/m7_check.py
```

The default suite checks generated files, links, all four comparison reports, regression tests and the Luau pilot. It runs serially. Add `--jobs 6` for parallel checks (2–8 workers). Each registered suite must pass at least one case. If inputs change during verification, rerun after editing. The timed native suites run one at a time after the parallel checks. Keep the machine idle before quoting their timings. Run the other benchmarks separately.

Inspect the test name and reason printed for every skip, including inside otherwise passing parallel workers. Both `m7_check.py` and `m7_focus.py --run` ignore an inherited `LUAU_ANALYZER`. Pass a trusted Luau 0.740 analyzer explicitly for strict analysis. The probe checks the diagnostic format, not the version. If strict analysis fails, confirm first that the analyzer is 0.740. Set `LUAU_TYPE_PROBE` to the `type_probe` built from `designs/tools/luau_types` to type-check the v5 starters and the complete scripts of D35, D2 and the Luau guide. Without it those tests are skipped. A value that names no program fails them.

For a complete local native run on Apple silicon, set `SAPPHIRE_JOLT_SRC` and `SAPPHIRE_JOLT_LIB` together from the [Jolt 5.7.0 build](tools/jolt_v2/README.md). This includes the quick restore-point selection. Use `python3 -ISB designs/tools/jolt_v2/run_points.py --jolt-src "$SAPPHIRE_JOLT_SRC" --jolt-lib "$SAPPHIRE_JOLT_LIB"` for the longer sweep. The [Wasmi C guests](tools/wasmi/checked_access/README.md) use a wasm32-capable `CLANG` and `WASM_LD`. Compare their versions with the first line of [guests.txt](tools/wasmi/checked_access/guests.txt). Populate the locked registry once with `cargo +1.99.0 fetch --locked --manifest-path designs/tools/wasmi/Cargo.toml` when needed. Keep fetches outside offline verification.

### Source and compiler options

The source options read pinned commits from Git and ignore the working tree. They need the full history. A shallow clone lacks the older commits, so run `git fetch --unshallow` first. A partial clone can lack file contents, and these checks never fetch them, so use a full clone. The few tools that need a checkout at one commit say so. Make one with `git worktree add --detach /path/to/sapphire COMMIT`.

```sh
python3 -ISB designs/tools/m7_check.py --engine ../.. --line78 ../.. \
  --analyzer /path/to/luau-analyze --cxx /path/to/clang++
```

| Option | Additional coverage |
|---|---|
| `--engine` | Three pinned M6 revisions, source citations, [evidence tables](tools/m7_m6_evidence.py) and each archive’s 52 recordings, digests and host trails. Review four known cross-architecture differences. |
| `--line78` | [Rendering supplement](m7-line78.md) at `0d3897b4`, including 19 groups for 63 changed files, count and image drift, citations and all `--line77` checks. |
| `--line77` | [M6 schema review](m7-line77.md) through `08a72450`, including the 1,446-path owner map and the line 46 and 47 checks. |
| `--line47` | [Line 47 review](m7-line47.md) through `4aee1aae`, including the 853-path owner map and the previous line 46 check. |
| `--line46` | [Earlier M6 changes](m7-m6-update.md) from `b04f89ad8` to `185b06b48`. Supply a checkout with both commits. |
| `--analyzer` | Strict Luau examples and edit diagnostics. |
| `--cxx` | Use a Clang-compatible C++17 driver and check the native dispatch trace. |
| `--rustc` | [Grid conversion](m7-grid-transfer.md), [census](tools/mesh_census/README.md) and [dense recovery](m7-animation.md#recovery-comparisons). Use Rust 1.99 or a compatible edition 2024 toolchain. Does not select the compiler for the native kernel suites. |

## Native checks

Add `--playback` to `m7_check.py --engine ../..`. Supply distinct trusted `sapphire_replay` executables for one architecture (`aarch64` or `x86_64`) in this order.

1. `bed1a153d` and `a73ae4fcc` for [historical and benchmark playback](m7-optimization.md#m6-playback).
2. Optionally append `b04f89ad8` for development.
3. Append `185b06b48` fourth for [line 46](m7-m6-update.md#headless-playback-on-the-latest-reviewed-tree). This enables `--line46` on the engine checkout unless supplied separately.
4. Append `4aee1aae` fifth for [line 47](m7-line47.md#playback-and-release). This enables `--line47` on the engine checkout unless supplied separately.
5. Append `08a72450` sixth for [line 77](m7-line77.md#playback-and-release). This enables `--line77` on the engine checkout unless supplied separately. Its nature-encounter tables hash is `e593f3cd63eea93b`.
6. Append `0d3897b4` seventh for [line 78](m7-line78.md#reproduce-the-review). This enables `--line78` unless supplied separately. Line 78 shares the archive with line 77. Supply an independent build for each.

Retain build records. Playback checks that historical and later runners reject each other’s `nature-encounter` recording for the expected tables hash. Archive validation alone does not run playback.

Run [additional native controls](tools/m7_native.py) separately with either or both compilers. C++ needs a little-endian POSIX host. Use ARM64 for the D3 and D21 ASIMD paths. On x86-64 these use scalar fallbacks. Omit `--jobs` for serial builds.

```sh
python3 -ISB designs/tools/m7_native.py --rustc /path/to/rustc --cxx /path/to/clang++ --jobs 6 --cross
```

With `--rustc` the [shade control](tools/shade/README.md) compares fast and exhaustive answers in all 202,500 placements. The [basket control](tools/baskets/capacity.md) checks inventory across capacities, including a million changes that reach the exact storage bound. The four basket tests run with overflow checks both enabled and disabled.

With `--cxx` the [orchard control](tools/orchard_native/README.md) checks C++ against the Python habitat model. With both compilers it also sends the resulting 44-byte records through the Rust W15 reader and checks the full authored growth domain against W9. A stale row count fails the run. These are separate test executables. They earn no device budget or engine release credit.

The Rust run also covers the [pressure transfer and early elbow turn](tools/swivel/README.md), [moving queue](tools/gangway/README.md), [need alarms](tools/alarms/README.md), [dated expiry](tools/baskets/expiry.md), [recall and reload](tools/baskets/retention.md), [age transfer](tools/age_transfer/README.md), [regulars](tools/watch/README.md), [hearing](tools/bylaw/README.md), [gait search](tools/gait/README.md) and [moving shutters](tools/readable/main.rs). Test modes require the named cases and reject missing, duplicated or skipped results.

`--cross` reuses the same optimized Rust binaries for independent Python comparisons of [garment anchors](tools/garment/README.md), [wind transport](tools/field_transport/README.md), [afternoon choices](tools/afternoon/README.md), [lost messages](tools/afternoon/lost.md), [pulse labels and a two-bit reader](tools/afternoon/channels.md), [local senders and duplicate delivery](tools/afternoon/dispatch.md), [garden seats](tools/bells/solver.md), [delayed reports](tools/afternoon/interrupt.md), [binocular fixation](tools/fixation/README.md), [remembered lessons](tools/recollection/README.md), resident ages, hearings, gate policies, the exported four-person example and two-tide observations. It requires `--rustc`. The larger route check additionally compiles the [actual commute](tools/commute/README.md), tests the long capacity bound and compares sampled walking poses if Node is supplied. For the following checks use a POSIX host with C++17, Rust and Python. Omit `--node` if only checking simulation.

```sh
python3 -ISB designs/tools/gangway/verify.py --date --node /path/to/node
python3 -ISB designs/tools/test_m7_shelf.py --deep
python3 -ISB designs/tools/m7_valley.py cover --contrasts --joint --proof --verify
python3 -ISB designs/tools/m7_valley.py lab
```

For the [afternoon](m7-afternoon.html), [garden](m7-bells.html), [fieldbook](m7-fieldbook.html) and [Valley lab](m7-valley-lab.html), keep the adjacent files under `tools/`. The first six commands use Python only. The optional browser tests require Node with Playwright and a matching installed browser. Pass `webkit` in place of `chromium` to check a second layout engine. Each test keeps external requests disabled.

```sh
python3 -ISB designs/tools/afternoon/visit.py --check
python3 -ISB designs/tools/test_m7_valley_lab.py
python3 -ISB designs/tools/test_m7_bells.py
python3 -ISB designs/tools/test_m7_carts.py
python3 -ISB designs/tools/afternoon/interrupt.py --check
python3 -ISB designs/tools/test_m7_holds.py --deep
python3 -ISB designs/tools/test_m7_silence.py --deep
python3 -ISB designs/tools/afternoon/dispatch.py
python3 -ISB designs/tools/test_m7_load_transfer.py --grip-limit
node designs/tools/afternoon/check.cjs chromium
node designs/tools/bells/check.cjs chromium
node designs/tools/fieldbook/check.cjs chromium
node designs/tools/valley/check-lab.cjs chromium
```

### Current kernel comparisons

The [revision report](m7-kernel-delta.md) compares starting and current M7 candidate kernels. It keeps each run order and excludes changed outputs, baselines and fixtures from speed comparisons. Matching counters and digests can still hide changed behavior outside a fixture. Inspect the [owner notes](m7-fieldbook.html) before drawing conclusions.

Verify the published reports and offline fieldbook without compiling or executing any archived source.

```sh
python3 -ISB designs/tools/m7_kernel_delta.py --published
python3 -ISB designs/tools/m7_fieldbook.py --check
python3 -ISB designs/tools/test_m7_kernels.py
```

**Capture builds and runs both source trees**, including the [starting inputs](tools/kernel_evidence/m7-start-sources.zip). Use a trusted checkout and quiet host. Keep compiler and flags fixed and use a multiple of 16 paired rounds. Name the device with `--host`. Write to separate paths to preserve the published record.

```sh
python3 -ISB designs/tools/m7_kernel_delta.py --capture /tmp/m7-pair.json --current /tmp/m7-current.json --runs 16 --host "Local host"
python3 -ISB designs/tools/m7_kernel_delta.py --check /tmp/m7-pair.json --current /tmp/m7-current.json --render /tmp/m7-revisions.md
```

Use [the eight-suite report](m7-kernel-evidence.md) for the independent controls inside the current revision. Check its source receipts, timings and rendered table offline with the first command. A fresh machine run writes a separate record. Keep a trusted published pair until the replacement has been reviewed. A change to a covered source or digest invalidates the pairing even if the old numbers look plausible.

```sh
python3 -ISB designs/tools/m7_kernels.py --check designs/tools/kernel_evidence/arm64.json --verify designs/m7-kernel-evidence.md
python3 -ISB designs/tools/m7_kernels.py --capture /tmp/m7-host.json --runs 11
python3 -ISB designs/tools/m7_kernels.py --check /tmp/m7-host.json --render /tmp/m7-host.md
```

Kernel times use local fixtures. Preserve the known losses. Compare the same work, quality, residency and validation requirements before acting on an improvement.

[Host and VM counters](tools/vm_alloc/README.md) · [C++ benchmarks](m7-optimization.md#reproduce-the-checks)

### Engine regressions

Retain the first three [playback commits](#native-checks) and the line 78 revision for the graph check. The current zone probe needs the [26 historical revisions](tools/zone/history.txt) in the same trusted checkout. For the earlier optional A5c `--line47` run, include the first five replay commits. Use Git, tar, rustup with Rust 1.99.0 and cached Cargo dependencies. These separate builds use temporary archives.

```sh
python3 -ISB designs/tools/graph_v2/check.py --engine ../.. --rev 0d3897b4 --exhaustive
python3 -ISB designs/tools/zone/current.py --engine ../.. --build-gameplay --pipeline
python3 -ISB designs/tools/zone/check.py --engine ../.. --build-gameplay
```

- [A5c](tools/graph_v2/README.md) accepts `--line47` for the line 47 comparison. At the known failures, require dev success and the exact release failure before checking the patch in both profiles. On a corrected tag use `--expect-fixed --rev v0.3.0 --exhaustive` to require both unmodified passes. Read the final process status.
- [Zone migration](tools/zone/README.md) checks v8–33 directly and through v32, then exercises the older v31 controls separately. `--build-gameplay` adds fresh gameplay builds. `--pipeline` checks the v32 and v33 pipeline paths. Run `python3 -ISB designs/tools/zone/current.py` for an offline check of the retained record.

## Release review

Use a clone with [the full history](#source-and-compiler-options). The inventory reads committed Git objects and ignores working tree edits. The first command rehearses against the baseline. Substitute any local commit for `--candidate`. The second requires the exact local lightweight or annotated `refs/tags/v0.3.0` and records the tag and commit.

```sh
python3 -ISB designs/tools/m7_release_review.py --engine ../.. --candidate b04f89ad8 --json
python3 -ISB designs/tools/m7_release_review.py --engine ../.. --since-line77 --since-line78 --json
```

Use `--candidate 0d3897b4 --since-line77` for the [line 78 supplement](m7-line78.md#reproduce-the-review). The exact commit has 19 groups in `line78.groups`. Later commits must earn a fresh assignment even if their file trees are identical. Keep the original `tree_diff` from `b04f89ad8`. At the tag, omit `--candidate` and include `--since-line77 --since-line78`. Check both differences for reverts.

For the underlying review at [line 77](m7-line77.md#reproduce-the-review), include `b04f89ad8`, `185b06b48`, `4aee1aae` and `08a72450`. The `--candidate 08a72450` report returns 71 groups of files, primary owners and tests for the 1,446 paths since line 47 in `line77.groups`. The `--candidate 4aee1aae` report returns the 74 groups of [line 47](m7-line47.md#reproduce-the-review) in `line47.groups`. The line 47 summary includes D0, so its combined impact reaches every package. Use `--impact-each` with `--json` to isolate one owner at a time.

**Rehearsal controls.** Comparing the baseline to itself should show no drift. With `--candidate a73ae4f`, the benchmark comparison against `b04f89ad8` found 339 changed files, 91 outside the watched paths. Nine watched paths and two Zone observations changed. All 46 primary input rows matched, while supporting rows V14a, W1b and W20 changed.

1. Review 100 observations covering nine source pins, three asset maps, 42 cooked versions and 46 input rows. Check `review_writer_versions` for unknown or occupied versions among the 24 reservations. Inspect `changed_input_text` even when counts match.
2. Check `changed_files` and `missing_or_wrong_type` for 66 watched paths. Trace every `tree_diff.unreviewed` file to its consumers.
3. The [supporting inputs](m7-schedule.md#supporting-inputs) hold 75 additional rows. Inspect `supporting_rows` and `review_support` for the 24 historical rows that this tool compares, and review the others by hand. Use upstream names, such as N8 for N8a and N8b. Pass `impact_inputs` and the relevant `line77.groups` and `line78.groups` owners to `m7.py --impact`. Review indirect consumers separately. Resolve `qualification_holds`, including A5c under A5.

**Exit codes.** By default, zero means the report ran. With `--check`, drift from `b04f89ad8` returns 1, including unwatched files. With `--since-line47`, `--since-line77` or `--since-line78`, drift against any selected comparison also returns 1 when `--check` is set. Input errors such as an unavailable tag or required Git object return 2. Omit `--json` for a summary and a ready-to-run impact command.

**A clean inventory decides nothing.** The 46 decisions, the A5c runs on the tag and the state of each gate are in [`xtask/m6_0_3_0_contract.lock`](../../../xtask/m6_0_3_0_contract.lock). The [handoff verifier](m7-plan.md#m6-handoff) checks them, from the repository's root and on every pull request:

```sh
cargo --locked xtask --locked verify-m6-handoff --tag v0.3.0
```

It needs the tag and the history back to it. The part that needs neither runs with `cargo test -p xtask --locked handoff`: the version of each format the contract lists is the last one written, M6's or one that the contract reserves and marks, and the contract agrees with `m7.py` and this tool's `WRITERS`. It lists the 42 cooked kinds and the 18 others of [the handoff page's table](../../m7-handoff.md#versions), and no other document. Its header says what to change with a reservation.

## Targeted checks

Start with the [focused test selector](m7-integrated-review.md#run-a-focused-test-set). List the selection before adding `--run`. Use `--design` for a whole design, `--tools` for planning and validation, or repeat `--suite` for registered tests.

```sh
python3 -ISB designs/tools/m7_focus.py --design D3 --tools
python3 -ISB designs/tools/m7_focus.py --suite needs --suite test_m7_impact_bulk.py --run
```

<details>
<summary>Plan, staffing and tests</summary>

Verify the [8/30/4 assignments](m7-delivery.md) against the [split contracts](tools/integration/parallel.tsv). The 28 selected splits use 39 helper assignments. Charge half a lead day per helper in addition to the direct package budget. Keep the 75 interface prices inside those budgets. Check the middle team’s [adjacent skills](m7-acceleration.md#staffing-for-the-active-plan) in order (7 / 9 / 8 / 2 / 4). Verify 3,321.5 owner-days of work against 4,633 person-days of full-stage capacity.

Check the joint LC0, ED7 and GK0 signature at S107.Q before starting [34 working days of production](m7-acceleration.md#deliver-content-in-parallel). Confirm all four deliveries (+6, +10, +15, +19), downstream completion (+23) and eleven full days of locale review. With immediate approvals, LC8 can start on day 137.5 and LC9 and AK20 both finish on day 174.5. Shift L32 and all 25.5 days of H work to actual signed S. Check the full engineering total of 200 working days separately from elapsed qualification.

```sh
python3 -ISB designs/tools/m7_acceleration.py --json
python3 -ISB designs/tools/m7_focus.py --suite acceleration --suite acceleration_audit --run
python3 -ISB designs/tools/m7_qualification.py --json
```

Use the following commands for the five-owner comparison. By default, parents carry interface work. `--price-interfaces` assigns it separately within the same budgets. The last command runs the Python test suite alone.

```sh
python3 -ISB designs/tools/m7_staffing.py --json
python3 -ISB designs/tools/m7_staffing.py --price-interfaces --json
python3 -ISB -m unittest discover -s designs/tools -p 'test_m7*.py'
```

### Implementation checks

Read the [register](m7-integration.md) from package to test, then open the named scenario and verify which phase owns the evidence. Run `python3 -ISB designs/tools/m7_work.py LC9 --json` to see the full list under `integration`. Use `m7_focus.py LC9 --run` for the union of design, package and scenario tests. Slices use their parent’s checks. An early interface has no independent package claim.

For a new obligation, put **Integration**, **Regression** and **Recovery** in the package’s specification, completion and fallback cells. Link the recovery to its register row using the owned scenarios in order. Add **Checks** in its design table and update **Package checks** in each scenario in plan order. Keep fixture, owner and review phases separate. Add the direct proofs in [sources.tsv](tools/integration/sources.tsv), using workspace-relative paths, space-separated IDs and `-` for an empty column. Each owner needs one design and at least one registered test. Use the support column for companion files. Record each [host row](tools/integration/timings.tsv) by suite and ID. Keep the original research inventory covered as new rows are added.

For a design change, use [passages.tsv](tools/integration/passages.tsv) to name each affected package and the unique opening words of its first and last lines. Collapse whitespace and use at least eight characters per prefix. Use `-` for the last line of a single-line change. The generator resolves the current line numbers and rejects missing or ambiguous citations. Check the resolved span after editing. The regression tests pin the historical coverage counts, so update the expectations deliberately when adding assignments.

For each package in [estimates.tsv](tools/integration/estimates.tsv), keep the original effort separate from additional build and verification time. Enter nonnegative half-day increments. The sum must match the Days column in the plan. For each package with an **Integration** clause, include verification time and a reason for the estimate. For unchanged packages, set both increments to zero and use `-` for the reason. The Days column covers direct work. Keep the package’s Active link in sync with direct work plus coordination.

For a split package, compare the [assignment](m7-delivery.md#parallel-packages) with the [parallel work register](tools/integration/parallel.tsv). Check each helper’s scope and the lead’s merge and verification windows. The register includes 52 candidate rows. Only the 28 selected by [the solver](tools/m7_acceleration.py) enter the active schedule. Check any change against the lead’s actual availability and rerun the affected evidence on the merged build.

Give whatever has begun a row in [progress.tsv](tools/integration/progress.tsv), in the change that builds it: the days it has left at most (0 once it's built), and why. The schedule works out [what comes next](m7-schedule.md#what-comes-next) from it, and [`m7_progress.py`](tools/m7_progress.py) holds the graph to it:

- Whatever has begun names what it takes from each prerequisite that isn't built, a spike's among them. If there's nothing to name, the edge is false, so take it out of the plan. Nothing can be taken from what hasn't begun. A name can be made up, and only a reader notices that.
- Nobody has more days left than the package's price.
- What only the rest of a package needs goes under `after`, since an edge of the graph holds up its start. It can't be built yet, and what's left can't wait for itself.
- The [handoff contract](m7-plan.md#m6-handoff) says which package writes which version of a format. Each writer needs the one before it, and has a row once it has written. It isn't built before it has written all of its own. The kit skips this if the engine isn't around it.

An edge that's missing for any other reason, or a name in the contract that's wrong, isn't found.

What one builder does next is written in [order.tsv](tools/integration/order.tsv), because the graph knows what has to wait and not what's worth doing first. A package can come more than once, with the days of each part. The days left belong to `progress.tsv` and the plan: what's done comes off a package's first part, and what's added goes to its last. The tools refuse an order that leaves out work of its phase, or has a package before one it needs. Change the order when a finding makes something else more urgent, and say why in the commit.

**Regeneration only.** Review the [delivery schedule](m7-delivery.md), [qualification plan](m7-qualification.md), [estimate report](m7-estimates.md), integration order, implementation register and manifest together. `--write` stages all changed files before replacing each separately. Identical files stay untouched. After an interruption, rerun `m7.py` without options and resolve any mismatch before using the outputs.

```sh
python3 -ISB designs/tools/m7.py --write
python3 -ISB designs/tools/m7_fieldbook.py --write
python3 -ISB designs/tools/m7.py
python3 -ISB designs/tools/m7_fieldbook.py --check
python3 -ISB designs/tools/check_links.py
```

</details>

<details>
<summary>Cost reports</summary>

Choose the original, follow-up, options or systems report, or use `--all` for the combined `252` comparisons in 49 modules. The [ledger](m7-systems.md) lists the lower, equal and higher counts of each report. Add `--jobs 6` (1–16 workers) to run independent experiment modules in parallel. The compiled `[M]` suites are separate from this ledger. Their pass result covers correctness, exact counts and digests. A 70% saving is a target and only sets a label. The commands below run RenderCore (`R1`–`R12`), AnimCore (`K1`–`K8`), WorldRenderCore (`G1`–`G18`), PhysicsCore (`P1`–`P16`), Jolt (`J1`–`J6`, add `--native` to link the real `libJolt.a`), WorldSimCore (`W1`–`W18`), OpsStudioCore (`O1`–`O18`), ProcGenCore (`P1`–`P12`), the chronicle soak, `SimKernelVM v1.1` (`K1`–`K6`) and the native `SapphireHostApi v5.9` tests on Luau 0.740. Run [`v5_bench.py`](tools/luau_vm/v5_bench.py) for Gates 1–15.

```sh
python3 -ISB designs/tools/m7_experiments.py
python3 -ISB designs/tools/m7_experiments.py --follow-up
python3 -ISB designs/tools/m7_experiments.py --options
python3 -ISB designs/tools/m7_experiments.py --systems
python3 -ISB designs/tools/m7_experiments.py --all --jobs 6
python3 -ISB designs/tools/test_m7_render_core_v2.py -v
python3 -ISB designs/tools/test_m7_anim_core_v2.py -v
python3 -ISB designs/tools/test_m7_world_render_core_v2.py -v
python3 -ISB designs/tools/test_m7_physics_core_v2.py -v
python3 -ISB designs/tools/test_m7_jolt_v2.py -v
python3 -ISB designs/tools/test_m7_world_sim_core_v2.py -v
python3 -ISB designs/tools/test_m7_ops_studio_core_v2.py -v
python3 -ISB designs/tools/test_m7_procgen_core_v2.py -v
python3 -ISB designs/tools/test_m7_wgsl_naga.py -v
python3 -ISB designs/tools/test_m7_chronicle_soak.py -v
python3 -ISB designs/tools/test_m7_sim_kernel_vm.py -v
python3 -ISB designs/tools/test_m7_luau_v5_native.py -v
python3 -ISB designs/tools/luau_vm/v5_bench.py
```

</details>

<details>
<summary>Animation and acting</summary>

Run the dense recovery benchmark separately from other workloads. Use the [integrated evidence checks](m7-animation.md#checking-the-integrated-evidence) for the S125 rehearsal and final trial.

```sh
python3 -ISB designs/tools/m7_recovery.py --dense --benchmark
python3 -ISB designs/tools/m7_motion.py --demo
python3 -ISB designs/tools/m7_acting.py --example setup
python3 -ISB designs/tools/m7_animation.py --template plan
python3 -ISB designs/tools/m7_i20.py --help
```

</details>

<details>
<summary>Mobile admission and graphics</summary>

The first three commands check the admission model, cold screen and shared buffers. Use `--transition` for the separate 48-display lead. The S22 latency example uses synthetic inputs. See [device captures](#device-captures) for GPU and desktop timing data.

```sh
python3 -ISB designs/tools/m7_admission.py
python3 -ISB designs/tools/test_m7_transfer_screen.py --report
python3 -ISB designs/tools/test_m7_grid_coalesced.py --report
python3 -ISB designs/tools/m7_grid_admission.py
python3 -ISB designs/tools/m7_grid_admission.py --transition
python3 -ISB designs/tools/m7_floor.py
python3 -ISB designs/tools/m7_metal.py
python3 -ISB designs/tools/m7_latency.py --smoke
python3 -ISB designs/tools/m7_gpu.py --help
python3 -ISB designs/tools/m7_gpu.py --desktop-high
```

</details>

### Trial calendars

Compare the [qualification plan](m7-qualification.md) with the [LC9 booking instructions](m7-integrated-review.md#book-the-human-trials). Save each export separately, outside the kit. Pass its path to `--check` to compare it with the current planning inputs.

```sh
out=$(mktemp -d)
python3 -ISB designs/tools/m7_work.py LC9 --json
python3 -ISB designs/tools/m7_qualification.py --json > "$out/qualification.json"
python3 -ISB designs/tools/m7_qualification.py --check "$out/qualification.json"
python3 -ISB designs/tools/m7_qualification.py --assignments > "$out/readers.json"
python3 -ISB designs/tools/m7_qualification.py --check "$out/readers.json"
for pace in 10 15 20 24 25; do
  python3 -ISB designs/tools/m7_qualification.py --appointments "$pace" > "$out/appointments-$pace.json"
  python3 -ISB designs/tools/m7_qualification.py --check "$out/appointments-$pace.json"
done
python3 -ISB designs/tools/m7_focus.py --suite test_m7_qualification.py --run
```

Inspect all [20 checkpoints](m7-qualification.md#checkpoints), starting with PREP for resources and PACE for the common calendar. Keep ten hours as the default. Test 15 first. Each faster calendar needs independent validation and approval before recruitment and the common lock. Only [three Continuity players](m7-life-trials.md#continuity-pace) can exceed ten. Check breaks, relief, device handoffs for 10 and 15, dedicated devices and backup appointments for 20, 24 and 25, and Saturday coverage for 24. Test each uncued recall against its own last active second (168–336 hours). A backup may cover a miss before first contact only.

Check all 24 references in each wave before script review. After the last recall, admit both complete packets together before human review. At four hours per working day, verify the S and H script bookings (12 × 2 and 24 × 1 reader-days) and human bookings (12 × 4 and 28 × 6). Check language coverage, conflicts, independent pairs and continuity across week boundaries. Confirm the [weekly fallback](m7-integrated-review.md#assign-the-readers) separately. An export cannot reserve staff, approve a pace or sign either arm.

For the historical four-reader comparison only, use `python3 -ISB designs/tools/m7_trial_calendar.py --stagger --review-hours 20`.

<details>
<summary>Host, physics and replay</summary>

These commands check archived timing summaries, 42,000 physics steps, Jolt fixtures and allocation counters without compiling.

```sh
python3 -ISB designs/tools/m7_dispatch.py
python3 -ISB designs/tools/m7_query.py
python3 -ISB designs/tools/jolt/mirror.py
python3 -ISB designs/tools/jolt/poses.py
python3 -ISB designs/tools/vm_alloc/check.py
```

The optional Luau GC probe needs the pinned Luau cache, C++17 and `patch`. The Wasmi probe needs ARM64 macOS, rustup with Rust 1.99.0, cached crates, `patch`, `otool` and `nm`. With `--guest-state` it only checks that a reset guest equals a fresh one. With `--checked-access` it only runs the laboratory of the checked accesses and the mod trial load, whose C guests also need a clang with the `wasm32` target and `wasm-ld` (`CLANG` and `WASM_LD`, else `PATH`). Without the toolchain or a needed crate it prints `SKIP` with the reason and ends with exit code 77.

```sh
python3 -ISB designs/tools/luau_vm/probe.py
python3 -ISB designs/tools/wasmi/verify.py
```

</details>

<details>
<summary>Luau catalogue and examples</summary>

```sh
python3 -ISB designs/tools/m7_api.py --check-idl
python3 -ISB designs/tools/m7_api.py --list-starters --api all
python3 -ISB designs/tools/m7_api.py --review-surface --json
python3 -ISB designs/tools/m7_context.py --json
python3 -ISB designs/tools/m7_authoring.py --lines
python3 -ISB designs/tools/m7_format.py
python3 -ISB designs/tools/luau_types/cost.py --check-captures
python3 -ISB designs/tools/m7_api.py --find Combat.force_move --mode sim
python3 -ISB designs/tools/m7_api.py --mode stage --grants Stage.anim.start_scene Stage.events.when Stage.events.sequence_ready --json
python3 -ISB designs/tools/m7_api.py --find Events.fact_learned --json
```

These walkthroughs and the grant preview require the [Luau source cache and C++17](luau/README.md#run-and-type-check) on POSIX.

```sh
python3 -ISB designs/tools/m7_harbor.py
python3 -ISB designs/tools/m7_signal.py
python3 -ISB designs/tools/m7_needs.py --source designs/luau/beacon.luau --json
```

</details>

<details>
<summary>Pinned source audits</summary>

Supply the local commits named below. Only the historical revision should match the original planning assumptions. The last two commands check line 77 and 78 citations.

```sh
python3 -ISB designs/tools/m7.py --engine ../..
python3 -ISB designs/tools/m7_reference.py --engine ../.. --rev bed1a153d --check --citations
python3 -ISB designs/tools/m7_reference.py --engine ../.. --rev a73ae4fcc --citations
python3 -ISB designs/tools/m7_reference.py --engine ../.. --rev b04f89ad8 --citations
python3 -ISB designs/tools/m7_reference.py --engine ../.. --rev 08a724504 --citations
python3 -ISB designs/tools/m7_reference.py --engine ../.. --rev 0d3897b4 --citations
```

</details>

### Device captures

**[GPU coverage](m7-capacity.md#gpu-intervals).** Run `python3 -ISB designs/tools/m7_gpu.py schedule.json frames.jsonl`. Freeze the active layouts independently of the timestamp probes. Keep the full GPU bracket for each expected frame, even when no pass can be timed. The example in `--help` shows how to retain untimed and repeated passes.

**Prior host measurement.** The [GPU validator](tools/m7_gpu.py) keeps the largest `1 + floor(frames/20)` duration and frame ID pairs for p95. In a [432,000-frame synthetic run](tools/test_m7_gpu.py) on CPython 3.9.6, peak traced Python allocations fell from 53,812,015 to 2,599,276 B (95.2%). All output matched, including ties. The run used an empty pass layout, excluded disk I/O and measured only the offline validator.

**[I20 paired desktop gate](m7-capacity.md#i20-paired-gate).** Run `python3 -ISB designs/tools/m7_i20.py capture.json` for one build, tier and round. For two registered rounds of the same build and tier, use `python3 -ISB designs/tools/m7_i20.py --schedule schedule.json r1.json r2.json`. This checks the entire activated roster for a fixed cohort, device and condition before computing statistics.

Use the schema in `--help`. Include all activated frames and preregister `full-pin`, `drift`, `voice-contention` and `transition` in `required_strata`. Cover every subset in every sampling unit. Require `combined.within_gate` in each scheduled report. A single stratum yields only a diagnostic. Exit zero means analysis completed. Intervals cover individual comparisons. Predeclare how to treat repeated comparisons and verify timing and fidelity independently.

## Campaign evidence

Generate blank S and H worksheets with `python3 -ISB designs/tools/m7_campaign.py --template S` or `--template H`. The [protocol](m7-campaign.md#qualification) requires four 100-hour rehearsal runs (`S108.v2`, including the `("merchant", "selective")` `MH Android` rehearsal), 24 new participants at final and matched scripted trials. Use `S108.v2`. Keep the common campaign lock and independent stage digests. The final form binds the exact rehearsal. Completed data requires independent review. The local checker, [chronicle soak verifier](tools/test_m7_chronicle_soak.py), and the [design reference cases](subsystems/03-living-world/m7-d44-living-campaigns.md#campaign) award no release credit.

Use the [joint checker](m7-life-trials.md#evidence) for Exit 62. It binds the two arms and verifies each study, the paired campaigns and all retained artifacts. Run `python3 -ISB designs/tools/m7_life.py --template S` for the additional rehearsal form. Budget 58 independent participants and 4,237 active player hours across 14 S and 44 H histories. The 9,650 active person-hours include 1,012 hours of review. Add 1,059.25 for turnaround, 44 for spare capacity inside the 1,056 scheduled reader-hours, 224 for separate coverage, and the [pace-specific breaks and uncovered waits](m7-integrated-review.md#book-the-human-trials).

## Kit abbreviations

An empty Expansion cell means that the kit has not recorded one.

| Term | Expansion | Meaning | Owner |
|---|---|---|---|
| ACB | | Per-agent block of `192` logical bytes for the actor cognition path. | [CG2](m7-plan.md#pkg-cg2) |
| BW-DRS | | Dynamic resolution that sheds load within the bandwidth and heat limits, in `32×32` tiles. | [D43](subsystems/04-gameplay-and-scripting/m7-d43-firstperson-foley-variety-photo-ops.md) |
| HHL (`Sapphire-HHL/DCO`) | | Route search over regional transit portals when an arc is blocked. | [D24](subsystems/03-living-world/m7-d24-world-scale-living-simulation.md) |
| HhTw | Hierarchical hashed time-wheel | Timer wheel for dated contracts, such as `CompactHhTwR16`. | [D24](subsystems/03-living-world/m7-d24-world-scale-living-simulation.md) |
| HSCH | | Two-level grammar that fills interiors with clutter outside the fixed step. | [D43](subsystems/04-gameplay-and-scripting/m7-d43-firstperson-foley-variety-photo-ops.md) |
| ICDP | | Facts and gossip exchanged by the citizens of one venue in one batch. | [D23](subsystems/03-living-world/m7-d23-emergent-social-life-sim.md) |
| LBF | Luau builtin function id | Slot of a fast call in the Luau VM. | [D35](subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md) |
| LUTAG | Light-userdata tag | Type tag of a `Handle64`, `0..=10`. | [D35](subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md) |
| QBN | Quality-based narrative | Storylets chosen by the current world qualities. | [D31](subsystems/03-living-world/m7-d31-presence-discourse-cycles-morphology.md) |
| QFT | Quick Frame Transport | HDMI mode that sends a frame faster than the refresh rate needs. | [Capacity](m7-capacity.md#rotational-latency) |
| SFDB | | Store of social ties, hot and cold. | [D23](subsystems/03-living-world/m7-d23-emergent-social-life-sim.md) |
| SKRN | | Section tag in a `.sscript` file: the SimKernel code. | [D35](subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md) |
| SPBP | | Prepared boot file for Continue, `8.000 MiB`. | [D20](subsystems/05-ux-studio-and-liveops/m7-d20-studio-editor-hotreload-hardening.md) |
| SRDL | | Save sidecar with ordered world deltas for each region. | [D40](subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md) |
| STBL | | Section tag in a `.sscript` or `.smod` file: the struct schemas, tables and borrow rows of the kernels. | [D35](subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md) |
| SZV (`SZV-512`) | | Reversible codec for a changed 512-byte block. | [D40](subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md) |
| TCS-VSP | | Shadow path of the street cascades (`WL4b`) and limb shadows (`O9`, `O15`). Mobile draws it in two passes without compute. | [D6](subsystems/01-character-and-physics/m7-d6-face-skin-shadows.md) |
| VX-TBOC | VX Tile-Binned Overdraw Culling | Skips effect pixels that opaque or dense effects already hide. | [D17](subsystems/02-rendering-and-world/m7-d17-stylized-vfx-material-graph.md) |
