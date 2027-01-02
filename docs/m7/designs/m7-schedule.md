# Sapphire M7 · Delivery Schedule & Integration Order

[Master plan](m7-plan.md) · [Assignments](m7-delivery.md) · [Architecture](m7-architecture.md) · [Capacity](m7-capacity.md) · [Acceptance](m7-acceptance.md) · [Manifest](m7-manifest.json)

**Active schedule · 8/30/4 engineers.** From verified M6 handoff, allow **200 working days (40 weeks)** for engineering and overlapping content production. At day 174.5, hold for signed S evidence before starting H. Add the actual waits for [studies and reviews](m7-integrated-review.md#book-the-human-trials) before H and after the final candidate. See [staffing and budget](#workload-and-timing) and [phase receipts](#phase-readiness).

**[Release path](m7-qualification.md)** · 10 h → 104.6–106.6 weeks · 15 h → 84.6–86.6 weeks · 20 h → 74.6–76.6 weeks · 24 h → 70.6–72.6 weeks · 25 h → 68.6–70.6 weeks. Script review takes 12 S readers for two days and 24 H readers for one. After joint admission, reserve 12 S readers for four days and 28 H readers for six at four hours per day. Ten hours is the weekly player default. Only the three Continuity players may use the higher paces with independent approval before the common lock. Add uncovered controls, admission, approval and repeat time.

Generated from the plan, acceptance register and [package estimates](m7-estimates.md) with the [graph](tools/m7.py) and [delivery solver](tools/m7_delivery.py). Regenerate with `python3 -ISB designs/tools/m7.py --write`.

## What comes next

[progress.tsv](tools/integration/progress.tsv) has a row for whatever has begun, with the days it has left at most. What only waits for its machine isn't counted there. M7-A has at most **41.5 days** left: 40 until [`I11`](m7-plan.md#pkg-i11) signs its receipt, and 1.5 after that for [the times that wait for their machine](m7-acceptance.md#timed-later). Three engineers need 18.5.

**One builder on one machine** takes it in this order. It's [written by hand](tools/integration/order.tsv), and the tools hold it to the graph and to the days left. A finding can make something else more urgent.

| Step | Work | Days | From day | What it gives |
|---:|---|---:|---:|---|
| 1 | [`I5`](m7-plan.md#pkg-i5) | 1 | 0 | What stands around a group comes into its solve, and so does the ground that the response meets. |
| 2 | [`D1`](m7-plan.md#pkg-d1) | 0.5 | 1 | One bench that steps bodies, for its counts. All that follows is judged by them. |
| 2 | [`D2`](m7-plan.md#pkg-d2) | 0.5 | 1.5 | A group of six in the same bench. |
| 3 | [`I7`](m7-plan.md#pkg-i7) | 1 | 2 | The counters and the view. They show how often a repair runs before it's written. |
| 3 | [`R0`](m7-plan.md#pkg-r0) | 0.5 | 3 | Text, for whoever isn't building: the contracts as they're built, before the repair is written by them. |
| 4 | [`D5`](m7-plan.md#pkg-d5) | 2 | 3.5 | The repair after a push, with a pair on a stair, one of them struck. |
| 5 | [`I6`](m7-plan.md#pkg-i6) | 1 | 5.5 | The hold that the simulation asks for. Two who ask with two holds each mustn't wait for each other. |
| 5 | [`D5`](m7-plan.md#pkg-d5) | 1 | 6.5 | A blow in a fight reaches the group of whoever is held. |
| 5 | [`I6`](m7-plan.md#pkg-i6) | 1 | 7.5 | The hero and the warrior. |
| 5 | [`D5`](m7-plan.md#pkg-d5) | 1 | 8.5 | Its last pull request. From here on a fight shows all of it. |
| 6 | [`D3`](m7-plan.md#pkg-d3) | 2 | 9.5 | The arena's fight starts on phones ([C046](m7-m6-carryover.md#c046)), and a desktop replays it alike. It needs no phone to build, and [`I11`](m7-plan.md#pkg-i11) plays that fight. |
| 7 | [`I10`](m7-plan.md#pkg-i10) | 2 | 11.5 | A hand on a ledge and on a crate. It waits for no furniture. |
| 8 | [`R1`](m7-plan.md#pkg-r1) | 3 | 13.5 | Hair, cloth and springs meet a partner. |
| 8 | [`D6`](m7-plan.md#pkg-d6) | 2 | 16.5 | Grips that open. |
| 9 | [`D3`](m7-plan.md#pkg-d3) | 4 | 18.5 | Props of several parts, and the zone's next version. |
| 9 | [`I9`](m7-plan.md#pkg-i9) | 2 | 22.5 | What they offer to hold and to sit on, in the version after that. |
| 9 | [`I10`](m7-plan.md#pkg-i10) | 1.5 | 24.5 | Somebody sits down. |
| 9 | [`R2`](m7-plan.md#pkg-r2) | 1 | 26 | Hair and cloth meet props and walls. |
| 10 | [`D4`](m7-plan.md#pkg-d4) | 2.5 | 27 | Falls that start at the speed a body had, and limits that hold where they should. |
| 11 | [`Q7.first_pair`](m7-plan.md#pkg-q7) | 1.5 | 29.5 | Two who dance. It may come any time after the first step, and sooner if somebody wants a picture. |
| 12 | [`I18`](m7-plan.md#pkg-i18) | 3 | 31 | Fingers that close. If anything has to go to M7-B1, this goes first, and the receipt changes with it: [`I11`](m7-plan.md#pkg-i11) needs it, and Exit 7 and S14 ask for fingers at M7-A. |
| 13 | [`R3.mobile`](m7-plan.md#pkg-r3) | 0.5 | 34 | One response on a phone. |
| 13 | [`I20.capture`](m7-plan.md#pkg-i20) | 0.5 | 34.5 | The groups of four and of six, whose counts are held from here on. |
| 13 | [`I11`](m7-plan.md#pkg-i11) | 5 | 35 | The acceptance: what works, on every host and on phones. Its receipt lets M7-B1 in. |
| 14 | [`I11`](m7-plan.md#pkg-i11) | 1.5 | 40 | [The times that M7-A left](m7-acceptance.md#timed-later), when their machine is back. No receipt waits for them. |

**Several engineers.** Whoever is free takes what can begin and has the longest chain of days behind it. That's all this order knows.

| | Three engineers | From day |
|---:|---|---:|
| 1 | [`D3`](m7-plan.md#pkg-d3) | 0 |
| 2 | [`I6`](m7-plan.md#pkg-i6) | 0 |
| 3 | [`I5`](m7-plan.md#pkg-i5) | 0 |
| 4 | [`R0`](m7-plan.md#pkg-r0) | 1 |
| 5 | [`R1`](m7-plan.md#pkg-r1) | 1.5 |
| 6 | [`D5`](m7-plan.md#pkg-d5) | 2 |
| 7 | [`I10`](m7-plan.md#pkg-i10) | 4.5 |
| 8 | [`D1`](m7-plan.md#pkg-d1) | 6 |
| 9 | [`D2`](m7-plan.md#pkg-d2) | 6 |
| 10 | [`I9`](m7-plan.md#pkg-i9) | 6.5 |

Half of [`I10`](m7-plan.md#pkg-i10) waits for [`I9`](m7-plan.md#pkg-i9): the seats that its sitting half needs. This order can't say so until [`I10`](m7-plan.md#pkg-i10) has begun. From then on progress.tsv has it under `after`.

| Begun | Days left | Takes from what isn't built | Its rest waits for | Why |
|---|---:|---|---|---|
| [`I5`](m7-plan.md#pkg-i5) | 1 | — | — | Members, clock, order and events are in. What stands around isn't: a group hands the solver no obstacles. Nobody has priced that, and a day is a guess. |
| [`D1`](m7-plan.md#pkg-d1) | 0.5 | — | — | What's open is the bench that steps bodies, for its counts. Threads come with what needs them, and its times wait for their machine. |
| [`D2`](m7-plan.md#pkg-d2) | 0.5 | [`D1`](m7-plan.md#pkg-d1): the library and its bridge | — | The world, its stop lines and the ten minutes are in. A group of six goes into D1's bench, and half a day is the least that's counted. |
| [`D3`](m7-plan.md#pkg-d3) | 6 | [`D1`](m7-plan.md#pkg-d1): the library and its bridge | — | Open are props of several parts, four days: a cook, one body of several shapes, queries against one body, and a version of the zone. The phones' fight is two days by itself: one skeleton for her on both cooks, its joints found by name. C042's test, that the release tool lists all that a fight binds, is hours on top. ED12 to ED14 and the new recordings are in, so the joined build's checks are run with I11's. |
| [`D4`](m7-plan.md#pkg-d4) | 2.5 | [`D1`](m7-plan.md#pkg-d1): the library and its bridge; [`D2`](m7-plan.md#pkg-d2): the figure that a ragdoll is one of; [`D3`](m7-plan.md#pkg-d3): the props that a ragdoll falls on | — | Open are a start from each body's speed, legs lifted out of the floor before the first step, falls that lie on each other and take the speed of a prop they meet, and limits that are read up to 1.7 times too far. |
| [`D5`](m7-plan.md#pkg-d5) | 4 | [`D1`](m7-plan.md#pkg-d1): the library and its bridge; [`D2`](m7-plan.md#pkg-d2): the world it steps; [`I5`](m7-plan.md#pkg-i5): the groups it answers for | [`I6`](m7-plan.md#pkg-i6) | Three of its six pull requests are open. The repair takes two days, with a palm that turns back late, an allowance for a thin chest and what was I8's, and the others a day each. Two of them need somebody who is held in a fight. The ground under a group comes from I5's list and isn't in the four days. |
| [`I6`](m7-plan.md#pkg-i6) | 2 | [`I5`](m7-plan.md#pkg-i5): the groups that its holds are in | — | Two of its five pull requests are open, a day each: a hold that the simulation asks for, and the hero and the warrior. Both say what they want each frame through Q5's keeper. |
| [`L0`](m7-plan.md#pkg-l0) | 0.5 | — | [`I11`](m7-plan.md#pkg-i11) | Both shader checks are in. The 144 B skinning job and the wardrobe's caps aren't. They come with the clothes, in M7-B1, and half a day is the least that's counted. |

**Built:** [`D0`](m7-plan.md#pkg-d0), [`I0`](m7-plan.md#pkg-i0), [`ED12`](m7-plan.md#pkg-ed12), [`ED13`](m7-plan.md#pkg-ed13), [`ED14`](m7-plan.md#pkg-ed14), [`I1`](m7-plan.md#pkg-i1), [`I2`](m7-plan.md#pkg-i2), [`I3`](m7-plan.md#pkg-i3), [`I4`](m7-plan.md#pkg-i4), [`I8`](m7-plan.md#pkg-i8), [`Q1`](m7-plan.md#pkg-q1), [`Q5`](m7-plan.md#pkg-q5).

<a id="release-sequence"></a>
## 1. Release sequence

**D0 preflight before M7-A implementation.** The M6 planning pin `bed1a153d` expects 44 As-built markers and two pending inputs (`W10`, `N14`). At line 77 (`08a724504`) `N14` is closed: M6 killed it unbuilt, so `VX0` and `VX3` use the stateless `N8b` + `N9` path. Recheck the [line 78 renderer changes](m7-line78.md#changes-by-package) (`0d3897b42`) at the tag, including the `W16f` reversal and the outstanding [weather retest](m7-line78.md#exit-15). `W10` is as built with its kill line untimed. Its Desktop-High timing on the tag is [deferred](m7-plan.md#m6-handoff), so nothing retires or replaces it first. Require the `v0.3.0` release handoff, `m6_0_3_0_contract.lock` and a passing `cargo --locked xtask --locked verify-m6-handoff --tag v0.3.0`, before proceeding. The [A5c release failure](tools/graph_v2/README.md#at-the-tag) is resolved: all seven frozen graphs pass on the tag in dev and release. The historical checks alone cannot clear this gate. Charge `D0` once within A.

1. **M7-A · Playable slice.** The 28 packages include [the inherited build checks](m7-plan.md#first-shipping-build) and `D1`/`D2` qualification and the `I11` acceptance binary. Land `R3.mobile`, `I20.capture` and `Q7.first_pair` before `I11`. Collect the A evidence for Exits 1–3, 5–7 and 28 on desktop and physical iOS and Android devices. That evidence is of what works. [Its times](m7-acceptance.md#timed-later) are `I20`'s to close by Exit 11, and the receipt doesn't wait for them. Off-branch L2 and spike prototypes may overlap A. Every later merge requires `A.receipt`.
2. **M7-B1 through M7-D · Character, cloth, world physics and film.** Overlap as dependencies clear. B1 freezes `ED3.schema` (`SapphireBlob v1`), finishes `R3` and `I20`, runs Exit 7 again on phones with `R3`'s springs, closes the times that A left, has [the people look](m7-acceptance.md#a-people) who hadn't at A, and records the first seven spike dispositions for Exit 11. B2 qualifies layered garments and `R12`–`R15`. C lands streamed physics, water and destruction (Exit 14a). D integrates anime and film output via the `O10 → Q8 → FM1` timeline sequence. `FM5` lands the shared DSP kernel after `FM4.delivery_manifest` for `UX5` parity at K.
3. **M7-E through M7-G and M7-I through M7-P · Core integration.** Combine crowds, biomes and `AK8` animation with `VX1` Uber-PSOs (`45 (51 ext) / 41 / 35 / 30`; reconciled pre-consolidation `89 (92 ext) / 82 / 65 / 49`; ML `4×∪1×` union `36 ≤ 45`), `.snav v5`, kinetic UI, `768.0 KiB` HIIR audio, `.sloc v3.1`, editor and `8.000 MiB SPBP v2.1` boot. Integrate cognition, character creation, social simulation and the 1M+ world. Freeze the ten-section save envelope in `CC1.save_tlv` and the borrowed age view in `SO6.legality_schema` before `WS1`.
4. **M7-Q · Expansion foundations.** Start `WK0.contracts` as soon as its Core inputs clear. Freeze `WorldSimGovernor v3`, Pool 5 (`688.0 KiB` [`43/244`p] ML / `5,568.0 KiB` [`348/1,536`p] DA / `7,744.0 KiB` [`484`p] UC) and `SRDL`. Land `WK0`, fields, objects, contracts, mastery, presence, `ED7`, `GK0`, `SL0`–`SL2`, `GP0`, `SC0`–`SC2` (`.sscript v5`, `sapphire_pred_vm`), early combat and dialogue work and platform spikes. Freeze `LC0` campaign contracts at `S107.Q`. Before starting any LC1–LC17 work, require the S107.Q receipt from LC0, ED7 and GK0 together. Land AK12, AK13 and AK15 for the Q part of Exit 63. Repeat the Core editor and age-table checks against the integrated runtime.
5. **M7-R · Simulation and gameplay.** Integrate ecology, witness law, rollback, storylets, society, politics and `SC3.idl` (`SapphireHostApi v5.9` / `WorldHostAbi v5.9`, compat `SapphireHostApi v5.8` / `SapphireHostApi v5.7` / `SapphireHostApi v5.6` / `SapphireHostApi v5.5` / `SapphireHostApi v5.4` / `SapphireHostApi v5.3` / `SapphireHostApi v5.2` / `WorldHostAbi v5.2`, `32` `--@sim` and `24` `--@stage` slots, 29 Wasm-parity and 21 presentation runtime domains, plus `SC7`–`SC8` `SimKernelVM` & zero-GC `ChunkSoA64`). Land `CB3`/`CB5`, `BT1`/`BT3`/`BT4`, `NV1`/`NV2`/`NV4`, creature animation, GI, `NW2`–`NW4` (`96.0 KiB` `NetRollbackRingV3`), Studio, immersive simulation and `PX1`–`PX5`. Integrate `LC1`–`LC8` and `LC10`–`LC17` in parallel against frozen fixtures and run the R campaign checks. Complete Exit 63 with AK14 and AK16. Start Exit 64 with AK17–AK19. Recheck affected Core evidence with co-op and save migration enabled.
6. **M7-S · Expansion sign-off.** Complete portals, `MD0`–`MD4` (`wasmi 2.0.6`, `0.500 MiB` ML), `SC4`–`SC5`, `SC9`–`SC11` (`SimJobs`, optional `KernelAot`, L5 `StageJobs`), `NV5`, mounts, flight and opt-in `HI9`. Run the mixed-session cases of `S84` and `S85` together on the same negotiated profile and roster. Repeat seed exchange with the live `MD3` generator. Exercise Exit 47 with `CB6` and `BT2`, Exits 53 and 54 with `NW1` and `NW5`, Exit 56 with `ST6`/`ST7`, Exit 58 with `IS6`/`IS8`, Exit 60 with `PX6`/`PX7`, Exit 61 with `S101`–`S107` and `S109`–`S116`, the `LC9` rehearsal of Exit 62 with `S108.S`, and Exit 66 with `S126`–`S128`. Complete Exit 64 with live producers and rehearse [Exit 65](m7-animation.md) on AK20. Require all applicable Desktop and Mobile evidence across five platforms with zero console targets.
7. **M7-H · Final sign-off.** Treat `H.ready` as an engineering lower bound. Wait for every non-H phase, signed S108 rehearsal evidence for both arms and signed S125 after Exits 63 and 64. Start `L32`, then land `L33.stet_schema` so the `.stet` cooker `L33` and GPU AVBD solver `L34` can run in parallel. Converge on `L35` → `L36`. If `L32` stops, keep the Tier-1 analytic path for diagnostic runs and leave `S21` and Exit 14b open. Require Exit 14b, the final film checks for Exit 16, the `S43` repeat for Exit 30, all 38 spike dispositions for Exit 11 and final device and replay evidence. Complete Exit 62 with an independent `S108` final cohort and [life studies](m7-life-trials.md). Require Exit 65 on the same final build, with S125 repeating all eight animation trials. Budget [animation sessions](m7-animation.md#production) and [campaign production, play and follow-up](m7-campaign.md#production) separately. See [Capacity & budgets](m7-capacity.md).

**Combined Transition rehearsals.** Run `V1` after `M7-F`, `V2` after `M7-L`, `V3` after `M7-P` and `V4` after `M7-S` with the integrated features available at each checkpoint. Run the first six-hour `S39` soak at `M7-L`. At `M7-H`, repeat the full transition and six-hour soak (Exit 28). Run one serial year of `S47` at each of P, Q and R. Run its ten years only from the sealed S build, before release.

<a id="exit-calendar"></a>
### Exit evidence by phase

Use the [exit register](m7-acceptance.md#exit-register) for the required tests and manual evidence. Only scenarios due in that phase run again, plus explicitly linked fixtures and work invalidated by changes. For Exit 14, C closes 14a on S20 and H closes 14b on S21. At N, Exit 30 requires S42 and S43, including the S16 wardrobe rerun in S43. At final, Exit 11 also reviews prior S22 evidence and all spike dispositions. A last checkpoint permits closure only after all prior evidence passes. Exit 5 applies on every change. B evidence is due by B2. The final decision follows the M7-H reruns.

| Checkpoint | Evidence due again later | Last required checkpoint |
|---|---|---|
| M7-A | 1, 2, 3, 5, 6, 7, 28 | — |
| M7-B1 | 5, 9, 11 | 7 |
| M7-B2 | 5, 6, 10 | 1, 2, 3, 4, 8, 9 |
| M7-C | 5, 6, 10, 12, 13, 14 | — |
| M7-D | 5, 10, 15, 16 | — |
| M7-E | 5, 6, 12, 13 | 17, 18, 19 |
| M7-F | 5, 10, 13, 16, 20 | 21 |
| M7-G | 5, 10, 23 | 22 |
| M7-I | 5, 24 | — |
| M7-J | 5, 6, 25 | 23 |
| M7-K | 5, 16, 26 | 10 |
| M7-L | 5, 26, 27, 28 | — |
| M7-M | 5, 29 | — |
| M7-N | 5, 29, 30 | — |
| M7-O | 5, 29, 31 | — |
| M7-P | 5, 6, 25, 31, 32 | 29 |
| M7-Q | 5, 6, 26, 27, 31, 32, 34, 36, 37, 38, 41, 43, 45, 46, 48, 51, 52, 53, 54, 55, 57, 59, 60, 61, 63 | 15, 25, 33, 39 |
| M7-R | 5, 13, 27, 45, 47, 49, 50, 51, 53, 54, 56, 58, 60, 61, 64, 66 | 6, 12, 20, 26, 31, 32, 34, 35, 36, 37, 38, 41, 42, 43, 44, 46, 48, 55, 57, 59, 63 |
| M7-S | 5, 62, 65 | 13, 24, 27, 40, 45, 47, 49, 50, 51, 52, 53, 54, 56, 58, 60, 61, 64, 66 |
| M7-H | 5 | 14, 16, 30 |
| Final | — | 5, 11, 28, 62, 65 |

### Repeated fixtures

At each target run, use the most recent source run due by then, including its active nested fixtures. Follow the receiving scenario for the exact clauses to repeat. A simultaneous capture can supply both checks. Only the linked receipt is due. Other source checks and prior exits keep their own dates.

| Receiving scenario | Phase | Source fixtures |
|---|---|---|
| S13 | M7-B2 | S16 |
| S14 | M7-B2 | S3, S12 |
| S16 | M7-B1 | S1, S2, S3, S4, S5, S6, S7 |
| S16 | M7-B2 | S1, S2, S3, S4, S5, S6, S7 |
| S20 | M7-C | S18, S19 |
| S20 | M7-E | S27 |
| S20 | M7-F | S28 |
| S22 | M7-G | S9 |
| S24 | M7-H | S21 |
| S25 | M7-E | S15, S22 |
| S28 | M7-F | S12, S27 |
| S28 | M7-R | S12, S27 |
| S31 | M7-G | S5, S13, S16, S24 |
| S31 | M7-J | S24 |
| S37 | M7-L | S36 |
| S37 | M7-Q | S36 |
| S37 | M7-R | S36 |
| S38 | M7-L | S16 |
| S43 | M7-N | S16, S22 |
| S47 | M7-P | S41 |
| S70 | M7-S | S10 |
| S73 | M7-S | S72 |
| S77 | M7-S | S75, S76 |
| S78 | M7-S | S91 |
| S79 | M7-R | S25 |
| S80 | M7-R | S22, S25 |
| S81 | M7-S | S80, S82 |
| S82 | M7-R | S48, S49, S50 |
| S84 | M7-S | S62, S72, S85 |
| S85 | M7-S | S46 |
| S86 | M7-R | S47 |
| S88 | M7-R | S67 |
| S90 | M7-S | S86 |
| S93 | M7-S | S91, S92 |
| S100 | M7-S | S94, S95, S96, S97, S98, S99 |
| S108 | M7-S | S101, S102, S103, S104, S105, S106, S107, S109, S110, S111, S112, S113, S114, S115, S116 |
| S108 | Final | S101, S102, S103, S104, S105, S106, S107, S109, S110, S111, S112, S113, S114, S115, S116 |
| S121 | M7-R | S5 |
| S122 | M7-R | S78 |
| S122 | M7-S | S78 |
| S125 | M7-S | S117, S118, S119, S120, S121, S122, S123, S124 |
| S125 | Final | S117, S118, S119, S120, S121, S122, S123, S124 |

<a id="workload-and-timing"></a>
## 2. Staffing, workload and critical paths

**Active 8/30/4 plan.** The [engineering critical path](m7-delivery.md) takes **200 working days**. With the 34-day production requirement, the critical path takes **200 working days**. Production overlaps engineering, adding 0 days to the path. The assigned work finishes in 200 days against a lower bound of 200 for these durations and constraints.

One [critical chain](m7-delivery.md) runs through D0 → I0 → I1 → I4 → I5 → D5 → I18 → I11 → A.receipt → M0 → M1 → M2.colliders → M2 → WL4 → BI4 → BI9 → ED2 → ED7 → GK0 → Signed content → LC8 → LC9 → H.ready → L32 → L33.stet_schema → L34 → L35 → L36. AK20 ties LC9 at S readiness. Both require clearance. Hold LC8 for [signed production](m7-delivery.md#production-bookings) and H for signed S.

Duration and critical path are in working days. Direct effort, coordination and their sum are engineering owner-days. Capacity counts person-days reserved if the full team stays throughout each stage, including idle time.

| Stage | Engineers | Duration | Critical path | Direct | Coordination | Total effort | Capacity |
|---|---:|---:|---:|---:|---:|---:|---:|
| A | 8 | 32 | 32 | 121.5 | 4.5 | 126.0 | 256.0 |
| B1–S | 30 | 142.5 | 142.5 | 3,138.5 | 12.5 | 3,151.0 | 4,275.0 |
| H | 4 | 25.5 | 25.5 | 42.0 | 2.5 | 44.5 | 102.0 |
| **Total** | 8/30/4 | **200** | 200 | 3,302.0 | 19.5 | **3,321.5** | 4,633.0 |

Booking each engineer from first to last assignment requires **3,652.5 person-days**, including 331.0 days of gaps. With reliable handovers, this frees 980.5 person-days of capacity relative to full-stage bookings.

Reserve six character and physics engineers, one Studio and operations engineer and one qualified in both for A. In B1–S use seven engineers qualified in character physics and rendering, nine in rendering and living world, eight in living world and gameplay, two in gameplay and Studio and four in Studio and character physics. Book four physics engineers for H relative to actual S sign-off. Verify individual skills, equipment and availability against [the roster](m7-acceleration.md).

**Direct work.** Repricing [implementation and verification work](m7-estimates.md) in 289 of 411 packages raises the estimate from 2,007.5 to **3,302.0 owner-days**. The increase covers 713.0 days of implementation and 581.5 of verification. Across [all 42 tracks](#package-summary) and 44 designs, Core takes 1,443.0 days and Expansion takes 1,859.0.

**Active budget.** Fund all 75 interfaces from their parents, including 1.5 days for `Q7.first_pair` and half a day for each other interface. Keep a lead through verification on each of the 28 [split packages](m7-delivery.md). The 39 helper assignments add 19.5 owner-days of coordination at 0.5 day each. Engineering therefore needs **3,321.5 owner-days** plus a 20% reserve of 664.3, or **3,985.8 owner-days** in total. Budget production and independent review staff separately. Verify every merge on the same revision before accepting the parent.

**Campaign production.** Prepare the team at D0. Start work only after signed `S107.Q` evidence from LC0, ED7 and GK0 together, earliest day 103.5. This local gate permits production before the ordered Q receipt on day 130. Require pilot evidence, deliveries at +6, +10, +15 and +19 working days, downstream completion by +23 and all eleven days of locale review. Admit LC8 only after the complete approved delivery, earliest day 137.5. Recheck all dependent translations, recordings and tests after changes. See [production assumptions and fallbacks](m7-acceleration.md).

<a id="phase-readiness"></a>
### Active phase receipts

Integration marks the last finish in each phase. The earliest receipt waits for that finish and every earlier phase. Count working days from verified M6 handoff, with D0 included. Each phase bears effort where the assignment runs, including interfaces. Coordination is included in total effort.

| Phase | Direct owner-days | Coordination | Total effort | Integration day | Earliest receipt day | Rehearsal |
|---|---:|---:|---:|---:|---:|---|
| M7-A | 121.5 | 4.5 | 126.0 | 32 | 32 | — |
| M7-B1 | 288.5 | 0.5 | 289.0 | 101.5 | 101.5 | — |
| M7-B2 | 63.0 | 0.0 | 63.0 | 106.5 | 106.5 | — |
| M7-C | 89.0 | 1.0 | 90.0 | 107 | 107 | — |
| M7-D | 111.5 | 0.5 | 112.0 | 100.5 | 107 | — |
| M7-E | 105.5 | 1.5 | 107.0 | 108 | 108 | — |
| M7-F | 98.5 | 1.0 | 99.5 | 108 | 108 | V1 |
| M7-G | 90.0 | 1.0 | 91.0 | 100.5 | 108 | — |
| M7-I | 50.0 | 1.0 | 51.0 | 106.5 | 108 | — |
| M7-J | 63.0 | 0.0 | 63.0 | 107 | 108 | — |
| M7-K | 68.0 | 0.0 | 68.0 | 110.5 | 110.5 | — |
| M7-L | 56.5 | 0.5 | 57.0 | 114 | 114 | V2 |
| M7-M | 44.5 | 0.0 | 44.5 | 112.5 | 114 | — |
| M7-N | 41.5 | 0.0 | 41.5 | 114.5 | 114.5 | — |
| M7-O | 62.5 | 1.0 | 63.5 | 106.5 | 114.5 | — |
| M7-P | 47.5 | 0.5 | 48.0 | 115 | 115 | V3 |
| M7-Q | 433.5 | 2.0 | 435.5 | 130 | 130 | — |
| M7-R | 1,147.0 | 1.0 | 1,148.0 | 164 | 164 | — |
| M7-S | 278.5 | 1.0 | 279.5 | 174.5 | 174.5 | V4 |
| M7-H | 42.0 | 2.5 | 44.5 | 200 | 200 | — |

**Release holds.** Day 174.5 is the earliest engineering handoff for S. Seal the build, sign both S108 arms and obtain signed S125 after Exits 63 and 64 before starting L32. Shift the full 25.5-day H block by any delay. After L36, allow a fresh final cohort and repeat the animation trials. These engineering dates assume immediate evidence acceptance.

### Elapsed release path

Read the preceding table in engineering days. Use the following weeks for qualification planning. Allow two working days in S and one in H for script reads, 30, 20, 15, 13 or 12 play weeks per wave, one to two weeks for recall, then four working days of human review in S and six in H. Weekly relief adds 0.8 weeks in S and 1.6 in H. Wait for joint admission before reading and independent animation approval before signing.

| Continuity h/week | S seal | Signed S / H start | L36 | Final decision | With main runs |
|---|---:|---:|---:|---:|---:|
| 10 · Standard | 34.9 | 67.1–68.1 | 72.2–73.2 | 104.6–106.6 | 105.79–107.79 |
| 15 · First validation only if approved | 34.9 | 57.1–58.1 | 62.2–63.2 | 84.6–86.6 | 85.79–87.79 |
| 20 · Accelerated only if approved | 34.9 | 52.1–53.1 | 57.2–58.2 | 74.6–76.6 | 75.79–77.79 |
| 24 · Four starts over six days only if approved | 34.9 | 50.1–51.1 | 55.2–56.2 | 70.6–72.6 | 71.79–73.79 |
| 25 · Five starts over five days only if approved | 34.9 | 49.1–50.1 | 54.2–55.2 | 68.6–70.6 | 69.79–71.79 |

The last column adds 100 hours of continuous reference execution per wave on 24 independent machines. The other columns exclude execution time. Add actual uncovered delays to the controlling path. Use the [checkpoint register](m7-qualification.md#checkpoints) to record the decisions. Shift [all H assignments](m7-qualification.md#shift-h) with signed S.

<a id="five-owner-comparison"></a>
### Comparison with the five-owner schedules

The following comparisons keep each package with one owner and omit the 19.5 days of helper coordination. The active team saves 503 working days against the revised five-owner parent schedule. Use the [active phase receipts](#phase-readiness) for delivery. The [five-owner solver](tools/m7_staffing.py) and [alternative interface assignment](tools/m7_positive_split.py) reproduce the comparisons below.

One owner would need 660.4 five-day weeks. A 20% reserve for rework, integration and device testing adds 660.4 owner-days, bringing the comparison budget to 3,962.4. Dividing by 25 owner-days per week gives **132.08 weeks** baseline or **158.50 weeks** with reserve. These are unlevelled throughput calculations assuming five fully utilized owners.

#### Comparison paths without helper assignments

The graph contains 2,707 unique internal edges before barriers. Each path assumes unlimited owners, enforces `A.receipt` and `H.ready` and includes the campaign receipt. With all work on the parents, the 75 early interfaces and both barriers take zero time. The [priced model](#priced-interfaces) assigns work to each interface from its parent's budget. Each row shows one longest chain. These are lower bounds on engineering time. The [package estimates](m7-estimates.md#critical-and-near-critical-packages) list tied branches and available float.

| Model | Estimate | Working days | Weeks | Critical chain |
|---|---|---:|---:|---|
| Parents | Original | 136.0 | 27.20 | D0 → I0 → I1 → I4 → I5 → D5 → I18 → I11 → A.receipt → Q4 → Q8 → FM1 → FM6 → AK1 → ED3 → WK0 → UX11 → OB5 → PX1 → ST8 → LC17 → AK18 → LC9 → H.ready → L32 → L33.stet_schema → L34 → L35 → L36 |
| Parents | Revised | **232.5** | **46.50** | D0 → I0 → D1 → D3 → I9 → R2 → I11 → A.receipt → O1 → O5 → O6 → O7 → AN2 → VX4 → VX5 → ED3 → WK0 → UX11 → OB5 → PX1 → ST8 → LC17 → AK18 → LC9 → H.ready → L32 → L33.stet_schema → L34 → L35 → L36 |
| Priced interfaces | Original | 135.5 | 27.10 | D0 → I0 → I1 → I4 → I5 → D5 → I18 → I11 → A.receipt → Q4 → Q8 → FM1 → FM6 → AK1 → ED3 → WK0 → UX11 → OB5 → PX1 → ST8 → LC17 → AK18 → LC9 → H.ready → L32 → L33.stet_schema → L34 → L35 → L36 |
| Priced interfaces | Revised | **232.0** | **46.40** | D0 → I0 → D1 → D3 → I9 → R2 → I11 → A.receipt → O1 → O5 → O10 → Q8 → FM1 → FM6 → AK1 → ED3 → WK0 → UX11 → OB5 → PX1 → ST8 → LC17 → AK18 → LC9 → H.ready → L32 → L33.stet_schema → L34 → L35 → L36 |

#### Five-owner schedule comparisons

**Five-owner comparison.** With all effort on parent packages, the previous schedule took 422 working days (84.4 weeks). The revised five-owner schedule takes **703 working days** (140.6 weeks), adding **281 days**. The A foundation adds 17.5 days, B1–S adds 246 and H adds 17.5. Allow separate time for [player trials and reviews](m7-integrated-review.md#book-the-human-trials) before H and after the release candidate.

Both schedules use the revised estimates and half-day starts. A zero gap proves the fastest finish for that allocation of interface work. All figures below are working days.

| Model | FIFO | A | B1–S | H | Scheduled finish | Lower bound | Gap |
|---|---:|---:|---:|---:|---:|---:|---:|
| Parents | 720.5 | 41.0 | 628.5 | 33.5 | **703.0** | 703.0 | 0.0 |
| Priced interfaces | 723.0 | 41.0 | 628.0 | 34.0 | **703.0** | 703.0 | 0.0 |

**Five-owner lower bound.** Assume each package has one owner at a time, all scheduled work respects the two hard barriers and off-branch prototypes earn no early credit. The three serial intervals are A, the overlapping phases B1 through S, and H. Only three early interfaces move effort across those barriers. `ED3.schema` moves work from L to B1 within the middle interval.

- A has 119 owner-days on its register, including D0 and I11. Only D0 is ready at entry and every A route ends at I11. Those endpoints tie up one owner for 9.5 working days with the other four idle. Immediately after D0, only I0, ED12, ED13 and ED14 can start. Even with fractional starts one owner must wait at least 0.5 working days. This forces at least **38.5 idle owner-days** before the A receipt.
- `R3.mobile` and `I20.capture` follow each other and can transfer a total of `x` days into A (`0 ≤ x ≤ 20`). `Q7.first_pair` lies beside them and can transfer `y` (`0 ≤ y ≤ 2.5`). The two work intervals require at least `(119 + x + y + 38.5) / 5` and `(3141 − x − y) / 5` days. Work and forced idle time require **659.7 days** through S regardless of the transfer. The A paths also require at least `max(41, 35.5 + x)` days before B1. The sum of that path bound and the middle work bound is lowest at `x = 5.5` and `y = 2.5`. H needs at least 33.5 days on its own path.
- With no transfer the continuous lower bound is **702.7 days (140.54 weeks)**. Across all splits the bound is **701.1 days (140.22 weeks)**, or **841.32 days (168.264 weeks)** with uniform 20% growth.

**Constructive schedule.** With all effort on parents, half-day starts and five interchangeable owners, the [assignment solver](tools/m7_staffing.py) reduces elapsed work from 720.5 days in ready-queue order to **703.0 days (140.6 weeks)**. The independently checked lower bound in this model is 703.0 days. A takes at least 41.0 days. Its 315 owner half-days including forced idle time require at least 63 half-days across five owners, and its longest path requires 82 half-days. The middle needs at least 628.5 days in whole half-day slots and H needs 33.5. The previous bounds ignore packing or relax interface accounting. Run `python3 -ISB designs/tools/m7_staffing.py --json` for start, end and owner for every package. Times use half-days from M6 handoff.

**Dispatch rules.** Compare FIFO, direct successor effort, longest path after the current package and the prior phase order with a median-duration bonus to R. Between A and H group ready work by phase. Prioritize the longest local path when phase effort exceeds five times its longest internal path. Break ties with the global remaining path. Otherwise use the remaining path, stopping at F through V1 and adding the job’s longest local path in the phase immediately before a rehearsal.

Rank R and S together by global remaining path. Add the current duration for S or the searched bonus for R. Search bonuses from zero through the maximum S score in half-day ticks. For each finish keep the bonus with the earliest R readiness, breaking ties by earlier receipts and then smaller bonus. If no shorter finish reaches R as early, retry each adjacent R/S priority swap independently, selecting only ready jobs. Also replay the receipt calendar by swapping the first R/S start priority with each later R/S job in turn.

Starting from the receipt order, try refitting the last 15 starts plus ties in Q, then R and S together, at their receipt bounds. Propagate deadlines backward, then try the earliest deadline first, breaking ties by longest duration and ID. Try owners in order, skipping equivalent free times. Limit each search to 10,000 partial assignments and replay dispatch after each fit. Retain the seed and each replay as candidates. If the middle still exceeds its lower bound, replay the Q allocation with one pair of priorities swapped at a time, within the 30 starts leading to the first owner gap or within the last 30 starts. Minimize elapsed days first, then prefer earlier cumulative receipts in phase order. Try to advance each rehearsal before S by refilling the same owner slots in that phase and its successor with ready jobs of equal duration. Use the earliest deadline first and preserve all other receipt deadlines.

<a id="priced-interfaces"></a>
**Sensitivity to early work.** Run `python3 -ISB designs/tools/m7_staffing.py --price-interfaces --json` to give all 75 interfaces owners. Deduct 1.5 days for `Q7.first_pair` and half a day for every other interface from their respective parents. The interfaces take 38.5 of the same 3,302.0 owner-days. Each interface and residual package needs at least one uninterrupted half-day. Owners can differ and switching costs zero. The solver takes **703.0 days (140.6 weeks)** versus 723.0 FIFO. For A, try building back from its receipt by longest path from the source, then longest duration and ID. This model adds 5 owner half-days in A. The A lower bound is 41 days. For a priced gap, work backward to find the prerequisites blocking the waiting job, then prioritize the chain together before repacking the tail. Rehearsal readiness in this assignment is V1 on day 204.5, V2 on day 275.5, V3 on day 320, V4 on day 669.

**Lower bound across positive splits.** Work and forced idle time through S require at least `ceil((238 + 6282 + 77) / 5) = 1320` half-days. If `R3.mobile` and `I20.capture` move `t` owner half-days into A, its paths require at least `max(82, 71 + t)` half-days. `Q7.first_pair` moves `u` more beside them, at most 4, because the rest of `Q7` keeps one. The middle then needs at least `ceil((6282 − t − u) / 5)` half-days. Combining the bounds requires at least 1336 half-days through S. H requires at least 68 half-days including the `L32 → L33.stet_schema → L34 → L35 → L36` chain. The resulting floor is 702.0 days.

A [separate checked assignment](tools/m7_positive_split.py) matches the 1336 + 68 half-day bound. Each interface receives half a day from its parent except for these allocations in days (`R3.mobile` 4, `Q7.first_pair` 2). The transfers total 42.5 owner-days. A takes 41 days. The middle takes 627 days with 0.5 idle owner-days. H takes 34 days. This gives **702 days** with no change in total effort. V1–V4 are ready on days 203.5, 274.5, 319.5 and 668.0. Verify actual interface costs before using this allocation.

A pooled reserve alone implies no specific delay. These models omit external handoff waits, skill-specific availability, device queues and extra sign-off time. Reprice after preflight and prototypes before setting dates. Never sum overlapping durations.

#### Five-owner receipt comparisons

**When can a phase be checked?** Days below count from the M6 handoff in each five-owner schedule. Integration is the last finish in the phase, including separately assigned interfaces in the priced model. The receipt column takes the latest finish across that phase and all earlier phases. It assumes zero extra wait for review, hardware, retries or previous signatures. Each package supplies its own evidence. An exit waits for every named fixture and prior receipt, even if its lead package finishes early. A tie still requires ordered checks. Independent work may overlap those checks subject to the mandatory A and H barriers. These dates cover engineering work only. Before forecasting release, add actual qualification queues and account for every invalidated run.

At a hypothetical 200 µs per tick, one uninterrupted [ten-year S47 run](m7-acceptance.md#qualification-protocol) alone needs 43.8 calendar days of raw serial time after its inputs freeze. P, Q and R each run one serial year. The ten years run only from the sealed S build. `SREPLAY v6.1` needs at least `210,240,000 B` (`~210 MB`) for an all-neutral ten years at the 3,600-tick chain cadence, or `~12.6 GB` at 60 ticks, before segment headers. 64 workers can repeat those ten years (Exit 28) in **16.4 hours**, but only from 64 checkpoints that the candidate reproduces bit for bit. Those checkpoints come from one serial run of the same simulation revision. A failed stitch invalidates every later checkpoint and needs a new serial pass of up to 43.8 days.

**Receipt lower bounds.** Reserve the H lower bound from the selected finish. Each prefix must fit its longest path and cumulative effort, including the part of every later job required by its latest possible start. Count shared descendants once. A matching allocation proves a minimum under this deadline. Starting at day 41, divide cumulative work by five and round up to a half day. The parent floors are day 99.5 for B1 (290.5 owner-days), 112 for B2 (353.5) and 384.5 for Q (1715.5). S has 7 jobs with no S successor (AK20, SC10, SC11, CR5, HI9, PX7, LC9). Their lengths constrain the last window before `H.ready`. The R floors are day 615.5 with parents and day 615 with priced interfaces. The assignments reach R on day 663 and 663, so neither R date is proven minimal. They reach S on day 669.5 and 669.

| Phase | Parent integration | Parent receipt | Priced integration | Priced receipt | Rehearsal |
|---|---:|---:|---:|---:|---|
| M7-A | 41.0 | 41.0 | 41.0 | 41.0 | — |
| M7-B1 | 100.0 | 100.0 | 100.0 | 100.0 | — |
| M7-B2 | 115.0 | 115.0 | 115.0 | 115.0 | — |
| M7-C | 138.5 | 138.5 | 137.5 | 137.5 | — |
| M7-D | 172.5 | 172.5 | 172.5 | 172.5 | — |
| M7-E | 187.5 | 187.5 | 186.5 | 186.5 | — |
| M7-F | 205.0 | 205.0 | 204.5 | 204.5 | V1 |
| M7-G | 220.5 | 220.5 | 221.0 | 221.0 | — |
| M7-I | 233.0 | 233.0 | 232.5 | 232.5 | — |
| M7-J | 246.0 | 246.0 | 246.5 | 246.5 | — |
| M7-K | 258.5 | 258.5 | 258.5 | 258.5 | — |
| M7-L | 278.0 | 278.0 | 275.5 | 275.5 | V2 |
| M7-M | 269.5 | 278.0 | 269.5 | 275.5 | — |
| M7-N | 289.0 | 289.0 | 290.5 | 290.5 | — |
| M7-O | 305.5 | 305.5 | 303.0 | 303.0 | — |
| M7-P | 323.5 | 323.5 | 320.0 | 320.0 | V3 |
| M7-Q | 384.5 | 384.5 | 384.0 | 384.0 | — |
| M7-R | 663.0 | 663.0 | 663.0 | 663.0 | — |
| M7-S | 669.5 | 669.5 | 669.0 | 669.0 | V4 |
| M7-H | 703.0 | 703.0 | 703.0 | 703.0 | — |

#### Five-owner comparison of phase effort and internal paths

All interface effort stays on parents here. Paths use only dependencies within the phase. The local five-owner bound takes the larger of revised effort divided by five and revised path length, then converts days to weeks.

| Phase | Packages | Original owner-days | Revised owner-days | Original path (days) | Revised path (days) | Local 5-owner bound (weeks) | Revised critical chain |
|---|---:|---:|---:|---:|---:|---:|---|
| M7-A | 28 | 68.5 | 119.0 | 20.0 | 41.0 | 8.20 | D0 → I0 → D1 → D3 → I9 → R2 → I11 |
| M7-B1 | 58 | 165.5 | 290.5 | 25.5 | 49.0 | 11.62 | L0 → L5 → L6 → L8 → L12 → D7 → R11 → I20 |
| M7-B2 | 23 | 43.0 | 63.0 | 7.0 | 16.5 | 3.30 | R12.cloth_schema → R13 → R15 |
| M7-C | 14 | 55.0 | 89.0 | 13.5 | 25.5 | 5.10 | M0 → M2.spcol_schema → M3 → M5 → M8 |
| M7-D | 18 | 61.0 | 111.5 | 24.0 | 53.0 | 10.60 | AN0 → AN4.post_contract → AN4 → AN7 → FM4 → FM9 → FM8 |
| M7-E | 14 | 51.5 | 105.5 | 16.5 | 35.0 | 7.00 | WL0 → WL4.grid_schema → WL6 → WL12 → WL11 → WL10 |
| M7-F | 11 | 49.5 | 98.5 | 16.5 | 35.5 | 7.10 | BI0 → BI4.terrain_schema → BI7 → BI8 → BI9 → BI10 |
| M7-G | 11 | 41.0 | 90.0 | 13.0 | 29.5 | 5.90 | AK0 → AK1 → AK7 → AK10 |
| M7-I | 8 | 29.0 | 50.0 | 13.0 | 28.5 | 5.70 | VX0 → VX1.shader_slots → VX4 → VX6 → VX7 |
| M7-J | 7 | 30.5 | 63.0 | 13.5 | 33.5 | 6.70 | AI0 → AI1.snav_v4_schema → AI2 → AI5 → AI6 |
| M7-K | 8 | 30.5 | 68.0 | 14.5 | 36.5 | 7.30 | UX0 → UX1 → UX2 → UX4 → UX7 |
| M7-L | 7 | 32.0 | 57.0 | 19.0 | 32.5 | 6.50 | ED0 → ED1.prefab_schema → ED3 → ED5 → ED6 |
| M7-M | 8 | 29.5 | 44.5 | 13.0 | 22.5 | 4.50 | CG0 → CG2.keys → CG2 → CG4 → CG7 |
| M7-N | 7 | 26.5 | 41.5 | 17.0 | 28.0 | 5.60 | CC0 → CC1.save_tlv → CC1 → CC2 → CC5 → CC6 |
| M7-O | 8 | 29.0 | 62.5 | 16.5 | 35.0 | 7.00 | SO0 → SO3.intent_schema → SO6.legality_schema → SO1 → SO6 → SO4 → SO7 |
| M7-P | 5 | 17.5 | 47.5 | 13.5 | 37.5 | 7.50 | WS0 → WS1.wtopo_schema → WS1 → WS3 → WS4 |
| M7-Q | 50 | 277.5 | 433.5 | 31.0 | 37.5 | 17.34 | WK0.contracts → WK0 → ED7 → GK0 |
| M7-R | 92 | 787.0 | 1147.0 | 60.5 | 89.5 | 45.88 | BS0 → BS2.volume_handle → BS2 → HI7 → IS4 → BT1 → GP6 → LC16 |
| M7-S | 29 | 161.0 | 278.5 | 37.5 | 64.0 | 12.80 | BS3.schema → BS3 → BT2 → IS6 → IS8 → SC5 → LC9 |
| M7-H | 5 | 22.5 | 42.0 | 16.0 | 33.5 | 6.70 | L32 → L33.stet_schema → L34 → L35 → L36 |

<a id="early-interfaces"></a>
## 3. Early interfaces

Landing a neutral early interface unblocks downstream integration without closing the parent package's full acceptance gate.

| Part | Phase | Prerequisites | Deliverable |
|---|---|---|---|
| `R3.mobile` | M7-A | R0 D5 I5 I7 | Whether a Mobile-High phone can have one response, behind a dev flag. Without one a blow on a held pair is the hit as it is now, with the hands kept on. The springs follow with R3 |
| `I20.capture` | M7-A | D0 I0 I5 D6 R3.mobile | A bench scene with groups of four and six, whose counts are held as rows. The profile schema, timer scopes, raw capture and sapphire_bench importer follow with I20 |
| `Q7.first_pair` | M7-A | Q5 | Two who dance: the first clips made for two, their hold and timeline, and the test that every shipped scene closes its holds |
| `L22.base` | M7-B1 | L4 | Prefix allocation, pinned output spans and motion history |
| `L22.bands` | M7-B1 | L22.base L16 | Band-aware order and final-view placement |
| `L37.packet` | M7-B1 | I2 L8 | Neutral typed contact packet in scene.rs and FramePacket before O17 |
| `D7.interface` | M7-B1 | D6 | Common native shape and ownership declarations for props and vehicles |
| `ED3.schema` | M7-B1 | D0 | SapphireBlob v1 version, bounds, compatibility, alignment, validation and cache keys. Adopt D0 Kind and SRDL reservations, declare the SPBP v2.1 layout and LiveLink v11 debug framing, then recook the loose A fixtures. |
| `L11.skeleton_v2` | M7-B1 | L0 | L2 Skeleton::VERSION +1 header and Stretch slot reservation decoupling I19 from L11/L13 |
| `L17.axis_schema` | M7-B1 | L15 L3 | L2 GarmentState axis and band-offset descriptor schema decoupling L21 from L17 |
| `L38.reaction_schema` | M7-B1 | I2 O3 | L2 ReactionProfile micro-acting presets (O4) in sapphire_assets decoupling AK3 from L38 |
| `O2.face_vocab` | M7-B1 | O0 | L2 64-target / 8-class / 7-region facial key-name table in sapphire_look decoupling O10 Timeline from O2 blendshapes |
| `Q21.audio_profile` | M7-B1 | D6 | L2 PhysicsAudioProfile and impact-surface tag schema decoupling UX5 and WL9 from Q21 |
| `R12.cloth_schema` | M7-B2 | R11 L3 | L2 ClothProxy constraint and seam-binding schema decoupling R13 and R14 from R12 |
| `M3.vehicle` | M7-C | D7.interface D3 | Vehicle bridge declaration in the shared native target |
| `M2.colliders` | M7-C | M3.vehicle M1 | Collider bridge declaration for streamed shapes |
| `M2.spcol_schema` | M7-C | M0 ED3.schema | L2 .spcol primitive collider records in sapphire_colliders decoupling Jolt-free AI1 from M2b |
| `M5.traffic_pods` | M7-C | M0 D3 | L2 SupportFrame, TrafficRingHandle and SweptTrafficBin PODs in sapphire_pod_world decoupling WL2, WL12 and WS2 from M5 |
| `M9.changeset` | M7-C | M0 ED3.schema | L2 5+1-channel WorldChangeSet and rubble footprint PODs decoupling AI2 from M9b |
| `M12.water_query` | M7-C | M0 D3 | L2 WaterSurfaceQuery and sample_ocean_height trait in sapphire_look/sapphire_pod_world decoupling BI1 from M12 |
| `AN2.ink_param` | M7-D | AN0 | Neutral FOV-stable outline parameter struct and surface-ID binding contract decoupling WL0 from O7/AN2 |
| `AN3.cadence_schema` | M7-D | AN0 | L2 PoseCadence (On1s/On2s/On3s/DynamicAction) quantizer POD in sapphire_render_types decoupling 2D UX2 from AN3 3D skinning |
| `AN4.post_contract` | M7-D | AN0 | L2 AnimeFilmPostParams, Step 17D 2-MRT and BI5<->AN4b T0 RenderGraph slot contract in sapphire_render_types decoupling BI5 and UX1 from AN4/AN5 |
| `FM4.delivery_manifest` | M7-D | FM0 | L2 offline cinema delivery, stem and shared DSP routing schema. FM5 lands the shared DSP in D for UX5 integration in K. |
| `WL2.crowd_flow_api` | M7-E | WL0 M9.changeset | L2 CrowdHydrateMirror, CrowdPromoteCommand and TrafficCongestionSample PODs in sapphire_pod_world decoupling WS1, WS2 and IM3 from WL2 |
| `WL3.smart_slot` | M7-E | WL0 | L2 SmartObjectSlot POD descriptors decoupling Layer 4 CG1 AffordanceRegistry from Layer 5 WL3 |
| `WL4.grid_schema` | M7-E | WL0 M1 ED3.schema | L2 city cell grid and lot-anchor descriptor schema decoupling WL5, WL6, WL12 and BI8 from WL4 |
| `WL8.clipmap_schema` | M7-E | WL0 | L2 WORLD_INTERACT_CLIPMAP and ToroidalGrid2D splat descriptor in sapphire_render_types decoupling BI1 from WL8 |
| `WL12.schema` | M7-E | WL0 ED3.schema | L2 InteriorVolume, TerrainCutout and PortalQuad PODs decoupling BI4, BI8, AI1, AI2, AI5 and CG1 from WL4/WL6/WL12 |
| `WL13.attenuation` | M7-E | WL12.schema | L2 PortalAttenuation::compute() deterministic audio/AI occlusion kernel decoupling AI5 from WL13 |
| `BI4.terrain_schema` | M7-F | BI0 WL12.schema | L2 terrain height and splat clipmap descriptor schema decoupling BI3, BI7, BI8, UX8 and BS0 from BI4 |
| `BI8.schema` | M7-F | BI0 ED3.schema | L2 WorldRecipe splines, road and venue keys for AI1, WS1 and WS3. WS1 remains the sole .wtopo writer. |
| `BI6.sim_weather` | M7-F | BI0 WL12.schema | L2 SimWeatherState, S3 crossing and weather-closure traits in sapphire_pod_world decoupling L3 AI5, L3 WS2 and L4 CG4 from BI6 |
| `AK3.blend_api` | M7-G | AK0 | L2 pose-blend graph and facial-channel tag interface decoupling AK5 and ST0 from AK3 |
| `AK4.prosody_schema` | M7-G | AK0 | L2 ProsodyTrack and VisemeLineGeneration keys in sapphire_pod_stage decoupling Layer 2 UX6 and NV3 from Layer 3 AK4 |
| `VX1.shader_slots` | M7-I | VX0 | L2 stylized VFX uber-shader slot and material-binding table decoupling VX3 and VX4 from VX1 |
| `AI1.snav_v4_schema` | M7-J | AI0 ED3.schema WL12.schema M2.spcol_schema | L2 compact .snav v5 u8x4 nav-tile header and adjacency schema decoupling AI2 and AI4 from AI1 (v4 in the dependency ID is historical) |
| `AI3.blackboard_schema` | M7-J | AI0 | L2 tactical blackboard and squad-intent key schema decoupling AI4 and CG2 from AI3 |
| `AI5.sensory_types` | M7-J | AI0 | L2 FlavorProfile, ScentTag, VocalBand and SensoryFrameInput PODs decoupling CG1 and SO1 from AI5 |
| `UX3.text_schema` | M7-K | UX0 | L2 kinetic text layout, SDF glyph metrics and .sloc v3.1 string-key schema decoupling UX6 from UX3 |
| `ED1.prefab_schema` | M7-L | ED0 ED3.schema | L2 prefab archetype and World Partition actor-header schema decoupling ED3, CC4 and ST0 from ED1 |
| `ED2.spline_schema` | M7-L | ED0 ED1 BI4.terrain_schema BI8.schema | L2 RoadSplineRecord Bezier/Catmull-Rom export schema (ED2b) in sapphire_assets_rt after the ED1 split, decoupling HI8 from ED2 |
| `ED6.platform_trait` | M7-L | ED0 | L2 zero-console PlatformServices v2 trait and capability contract decoupling SC2 and NW0 from ED6 |
| `CG1.affordance_schema` | M7-M | CG0 WL12.schema WL3.smart_slot AI5.sensory_types | L2 AffordanceRegistry and utility-tag POD schema decoupling CG2 and CG5 from CG1 |
| `CG2.keys` | M7-M | CG0 | Persistent social IDs, generations, memory handles and read interfaces |
| `CG4.director_hook` | M7-M | CG0 | L2 narrative director event and beat-budget hook schema decoupling CG5 from CG4 |
| `CG5.proposal` | M7-M | CG0 CG2.keys | L2 sleep-reflection proposal POD decoupling SO2 from CG4/CG5 |
| `CG6.policy_schema` | M7-M | CG0 AI5.sensory_types | L2 ObservationVector and PolicyActionCommand PODs in sapphire_pod_world decoupling SC1 from CG6 |
| `CC1.save_tlv` | M7-N | CC0 ED3.schema | L2 upfront 10-section Save::VERSION 3+ (SPSL v2) TLV framing and chunk-0 digest schema decoupling SO, WS and WK0.contracts from CC1 |
| `CC2.appearance_schema` | M7-N | CC0 | L2 AppearanceDescriptor, ScentProfile and armor-layer rating POD in sapphire_pod_society decoupling PL3, CB3 and SO4 from CC2 |
| `CC3.body_rev_schema` | M7-N | CC0 I2 | L2 BodyRevision and silhouette-change descriptor schema decoupling SO6 from CC3/L18/L20 |
| `SO3.intent_schema` | M7-O | SO0 CG2.keys | L2 social intent, relationship-delta and life-state event POD schema decoupling SO4–SO6, WS1–WS2, SL1 and OB2 from SO3 |
| `SO6.legality_schema` | M7-O | SO0 CC1.save_tlv SO3.intent_schema | L2 birth_minute_off, FounderCert and borrowed AgeEpochTableView<'a> in sapphire_pod_society. Declare opaque VerifiedAdultId and ConsentToken interfaces. Only the serial authority may mint live proofs. Never persist them. |
| `WS1.wtopo_schema` | M7-P | WS0 BI8.schema WL12.schema CC1.save_tlv | L2 .wtopo CSR district, venue and route topology schema decoupling WS2, WK0.contracts, NW0, PR3, SC1 and ST0 from WS1; world_base.swb schema 1, seek table, checked reader and fixture writer |
| `WK0.contracts` | M7-Q | D0 D3 ED3.schema FM4.delivery_manifest UX0 CG0 SO0 WS0 CC1.save_tlv WS1.wtopo_schema SO6.legality_schema | L2 sapphire_sim_profile / sapphire_pod_* contracts, WorldSimGovernor v3 ABI and 25-slice Local Pool 5 partition. Reuse the D3 bit grid, SO6 age view, CC1 framing, FM4 routing and ED3.schema reservations for SPBP, Kinds 64..=82 / 83..=98 and SRDL. WK0 integrates the FM5 DSP, ED3 boot pack and WS1 save. |
| `ED7.causal_trace_api` | M7-Q | ED0 WK0.contracts | L2 ScriptCausalOrigin and CausalTraceSink dev seam in sapphire_pod_world decoupling IM3 and PX6 from ED7 |
| `GK0.schema` | M7-Q | WK0.contracts SL0 GP0 | 6 orthogonal Layer-B DomainPack RON/JSON schemas (Axes 1-6 incl. SL/GP) & Stage-3 validator contract (>= 18, MAX_ORGANS_PER_POLITY = 32, baked_spouse_id) |
| `FD1.field_view` | M7-Q | FD0 | L2 sparse ambient field cell-view and sampling trait decoupling FD2, FD3 and BS1 from FD1 |
| `IM1.presence_schema` | M7-Q | IM0 | L2 WorldTruthGuard and BackchannelStance POD contract in sapphire_pod_world decoupling SL1 and SC2 from IM1 |
| `IM2.discourse_schema` | M7-Q | IM0 CG4.director_hook | L2 .sdisc/.sstory DiscourseTrigger, ToneVector and StoryletTag PODs in sapphire_pod_world decoupling SL1, SL4–SL6 and GP5 from IM2/IM3 |
| `IM5.morph_schema` | M7-Q | IM0 WK0.contracts | L2 MorphologyId and adult_maturity_years records in sapphire_pod_society for GP1. Use the borrowed SO6 AgeEpochTableView<'a> over IM5 epoch storage. |
| `OB1.container_api` | M7-Q | OB0 | L2 physicalized object slot, container and item-handle trait decoupling OB2–OB5 from OB1 |
| `UX9.lens_schema` | M7-Q | WK0.contracts UX0 OB0 | L2 diegetic lens, radial wheel and inspection-overlay schema decoupling PR2 and SC2 from UX9 |
| `SL2.tenure_schema` | M7-Q | SL0 OB0 | L2 TenureRecord, ObligationLedger, AccessZonePolicy, EquityAndCollateralLink & AnchoredFixtureRef PODs |
| `BS2.volume_handle` | M7-R | BS0 | L2 SdfBrick8 narrow-band volume handle and octant-dirty ABI decoupling BS3, NW1 and SC3 from BS2 |
| `IM4.celestial_schema` | M7-R | IM0 BI6.sim_weather | L2 CelestialLightState and multi-sun/moon irradiance POD in sapphire_pod_world decoupling HI1 and HI4 from IM4 |
| `NW4.migration_schema` | M7-R | NW0 CC1.save_tlv | L2 Save::VERSION 3+ SymbolRemapTable and upcaster manifest header in sapphire_blob decoupling NW5 and PX6 from NW4 |
| `SL6.companion_schema` | M7-R | SL0 | L2 DomesticCompanionRecord and bonding-slot POD schema decoupling CR2 from SL6 |
| `GP2.schema` | M7-R | GP0 | L2 SubordinationEdge, ArmyCohortReadView, DistrictOwnershipFlipCmd, CampaignShockEvent, WarSupplyDeficit & MilitaryDeploymentOrder PODs |
| `FD5.sensor_schema` | M7-R | FD0 | L2 SensorWitnessNode FactId (H8) & SensorAlertEvent PODs upholding zero L3-to-L3 peer imports |
| `SL4.civic_schema` | M7-R | SL0 GP0 | L2 LegalCaseDocket, CustodyCommand, BorderCheckpointRule and CredentialTag PODs decoupling GP3–GP5 from SL4 |
| `SL5.manifest_schema` | M7-R | SL0 OB0 | L2 WorkAndDocumentManifest, ConditionExemptView and PublicPersona ID PODs decoupling GP3–GP5 from SL5 |
| `SC3.idl` | M7-R | SC0 FD0 OB0 BS0 PL0 PR0 IM0 SL0 GP0 CB0 NV0 NW0 IS0 | WorldHostAbi v5.9 / SapphireHostApi v5.9 (compat SapphireHostApi v5.8 / SapphireHostApi v5.7 / SapphireHostApi v5.6 / SapphireHostApi v5.5 / SapphireHostApi v5.4 / SapphireHostApi v5.3 / SapphireHostApi v5.2 / WorldHostAbi v5.2; 32 --@sim and 24 --@stage slots, 29 Wasm-parity and 21 presentation runtime domains, luau_api_idl.toml, sapphire_script_abi) decoupling MD1 wasmi 2.0.6, NW1, SC7 and SC8 from SC3 Luau bindings |
| `BS3.schema` | M7-S | BS0 WL12.schema | L2 RealmDescriptor, u16 multi-realm graph and DynamicPortalPool ABI decoupling MD3 and SC4 from BS3 |
| `L33.stet_schema` | M7-H | L32 ED3.schema | L2 .stet tetrahedral BCC mesh header and rest-metric buffer schema decoupling GPU AVBD solver L34 from offline cooker L33 |

<a id="shared-file-order"></a>
## 4. Shared-file & schema landing order

| Area | Required landing sequence |
|---|---|
| scene.rs | L37.packet → O17 |
| FramePacket | L37.packet → O17 |
| native bridge | D7.interface → M3.vehicle → M2.colliders |
| Timeline | Q1 → O10 → Q8 → FM1 |
| Mesh | L1 → L7 |
| Skeleton | L11.skeleton_v2 → L11 → L13 |
| tagged Save | CC1.save_tlv → WS1 → WK0 → NW4 |
| wardrobe order | L22.base → L22.bands → L22 |

- In `M7-B1`, `L1` alone bumps `Mesh::VERSION` from 19 to 20 and reserves optional streams, and `L7` populates those streams under the same v20 envelope.
- `L11.skeleton_v2` reserves skeleton additions, `L11` implements the v2 skeleton and `L13` populates `Stretch`. `D3` writes `Zone` 34 and 35 and `I9` writes 36, in that order, `L3` owns `.svariant` v2 and `AK8` owns `Clip` v3. `Q1 → O10 → Q8 → FM1` serialize `Timeline`.
- Freeze `Save::VERSION 3+` (`SPSL v2`) ten-section TLV framing at `CC1.save_tlv`. At P, `WS1` binds the Core save to `world_base.swb` and the journal root. At Q, `WK0` integrates Expansion sections, Pool 5 and `SRDL v1` `.srdelta` with the same envelope. At R, `NW4` completes `SymbolRemapTable` and declarative per-section upcasters. Layer 6 coordinates publication at explicit save boundaries.
- Keep Core-M7 Kinds `83..=98` (`.sphysique`–`.sprefab`) and Expansion Kinds `64..=82` (`.seff`–`.sapphireugc v2`) + `SRDL` `.srdelta` sidecar producers isolated (open M6 gap `43..=63` unassigned); recook `.snav` v2 as v5 (and extend live M6 in-place kinds `.smoves v13`, `.sloc v3.1`, `.sscript v5`, `.sdialogue v5`) under `ED3.schema`.
- Four high-contention non-serialized areas use upfront fixed slot/TLV reservation tables frozen in `D0`/`I0`/`L0` (`scene/pbr`/Group 0 `b25–32` [`AN1=@25, CC=@26, O5=@28, GI1=@29, O8+O17=@30, O6=@31, WL8=@32`, live M6 `@23/@24` untouched, M6 `@25` `screen_reflections` and `@26` `snow_trench` with its snow press and MH cover lattice isolated in the `G1` compat layout and retired before `AN1` and `CC` bind], `simulation.rs`/`TickReceipt`, `xtask/layers.toml`/`deny.toml`, and `sapphire_bench` modular suite registry), keeping `LANDINGS` at its 8 linear schema areas with zero extra DAG cycles or serialization edges.

<a id="dependency-waves"></a>
## 5. Dependency waves

Each row lists locally ready items within its phase after predecessors clear. Respect cross-phase prerequisites, the `M7-A` and `M7-H` barriers and the `S107.Q` receipt for LC1–LC17.

| Phase | Wave | Ready work |
|---|---:|---|
| M7-A | 1 | [D0](m7-plan.md#pkg-d0) |
| M7-A | 2 | [ED12](m7-plan.md#pkg-ed12), [ED13](m7-plan.md#pkg-ed13), [ED14](m7-plan.md#pkg-ed14), [I0](m7-plan.md#pkg-i0) |
| M7-A | 3 | [D1](m7-plan.md#pkg-d1), [I1](m7-plan.md#pkg-i1), [I2](m7-plan.md#pkg-i2), [I3](m7-plan.md#pkg-i3), [R0](m7-plan.md#pkg-r0) |
| M7-A | 4 | [D2](m7-plan.md#pkg-d2), [D3](m7-plan.md#pkg-d3), [I4](m7-plan.md#pkg-i4) |
| M7-A | 5 | [D4](m7-plan.md#pkg-d4), [I5](m7-plan.md#pkg-i5), [I8](m7-plan.md#pkg-i8), [I9](m7-plan.md#pkg-i9) |
| M7-A | 6 | [D5](m7-plan.md#pkg-d5), [I6](m7-plan.md#pkg-i6), [I7](m7-plan.md#pkg-i7), [Q1](m7-plan.md#pkg-q1), [R1](m7-plan.md#pkg-r1) |
| M7-A | 7 | [D6](m7-plan.md#pkg-d6), [I10](m7-plan.md#pkg-i10), [I18](m7-plan.md#pkg-i18), [Q5](m7-plan.md#pkg-q5), [R2](m7-plan.md#pkg-r2), [R3.mobile](m7-plan.md#pkg-r3) |
| M7-A | 8 | [I20.capture](m7-plan.md#pkg-i20), [Q7.first_pair](m7-plan.md#pkg-q7) |
| M7-A | 9 | [I11](m7-plan.md#pkg-i11) |
| M7-B1 | 1 | [D7.interface](m7-plan.md#pkg-d7), [D8](m7-plan.md#pkg-d8), [D9](m7-plan.md#pkg-d9), [ED3.schema](m7-plan.md#pkg-ed3), [L0](m7-plan.md#pkg-l0), [O0](m7-plan.md#pkg-o0), [O1](m7-plan.md#pkg-o1), [Q21.audio_profile](m7-plan.md#pkg-q21), [Q4](m7-plan.md#pkg-q4), [R4](m7-plan.md#pkg-r4) |
| M7-B1 | 2 | [L1](m7-plan.md#pkg-l1), [L11.skeleton_v2](m7-plan.md#pkg-l11), [L5](m7-plan.md#pkg-l5), [O2.face_vocab](m7-plan.md#pkg-o2), [O5](m7-plan.md#pkg-o5), [O8](m7-plan.md#pkg-o8), [Q22](m7-plan.md#pkg-q22), [Q7](m7-plan.md#pkg-q7), [R5](m7-plan.md#pkg-r5) |
| M7-B1 | 3 | [I19](m7-plan.md#pkg-i19), [L2](m7-plan.md#pkg-l2), [L6](m7-plan.md#pkg-l6), [L7](m7-plan.md#pkg-l7), [O10](m7-plan.md#pkg-o10), [O2](m7-plan.md#pkg-o2), [O6](m7-plan.md#pkg-o6), [O9](m7-plan.md#pkg-o9), [Q9](m7-plan.md#pkg-q9) |
| M7-B1 | 4 | [L11](m7-plan.md#pkg-l11), [L15](m7-plan.md#pkg-l15), [L3](m7-plan.md#pkg-l3), [L8](m7-plan.md#pkg-l8), [O3](m7-plan.md#pkg-o3), [O7](m7-plan.md#pkg-o7) |
| M7-B1 | 5 | [L12](m7-plan.md#pkg-l12), [L13](m7-plan.md#pkg-l13), [L16](m7-plan.md#pkg-l16), [L17.axis_schema](m7-plan.md#pkg-l17), [L20](m7-plan.md#pkg-l20), [L37.packet](m7-plan.md#pkg-l37), [L38.reaction_schema](m7-plan.md#pkg-l38), [L4](m7-plan.md#pkg-l4), [L9](m7-plan.md#pkg-l9), [O18](m7-plan.md#pkg-o18), [O4](m7-plan.md#pkg-o4) |
| M7-B1 | 6 | [D7](m7-plan.md#pkg-d7), [L10](m7-plan.md#pkg-l10), [L17](m7-plan.md#pkg-l17), [L21](m7-plan.md#pkg-l21), [L22.base](m7-plan.md#pkg-l22), [L31](m7-plan.md#pkg-l31), [L37](m7-plan.md#pkg-l37), [O11](m7-plan.md#pkg-o11), [O12](m7-plan.md#pkg-o12), [R3](m7-plan.md#pkg-r3) |
| M7-B1 | 7 | [L22.bands](m7-plan.md#pkg-l22), [L38](m7-plan.md#pkg-l38), [O16](m7-plan.md#pkg-o16), [Q21](m7-plan.md#pkg-q21), [R11](m7-plan.md#pkg-r11), [R6](m7-plan.md#pkg-r6) |
| M7-B1 | 8 | [L18](m7-plan.md#pkg-l18), [L22](m7-plan.md#pkg-l22), [O15](m7-plan.md#pkg-o15), [O17](m7-plan.md#pkg-o17) |
| M7-B1 | 9 | [I20](m7-plan.md#pkg-i20), [L19](m7-plan.md#pkg-l19) |
| M7-B1 | 10 | [L23](m7-plan.md#pkg-l23) |
| M7-B2 | 1 | [I12](m7-plan.md#pkg-i12), [I13](m7-plan.md#pkg-i13), [I14](m7-plan.md#pkg-i14), [I15](m7-plan.md#pkg-i15), [I16](m7-plan.md#pkg-i16), [I17](m7-plan.md#pkg-i17), [L14](m7-plan.md#pkg-l14), [L24](m7-plan.md#pkg-l24), [L25](m7-plan.md#pkg-l25), [L26](m7-plan.md#pkg-l26), [L27](m7-plan.md#pkg-l27), [L28](m7-plan.md#pkg-l28), [L29](m7-plan.md#pkg-l29), [L30](m7-plan.md#pkg-l30), [O13](m7-plan.md#pkg-o13), [O14](m7-plan.md#pkg-o14), [Q17](m7-plan.md#pkg-q17), [Q20](m7-plan.md#pkg-q20), [Q8](m7-plan.md#pkg-q8), [R12.cloth_schema](m7-plan.md#pkg-r12) |
| M7-B2 | 2 | [R12](m7-plan.md#pkg-r12), [R13](m7-plan.md#pkg-r13), [R14](m7-plan.md#pkg-r14) |
| M7-B2 | 3 | [R15](m7-plan.md#pkg-r15) |
| M7-C | 1 | [M0](m7-plan.md#pkg-m0), [M3.vehicle](m7-plan.md#pkg-m3) |
| M7-C | 2 | [M1](m7-plan.md#pkg-m1), [M12.water_query](m7-plan.md#pkg-m12), [M2.spcol_schema](m7-plan.md#pkg-m2), [M5.traffic_pods](m7-plan.md#pkg-m5), [M9.changeset](m7-plan.md#pkg-m9) |
| M7-C | 3 | [M2.colliders](m7-plan.md#pkg-m2), [M3](m7-plan.md#pkg-m3), [M6](m7-plan.md#pkg-m6), [M9](m7-plan.md#pkg-m9) |
| M7-C | 4 | [M10](m7-plan.md#pkg-m10), [M12](m7-plan.md#pkg-m12), [M2](m7-plan.md#pkg-m2), [M4](m7-plan.md#pkg-m4), [M5](m7-plan.md#pkg-m5), [M7](m7-plan.md#pkg-m7) |
| M7-C | 5 | [D10](m7-plan.md#pkg-d10), [M11](m7-plan.md#pkg-m11), [M8](m7-plan.md#pkg-m8) |
| M7-D | 1 | [AN0](m7-plan.md#pkg-an0), [FM0](m7-plan.md#pkg-fm0) |
| M7-D | 2 | [AN1](m7-plan.md#pkg-an1), [AN2.ink_param](m7-plan.md#pkg-an2), [AN3.cadence_schema](m7-plan.md#pkg-an3), [AN4.post_contract](m7-plan.md#pkg-an4), [AN6](m7-plan.md#pkg-an6), [FM1](m7-plan.md#pkg-fm1), [FM4.delivery_manifest](m7-plan.md#pkg-fm4) |
| M7-D | 3 | [AN2](m7-plan.md#pkg-an2), [AN3](m7-plan.md#pkg-an3), [AN4](m7-plan.md#pkg-an4), [FM2](m7-plan.md#pkg-fm2), [FM5](m7-plan.md#pkg-fm5), [FM6](m7-plan.md#pkg-fm6), [FM7](m7-plan.md#pkg-fm7) |
| M7-D | 4 | [AN5](m7-plan.md#pkg-an5), [AN7](m7-plan.md#pkg-an7), [FM3](m7-plan.md#pkg-fm3) |
| M7-D | 5 | [FM4](m7-plan.md#pkg-fm4) |
| M7-D | 6 | [FM9](m7-plan.md#pkg-fm9) |
| M7-D | 7 | [FM8](m7-plan.md#pkg-fm8) |
| M7-E | 1 | [WL0](m7-plan.md#pkg-wl0) |
| M7-E | 2 | [WL1](m7-plan.md#pkg-wl1), [WL12.schema](m7-plan.md#pkg-wl12), [WL2.crowd_flow_api](m7-plan.md#pkg-wl2), [WL3.smart_slot](m7-plan.md#pkg-wl3), [WL4.grid_schema](m7-plan.md#pkg-wl4), [WL8.clipmap_schema](m7-plan.md#pkg-wl8) |
| M7-E | 3 | [WL13.attenuation](m7-plan.md#pkg-wl13), [WL2](m7-plan.md#pkg-wl2), [WL4](m7-plan.md#pkg-wl4), [WL5](m7-plan.md#pkg-wl5), [WL6](m7-plan.md#pkg-wl6), [WL7](m7-plan.md#pkg-wl7), [WL8](m7-plan.md#pkg-wl8) |
| M7-E | 4 | [WL12](m7-plan.md#pkg-wl12), [WL3](m7-plan.md#pkg-wl3), [WL9](m7-plan.md#pkg-wl9) |
| M7-E | 5 | [WL11](m7-plan.md#pkg-wl11), [WL13](m7-plan.md#pkg-wl13) |
| M7-E | 6 | [WL10](m7-plan.md#pkg-wl10) |
| M7-F | 1 | [BI0](m7-plan.md#pkg-bi0) |
| M7-F | 2 | [BI1](m7-plan.md#pkg-bi1), [BI4.terrain_schema](m7-plan.md#pkg-bi4), [BI5](m7-plan.md#pkg-bi5), [BI6.sim_weather](m7-plan.md#pkg-bi6), [BI8.schema](m7-plan.md#pkg-bi8) |
| M7-F | 3 | [BI3](m7-plan.md#pkg-bi3), [BI4](m7-plan.md#pkg-bi4), [BI6](m7-plan.md#pkg-bi6), [BI7](m7-plan.md#pkg-bi7) |
| M7-F | 4 | [BI2](m7-plan.md#pkg-bi2), [BI8](m7-plan.md#pkg-bi8) |
| M7-F | 5 | [BI9](m7-plan.md#pkg-bi9) |
| M7-F | 6 | [BI10](m7-plan.md#pkg-bi10) |
| M7-G | 1 | [AK0](m7-plan.md#pkg-ak0) |
| M7-G | 2 | [AK1](m7-plan.md#pkg-ak1), [AK2](m7-plan.md#pkg-ak2), [AK3.blend_api](m7-plan.md#pkg-ak3), [AK4.prosody_schema](m7-plan.md#pkg-ak4), [AK6](m7-plan.md#pkg-ak6), [AK8](m7-plan.md#pkg-ak8) |
| M7-G | 3 | [AK3](m7-plan.md#pkg-ak3), [AK4](m7-plan.md#pkg-ak4), [AK5](m7-plan.md#pkg-ak5), [AK9](m7-plan.md#pkg-ak9) |
| M7-G | 4 | [AK7](m7-plan.md#pkg-ak7) |
| M7-G | 5 | [AK10](m7-plan.md#pkg-ak10) |
| M7-I | 1 | [VX0](m7-plan.md#pkg-vx0) |
| M7-I | 2 | [VX1.shader_slots](m7-plan.md#pkg-vx1) |
| M7-I | 3 | [VX1](m7-plan.md#pkg-vx1), [VX3](m7-plan.md#pkg-vx3), [VX4](m7-plan.md#pkg-vx4) |
| M7-I | 4 | [VX2](m7-plan.md#pkg-vx2), [VX5](m7-plan.md#pkg-vx5) |
| M7-I | 5 | [VX6](m7-plan.md#pkg-vx6) |
| M7-I | 6 | [VX7](m7-plan.md#pkg-vx7) |
| M7-J | 1 | [AI0](m7-plan.md#pkg-ai0) |
| M7-J | 2 | [AI1.snav_v4_schema](m7-plan.md#pkg-ai1), [AI3.blackboard_schema](m7-plan.md#pkg-ai3), [AI5.sensory_types](m7-plan.md#pkg-ai5) |
| M7-J | 3 | [AI1](m7-plan.md#pkg-ai1), [AI2](m7-plan.md#pkg-ai2), [AI3](m7-plan.md#pkg-ai3), [AI4](m7-plan.md#pkg-ai4) |
| M7-J | 4 | [AI5](m7-plan.md#pkg-ai5) |
| M7-J | 5 | [AI6](m7-plan.md#pkg-ai6) |
| M7-K | 1 | [UX0](m7-plan.md#pkg-ux0) |
| M7-K | 2 | [UX1](m7-plan.md#pkg-ux1), [UX3.text_schema](m7-plan.md#pkg-ux3), [UX5](m7-plan.md#pkg-ux5) |
| M7-K | 3 | [UX2](m7-plan.md#pkg-ux2), [UX3](m7-plan.md#pkg-ux3), [UX6](m7-plan.md#pkg-ux6) |
| M7-K | 4 | [UX4](m7-plan.md#pkg-ux4) |
| M7-K | 5 | [UX7](m7-plan.md#pkg-ux7) |
| M7-L | 1 | [ED0](m7-plan.md#pkg-ed0) |
| M7-L | 2 | [ED1.prefab_schema](m7-plan.md#pkg-ed1), [ED4](m7-plan.md#pkg-ed4), [ED6.platform_trait](m7-plan.md#pkg-ed6) |
| M7-L | 3 | [ED1](m7-plan.md#pkg-ed1), [ED3](m7-plan.md#pkg-ed3) |
| M7-L | 4 | [ED2.spline_schema](m7-plan.md#pkg-ed2), [ED5](m7-plan.md#pkg-ed5) |
| M7-L | 5 | [ED2](m7-plan.md#pkg-ed2) |
| M7-L | 6 | [ED6](m7-plan.md#pkg-ed6) |
| M7-M | 1 | [CG0](m7-plan.md#pkg-cg0) |
| M7-M | 2 | [CG1.affordance_schema](m7-plan.md#pkg-cg1), [CG2.keys](m7-plan.md#pkg-cg2), [CG4.director_hook](m7-plan.md#pkg-cg4), [CG6.policy_schema](m7-plan.md#pkg-cg6) |
| M7-M | 3 | [CG1](m7-plan.md#pkg-cg1), [CG2](m7-plan.md#pkg-cg2), [CG5.proposal](m7-plan.md#pkg-cg5), [CG6](m7-plan.md#pkg-cg6) |
| M7-M | 4 | [CG3](m7-plan.md#pkg-cg3), [CG4](m7-plan.md#pkg-cg4), [CG5](m7-plan.md#pkg-cg5) |
| M7-M | 5 | [CG7](m7-plan.md#pkg-cg7) |
| M7-N | 1 | [CC0](m7-plan.md#pkg-cc0) |
| M7-N | 2 | [CC1.save_tlv](m7-plan.md#pkg-cc1), [CC2.appearance_schema](m7-plan.md#pkg-cc2), [CC3.body_rev_schema](m7-plan.md#pkg-cc3) |
| M7-N | 3 | [CC1](m7-plan.md#pkg-cc1) |
| M7-N | 4 | [CC2](m7-plan.md#pkg-cc2), [CC3](m7-plan.md#pkg-cc3), [CC4](m7-plan.md#pkg-cc4) |
| M7-N | 5 | [CC5](m7-plan.md#pkg-cc5) |
| M7-N | 6 | [CC6](m7-plan.md#pkg-cc6) |
| M7-O | 1 | [SO0](m7-plan.md#pkg-so0) |
| M7-O | 2 | [SO3.intent_schema](m7-plan.md#pkg-so3) |
| M7-O | 3 | [SO6.legality_schema](m7-plan.md#pkg-so6) |
| M7-O | 4 | [SO1](m7-plan.md#pkg-so1), [SO2](m7-plan.md#pkg-so2) |
| M7-O | 5 | [SO6](m7-plan.md#pkg-so6) |
| M7-O | 6 | [SO3](m7-plan.md#pkg-so3), [SO4](m7-plan.md#pkg-so4), [SO5](m7-plan.md#pkg-so5) |
| M7-O | 7 | [SO7](m7-plan.md#pkg-so7) |
| M7-P | 1 | [WS0](m7-plan.md#pkg-ws0) |
| M7-P | 2 | [WS1.wtopo_schema](m7-plan.md#pkg-ws1) |
| M7-P | 3 | [WS1](m7-plan.md#pkg-ws1), [WS2](m7-plan.md#pkg-ws2) |
| M7-P | 4 | [WS3](m7-plan.md#pkg-ws3) |
| M7-P | 5 | [WS4](m7-plan.md#pkg-ws4) |
| M7-Q | 1 | [AK12](m7-plan.md#pkg-ak12), [AK13](m7-plan.md#pkg-ak13), [WK0.contracts](m7-plan.md#pkg-wk0) |
| M7-Q | 2 | [CB0](m7-plan.md#pkg-cb0), [ED7.causal_trace_api](m7-plan.md#pkg-ed7), [FD0](m7-plan.md#pkg-fd0), [HI0](m7-plan.md#pkg-hi0), [IM0](m7-plan.md#pkg-im0), [NW0](m7-plan.md#pkg-nw0), [OB0](m7-plan.md#pkg-ob0), [PL0](m7-plan.md#pkg-pl0), [PR0](m7-plan.md#pkg-pr0), [SC0](m7-plan.md#pkg-sc0), [UX8](m7-plan.md#pkg-ux8), [WK0](m7-plan.md#pkg-wk0) |
| M7-Q | 3 | [CB4](m7-plan.md#pkg-cb4), [FD1.field_view](m7-plan.md#pkg-fd1), [HI2](m7-plan.md#pkg-hi2), [IM1.presence_schema](m7-plan.md#pkg-im1), [IM2.discourse_schema](m7-plan.md#pkg-im2), [IM5.morph_schema](m7-plan.md#pkg-im5), [NV0](m7-plan.md#pkg-nv0), [OB1.container_api](m7-plan.md#pkg-ob1), [PL1](m7-plan.md#pkg-pl1), [PR1](m7-plan.md#pkg-pr1), [PX0](m7-plan.md#pkg-px0), [SC1](m7-plan.md#pkg-sc1), [SL0](m7-plan.md#pkg-sl0), [ST0](m7-plan.md#pkg-st0), [UX12](m7-plan.md#pkg-ux12), [UX9.lens_schema](m7-plan.md#pkg-ux9) |
| M7-Q | 4 | [FD1](m7-plan.md#pkg-fd1), [FD2](m7-plan.md#pkg-fd2), [FD3](m7-plan.md#pkg-fd3), [GP0](m7-plan.md#pkg-gp0), [HI3](m7-plan.md#pkg-hi3), [IM2](m7-plan.md#pkg-im2), [IM5](m7-plan.md#pkg-im5), [NV3](m7-plan.md#pkg-nv3), [OB1](m7-plan.md#pkg-ob1), [OB2](m7-plan.md#pkg-ob2), [SC2](m7-plan.md#pkg-sc2), [SL1](m7-plan.md#pkg-sl1), [SL2.tenure_schema](m7-plan.md#pkg-sl2), [UX9](m7-plan.md#pkg-ux9) |
| M7-Q | 5 | [AK15](m7-plan.md#pkg-ak15), [CB1](m7-plan.md#pkg-cb1), [ED7](m7-plan.md#pkg-ed7), [FD4](m7-plan.md#pkg-fd4), [GK0.schema](m7-plan.md#pkg-gk0), [IM1](m7-plan.md#pkg-im1), [IS0](m7-plan.md#pkg-is0), [OB4](m7-plan.md#pkg-ob4), [PR3](m7-plan.md#pkg-pr3), [PR4](m7-plan.md#pkg-pr4) |
| M7-Q | 6 | [CB2](m7-plan.md#pkg-cb2), [FD6](m7-plan.md#pkg-fd6), [GK0](m7-plan.md#pkg-gk0), [LC0](m7-plan.md#pkg-lc0), [SL2](m7-plan.md#pkg-sl2) |
| M7-R | 1 | [BS0](m7-plan.md#pkg-bs0), [FD5.sensor_schema](m7-plan.md#pkg-fd5), [GP2.schema](m7-plan.md#pkg-gp2), [IM3](m7-plan.md#pkg-im3), [IM4.celestial_schema](m7-plan.md#pkg-im4), [LC8](m7-plan.md#pkg-lc8), [NW4.migration_schema](m7-plan.md#pkg-nw4), [OB3](m7-plan.md#pkg-ob3), [PL2](m7-plan.md#pkg-pl2), [SL4.civic_schema](m7-plan.md#pkg-sl4), [SL5.manifest_schema](m7-plan.md#pkg-sl5), [SL6.companion_schema](m7-plan.md#pkg-sl6), [ST1](m7-plan.md#pkg-st1), [ST2](m7-plan.md#pkg-st2), [UX10](m7-plan.md#pkg-ux10), [UX11](m7-plan.md#pkg-ux11) |
| M7-R | 2 | [BS1](m7-plan.md#pkg-bs1), [BS2.volume_handle](m7-plan.md#pkg-bs2), [BT4](m7-plan.md#pkg-bt4), [CR0](m7-plan.md#pkg-cr0), [GP1](m7-plan.md#pkg-gp1), [GP3](m7-plan.md#pkg-gp3), [HI1](m7-plan.md#pkg-hi1), [HI4](m7-plan.md#pkg-hi4), [IM4](m7-plan.md#pkg-im4), [NV1](m7-plan.md#pkg-nv1), [OB5](m7-plan.md#pkg-ob5), [PL3](m7-plan.md#pkg-pl3), [PR2](m7-plan.md#pkg-pr2), [SC3.idl](m7-plan.md#pkg-sc3) |
| M7-R | 3 | [BS2](m7-plan.md#pkg-bs2), [BS4](m7-plan.md#pkg-bs4), [BS5](m7-plan.md#pkg-bs5), [CR1](m7-plan.md#pkg-cr1), [CR3](m7-plan.md#pkg-cr3), [FD5](m7-plan.md#pkg-fd5), [GP4](m7-plan.md#pkg-gp4), [GP5](m7-plan.md#pkg-gp5), [NV2](m7-plan.md#pkg-nv2), [NV4](m7-plan.md#pkg-nv4), [NW4](m7-plan.md#pkg-nw4), [PL4](m7-plan.md#pkg-pl4), [PX5](m7-plan.md#pkg-px5), [SC3](m7-plan.md#pkg-sc3), [SC7](m7-plan.md#pkg-sc7), [SL3](m7-plan.md#pkg-sl3), [SL5](m7-plan.md#pkg-sl5) |
| M7-R | 4 | [BS6](m7-plan.md#pkg-bs6), [CB3](m7-plan.md#pkg-cb3), [CR4](m7-plan.md#pkg-cr4), [GP2](m7-plan.md#pkg-gp2), [HI7](m7-plan.md#pkg-hi7), [HI8](m7-plan.md#pkg-hi8), [IM6](m7-plan.md#pkg-im6), [IS7](m7-plan.md#pkg-is7), [LC11](m7-plan.md#pkg-lc11), [LC12](m7-plan.md#pkg-lc12), [NW3](m7-plan.md#pkg-nw3), [OB6](m7-plan.md#pkg-ob6), [PX1](m7-plan.md#pkg-px1), [PX2](m7-plan.md#pkg-px2), [PX3](m7-plan.md#pkg-px3), [SC8](m7-plan.md#pkg-sc8), [SL4](m7-plan.md#pkg-sl4), [SL6](m7-plan.md#pkg-sl6), [ST3](m7-plan.md#pkg-st3), [ST4](m7-plan.md#pkg-st4), [ST5](m7-plan.md#pkg-st5) |
| M7-R | 5 | [AK14](m7-plan.md#pkg-ak14), [AK16](m7-plan.md#pkg-ak16), [AK17](m7-plan.md#pkg-ak17), [BT3](m7-plan.md#pkg-bt3), [CB5](m7-plan.md#pkg-cb5), [IS1](m7-plan.md#pkg-is1), [IS2](m7-plan.md#pkg-is2), [IS4](m7-plan.md#pkg-is4), [IS5](m7-plan.md#pkg-is5), [LC13](m7-plan.md#pkg-lc13), [LC14](m7-plan.md#pkg-lc14), [LC15](m7-plan.md#pkg-lc15), [LC4](m7-plan.md#pkg-lc4), [LC5](m7-plan.md#pkg-lc5), [LC7](m7-plan.md#pkg-lc7), [NW2](m7-plan.md#pkg-nw2), [PL5](m7-plan.md#pkg-pl5), [SL7](m7-plan.md#pkg-sl7), [ST8](m7-plan.md#pkg-st8) |
| M7-R | 6 | [AK19](m7-plan.md#pkg-ak19), [BT1](m7-plan.md#pkg-bt1), [IS3](m7-plan.md#pkg-is3), [LC17](m7-plan.md#pkg-lc17), [PR5](m7-plan.md#pkg-pr5), [PX4](m7-plan.md#pkg-px4) |
| M7-R | 7 | [AK18](m7-plan.md#pkg-ak18), [GP6](m7-plan.md#pkg-gp6), [LC10](m7-plan.md#pkg-lc10), [LC2](m7-plan.md#pkg-lc2), [LC3](m7-plan.md#pkg-lc3), [LC6](m7-plan.md#pkg-lc6) |
| M7-R | 8 | [LC1](m7-plan.md#pkg-lc1), [LC16](m7-plan.md#pkg-lc16) |
| M7-S | 1 | [BS3.schema](m7-plan.md#pkg-bs3), [CR2](m7-plan.md#pkg-cr2), [MD0](m7-plan.md#pkg-md0), [NW5](m7-plan.md#pkg-nw5) |
| M7-S | 2 | [BS3](m7-plan.md#pkg-bs3), [HI5](m7-plan.md#pkg-hi5), [HI6](m7-plan.md#pkg-hi6), [MD1](m7-plan.md#pkg-md1), [MD2](m7-plan.md#pkg-md2), [NW1](m7-plan.md#pkg-nw1), [ST7](m7-plan.md#pkg-st7) |
| M7-S | 3 | [BT2](m7-plan.md#pkg-bt2), [CB6](m7-plan.md#pkg-cb6), [CR5](m7-plan.md#pkg-cr5), [HI9](m7-plan.md#pkg-hi9), [MD3](m7-plan.md#pkg-md3), [NV5](m7-plan.md#pkg-nv5), [SC4](m7-plan.md#pkg-sc4), [ST6](m7-plan.md#pkg-st6) |
| M7-S | 4 | [AK20](m7-plan.md#pkg-ak20), [IS6](m7-plan.md#pkg-is6), [PX6](m7-plan.md#pkg-px6), [SC9](m7-plan.md#pkg-sc9) |
| M7-S | 5 | [IS8](m7-plan.md#pkg-is8), [MD4](m7-plan.md#pkg-md4), [PX7](m7-plan.md#pkg-px7), [SC10](m7-plan.md#pkg-sc10), [SC11](m7-plan.md#pkg-sc11) |
| M7-S | 6 | [SC5](m7-plan.md#pkg-sc5) |
| M7-S | 7 | [LC9](m7-plan.md#pkg-lc9) |
| M7-H | 1 | [L32](m7-plan.md#pkg-l32) |
| M7-H | 2 | [L33.stet_schema](m7-plan.md#pkg-l33) |
| M7-H | 3 | [L33](m7-plan.md#pkg-l33), [L34](m7-plan.md#pkg-l34) |
| M7-H | 4 | [L35](m7-plan.md#pkg-l35) |
| M7-H | 5 | [L36](m7-plan.md#pkg-l36) |

### Impact & scope-change closure

Run `python3 -ISB designs/tools/m7.py --impact <IDs>` (read-only) for reverse dependencies, affected fixtures and reruns, milestone exits and `M7-A` protection checks. Add `--json` to get one report with the ordered checkpoints for each affected scenario. Use the consumer-first list to invalidate evidence and the producer-first list to retest. Confirm unaffected inputs at each receipt. The report does not schedule scarce owners.

**[Campaign evidence](m7-campaign.md#qualification).** Compare the sealed S build, H candidate and campaign lock independently. After a fix to the S build or the H candidate, repeat the affected S108 cells plus the sealed random sample, with at most two reruns per cell. Replacement signed S evidence invalidates the H wave. A changed campaign lock requires both full matrices, in order. Include both S108 arms and their independent follow-ups. Withhold Exit 62 if the comparison or required evidence is missing. Bind S123 to the corresponding campaigns. Recheck S125 with fresh S117–S124 evidence at Exit 65 on each affected build.

Mix any of the 46 inherited M6 inputs with M7 IDs, for example `--impact W10 ED12 --json`. The manifest’s `m6_consumers` maps each input to its declared direct M7 consumers. The report includes only requested inputs and adds their consumers to `roots`. Every directly impacted package in `roots` propagates its owned early interfaces into the impact closure (except any explicitly audited `M6_INTERFACE_EXEMPT` entries). Follow the [M6 handoff](m7-plan.md#m6-handoff) for every input change. Recheck v0.3.0 release evidence for all 46 inputs at D0 and review indirect consumers outside the declared dependencies. Reconcile the six line 78 additions and the W16f reversal against the tag. A5c must pass every_frozen_graph_plays_what_version_1_played in dev and release on the same tag with all seven original digest pairs. This report cannot authorize M7-A.

<a id="supporting-inputs"></a>
#### Additional M6 evidence

Use an upstream row ID from this table with `--impact` as well. The manifest keeps these review routes in `m6_support` apart from the frozen historical inputs. The listed owners start the review. A supporting row cannot confer readiness or create a scheduling edge.

| M6 row | Start with | What to verify |
|---|---|---|
| `A15` | ST2 | Check clearance for mantle and vault against the vertical warp. |
| `B10b` | ED5 | Judge against the line 77 `bench/reference.ron`. A figure that fails B0's chance rule stays void. |
| `B10c` | ED5 | Plan sittings from the measured Mac Studio rates, not the older MacBook ones. |
| `B10d` | ED5 | Label a worst frame that no other playthrough repeats as a one-off. |
| `C11c` | ED3 | Keep the output record that lets a no-op cook skip exact work. |
| `C13` | AK4, L17, L7, ST5 | Expand named weights over FBX in-between targets. |
| `C14` | L1, L16, L22, L6, ST5 | Cook authored levels as modelled and charge every level's vertices. |
| `F5c` | AN0, WL11 | Keep the main pass on the prepass's depth on integrated Metal GPUs. |
| `G2f` | BI3 | Draw trees past the phones' draw cap as impostors before cutting any group. |
| `G3` | AN6, BI3 | Retain canopy normals across baked tree levels and shadow proxies. Proxies cast only into cascades that begin at `proxy_distance` (20 m) or farther. Near cascades and spot tiles keep the leaf cards. |
| `G4b` | AN6, BI3, BI4, L1, VX4, WL8 | Preserve palette names, ordered mesh slots, grass root tint and the embedded block ABI across recooks. |
| `G4d` | BI3, BI4, WL8 | Keep the CPU ground word in each ring-edge run. The field binds no terrain map, albedo array or uniform. |
| `G6` | AN6, BI3 | Review the G6a generator and leaf bake before each foliage recook. |
| `H1a` | BI1, M12, M12.water_query | Match the CPU and GPU planar waves before adding ocean bands. |
| `H4` | BI1, HI3 | Keep bed caustics, the dive pass and the underwater wobble as separate tier choices. |
| `H6` | BI1, WL8 | Keep rain on water separate from contact splats. |
| `H6b` | BI1, BI5, BI6, M12, WL8 | Keep wading and water-entry effects separate from the storm. Keep rain and snow ending at the water surface (`precipitation_water`, group 2 binding 12, `PRECIPITATION_WATER`) and the height fog's constant density below its base. |
| `H6c` | BI1, WL8 | Skip the ring loop outside the events' reach disc without changing a pixel. |
| `H8a` | BI1, BI2 | Keep the water info texture in metres and the look behind `WATER_LOOK`. |
| `H8b` | BI1, BI2 | Keep the cooked fall curve and its landing foam at every distance. |
| `J1` | AK1, AK2, R1, R13, R2, R3 | Keep springs' seeded entry and the clearance interval per tier. |
| `J1c` | AK1, R1, R13, R2, R3 | Keep the cut's one-strand-a-tick order and Mobile-Low's split chain. |
| `J1d` | AK1, R1, R13, R2, R3 | Keep the bounded search with stale reads and search misses at 0. |
| `J4c` | PX7 | Lower textures for the pool only. A memory warning still drains at the full cap. |
| `K2b` | NW5 | Start the install as the download ends, with no frame's poll between them, or prove a replacement at the same fault cuts. |
| `K2c` | NW5 | Keep the clone install and its single claim. An update is installed or given up, never both. |
| `K2d` | NW5 | Keep the flush rules that leave one whole release after a power cut. |
| `N16` | BI6, VX1 | Keep placed world effects seeded by placement and aged by the world clock. |
| `N7` | VX0, VX1 | Migrate the mesh-particle record without reinterpreting its bytes. |
| `N8` | VX0, VX3 | Review both N8a and N8b before accepting the stateless fallback with N9. |
| `S1b` | WL4 | Keep each held cascade's split refit on its own turns. No receiver may read a half-drawn map. |
| `S1f` | BI3, BI4, WL4 | Line 78 (0d3897b42). Balance the two refit turns on DH only. Keep the old map until both finish. Restart with a whole refit after a cell, texture or terrain change. |
| `S1g` | BI3, BI4, HI1, WL11 | Line 78 (0d3897b42). Compare view culling against `--caster-cull fit` for fresh cascades, including mirrors and face probes. Retry a lost redraw from the original eye. Keep fit culling for held cascades. |
| `T12b` | ED1, ED2 | Keep the timing spans that name the pane behind a slow pass at rest. |
| `T12d` | ED1, ED2 | Edit a document in place instead of rebuilding its set. |
| `T12g` | ED1, ED2 | Keep the walk of the document roots off the frame thread. |
| `V12` | BI5, BI6, HI6 | Test analytic cloud shadows on DH, DL and MH. Keep the ML receiver disabled. |
| `V14a` | BI0, BI5, HI6 | Separate opt-in desktop fog from the M7 integration and history tests. |
| `V14b` | BI1, BI5, HI4, HI6, O1, VX1, WL8 | Replace the water-depth dependency before W10 retirement. Recheck transparency, rain and analytic fallbacks. |
| `V17` | BI5, BI6, VX1 | Pass fog volumes, darkness and water fog to every draw after the resolve. |
| `V5d` | BI1, BI6, WL12 | Line 78 (0d3897b42). Compare shelter gather with `--shelter-read loads` at open edges and under roofs. Preserve all four weights. Stamps always gather and falling precipitation reads one height. |
| `V5e` | BI3, BI6, WL8 | Line 78 (0d3897b42). Check the MH cover lattice at first fill, one axial step and rest (16,384, 128 and 0 cells). Hash outside the window and on other tiers. Include the lattice when retiring `G0 @26`. |
| `V6` | IS7, M12 | Retain the frozen-water surface and the ice shader. |
| `V6b` | IS7, M12 | Review walkable ice against collision and navigation. |
| `V8b` | BI4, CC1, HI8, O1, WL8 | Keep the snow press and trench read working in the `G1` layout until WL8 and HI8 replace them. Free group 0 `@26` before CC binds it. |
| `V8c` | HI8, WL8 | Keep the snow press in the trench storage buffer, refilled in place by one dispatch. |
| `V8d` | CC0, HI8, WL8 | Line 78 (0d3897b42). Compare whole snow press refills with `--press-refill rect` on DH, DL and MH. ML has no press. Restart once on room change even when the lattice survives. At CC0 verify both retire before CC1 binds `G0 @26`. |
| `W11` | AN0, BI1, HI4, O1 | Isolate the MH mirror before reusing the desktop reflection binding. |
| `W13e` | BI4, WL4 | Mobile-Low draws no terrain lamp lists (`object_lights: false`). Mobile-High keeps at most four lamps a quarter. |
| `W15` | BI3, BI4, WL8 | Check W15a placement and terrain color at the ring edge separately from W15b grass interaction. |
| `W16c` | BI3 | Draw far trees from the zone's far list wherever the streamer holds no cell. |
| `W16d` | BI3 | Keep each far tree's cooked sink and the impostor atlas mips. |
| `W16f` | BI3, ED5, WL11 | Line 78 (0d3897b42). Verify the reversal to per-pixel impostor views. Match prepass and colour coverage and charge the prepass. Repeat the outstanding foliage weather pair. |
| `W19b` | FM1, L2, L3, L4 | Keep attached parts on their joints for every dressed entity. |
| `W1b` | BI0, ED5 | Keep the sampled walk separate from continuous and physical device runs. |
| `W2` | BI1, M12, M12.water_query | Preserve body selection, floor rejection and query order. |
| `W20` | BI0, BI5, HI4 | Check the day keys, haze and actual probe residency per tier. |
| `W22b` | BI3, BI7, I9 | Keep far dressing flagged by index in `Zone` 32 and later. It names no collider and Mobile-Low leaves it out. |
| `W24b` | BI4, BI6 | Draw the open wet on every tier (`wet_open`), with no shelter read, so ground under a roof darkens too. Skip the cover work on wet frames that lay no cover. |
| `W28a` | BI3, WL11 | Keep the field and impostor `Equal` twins wherever the main pass tests the prepass's depth. |
| `W28e` | BI3 | Keep the run tables and the listing boxes that hold trail push, sink and card corners. |
| `W4b` | HI4, HI6 | Recheck the sky-cube face rate before relighting probes from it. |
| `W5` | M12, WL8 | Check hit-driven wakes and rings independently of precipitation. |
| `W7` | AN6, WL8 | Test rain rings and streaks on wet surfaces independently of W9. |
| `X7` | ED14 | Deal golden shards by measured scene cost and keep the test that every scene is drawn once. |
| `Y1` | BI3, BI6, HI6, I5, R1, R13, WL7 | Cross-check wind sampling, tier caps, phase and rebases. Keep Y3 response separate. |
| `Y1c` | BI3, BI6 | Apply local wind volumes only to the chunks they reach. |
| `Y4c` | HI6, WL4 | Keep the storm deck's lattice table equal to its hash bit for bit. |
| `Y5c` | BI5, VX1 | Draw the families after the resolve in one pass and the rain sheets in one draw. |
| `Y5e` | BI6, VX4 | Line 78 (0d3897b42). Compare hashed streaks with `--sheet-streaks table` for rain over hail and reversed layer order. Charge both 12 KiB tables until the old `G2 @13` bind groups retire. |
| `Y6` | BI6, HI6 | Retain weather preset lighting on all tiers. |
| `Y7` | BI6, WL3 | Check cold breath and character dusting separately from accumulation. |
| `Z1c` | AN0, ED14, VX0 | Declare every zone constant before the first warm-up that takes it. |
| `Z1d` | AN0, ED14, VX0 | Build one mesh batch a warm-up instead of a barrier for each prepare. |
| `Z3` | BI1, BI4, BI6, HI1 | Keep the review fixes to the lightning limiter, hour jumps, probe share, fall query and terrain blend. |

#### How to read the manifest

Use `qualification.cases` for elapsed weeks, H offsets and staffing under the three player calendars. `qualification.gates` and `qualification.owners` bind the checkpoint evidence to work. The default is ten hours until a signed common decision permits another pace. Use `delivery.jobs` for active leads, helpers and working days, `delivery.receipts` for phase checks and `global_critical_path` for the path including signed content. For each package, `planned_days` includes all its interfaces. Sum `effort` across the individual jobs for the same total. The `baseline_critical_path` and `five_owner_*` entries retain the comparison models.

The manifest maps work slices such as `UX5a` to their scheduled parent in `work_slices`. Named interfaces have separate prerequisites. The `finish_joins` map records which inputs must pass before a merge and which checks to repeat there. These inputs leave private starts unchanged. Package `exits` lists all linked scenarios’ exits. Use `applicable_exits` for direct receipts at their actual checkpoints. The exit `checkpoints` map lists new runs. Its optional `reviews` map points to prior evidence. The acceptance register marks extension owners after `+` and explicitly deferred inputs with `@phase`. The manifest resolves these into `scenario_early_subsets`. `scenario_reruns` adds fixture checks at the indicated checkpoints. Apply the clauses named by the receiving scenario. Use the latest source run on or before that checkpoint, including only its active nested fixtures. The JSON impact report resolves these in `fixture_runs`. Follow each nested source at its own `phase`. The `exit_evidence` map separates `checkpoints` that need fresh runs from `reviews` of named earlier runs. Repeating a fixture in S does not reopen an earlier exit for an S-only change. All 411 packages remain in scope. Recheck `G1`–`G10` and device sign-off after any scope change.

<a id="package-summary"></a>
## 6. Package summary

All effort is in owner-days. Each parent includes its interfaces exactly once, even when they land in a different phase. The active budget adds lead coordination to the [direct package estimates](m7-estimates.md). See [assignments](m7-delivery.md) for the individual handoffs.

| Track | Packages | Repriced | Original | Added build | Added verification | Direct | Coordination | Active | Completion phases |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| [D](m7-plan.md#track-d) | 11 | 7 | 29.0 | 17.5 | 13.5 | 60.0 | 2.5 | 62.5 | A, B1, C |
| [I](m7-plan.md#track-i) | 21 | 7 | 44.0 | 13.0 | 14.0 | 71.0 | 2.0 | 73.0 | A, B1, B2 |
| [Q](m7-plan.md#track-q) | 10 | 2 | 23.0 | 8.0 | 5.5 | 36.5 | 0.0 | 36.5 | A, B1, B2 |
| [R](m7-plan.md#track-r) | 12 | 7 | 26.5 | 16.0 | 13.0 | 55.5 | 0.0 | 55.5 | A, B1, B2 |
| [L](m7-plan.md#track-l) | 39 | 24 | 119.0 | 43.0 | 38.0 | 200.0 | 2.5 | 202.5 | B1, B2, H |
| [O](m7-plan.md#track-o) | 19 | 8 | 48.5 | 13.5 | 10.5 | 72.5 | 0.5 | 73.0 | B1, B2 |
| [M](m7-plan.md#track-m) | 13 | 9 | 52.0 | 18.5 | 15.5 | 86.0 | 1.0 | 87.0 | C |
| [AN](m7-plan.md#track-an) | 8 | 7 | 25.5 | 12.5 | 11.5 | 49.5 | 0.0 | 49.5 | D |
| [FM](m7-plan.md#track-fm) | 10 | 6 | 35.5 | 14.5 | 12.0 | 62.0 | 0.5 | 62.5 | D |
| [WL](m7-plan.md#track-wl) | 14 | 11 | 51.5 | 31.0 | 23.0 | 105.5 | 1.5 | 107.0 | E |
| [BI](m7-plan.md#track-bi) | 11 | 10 | 49.5 | 25.5 | 23.5 | 98.5 | 1.0 | 99.5 | F |
| [AK](m7-plan.md#track-ak) | 20 | 18 | 201.0 | 43.5 | 39.5 | 284.0 | 1.0 | 285.0 | G, Q, R, S |
| [VX](m7-plan.md#track-vx) | 8 | 6 | 29.0 | 10.0 | 11.0 | 50.0 | 1.0 | 51.0 | I |
| [AI](m7-plan.md#track-ai) | 7 | 7 | 30.5 | 17.5 | 15.0 | 63.0 | 0.0 | 63.0 | J |
| [UX](m7-plan.md#track-ux) | 13 | 9 | 57.5 | 23.5 | 19.0 | 100.0 | 0.0 | 100.0 | K, Q, R |
| [ED](m7-plan.md#track-ed) | 11 | 10 | 49.5 | 21.5 | 22.0 | 93.0 | 1.0 | 94.0 | A, L, Q |
| [CG](m7-plan.md#track-cg) | 8 | 4 | 29.5 | 8.0 | 7.0 | 44.5 | 0.0 | 44.5 | M |
| [CC](m7-plan.md#track-cc) | 7 | 5 | 26.5 | 7.5 | 7.5 | 41.5 | 0.0 | 41.5 | N |
| [SO](m7-plan.md#track-so) | 8 | 7 | 29.0 | 19.5 | 14.0 | 62.5 | 1.0 | 63.5 | O |
| [WS](m7-plan.md#track-ws) | 5 | 5 | 17.5 | 17.5 | 12.5 | 47.5 | 0.5 | 48.0 | P |
| [WK](m7-plan.md#track-wk) | 1 | 1 | 6.5 | 7.5 | 4.0 | 18.0 | 1.0 | 19.0 | Q |
| [FD](m7-plan.md#track-fd) | 7 | 5 | 33.5 | 10.5 | 9.0 | 53.0 | 0.0 | 53.0 | Q, R |
| [OB](m7-plan.md#track-ob) | 7 | 5 | 34.5 | 14.0 | 10.5 | 59.0 | 0.0 | 59.0 | Q, R |
| [BS](m7-plan.md#track-bs) | 7 | 4 | 52.5 | 11.5 | 9.0 | 73.0 | 0.0 | 73.0 | R, S |
| [PL](m7-plan.md#track-pl) | 6 | 5 | 24.5 | 14.0 | 11.0 | 49.5 | 0.0 | 49.5 | Q, R |
| [PR](m7-plan.md#track-pr) | 6 | 5 | 19.5 | 10.0 | 7.5 | 37.0 | 0.0 | 37.0 | Q, R |
| [IM](m7-plan.md#track-im) | 7 | 5 | 35.0 | 17.0 | 12.5 | 64.5 | 0.0 | 64.5 | Q, R |
| [MD](m7-plan.md#track-md) | 5 | 4 | 24.5 | 14.0 | 10.0 | 48.5 | 0.0 | 48.5 | S |
| [GK](m7-plan.md#track-gk) | 1 | 0 | 5.5 | 0.0 | 0.0 | 5.5 | 0.5 | 6.0 | Q |
| [SL](m7-plan.md#track-sl) | 8 | 7 | 40.0 | 19.5 | 14.0 | 73.5 | 0.0 | 73.5 | Q, R |
| [GP](m7-plan.md#track-gp) | 7 | 6 | 36.0 | 12.5 | 10.5 | 59.0 | 0.0 | 59.0 | Q, R |
| [SC](m7-plan.md#track-sc) | 11 | 11 | 67.5 | 23.5 | 20.5 | 111.5 | 0.0 | 111.5 | Q, R, S |
| [CB](m7-plan.md#track-cb) | 7 | 2 | 31.0 | 2.5 | 3.0 | 36.5 | 0.0 | 36.5 | Q, R, S |
| [BT](m7-plan.md#track-bt) | 4 | 3 | 19.0 | 7.0 | 5.5 | 31.5 | 0.0 | 31.5 | R, S |
| [NV](m7-plan.md#track-nv) | 6 | 4 | 27.5 | 8.0 | 8.0 | 43.5 | 0.0 | 43.5 | Q, R, S |
| [CR](m7-plan.md#track-cr) | 6 | 6 | 32.5 | 15.5 | 13.5 | 61.5 | 0.0 | 61.5 | R, S |
| [HI](m7-plan.md#track-hi) | 10 | 10 | 65.5 | 29.0 | 21.0 | 115.5 | 0.0 | 115.5 | Q, R, S |
| [NW](m7-plan.md#track-nw) | 6 | 5 | 29.0 | 20.0 | 11.5 | 60.5 | 0.0 | 60.5 | Q, R, S |
| [ST](m7-plan.md#track-st) | 9 | 7 | 44.0 | 18.0 | 14.0 | 76.0 | 0.0 | 76.0 | Q, R, S |
| [IS](m7-plan.md#track-is) | 9 | 4 | 41.0 | 10.0 | 7.5 | 58.5 | 0.0 | 58.5 | Q, R, S |
| [PX](m7-plan.md#track-px) | 8 | 3 | 36.5 | 4.0 | 5.5 | 46.0 | 0.0 | 46.0 | Q, R, S |
| [LC](m7-plan.md#track-lc) | 18 | 18 | 328.0 | 63.5 | 46.0 | 437.5 | 2.0 | 439.5 | Q, R, S |
| **Core** | 240 | 159 | 782.0 | 356.5 | 304.5 | 1,443.0 | 15.5 | 1,458.5 | A, B1, B2, C, D, E, F, G, I, J, K, L, M, N, O, P, H |
| **Expansion** | 171 | 130 | 1,225.5 | 356.5 | 277.0 | 1,859.0 | 4.0 | 1,863.0 | Q, R, S |
| **Total** | 411 | 289 | 2,007.5 | 713.0 | 581.5 | 3,302.0 | 19.5 | 3,321.5 | All phases |
