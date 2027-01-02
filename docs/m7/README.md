# Sapphire M7 · Developer guide

[Master plan](designs/m7-plan.md) · [8/30/4 delivery](designs/m7-delivery.md) · [Pick a task](#pick-a-task) · [Subsystem index](#subsystem-designs-by-pillar-d1d44) · [Decisions](designs/m7-results.md) · [Verification](#verification--tooling) · [Open gates](#release-readiness)

**[Open the research fieldbook](designs/m7-fieldbook.html)** · [What changed across the five pillars](designs/m7-research.md) · [Paired measurements](designs/m7-kernel-delta.md)

GitHub shows the kit's eight HTML pages as source, so open them from a clone.

Find a design question, see the result and its limits, then open the source. In **Work**, select any of 411 packages or 75 interfaces to trace which other work needs a recheck and why. For instance, [work package D3](designs/m7-plan.md#pkg-d3) belongs to [design D7](designs/subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md).

**M7 targets a deterministic desktop and mobile engine and a playable reference game, [Sapphire Valley](designs/m7-campaign.md).** It covers open worlds, a 3-workflow PBR and anime material architecture (`StandardPBR`, `StylizedPBR`, and `AnimeCharacter` on two shader cores at `+0` PSOs), character animation, Luau and authoring tools. The migration must preserve M6 combat, saves and replay behavior.

This folder is the M7 kit: the plan, models, prototypes and tests. It lives in the [Sapphire engine](https://github.com/nameless525/sapphire)'s own repository at `docs/m7`, so from here the engine checkout is `../..`. **The [M6 handoff](designs/m7-plan.md#m6-handoff) is a contract and a check that CI runs on every pull request.** Five of its gates are deferred, and the section says what each one stops. M6 closed with release 0.3.0, and the [register of what it left](designs/m7-m6-carryover.md) gives every open item an owner. Use the [line 77 schema review](designs/m7-line77.md) with the [line 78 rendering changes](designs/m7-line78.md) at `0d3897b4`. All [seven ARM64 replay builds](designs/m7-optimization.md#m6-playback) passed their own 52 recordings. Before implementing M7-A, run the check: `cargo --locked xtask --locked verify-m6-handoff --tag v0.3.0`.

## Carry the research into implementation

Use the [implementation register](designs/m7-integration.md) to find the 289 work packages with new requirements. Each package has a build step, a regression check and a recovery path. Each affected [acceptance scenario](designs/m7-acceptance.md#implementation-evidence) links back to its owners. In the fieldbook, choose **Work**, enter `LC9`, then expand **Implementation checks** to follow the [Valley visit](designs/m7-campaign.md#research-visits). From a timing, follow **Work packages** to the corresponding owners.

The [package estimates](designs/m7-estimates.md) add 716.5 owner-days for implementation and 582 for verification. The other 122 packages keep their previous estimates. Direct work across all 411 packages totals 3,306 owner-days. Coordinating 39 helper assignments adds 19.5, bringing engineering to **3,325.5 owner-days** or 3,990.6 with the 20% reserve.

## Deliver M7 with 8/30/4 staffing

**Plan for 104.7–106.7 weeks from verified M6 handoff** at the default ten active player hours per week. The [delivery schedule](designs/m7-delivery.md) uses **200.5 working days (40.1 weeks)** of engineering. Eight engineers cover A for 32.5 days, 30 cover B1–S for 142.5 and four cover H for 25.5. Keeping those teams throughout each stage reserves 4,637 person-days. A separate team needs [34 working days for content](designs/m7-acceleration.md#deliver-content-in-parallel) between the joint S107.Q signature and LC8. Rehearse the four deliveries and verify specialist availability before committing.

Follow the [20 qualification checkpoints](designs/m7-qualification.md#checkpoints) beginning with PREP and PACE. At four reading hours per person per working day, the [review schedule](designs/m7-integrated-review.md#assign-the-readers) reserves 1,056 reader-hours plus 224 for cover. The 13 review days save 2.4 weeks and the engineering changes save five against the [earlier schedule](designs/release-study/continuity/README.md).

| Wave | Script readers after references | Human reviewers after all recalls and joint admission |
|---|---|---|
| Rehearsal (S) | 12 for two days | 12 for four days |
| Final (H) | 24 for one day | 28 for six days |

**Hold L32 and all H work until S signs.** Complete every non-H receipt, both S108 rehearsal decisions and S125. After L36, seal a fresh final candidate and repeat with new participants. Only the three 300-hour Continuity players may use the [faster calendars](designs/m7-integrated-review.md#book-the-human-trials). Test 15 hours/week first (84.7–86.7 weeks). The other options are 20 (74.7–76.7 weeks), 24 (70.7–72.7) and 25 (68.7–70.7). Each requires its own [independent validation and approval](designs/m7-life-trials.md#continuity-pace) before recruitment and the common lock. Keep ten if evidence is late or inconclusive.

The ranges vary recall from seven to fourteen days per wave. Add reference execution, approvals, device queues, repeats and other uncovered waits to the projected dates.

## See a day in Sapphire Valley

Open [An afternoon of your own](designs/m7-afternoon.html) directly in a browser. A delivery is about to miss setup. Choose what to buy, pack two tools and see which plans are still possible after lunch. In Studio, move one interruption from tick 264 to 265. Then test whether one public flag can keep all three workshops available on every morning.

Then try [a shorter interruption](designs/m7-afternoon.html#gate). End it at tick 516 instead of 517 and two deliveries miss setup. In [The last chair under the willows](designs/m7-bells.html), find out whether you can still meet Dad on his one break while your neighbors decide what to do. Compare what the two visitors can arrange at [separate loan counters](designs/m7-bells.html#carts).

[Take a shift at the loan counter](designs/m7-afternoon.html#counter). Can you still lend the right tools when two reports go missing? Open **Can two lamps remember enough?** and try a tick of silence. The [two-bit decision rule](designs/tools/afternoon/channels.md) matches the first guaranteed decision time of a clerk with every name and arrival time.

[Ten other studies](designs/m7-valley-lab.html) · [Five-minute field guide](designs/m7-valley.md) · [Native measurements](designs/m7-kernel-evidence.md) · [What remains open](designs/m7-results.md)

The pages run offline from this folder. Keep `designs/tools/` beside them. The studies contain alternate histories and author-only information. The standalone experiments can reject a design before implementation. They cannot qualify a shipping build.

## Start here

For an overview, read the [delivery sequence](designs/m7-plan.md#delivery-sequence) and [engineering rules](designs/m7-plan.md#engineering-rules). For a specific change, start with its [work brief](#pick-a-task) and follow the exact sections it names. There are **411 packages across 42 tracks**. You can work on one without loading the whole plan or manifest. Look up short names in the [kit abbreviations](designs/m7-checks.md#kit-abbreviations).

| Question | Where to look or edit |
|---|---|
| What must ship and in what order? | [Master plan](designs/m7-plan.md#packages) for scope, prerequisites, estimates and completion criteria. [Assignments](designs/m7-delivery.md#assignments) for leads and dates. [Schedule](designs/m7-schedule.md) for integration order. |
| How should it work? | The [owning subsystem](#subsystem-designs-by-pillar-d1d44) for the design, [architecture](designs/m7-architecture.md) for shared behavior and [capacity](designs/m7-capacity.md) for limits. |
| What proves it works? | [Acceptance](designs/m7-acceptance.md) defines scenarios, invariants and [66 release exits](designs/m7-acceptance.md#exit-register). The [verification guide](designs/m7-checks.md) explains how to gather evidence. |
| What can I run? | [Luau examples](designs/luau/README.md), [local checks](#verification--tooling) and [native prototypes](designs/m7-checks.md#native-checks). Local results alone cannot qualify an engine build. |

## Pick a task

Run commands from this directory, the kit root, with Python 3.9+. Lookup, impact reports and the two [quick checks](#verification--tooling) use the standard library.

For the [first shipping build](designs/m7-plan.md#first-shipping-build), start with [D0](designs/m7-plan.md#pkg-d0). Otherwise use the case-sensitive package ID from the [subsystem index](#subsystem-designs-by-pillar-d1d44).

```sh
python3 -ISB designs/tools/m7_work.py D0
python3 -ISB designs/tools/m7_work.py AK16 R3.mobile --json
```

Each brief gives source locations relative to `designs/`, prerequisites, direct consumers and required evidence. For a split package, try `python3 -ISB designs/tools/m7_work.py D1`. The [D1 assignment](designs/m7-delivery.md#job-d1) spans 7.5 working days. Its lead and two helpers use 10.5 direct owner-days plus one day of coordination. Check the [merge requirements](designs/m7-delivery.md#split-d1) before integrating their work. For AI or script use, `--json` returns one object for one ID or an ordered array for several. The second example pairs two kinds of work.

- `AK16` is the [weight and recovery package](designs/m7-animation.md#ak16). Use its scenarios and exits to plan the tests.
- `R3.mobile` is an [early interface](designs/m7-schedule.md#early-interfaces): one response tried on a phone, behind a flag. It can unblock integration in phase A. Its parent package `R3` still needs acceptance in B1.

### Trace a change

```sh
python3 -ISB designs/tools/m7.py --impact AK16
```

For `AK16`, withdraw evidence for `AK20` first, then `AK16`. Reconfirm `A.receipt`, retest `AK16`, then `AK20`. Repeat S121 in phase R and within [S125](designs/m7-acceptance.md#animation-tests) in phase S and at final sign-off. Check the [exit calendar](designs/m7-schedule.md#exit-calendar) for reruns. For several IDs, choose a [combined or individual report](designs/m7-checks.md#impact-reports).

**Edit the sources.** The master plan and acceptance register supply the work and test requirements. [`m7.py`](designs/tools/m7.py) defines early interfaces, shared file order and retest rules. [Parallel work](designs/tools/integration/parallel.tsv) defines the lead, helper and merge duties for [the 32 selected splits](designs/m7-acceleration.md#how-the-work-splits). Keep the plan’s Days column in sync with [estimates.tsv](designs/tools/integration/estimates.tsv). Whoever builds a package keeps its row in [progress.tsv](designs/tools/integration/progress.tsv), which gives [what comes next](designs/m7-schedule.md#what-comes-next). The [delivery schedule](designs/m7-delivery.md), [qualification plan](designs/m7-qualification.md), [estimate report](designs/m7-estimates.md), [schedule](designs/m7-schedule.md), [manifest](designs/m7-manifest.json) and [implementation register](designs/m7-integration.md) are generated. Follow the [regeneration steps](designs/m7-checks.md#implementation-checks) after changing their inputs.

### Run the tests for a change

```sh
python3 -ISB designs/tools/m7_focus.py AK16
python3 -ISB designs/tools/m7_focus.py AK16 --run --jobs 4
```

The first command lists the [selected suites](designs/m7-integrated-review.md#run-a-focused-test-set). The second runs them with four workers. Review skipped cases, then run the [full check](designs/m7-checks.md#full-check) before acceptance.

Use `--design D7` for all Jolt packages. A bare `D7` selects [soft props](designs/m7-plan.md#pkg-d7).

### Try Luau

[Choose among `21` starters](designs/luau/README.md#find-a-feature) (`21` v4 + `34` v5 = `55` total showcases), [check a first edit](designs/luau/README.md#check-your-first-edit) or [run Harbor Watch](designs/luau/README.md#run-the-linked-harbor-watch-example). The `17` Sim and Stage examples also support [grant previews](designs/luau/README.md#check-an-edit-and-preview-grants-together) for direct calls.

## Verification & Tooling

```sh
python3 -ISB designs/tools/m7.py
python3 -ISB designs/tools/check_links.py
```

Look for `Derived files match the contracts.` and `0 errors`. CI's Lint job runs both, and `m7_carryover.py`, which holds every item M6 left to an owner. Without `--engine`, the first command skips the M6 source check. Add `--engine ../..` to include it. That needs the repository's full history: a shallow clone lacks the pinned commits until you run `git fetch --unshallow`.

For the [full check](designs/m7-checks.md#full-check), run `python3 -ISB designs/tools/m7_check.py` on POSIX with Git supporting `--no-lazy-fetch`, C++17, `rustc` on `PATH` or in `~/.cargo/bin` for the native kernel suites, and [cached Luau sources](designs/luau/README.md#run-and-type-check).

<a id="campaign-evidence"></a>

[Source and strict type checks](designs/m7-checks.md#source-and-compiler-options) · [Native playback](designs/m7-checks.md#native-checks) · [Targeted checks](designs/m7-checks.md#targeted-checks) · [Device captures](designs/m7-checks.md#device-captures) · [Campaign evidence](designs/m7-checks.md#campaign-evidence)

<a id="release-review"></a>

## Release readiness

Run the [tag inventory](designs/m7-checks.md#release-review) from the kit root with `--engine ../..`. Only the [engine verifier and release evidence](designs/m7-plan.md#m6-handoff) can clear the handoff.

| Decision | Current position |
|---|---|
| M6 compatibility | Review [line 78](designs/m7-line78.md) alongside [line 77](designs/m7-line77.md), the earlier [line 47 changes](designs/m7-line47.md) and [Z1–Z4 evidence](designs/m7-acceptance.md#m6-evidence), including its recorded exceptions. [A5c failed in release](designs/tools/graph_v2/README.md) until `4e9b7f709`. Retest both dev and release on the tag. N14 is closed: M6 killed it unbuilt, so VX0 and VX3 use the stateless N8b + N9 path. W10 is as built, but its 0.6 ms Desktop-High kill line is untimed at line 77: time `ssr`, `ssr-lake` and `ssr-coast`, on against `--ssr off`, on DH and DL. |
| Delivery | The [8/30/4 plan](designs/m7-delivery.md) reaches S engineering readiness on day 175. Reserve four H engineers for 25.5 working days from actual S sign-off. Check the [reader assignments and trial appointments](designs/m7-checks.md#trial-calendars) separately. |
| Exits 61–62 | Test [local upbringing and community life](designs/m7-native-life.md) through [100-hour campaigns](designs/m7-campaign.md#qualification) and [ten life studies](designs/m7-life-trials.md). |
| Exits 63–65 | Test [production animation](designs/m7-animation.md) and repeat the [continuous playable sequence](designs/m7-animation.md#ak20) at rehearsal and final sign-off. |
| Exit 66 | Certify `SC7`–`SC11` (`SapphireHostApi v5.9` [`SimKernelVM v1.1`](designs/m7-kernel-evidence.md#sim-kernel-vm-v1) `K1`–`K6`, zero-GC `ChunkSoA64`, L4 `SimJobs`, optional `KernelAot`, L5 `--@stage --@job`, Gates 11–15, [`WorldRenderCore v2`](designs/m7-kernel-evidence.md#world-render-core-v2) `G1`–`G18`, [`WorldSimCore v2`](designs/m7-kernel-evidence.md#world-sim-core-v2) `W1`–`W18`, [`OpsStudioCore v2`](designs/m7-kernel-evidence.md#ops-studio-core-v2) `O1`–`O18`, and [`ProcGenCore v2`](designs/m7-kernel-evidence.md#procgen-core-v2) `P1`–`P12` Procedural Graphics & PCG bindings) via `S126`–`S128`. |
| Capacity | Preserve [existing bookings](designs/m7-admission.md#fixed-date-service) and [Mobile-Low allocation denials](designs/m7-results.md#extreme-memory-review). New [transfer schedules](designs/m7-grid-transfer.md) and [thermal profiles](designs/m7-thermal-floor.md) still need device evidence. |

<details>
<summary>Engineering rules and evidence by topic</summary>

| Topic | Where to look |
|---|---|
| Architecture | [Crate boundaries](designs/m7-architecture.md#authority-and-layering) · [Shared records](designs/m7-architecture.md#shared-records) · [Fixed step](designs/m7-architecture.md#fixed-step) · [Presentation](designs/m7-architecture.md#presentation) · [Save and replay](designs/m7-architecture.md#replay-and-recovery) |
| Integration | [Release sequence](designs/m7-schedule.md#release-sequence) · [Shared files and schemas](designs/m7-schedule.md#shared-file-order) · [Dependency waves](designs/m7-schedule.md#dependency-waves) |
| Tier limits | [Frame costs](designs/m7-capacity.md#frame-and-stage-limits) · [GPU and bandwidth](designs/m7-capacity.md#gpu-and-bandwidth-budgets) · [Memory](designs/m7-capacity.md#memory-admission) · [Power and thermal limits](designs/m7-capacity.md#power-and-thermal) |
| Simulation | [Issued work](designs/m7-locked.md) · [New bookings](designs/m7-admission.md#separately-dated-work) · [Repeated load](designs/m7-resilience.md) · [Memory headroom](designs/m7-headroom.md) |
| Acceptance | [Qualification protocol](designs/m7-acceptance.md#qualification-protocol) · [38 spikes](designs/m7-acceptance.md#spike-gates) · [128 scenarios](designs/m7-acceptance.md#scenario-register) · [10 global invariants](designs/m7-acceptance.md#global-invariants) · [Combined transitions](designs/m7-acceptance.md#mixed-transition) |
| Optimization | [Find comparisons by package](designs/m7-integrated-review.md#compare-the-costs-related-to-a-package) · [Decisions by subsystem](designs/m7-optimization.md#design-map) · [Native measurements](designs/m7-optimization.md#native-measurements) · [Follow-up reviews (Rounds 1–6)](designs/m7-five-rounds.md) · [Alternative designs](designs/m7-options.md) |

</details>

<details>
<summary>Planning figures, compatibility and measurement limits</summary>

- **Platforms.** macOS ARM64, Windows x86-64, Linux and Steam Deck x86-64, iOS and Android ARM64. Zero console targets.
- **Dependencies.** The [manifest](designs/m7-manifest.json) tracks `2,707` unique scheduling edges and 75 early interfaces. The [active critical path](designs/m7-delivery.md#critical-path) takes 200.5 working days with campaign production. LC9 and AK20 both reach day 175. The [five-owner comparison](designs/m7-schedule.md#workload-and-timing) takes 703.5 days, with a 232.5 d dependency path when parents carry interface work. There are 121 declared links from 46 M6 inputs and 194 review links from 75 additional source rows.
- **Versions.** Compare [`bed1a153d`](https://github.com/nameless525/sapphire/tree/bed1a153d8de9b81fabaffc868fb7fb60684687b) with [`b04f89a`](https://github.com/nameless525/sapphire/tree/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d) across 42 inherited cooked formats. At [`08a72450`](https://github.com/nameless525/sapphire/tree/08a7245043f33f74bcdf5e78e7fb7412a2870211) (line 77) and [line 78](designs/m7-line78.md), M6 uses Mesh 19, Zone 33, WaterMesh 5 and TerrainLayers 5, and its standalone Material is 20. Reserve 21 for the first M7 writer. Move WaterMesh 5 → 6 and keep TerrainLayers 5. Preserve the [line 47](designs/m7-line47.md) foliage hang byte in the planned Mesh 19 → 20 migration. The first M7 writers use Zone 34 and Foliage 9 and retain Enemy 2. Zone 35 follows at `D3`, for props of several parts, and Zone 36 at `I9`. VX3 keeps the EffectLibrary v5 fields `far_alpha`, `far_line` and `thinned_on_mobile_low`. COL-05 isolates `snow_trench` at `G0 @26` before `CC @26`. Adopt the `e0608b2` glare footprint weighting and the `d50fc6c` weak-GPU caps. Recheck every target against `v0.3.0`.
- **Scripting & Parallel Compute (`SapphireHostApi v5.9` + `SimKernelVM v1.1`).** `SapphireHostApi v5.9` and `WorldHostAbi v5.9` stay compatible with `v5.8`–`v5.3`, `SapphireHostApi v5.2` / `WorldHostAbi v5.2`, `v5.1`, `v5.0` and `v4.0`. They reserve 32 `--@sim` and 24 `--@stage` slots (`56` domains). The IDL holds `1,739` canonical entries (`1,528` members + `211` events = `182` Sim + `29` Stage), `789` unique wire IDs, `67` frozen wire buffers (`61` `align(16)`, `4` `align(8)`, `2` `align(4)`), `294` contiguous logical fastcalls `0..=293`, `92` closed enums, `33` units, `64` sealed members, `24` redirects, `72` SARIF rules `SAP001`–`SAP072`, `11` `Handle64` tags (`LUTAG 0..=10`) and `18` AI packs of at most `16,384 B` each. Every Sim and Stage runtime member declares its `required_grants`. `55` example modules (`21` v4 + `34` v5) type-check with `0` `any`. The runtime uses 35-bit-generation `FactToken64`, zero-alloc `BatchView` + `ChunkSoA64` value types, the `24`-op `PredOp8 v2.2` `sapphire_pred_vm`, constant-time 4-slot `DisclosureMapV2` and `EventRouter256V2`. Gates 1–15 run on real Luau `0.740`. Gate 10 cuts host calls `400 → 3` (`−99.25%`) and Gate 15 `576 → 9` (`−98.44%`, `18,000` fastcall hits). The Gate 15 CPU time is `21.94 → 3.75 µs` (`−82.9%`). [Gate figures and digests](designs/m7-optimization.md#round-6) name each reference. [`SimKernelVM v1.1`](designs/tools/sim_kernel_vm_v1.rs) runs `K1`–`K6` in safe Rust with `53` tests and digest `0x5776907a2bfd2081`, `0` FMA, `0` `libm` and byte-equal results at `W=1..8` and between the VM and AOT. Its times compare against a bytecode interpreter, and savings at several workers are elapsed time, not CPU ([scorecard](designs/m7-kernel-evidence.md#sim-kernel-vm-v1)). The Mobile-Low `ModSandboxArena` budget is 0.500 MiB: a `320 KiB` guest of 5 standard 64 KiB Wasm pages (`page_size_log2 = 16`), `160 KiB` host and `32 KiB` metadata. 4 KiB is only the unit of host dirty tracking.
- **Formats.** Expansion takes asset kinds `64..=82` and Core-M7 takes `83..=98` (`77` kinds, of which 84 and 85 are free, `76` pools, `13` non-pack sidecars). See [architecture](designs/m7-architecture.md) for `.sscript v5` (compatible with `.sscript v4`), `.sloc v3.1`, `SREPLAY v6.1`, `SRDL v1`, `DeltaRingV4`, reversible `SZV-512 v2.1` (Mode-4 zero-run RLE and Mode-5 occupancy-masked age rebase) and `zstd 0.14.3`. Prepared Continue uses `SPBP v2.1` (8.000 MiB with dictionary-compressed Wave-0 shaders, `dict_id=3 <= 12 KiB`, and a `4.0 KiB` `32×32 Rg16Float` DFG LUT ROM in Seg 6).
- **Budgets.** Pool 3 uses `109p` ML (`1,785,856 B`), `115p` in MH co-op, `120p` on solo `MobileHigh100k` and `427p` DA (`6,990,288` of `6,995,968 B`). Pool 5 uses `688.0 KiB` on Mobile-Low (`43 / 244` pages), `5,568.0 KiB` on DesktopAAA (`348p`; `354p` with the opt-in dense storm bank) and `7,744.0 KiB` with UltraCarve (`484p`; `490p` with both). On ML the compact D38+D39 set takes `663,552 B`, of which `657,920 B` lies outside Pool 5 (`42` pages, `688,128 B`, on M5). `CR3` owns `3,072 / 12,288 B` of Slice 15 (ML / DA). Include the 96.0 KiB co-op charge (`NetRollbackRingV3`: `84,992 B` Undo / `12,288 B` Transport / `1,024 B` Host) where applicable. `DeltaRingV4` has its first `81,920 B` there. In a co-op session a pool extension and one restore image take `37 / 42 / 195` more pages on ML / MH / desktop: from booked budgets on ML and MH, from the host spare on desktop. `ColumnarReceiptRingV2` (`96 KiB` MC / `128 KiB` DA) holds 8 ticks at ordinary load and at least 4 at peak burst. Skinning uses tier-split `L6 v4.1` (Desktop/MH `SkinnedVtx12`; ML `6 B` `SkinnedPlanar6` + demand-paged `PackedVel16`), which leaves `+0.647..+0.952 MiB` of ML Pool 2 before live velocity. The certified continuous fixture leaves `17,832 B` and has no room for fused `L12`. The [pipeline inventory](designs/m7-capacity.md#pipeline-inventory) consolidates reconciled counts of `89 (92 ext) / 82 / 65 / 49` into the WebGPU Core Uber-PSO target of `45 (51 ext) / 41 / 35 / 30` for DH / DL / MH / ML (`W0 18/17/13/11`, `W1 27(33)/24/22/19`; ML `4×∪1×` union `36 <= 45`), with strictly `1` ML/MH compute PSO, `L6_SKINNING`. D19 glyph uploads use copies and add no PSO. D22 stature and limb controls rebuild the actor's palette on the CPU.
- **Materials & Rendering (`RenderCore v2`, `AnimCore v2` & `WorldRenderCore v2`).** Sapphire M7 has three material workflows on two shader cores (`+0` PSOs) inside the `45 (51 ext) / 41 / 35 / 30` Uber-PSO target. `StandardPBR` and `StylizedPBR` share `PbrSurfaceUber` (`17B` World `PipelineLayout`, `Material v21` `MaterialParamBlock128`): glTF 2.0 Metallic-Roughness, Multi-Scatter GGX [Turquin direct + Fdez-Agüera IBL], analytic clearcoat, anisotropy and single-pass Wrap SSS. DT/MH use `≤ 4` `G3` maps and a `4.0 KiB` `32×32 Rg16Float` DFG LUT [`SPBP v2.1` Seg 6] at `G3 @4` inside `16/16` Expanded World. ML uses `≤ 3` `G3` maps and the 2-SFU rational Padé `dfg_analytic_ml_v2` inside `14/16` Expanded World (`0 B` ROM, `≤ 22` VGPRs, `0` TBDR splits). `AnimeCharacter` has its own core (`14/16` DT/MH, `9/16` ML). Transmission is optional on DT in M7-R, with a `17C` Fresnel alpha fallback on MH/ML. WebGPU-Core rules: DH/DL/MH `17B` opaque uses `CompareFunction::GreaterEqual` with `depth_write_enabled = false`, and ML `4×` and the cleared fallback use `Greater` with depth writes. Hair and brow share Character-layout `17C_CHAR_HAIR_AND_T02B_PREMULT` on DH/DL/MH, checked against `F4` `HAIR_FRINGE_BIT` without `frag_depth`. No pass renders to `R8Unorm`. `Step 17B-pre` runs `HI6 v2.1` clouds and XeGTAO after Hi-Z and before `17B`; `17C` composites `HI6`. `AN2` pulled hulls execute in `F4_OPAQUE_PREPASS` + `17B` before `AN7 v2` Kuwahara. Bloom runs one `17D_BLOOM_KAWASE_AND_SHAFTS` PSO with return targets of `4.614 / 2.596 / 1.482 / 0.448 MiB` (DH / DL / MH / ML). TSR uses the `paper_white_nits` PQ-10000 shoulder on DH/DL and the bounded Sqrt-Reinhard-16k on MH. `VsmCacheV2` binds its page table as a `7,680 B` uniform at `G0 @34`. `MaterialStreamingV2` takes texel-density feedback from `ClusterCullV2` with `0` fragment SSBOs. `CR3` swarms pull `DeltaVat16` from `G2 @2`. Neutral `RF1 v2.1` sky-IBL (`RF1SkyMode::NeutralPhysical`), a full anime-off path, `17D` `TonemapMode::{AnimeFilm, AgX, KhronosPBRNeutral}` (`+0` PSOs) and five Khronos glTF 2.0 goldens (`MetalRoughSpheres`, `DamagedHelmet`, `ClearCoatTest`, `NormalTangentMirrorTest`, `AnisotropyBarnLamp`) qualify realistic and stylized titles. Three safe-Rust suites with `0` FMA and `0` `libm` check the reference kernels: **`RenderCore v2`** ([`render_core_v2.rs`](designs/tools/render_core_v2.rs), `R1`–`R12`, embedded WGSL checked by Naga `30.0.2`, `92` tests and digest `0xc492c69fcb506a98`, [scorecard](designs/m7-kernel-evidence.md#render-core-v2)), **`AnimCore v2`** ([`anim_core_v2.rs`](designs/tools/anim_core_v2.rs), `K1`–`K8`, `114` tests and digest `0x4ce524f15155165d`, [scorecard](designs/m7-kernel-evidence.md#anim-core-v2)) and **`WorldRenderCore v2`** ([`world_render_core_v2.rs`](designs/tools/world_render_core_v2.rs), `G1`–`G18`, `287` tests and digest `0x78caec93678cf852`, [scorecard](designs/m7-kernel-evidence.md#world-render-core-v2)). The scorecards compare each kernel with its named baseline. A 70% cut is a target, not a gate.
- **Physics (`PhysicsCore v2` and Jolt 5.7.0).** **`PhysicsCore v2`** ([`physics_core_v2.rs`](designs/tools/physics_core_v2.rs)) checks `P1`–`P16` in safe Rust with `0` FMA and `123` tests and digest `0xa1b5b0aedaeff61a`. The [Jolt suite](designs/tools/jolt_v2/README.md) runs `J1`–`J6` through C++17 and Rust FFI against upstream Jolt 5.7.0, with four [tie patches](designs/tools/jolt/patches/README.md) linked before `libJolt.a`. All six passed on 2026-12-22 on an Apple M5 (arm64), digest `0x1c3332814eaabd14` ([run](designs/tools/jolt_v2/run-2026-12-22-arm64.json)); x86-64 has not been run. The printed cuts of `J1`–`J6` come from an earlier version of the suite and are historical. `J1` and `J2` are elapsed time, `J4` has no fair baseline and `J5` compared different work. Together they cover, some only as Rust kernels, `SapphireMoveBatch8V2`, `FlatRoadTile16V2`, `QbvhWindow128 + QbvhWindowTag24` (`152 B`), the analytic capsule-OBB, the `BodyPair` ring, the slot allocator of the decoupled `40+80+28 B` contact store (no Jolt patch builds the store), ground-first `16`-contact retention, `R13` Chebyshev-XPBD cloth, `L34_TET_MEGA`, `DyadicClockQ40_24` (`B = 125 × 2^17`) and `SapphirePhysicsDeltaRecorder`. For `P1`–`P16`, see the [PhysicsCore measurements, baselines and labels](designs/m7-kernel-evidence.md#physics-core-v2). See [line 77](designs/m7-line77.md#faults-still-open-in-m6) for the open M6 faults.
- **Living-World Simulation (`WorldSimCore v2`).** **`WorldSimCore v2`** ([`world_sim_core_v2.rs`](designs/tools/world_sim_core_v2.rs), `W1`–`W18` in safe Rust, `0` FMA, `0` `libm`, equal bytes at `W=1..8`, `239` tests and digest `0x89188b34fc6063a0`) checks IAUS/GOAP/CG6 (`W1`), CiF/SFDB/PageCSR/RaBitQ (`W2`), gossip/ICDP and SI spread (`W3`), the two-level tick and calendar wheels (`W4`), `ResidentMap`/`CompactRadixHeapV2`/`Ws5SieveV2` (`W5`), `DirtyStripeTrackerV3`/`SZV-512 v2.1`/`ColumnarReceiptRingV2` (`W6`), `FD1`/`FD2` fields (`W7`), `CDA`/Leontief/`Iceberg-16 v2` (`W8`), biosphere/Lefkovitch/SDF (`W9`), `DeonticPredVm`/veto (`W10`), `272 B` `CompactHhTwR16` + buddy sessions (`W11`), `TargetMajorCSR v2`/coalitions/Kuran (`W12`), `ZoneTile4`/labor (`W13`), mastery/culture/Brent skip (`W14`), `LogChronicleTree`/`Lc5Cohort44`/WorldForge (`W15`), cross-pillar seams (`W16`), Dual-VM `DirtyLineTrackerV2`/CFG verifier (`W17`) and Morton `ChunkSoA64` parallel lockstep (`W18`). The [chronicle soak](designs/tools/test_m7_chronicle_soak.py) is a separate suite. Each kernel’s measurements, baseline and label are in the [scorecard](designs/m7-kernel-evidence.md#world-sim-core-v2).
- **UX, Audio, Loc, Studio, Co-op, LiveOps, Debug, AI & A11y (`OpsStudioCore v2`).** **`OpsStudioCore v2`** ([`ops_studio_core_v2.rs`](designs/tools/ops_studio_core_v2.rs), `O1`–`O18` in safe Rust, `0` FMA, `0` `libm`, `size_of` ABI layouts checked by `--check-abi`, `238` tests and digest `0x14640506b7e1ec49`) checks dirty UI layout/damage culling (`O1`), analytical spring scroll (`O2`), generational `256 B`-aligned bump-shelf UI atlas (`O3`), spatial focus graph (`O4`), `.sloc v3.1` bytecode + `DetachedCaptionSlab` (`O5`), `RollingSumQ46` + `TimingWheel64` + Van Herk limiter (`O6`), full-rate `48 kHz` FDN-8 + `M=7` HIIR + FOA HRTF + `SoundPatchVm128` (`O7`), portal acoustics + `ScoreClock32` (`O8`), deduplicated `FoleyBucket8` + Block-FP SPSC (`O9`), Salsa + `CellMerkle16` + `SPBP v2.1` (`O10`), CoW `UndoArenaV2` + `OfpaActorBox16` + `AssetEpochLedgerV2` (`O11`), `Wire v3.2` + `NetRollbackRingV3` (`O12`), `ColumnarReceiptRingV2` + `DirtyStripeTrackerV3` (`O13`), `FastCDC-8K` + `UgcHeader256` + `O(N)` T1 demotion (`O14`), seqlock trace + `Ed4Span16` flamegraph (`O15`), `O(log T)` bisect + `ddmin` + `.sminrepro` (`O16`), Compact Columnar Snapshot (CCS) MCP + sparse `CowSandboxOverlay` (`O17`), and 6-ch ITU-R BT.1702-3 Count-SAT + WCAG + incremental `AccessKit` (`O18`). Each kernel’s measurements, baseline and label are in the [scorecard](designs/m7-kernel-evidence.md#ops-studio-core-v2).
- **Procedural Graphics & Luau PCG (`ProcGenCore v2`).** **`ProcGenCore v2`** ([`procgen_core_v2.rs`](designs/tools/procgen_core_v2.rs), `P1`–`P12` in safe Rust, `0` FMA, `0` `libm`, `size_of` ABI layouts checked by `--check-abi`, `140` tests and digest `0xe68200c7a6e8fdf8`) checks opt-in features that cost `0 B` and `+0` PSOs while inactive: pulled dynamic meshes (`P1`, `DynamicMeshPool`), tiled procedural textures (`P2`/`P4`, `DynamicTexPool`), deterministic SoA noise (`P3`), cook-time Material/VFX AST prune & dedup (`P5`), desktop-only `4 DL / 8 DH` `CustomWgslComputeSlots` with `0` ML/MH (`P6`), active terrain erosion (`P7`), priority-flood hydrology (`P8`), Morton Poisson scatter (`P9`), off-step AC-4/MRV WFC (`P10`, `WfcOffStepScratch = 16,304 B <= 16.0 KiB`, `0 B` steady Pool 5), CGA `.mstamp` settlements (`P11`, a transient `20.0 KiB` off-step worker lease) and L-system spline meshes (`P12`). Each kernel’s measurements, baseline and label are in the [scorecard](designs/m7-kernel-evidence.md#procgen-core-v2). See the [tier budgets](designs/m7-capacity.md#procgen-opt-in-budgets).
- **Comparisons.** The [combined ledger](designs/m7-systems.md) holds `252` comparisons in 49 modules, with `216` lower costs (`184` of them by at least 70%), `32` ties and `4` increases. The units differ, so these figures cannot predict a whole-engine speedup. The [original subset](designs/m7-optimization.md#workload-results) records `82` lower costs in `92` comparisons, including `67` reductions of at least 70%. It also records `7` ties and `3` increases.

</details>

## Subsystem designs by pillar (`D1`–`D44`)

<details>
<summary>01 · Character and Physics · 11 designs</summary>

| Design | Packages | Responsibility |
|---|---|---|
| [D1](designs/subsystems/01-character-and-physics/m7-d1-contact-posing.md) | `I0`–`I19` | Contact poses and fingers |
| [D2](designs/subsystems/01-character-and-physics/m7-d2-multi-actor-scenes.md) | `Q1`, `Q4`, `Q5`, `Q7`–`Q9`, `Q17`, `Q20` | Scenes of two to six people |
| [D3](designs/subsystems/01-character-and-physics/m7-d3-physical-response.md) | `R0`–`R6`, `R11`–`R15` | Physical response, springs and cloth |
| [D4](designs/subsystems/01-character-and-physics/m7-d4-deformation.md) | `L5`–`L14`, `L24`–`L26` | Skinning and deformation |
| [D5](designs/subsystems/01-character-and-physics/m7-d5-garments.md) | `L0`–`L4`, `L15`–`L23`, `L27`–`L30` | Garment layers and fit |
| [D6](designs/subsystems/01-character-and-physics/m7-d6-face-skin-shadows.md) | `O0`–`O14` | Faces, skin and shadows |
| [D7](designs/subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md) | `D0`–`D10` | Jolt physics and migration |
| [D8](designs/subsystems/01-character-and-physics/m7-d8-ananta-world-physics.md) | `M0`–`M12` | World physics, vehicles, traversal and destruction |
| [D9](designs/subsystems/01-character-and-physics/m7-d9-soft-tissue-upgrade.md) | `L31`–`L37` | Soft tissue |
| [D10](designs/subsystems/01-character-and-physics/m7-d10-fluid-strands-decals.md) | `O16`–`O17` | Fluid strands and decals |
| [D11](designs/subsystems/01-character-and-physics/m7-d11-audio-camera-lod-tooling.md) | `O15`, `O18`, `Q21`–`Q22`, `I20`, `L38` | Camera, audio, detail and profiling |

</details>

<details>
<summary>02 · Rendering and World · 9 designs</summary>

| Design | Packages | Responsibility |
|---|---|---|
| [D12](designs/subsystems/02-rendering-and-world/m7-d12-anime-polish.md) | `AN0`–`AN7` | Anime rendering, anime-off mode and 17D tonemapping |
| [D13](designs/subsystems/02-rendering-and-world/m7-d13-anime-movie-studio.md) | `FM0`–`FM9` | Cutscenes and film |
| [D14](designs/subsystems/02-rendering-and-world/m7-d14-dense-worlds-crowds-life.md) | `WL0`–`WL13` | Cities, interiors and crowds |
| [D15](designs/subsystems/02-rendering-and-world/m7-d15-biomes-weather-procedural-worlds.md) | `BI0`–`BI10` | Biomes, oceans and weather |
| [D16](designs/subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md) | `AK0`–`AK10`, `AK12`–`AK20` | Animation, speech and capture |
| [D17](designs/subsystems/02-rendering-and-world/m7-d17-stylized-vfx-material-graph.md) | `VX0`–`VX7` | Effects, 3-workflow PBR materials and material graph |
| [D18](designs/subsystems/02-rendering-and-world/m7-d18-dynamic-navmesh-tactical-ai.md) | `AI0`–`AI6` | Navigation, perception and tactics |
| [D38](designs/subsystems/02-rendering-and-world/m7-d38-creatures-mounts-swarms.md) | `CR0`–`CR5` | Creatures, mounts and swarms |
| [D39](designs/subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md) | `HI0`–`HI9` | Lighting, neutral RF1 sky-IBL, upscaling, flight and water |

</details>

<details>
<summary>03 · Living World · 15 designs</summary>

| Design | Packages | Responsibility |
|---|---|---|
| [D21](designs/subsystems/03-living-world/m7-d21-lifelike-ai-cognition-models.md) | `CG0`–`CG7` | Cognition and model providers |
| [D22](designs/subsystems/03-living-world/m7-d22-character-studio-ruri-mascot.md) | `CC0`–`CC6` | Character Studio and Ruri Sapphire |
| [D23](designs/subsystems/03-living-world/m7-d23-emergent-social-life-sim.md) | `SO0`–`SO7` | Social life and memory |
| [D24](designs/subsystems/03-living-world/m7-d24-world-scale-living-simulation.md) | `WS0`–`WS4` | World simulation at scale |
| [D25](designs/subsystems/03-living-world/m7-d25-worldsim-governor-platform.md) | `WK0` | World budgets, storage and replay |
| [D26](designs/subsystems/03-living-world/m7-d26-ambient-fields-reaction-effects.md) | `FD0`–`FD6` | Fields, reactions and effects |
| [D27](designs/subsystems/03-living-world/m7-d27-physicalized-objects-synthesis-trade.md) | `OB0`–`OB6` | Objects, crafting and trade |
| [D28](designs/subsystems/03-living-world/m7-d28-biosphere-sdf-portals-colossal.md) | `BS0`–`BS6` | Ecology, terrain volumes and portals |
| [D29](designs/subsystems/03-living-world/m7-d29-polities-law-runtime-settlements.md) | `PL0`–`PL5` | Settlements, law and government |
| [D30](designs/subsystems/03-living-world/m7-d30-mastery-overrides-squads-recovery.md) | `PR0`–`PR5` | Mastery, squads and recovery |
| [D31](designs/subsystems/03-living-world/m7-d31-presence-discourse-cycles-morphology.md) | `IM0`–`IM6` | Presence, discourse and seasons |
| [D32](designs/subsystems/03-living-world/m7-d32-dualvm-modding-worldforge-presets.md) | `MD0`–`MD4`, `GK0` | Mods, WorldForge and genre presets |
| [D33](designs/subsystems/03-living-world/m7-d33-second-life-everyday-society.md) | `SL0`–`SL7` | Everyday life and careers |
| [D34](designs/subsystems/03-living-world/m7-d34-composable-politics-geopolitics-mandates.md) | `GP0`–`GP6` | Politics and mandates |
| [D44](designs/subsystems/03-living-world/m7-d44-living-campaigns.md) | `LC0`–`LC17` | Living campaigns and community change |

</details>

<details>
<summary>04 · Gameplay and Scripting · 5 designs</summary>

| Design | Packages | Responsibility |
|---|---|---|
| [D35](designs/subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md) | `SC0`–`SC5`, `SC7`–`SC11` | Luau, host interfaces, `SimKernelVM` and L4/L5 parallel jobs |
| [D36](designs/subsystems/04-gameplay-and-scripting/m7-d36-action-combat-battalions-dungeons.md) | `CB0`–`CB6`, `BT1`–`BT4` | Combat, battalions and dungeons |
| [D37](designs/subsystems/04-gameplay-and-scripting/m7-d37-branching-narrative-quests-voice.md) | `NV0`–`NV5` | Dialogue, quests and voice |
| [D42](designs/subsystems/04-gameplay-and-scripting/m7-d42-immsim-stealth-contraptions-arcane.md) | `IS0`–`IS8` | Stealth, contraptions and survival |
| [D43](designs/subsystems/04-gameplay-and-scripting/m7-d43-firstperson-foley-variety-photo-ops.md) | `PX0`–`PX7` | First-person view, Foley, Photo Studio and thermal control |

</details>

<details>
<summary>05 · Interface, tools and operations · 4 designs</summary>

| Design | Packages | Responsibility |
|---|---|---|
| [D19](designs/subsystems/05-ux-studio-and-liveops/m7-d19-motion-ui-interactive-audio-loc.md) | `UX0`–`UX12` | UI, localization and interactive audio |
| [D20](designs/subsystems/05-ux-studio-and-liveops/m7-d20-studio-editor-hotreload-hardening.md) | `ED12`–`ED14`, `ED0`–`ED7` | Build, editor, cooking and reload |
| [D40](designs/subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md) | `NW0`–`NW5` | Co-op, saves and delivery |
| [D41](designs/subsystems/05-ux-studio-and-liveops/m7-d41-aaa-studio-pipeline-debugger-accessibility.md) | `ST0`–`ST8` | Studio tools, debugging and accessibility |

</details>

