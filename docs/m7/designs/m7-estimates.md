# Sapphire M7 · Engineering estimates

[Plan](m7-plan.md) · [Staffing and assignments](m7-delivery.md) · [Schedule](m7-schedule.md#workload-and-timing) · [Implementation register](m7-integration.md) · [Estimate inputs](tools/integration/estimates.tsv)

**3,385.0 owner-days** cover 3,363.5 of direct work and 21.5 of lead coordination. With a separate 20% reserve of 677.0, budget **4,062.0 owner-days**. The reserve covers engineering risk. It does not guarantee a release date.

Staff 8 engineers for 39 working days in A, 30 for 142.5 days in B1–S and 4 for 25.5 days in H. The engineering critical path is 207 days. The [active schedule](m7-delivery.md) takes **207 working days** from verified M6 handoff. Retaining everyone for each full stage reserves 4,689 person-days. Booking each slot from first to last assignment takes 3,704 person-days including internal gaps.

Allow 34 working days after LC0, ED7 and GK0 jointly sign local S107.Q (earliest day 110.5). Require the [pilot, four deliveries and final locale reviews](m7-acceleration.md#deliver-content-in-parallel) before LC8 on day 144.5 at earliest. Budget 1,129 production person-days and 16 English studio days separately. If capacity fails, replan with 40 days and 29 middle engineers or 59 days and 24. Recheck each affected assignment.

LC9 and AK20 both finish on day 181.5. Hold H for every non-H receipt, both signed S108 rehearsal decisions and S125 after Exits 63 and 64. Shift the entire [H block](m7-qualification.md#shift-h) to actual sign-off. Repeat qualification after L36.

**[Release path](m7-qualification.md)** · 10 h → 106–108 weeks · 15 h → 86–88 weeks · 20 h → 76–78 weeks · 24 h → 72–74 weeks · 25 h → 70–72 weeks. Script review takes 12 S readers for two days and 24 H readers for one. After joint admission, reserve 12 S readers for four days and 28 H readers for six at four hours per day. Ten hours is the weekly player default. Only the three Continuity players may use the higher paces with independent approval before the common lock. Add uncovered controls, admission, approval and repeat time.

### Independent qualification budget

Keep the following hours outside the engineering estimate. LC9 coordinates both S108 arms with LC17. AK15, AK18 and AK20 retain their independent panel and capture budgets. No engineering day is converted into a reader shift.

| Wave | Script readers × days | Human readers × days | Script work | Paired reads | Total work | Scheduled capacity |
|---|---:|---:|---:|---:|---:|---:|
| S | 12 × 2 | 12 × 4 | 96 h | 156 h | 252 h | 288 h |
| H | 24 × 1 | 28 × 6 | 96 h | 664 h | 760 h | 768 h |

Limit reading to four hours per working day and twenty per week. Start script checks after all references. Start paired reads after all recalls and joint admission. The [weekly relief plan](m7-qualification.md#reader-dispatch) with 10 S or 18 H human readers adds 0.8 or 1.6 weeks respectively. Choose separately before dispatch.

Book 1,056 scheduled hours plus 224 on standby for 1,280 reader-hours. The 9,650 person-hours already include 1,012 for reading. Add only 268 for excess reader capacity and 1,059.25 for observer turnaround. The totals below also cover minimum observer breaks and any protected backup interview slots in the [appointment calendars](m7-qualification.md#staff-and-equipment). Price longer gaps, equipment, training, consent, validation, late evidence and repeats separately.

| Continuity h/week | Play weeks per wave | Starts × days per week | Observer breaks, h | Backup interviews, h | Both waves, person-hours |
|---:|---:|---:|---:|---:|---:|
| 10 | 30 | 2 × 5 | 799.75 | 0 | 11,777.00 |
| 15 | 20 | 3 × 5 | 834.25 | 0 | 11,811.50 |
| 20 | 15 | 4 × 5 | 730.00 | 29 | 11,736.25 |
| 24 | 13 | 4 × 6 | 740.25 | 29 | 11,746.50 |
| 25 | 12 | 5 × 5 | 750.25 | 29 | 11,756.50 |

Validate 15 hours first. Keep buffered device bookings at 10 and 15. At 20, 24 and 25 reserve dedicated devices and backup recall slots. At 24, Monday–Saturday play leaves three spare days in week 13. At 25, weekday play finishes in twelve weeks. Offer week 13 as voluntary contingency. Require [separate approval](m7-life-trials.md#continuity-pace) for each faster calendar before recruitment and lock.

## What each estimate covers

Assume an engineer familiar with the subsystem, access to existing prototypes and a verified M6 handoff. Estimate in half owner-days. These are planning judgments. Benchmark speedups do not imply shorter development time.

- **Prior** covers original scope. **Build** adds production changes, adapters, authoring, instrumentation and fallback work.
- **Verify** adds parity checks, adverse cases, reruns with real producers and evidence review. Charge a shared implementation to its producer. Consumers pay for their own integration and checks. Reuse a matching capture across exits.
- **Base** sums those three columns. The 301 revised packages add 1,331.0 owner-days (65.5%) to prior scope. The other 123 retain their direct prices. The historical five-owner budget of 4,036.2 owner-days included a 20% reserve of 672.7.
- **Planned** adds coordination to base effort. Across 32 packages the lead spends half a day for each of 43 helper assignments after the branches join. Keep the full verification allowance in the serial work that follows. The 74 [paid interfaces](#paid-interfaces) draw from their own package budgets. Work slices add no separate effort.
- Review risks at D0 and each spike decision. Book devices, content production, recruitment, player hours, elapsed soaks and external review waits on the [trial calendar](m7-integrated-review.md#book-the-human-trials).

## Critical and near-critical packages

Float is the delay a job can absorb without extending the dependency path. It includes the production window, paid interfaces, serial joins and barriers. Several branches can tie. A particular engineer’s next assignment can leave less room. The package lists cover work remaining after interfaces. Each interface has its own float below.

**Zero float** · [D0](#estimate-d0), [I0](#estimate-i0), [I1](#estimate-i1), [I4](#estimate-i4), [I5](#estimate-i5), [I6](#estimate-i6), [I11](#estimate-i11), [Q5](#estimate-q5), [Q7](#estimate-q7), [Q17](#estimate-q17), [L32](#estimate-l32), [L34](#estimate-l34), [L35](#estimate-l35), [L36](#estimate-l36), [O1](#estimate-o1), [O5](#estimate-o5), [O10](#estimate-o10), [M0](#estimate-m0), [M1](#estimate-m1), [M2](#estimate-m2), [AN0](#estimate-an0), [FM1](#estimate-fm1), [FM6](#estimate-fm6), [WL0](#estimate-wl0), [WL4](#estimate-wl4), [BI4](#estimate-bi4), [BI9](#estimate-bi9), [AK1](#estimate-ak1), [AK18](#estimate-ak18), [AK20](#estimate-ak20), [AI0](#estimate-ai0), [AI2](#estimate-ai2), [AI5](#estimate-ai5), [UX11](#estimate-ux11), [ED2](#estimate-ed2), [ED3](#estimate-ed3), [ED7](#estimate-ed7), [WS2](#estimate-ws2), [WK0](#estimate-wk0), [OB5](#estimate-ob5), [PR2](#estimate-pr2), [IM4](#estimate-im4), [GK0](#estimate-gk0), [SC5](#estimate-sc5), [BT2](#estimate-bt2), [NV2](#estimate-nv2), [HI8](#estimate-hi8), [NW2](#estimate-nw2), [ST3](#estimate-st3), [ST8](#estimate-st8), [IS6](#estimate-is6), [IS8](#estimate-is8), [PX1](#estimate-px1), [LC8](#estimate-lc8), [LC17](#estimate-lc17), [LC9](#estimate-lc9)

**Up to two days of positive float** · [D1](#estimate-d1), [D3](#estimate-d3), [I2](#estimate-i2), [I9](#estimate-i9), [I18](#estimate-i18), [Q4](#estimate-q4), [Q6](#estimate-q6), [R1](#estimate-r1), [L33](#estimate-l33), [O6](#estimate-o6), [O7](#estimate-o7), [M9](#estimate-m9), [AN2](#estimate-an2), [WL2](#estimate-wl2), [WL9](#estimate-wl9), [BI7](#estimate-bi7), [BI8](#estimate-bi8), [VX4](#estimate-vx4), [VX5](#estimate-vx5), [CG0](#estimate-cg0), [SO0](#estimate-so0), [SO1](#estimate-so1), [SO2](#estimate-so2), [WS1](#estimate-ws1), [WS3](#estimate-ws3), [PL2](#estimate-pl2), [NV1](#estimate-nv1)

## Work by phase

The base columns group work by parent phase. The transfer column moves paid interfaces into the phases where they run. Planned effort includes these transfers and coordination. Receipt days show the earliest ordered review under each assignment, assuming no extra waits. The five-owner column preserves the earlier comparison.

| Phase | Repriced / total | Prior | Build | Verify | Base | Transfer | Coordination | Planned | Receipt day | Five-owner day |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| M7-A | 26 / 40 | 101.0 | 51.0 | 45.5 | 197.5 | 3.5 | 6.5 | 207.5 | 39 | 50 |
| M7-B1 | 34 / 57 | 155.0 | 63.0 | 53.5 | 271.5 | -3.0 | 0.5 | 269.0 | 104.5 | 105 |
| M7-B2 | 5 / 25 | 46.5 | 10.5 | 9.5 | 66.5 | 0.0 | 0.0 | 66.5 | 108 | 120.5 |
| M7-C | 9 / 14 | 55.0 | 18.5 | 15.5 | 89.0 | 0.0 | 1.0 | 90.0 | 108 | 145 |
| M7-D | 13 / 18 | 61.0 | 27.0 | 23.5 | 111.5 | 0.0 | 0.5 | 112.0 | 108 | 178.5 |
| M7-E | 11 / 14 | 51.5 | 31.0 | 23.0 | 105.5 | 0.0 | 1.5 | 107.0 | 108 | 193.5 |
| M7-F | 10 / 11 | 49.5 | 25.5 | 23.5 | 98.5 | 0.0 | 1.0 | 99.5 | 109 | 211 |
| M7-G | 10 / 11 | 41.0 | 26.5 | 21.5 | 89.0 | 0.0 | 1.0 | 90.0 | 109 | 226 |
| M7-I | 6 / 8 | 29.0 | 10.0 | 11.0 | 50.0 | 0.0 | 1.0 | 51.0 | 109.5 | 238.5 |
| M7-J | 7 / 7 | 30.5 | 17.5 | 15.0 | 63.0 | 0.0 | 0.0 | 63.0 | 111 | 252 |
| M7-K | 8 / 8 | 30.5 | 21.0 | 16.5 | 68.0 | 0.0 | 0.0 | 68.0 | 111 | 264 |
| M7-L | 6 / 7 | 32.0 | 12.5 | 12.5 | 57.0 | -0.5 | 0.5 | 57.0 | 115.5 | 284 |
| M7-M | 4 / 8 | 29.5 | 8.0 | 7.0 | 44.5 | 0.0 | 0.0 | 44.5 | 115.5 | 284 |
| M7-N | 5 / 7 | 26.5 | 7.5 | 7.5 | 41.5 | 0.0 | 0.0 | 41.5 | 117.5 | 294.5 |
| M7-O | 7 / 8 | 29.0 | 19.5 | 14.0 | 62.5 | 0.0 | 1.0 | 63.5 | 117.5 | 310 |
| M7-P | 5 / 5 | 17.5 | 17.5 | 12.5 | 47.5 | 0.0 | 0.5 | 48.0 | 117.5 | 319.5 |
| M7-Q | 34 / 50 | 277.0 | 89.5 | 66.5 | 433.0 | 0.0 | 2.0 | 435.0 | 135 | 390.5 |
| M7-R | 69 / 92 | 787.0 | 208.5 | 151.5 | 1,147.0 | 0.0 | 1.0 | 1,148.0 | 171 | 668.5 |
| M7-S | 27 / 29 | 161.0 | 58.5 | 59.0 | 278.5 | 0.0 | 1.0 | 279.5 | 181.5 | 675 |
| M7-H | 5 / 5 | 22.5 | 10.5 | 9.0 | 42.0 | 0.0 | 2.5 | 44.5 | 207 | 708.5 |
| **All** | 301 / 424 | 2,032.5 | 733.5 | 597.5 | 3,363.5 | 0.0 | 21.5 | 3,385.0 | — | — |

## Package estimates

Open the ID for the plan, the base price for added checks and the planned price for assignments. Slots show the lead followed by any helpers. Stage B covers B1–S. Prices include interfaces. Float is in working days. A dash in the reason column means the direct scope is unchanged. Regenerate with `python3 -ISB designs/tools/m7.py --write`.

### [Track D](m7-plan.md#track-d)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-d0"></a>[D0](m7-plan.md#pkg-d0) | A | 0.5 | 0.5 | 2.0 | [3.0](m7-integration.md#work-d0) | 0.0 | [3.0](m7-delivery.md#job-d0) | A01 | 0.0 | Pin the four replay prototypes and reconcile release changes, then repeat stock and patched builds and verify archive and presentation evidence. |
| <a id="estimate-d1"></a>[D1](m7-plan.md#pkg-d1) | A | 3.0 | 4.5 | 3.0 | [10.5](m7-integration.md#work-d1) | 1.0 | [11.5](m7-delivery.md#job-d1) | A03 + A04 + A05 | 1.5 | Pay the step's memory up front, retest tied hits and hold each patch of the library to its promise. Pools for workers wait with the workers. |
| <a id="estimate-d2"></a>[D2](m7-plan.md#pkg-d2) | A | 0.5 | 0.5 | 1.0 | [2.0](m7-integration.md#work-d2) | 0.0 | [2.0](m7-delivery.md#job-d2) | A05 | 10.5 | Grow the ragdoll's world into a group's, time six ragdolls in it, and verify refusal before mutation at 257 points or excess memory. |
| <a id="estimate-d3"></a>[D3](m7-plan.md#pkg-d3) | A | 6.5 | 7.0 | 4.0 | [17.5](m7-integration.md#work-d3) | 1.0 | [18.5](m7-delivery.md#job-d3) | A03 + A02 + A04 | 1.5 | Move queries, bodies and props onto Jolt, props of several parts last, then record once more for changes to the fight. Shortcuts, crush loads and restores wait. |
| <a id="estimate-d4"></a>[D4](m7-plan.md#pkg-d4) | A | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-d4) | A04 | 9.0 | — |
| <a id="estimate-d5"></a>[D5](m7-plan.md#pkg-d5) | A | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-d5) | 0.5 | [5.5](m7-delivery.md#job-d5) | A08 + A06 | 4.0 | Match the pushes of both steps, then force a full group, one contact too many and a seat that somebody new takes. |
| <a id="estimate-d6"></a>[D6](m7-plan.md#pkg-d6) | A | 3.0 | 1.5 | 1.0 | [5.5](m7-integration.md#work-d6) | 0.5 | [6.0](m7-delivery.md#job-d6) | A05 + A06 | 3.0 | Validate and sort joined physical samples, retain the full scan and compare grip decisions under shuffled arrivals and key collisions. |
| <a id="estimate-d7"></a>[D7](m7-plan.md#pkg-d7) | B1 | 6.5 | 2.5 | 1.5 | [10.5](m7-integration.md#work-d7) | 0.0 | [10.5](m7-delivery.md#job-d7) | B04 | 5.5 | Move reciprocal mass and friction updates inside native substeps, guard display sampling and compare momentum and strip crossings with the hook disabled. |
| <a id="estimate-d8"></a>[D8](m7-plan.md#pkg-d8) | B1 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-d8) | B07 | 142.0 | — |
| <a id="estimate-d9"></a>[D9](m7-plan.md#pkg-d9) | B1 | 0.5 | 0.5 | 0.5 | [1.5](m7-integration.md#work-d9) | 0.0 | [1.5](m7-delivery.md#job-d9) | B06 | 141.0 | Share the native visitor, skip inconsistent snapshots and compare the next step with drawing toggled during cache rotation. |
| <a id="estimate-d10"></a>[D10](m7-plan.md#pkg-d10) | C | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-d10) | B03 | 51.0 | — |
| **Track D** | — | 30.0 | 18.0 | 14.0 | 62.0 | 3.0 | 65.0 | — | — | — |

### [Track I](m7-plan.md#track-i)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-i0"></a>[I0](m7-plan.md#pkg-i0) | A | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-i0) | A01 | 0.0 | — |
| <a id="estimate-i1"></a>[I1](m7-plan.md#pkg-i1) | A | 3.5 | 1.0 | 1.0 | [5.5](m7-integration.md#work-i1) | 0.5 | [6.0](m7-delivery.md#job-i1) | A01 + A02 | 0.0 | Separate cold solves, warm solves and repairs in the ring benchmark, then replay a new shared keep-out against scalar sweeps. |
| <a id="estimate-i2"></a>[I2](m7-plan.md#pkg-i2) | A | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-i2) | A06 | 1.5 | — |
| <a id="estimate-i3"></a>[I3](m7-plan.md#pkg-i3) | A | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-i3) | A02 | 4.0 | — |
| <a id="estimate-i4"></a>[I4](m7-plan.md#pkg-i4) | A | 3.5 | 4.0 | 2.5 | [10.0](m7-integration.md#work-i4) | 0.5 | [10.5](m7-delivery.md#job-i4) | A01 + A02 | 0.0 | Extend motion bounds through helper rotations, integrate Cayley steps and starts, then verify overflow and convergence against serialized solves. |
| <a id="estimate-i5"></a>[I5](m7-plan.md#pkg-i5) | A | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-i5) | 0.5 | [5.5](m7-delivery.md#job-i5) | A01 + A02 | 0.0 | Instrument joins and rejected work per crossing, then reconcile overlapping spans with full six-member display traces under cold eviction. |
| <a id="estimate-i6"></a>[I6](m7-plan.md#pkg-i6) | A | 0.5 | 1.5 | 1.0 | [3.0](m7-integration.md#work-i6) | 0.0 | [3.0](m7-delivery.md#job-i6) | A02 | 0.0 | Compare socket trajectories and one-sided rates around each switch, testing wrong tangents and retained attachments when future choices remain unavailable. |
| <a id="estimate-i7"></a>[I7](m7-plan.md#pkg-i7) | A | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-i7) | A06 | 2.5 | — |
| <a id="estimate-i8"></a>[I8](m7-plan.md#pkg-i8) | A | 3.0 | 3.5 | 2.0 | [8.5](m7-integration.md#work-i8) | 0.0 | [8.5](m7-delivery.md#job-i8) | A05 | 3.5 | Guard hinge specialization and plan joint elbow motion, then replay the greedy stall through restored velocity with fresh pressure and clearance checks. |
| <a id="estimate-i9"></a>[I9](m7-plan.md#pkg-i9) | A | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-i9) | A06 | 1.5 | — |
| <a id="estimate-i10"></a>[I10](m7-plan.md#pkg-i10) | A | 3.0 | 1.5 | 1.0 | [5.5](m7-integration.md#work-i10) | 0.0 | [5.5](m7-delivery.md#job-i10) | A08 | 3.5 | Gate handoffs on grounded load paths and separate force and wrist evidence, then replay wet refusal and shared descent. |
| <a id="estimate-i11"></a>[I11](m7-plan.md#pkg-i11) | A | 3.0 | 0.5 | 3.0 | [6.5](m7-integration.md#work-i11) | 0.5 | [7.0](m7-delivery.md#job-i11) | A01 + A02 | 0.0 | Extend the acceptance report for body builds and coupled spans, then rerun device partitions, rollback and geometric checks across stature pairs. |
| <a id="estimate-i12"></a>[I12](m7-plan.md#pkg-i12) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-i12) | B07 | 142.0 | — |
| <a id="estimate-i13"></a>[I13](m7-plan.md#pkg-i13) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-i13) | B03 | 142.0 | — |
| <a id="estimate-i14"></a>[I14](m7-plan.md#pkg-i14) | B2 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-i14) | B27 | 139.5 | — |
| <a id="estimate-i15"></a>[I15](m7-plan.md#pkg-i15) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-i15) | B07 | 142.0 | — |
| <a id="estimate-i16"></a>[I16](m7-plan.md#pkg-i16) | B2 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-i16) | B29 | 139.5 | — |
| <a id="estimate-i17"></a>[I17](m7-plan.md#pkg-i17) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-i17) | B03 | 33.0 | — |
| <a id="estimate-i18"></a>[I18](m7-plan.md#pkg-i18) | A | 3.0 | 3.5 | 2.0 | [8.5](m7-integration.md#work-i18) | 0.5 | [9.0](m7-delivery.md#job-i18) | A03 + A04 | 1.0 | Integrate ordered Bernstein subdivision across moving blockers, testing the shared split limit, missed tangency, earliest ties and uncertain clearance. |
| <a id="estimate-i19"></a>[I19](m7-plan.md#pkg-i19) | B1 | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-i19) | 0.0 | [5.0](m7-delivery.md#job-i19) | B30 | 24.5 | Apply shared sweep bounds to each stretching link before transform collapse and verify coverage under local rotation and transverse travel. |
| <a id="estimate-i20"></a>[I20](m7-plan.md#pkg-i20) | B1 | 3.0 | 2.5 | 3.5 | [9.0](m7-integration.md#work-i20) | 0.0 | [9.0](m7-delivery.md#job-i20) | B01 | 7.0 | Extend the recorder with control identities and comparison checks, audit 108 rows across eight suites and rerun integrated device budgets. |
| **Track I** | — | 44.0 | 20.0 | 18.0 | 82.0 | 2.5 | 84.5 | — | — | — |

### [Track Q](m7-plan.md#track-q)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-q0"></a>[Q0](m7-plan.md#pkg-q0) | A | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-q0) | A04 | 8.5 | — |
| <a id="estimate-q1"></a>[Q1](m7-plan.md#pkg-q1) | A | 3.5 | 0.0 | 0.0 | 3.5 | 0.0 | [3.5](m7-delivery.md#job-q1) | A02 | 9.5 | — |
| <a id="estimate-q2"></a>[Q2](m7-plan.md#pkg-q2) | A | 3.0 | 0.5 | 1.0 | [4.5](m7-integration.md#work-q2) | 0.0 | [4.5](m7-delivery.md#job-q2) | A08 | 8.5 | Separate carrier movement from crossing updates and compare phase, commands and random state across split frames and empty redraws. |
| <a id="estimate-q3"></a>[Q3](m7-plan.md#pkg-q3) | A | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-q3) | A04 | 8.5 | — |
| <a id="estimate-q4"></a>[Q4](m7-plan.md#pkg-q4) | A | 3.0 | 3.5 | 2.5 | [9.0](m7-integration.md#work-q4) | 0.0 | [9.0](m7-delivery.md#job-q4) | A01 | 0.5 | Bound writer storage, order event retirement and isolate display work, then replay custody changes and grant loss across every restore cut. |
| <a id="estimate-q5"></a>[Q5](m7-plan.md#pkg-q5) | A | 3.0 | 3.0 | 2.5 | [8.5](m7-integration.md#work-q5) | 0.5 | [9.0](m7-delivery.md#job-q5) | A02 + A03 | 0.0 | Track zero-share dependencies and pressure reuse separately, then compare live contested replay with direct checks around the friction threshold. |
| <a id="estimate-q6"></a>[Q6](m7-plan.md#pkg-q6) | A | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-q6) | A08 | 1.5 | — |
| <a id="estimate-q7"></a>[Q7](m7-plan.md#pkg-q7) | A | 3.0 | 1.5 | 1.5 | [6.0](m7-integration.md#work-q7) | 0.5 | [6.5](m7-delivery.md#job-q7) | A01 + A02 | 0.0 | Stage staggered closure and cancellation on one shared timeline, verifying rim clearance and load release before the socket changes. |
| <a id="estimate-q8"></a>[Q8](m7-plan.md#pkg-q8) | A | 3.0 | 3.0 | 2.0 | [8.0](m7-integration.md#work-q8) | 0.0 | [8.0](m7-delivery.md#job-q8) | A06 | 18.0 | Implement bounded support masks with ramp carry and direct fallback, comparing packed and streamed costs across binding and block changes. |
| <a id="estimate-q9"></a>[Q9](m7-plan.md#pkg-q9) | B1 | 3.0 | 1.5 | 1.0 | [5.5](m7-integration.md#work-q9) | 0.0 | [5.5](m7-delivery.md#job-q9) | B06 | 135.0 | Extend admission to concurrent emissions and retained witness costs, then verify mobile overflow leaves the cast and supports untouched. |
| <a id="estimate-q10"></a>[Q10](m7-plan.md#pkg-q10) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-q10) | B01 | 139.5 | — |
| <a id="estimate-q11"></a>[Q11](m7-plan.md#pkg-q11) | B1 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-q11) | B03 | 142.0 | — |
| <a id="estimate-q12"></a>[Q12](m7-plan.md#pkg-q12) | B1 | 0.5 | 0.5 | 1.0 | [2.0](m7-integration.md#work-q12) | 0.0 | [2.0](m7-delivery.md#job-q12) | B28 | 20.5 | Refresh reactions after elbow adjustment and compare breath phase and arm poses through dry and cancelled catch-up runs. |
| <a id="estimate-q13"></a>[Q13](m7-plan.md#pkg-q13) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-q13) | B30 | 118.0 | — |
| <a id="estimate-q14"></a>[Q14](m7-plan.md#pkg-q14) | B1 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-q14) | B06 | 10.5 | — |
| <a id="estimate-q15"></a>[Q15](m7-plan.md#pkg-q15) | B1 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-q15) | B05 | 142.0 | — |
| <a id="estimate-q16"></a>[Q16](m7-plan.md#pkg-q16) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-q16) | B07 | 142.0 | — |
| <a id="estimate-q17"></a>[Q17](m7-plan.md#pkg-q17) | B2 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-q17) | B02 | 0.0 | — |
| <a id="estimate-q18"></a>[Q18](m7-plan.md#pkg-q18) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-q18) | B27 | 28.5 | — |
| <a id="estimate-q19"></a>[Q19](m7-plan.md#pkg-q19) | B2 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-q19) | B05 | 139.5 | — |
| <a id="estimate-q20"></a>[Q20](m7-plan.md#pkg-q20) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-q20) | B05 | 43.5 | — |
| <a id="estimate-q21"></a>[Q21](m7-plan.md#pkg-q21) | B1 | 3.0 | 3.5 | 2.5 | [9.0](m7-integration.md#work-q21) | 0.0 | [9.0](m7-delivery.md#job-q21) | B29 | 36.0 | Aggregate impulses before cooldown, rescan overflow and advance silent speech cursors, then test reversed storms, clock wrap and starvation recovery. |
| <a id="estimate-q22"></a>[Q22](m7-plan.md#pkg-q22) | B1 | 3.0 | 4.5 | 3.0 | [10.5](m7-integration.md#work-q22) | 0.0 | [10.5](m7-delivery.md#job-q22) | B30 | 16.0 | Sweep every blocker provider, cache exposure queries and revalidate the final view under the eight-call limit through overflow and eye occlusion. |
| **Track Q** | — | 49.5 | 21.5 | 17.0 | 88.0 | 1.0 | 89.0 | — | — | — |

### [Track R](m7-plan.md#track-r)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-r0"></a>[R0](m7-plan.md#pkg-r0) | A | 0.5 | 0.5 | 0.5 | [1.5](m7-integration.md#work-r0) | 0.0 | [1.5](m7-delivery.md#job-r0) | A04 | 15.5 | Document substep and repair ownership, reconcile what a group's pushes take and repeat fast rotation and oscillation checks against the feedback rules. |
| <a id="estimate-r1"></a>[R1](m7-plan.md#pkg-r1) | A | 3.0 | 2.5 | 1.5 | [7.0](m7-integration.md#work-r1) | 0.0 | [7.0](m7-delivery.md#job-r1) | A04 | 1.0 | Integrate persistent Morton gathering with exhaustive fallback and measure retained storage after confirming swept crossings and off-mask props survive. |
| <a id="estimate-r2"></a>[R2](m7-plan.md#pkg-r2) | A | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-r2) | A04 | 3.0 | — |
| <a id="estimate-r3"></a>[R3](m7-plan.md#pkg-r3) | B1 | 3.0 | 4.5 | 3.0 | [10.5](m7-integration.md#work-r3) | 0.0 | [10.5](m7-delivery.md#job-r3) | B30 | 35.0 | Combine bounded spring kicks with ordered ferry screening and turning-deck load transfer, verifying damping limits, mirrored plants, continuous friction and pin drift. |
| <a id="estimate-r4"></a>[R4](m7-plan.md#pkg-r4) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-r4) | B29 | 37.0 | — |
| <a id="estimate-r5"></a>[R5](m7-plan.md#pkg-r5) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-r5) | B27 | 43.0 | — |
| <a id="estimate-r6"></a>[R6](m7-plan.md#pkg-r6) | B1 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-r6) | B05 | 133.0 | — |
| <a id="estimate-r11"></a>[R11](m7-plan.md#pkg-r11) | B1 | 0.5 | 2.0 | 2.0 | [4.5](m7-integration.md#work-r11) | 0.0 | [4.5](m7-delivery.md#job-r11) | B03 | 9.5 | Adapt mask and grouped-sheet prototypes for timed comparisons, then verify span edits and three restored replays against scalar cloth outputs. |
| <a id="estimate-r12"></a>[R12](m7-plan.md#pkg-r12) | B2 | 3.0 | 1.5 | 1.0 | [5.5](m7-integration.md#work-r12) | 0.0 | [5.5](m7-delivery.md#job-r12) | B07 | 94.5 | Compile regular sheet descriptors and inner triangle bindings, checking exclusions against adjacency and reverting to scalar ordering after pin changes. |
| <a id="estimate-r13"></a>[R13](m7-plan.md#pkg-r13) | B2 | 3.0 | 3.5 | 2.5 | [9.0](m7-integration.md#work-r13) | 0.0 | [9.0](m7-delivery.md#job-r13) | B07 | 13.5 | Integrate guarded extrapolation, multiplier resets and inflated sweeps, then check edited garments against exhaustive collision and scalar replay over staggered rebuilds. |
| <a id="estimate-r14"></a>[R14](m7-plan.md#pkg-r14) | B2 | 3.0 | 0.5 | 1.5 | [5.0](m7-integration.md#work-r14) | 0.0 | [5.0](m7-delivery.md#job-r14) | B07 | 94.5 | Gate desktop binding on fitted-layer readback and repeat seam, free hem and displaced anchor checks through blending and previous-pose reads. |
| <a id="estimate-r15"></a>[R15](m7-plan.md#pkg-r15) | B2 | 3.0 | 2.5 | 2.0 | [7.5](m7-integration.md#work-r15) | 0.0 | [7.5](m7-delivery.md#job-r15) | B03 | 90.5 | Resolve outer separation against frozen inner triangles and verify every excess sweep under the complete rendered stack timing budget. |
| **Track R** | — | 26.0 | 17.5 | 14.0 | 57.5 | 0.0 | 57.5 | — | — | — |

### [Track L](m7-plan.md#track-l)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-l0"></a>[L0](m7-plan.md#pkg-l0) | A | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-l0) | A05 | 16.0 | — |
| <a id="estimate-l1"></a>[L1](m7-plan.md#pkg-l1) | A | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l1) | A05 | 16.0 | — |
| <a id="estimate-l2"></a>[L2](m7-plan.md#pkg-l2) | A | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-l2) | 0.0 | [5.0](m7-delivery.md#job-l2) | A08 | 16.0 | Derive visible spans from final anchor masks and test isolated hidden buckets against material breaks and reserved draws across views. |
| <a id="estimate-l3"></a>[L3](m7-plan.md#pkg-l3) | A | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l3) | A06 | 16.0 | — |
| <a id="estimate-l4"></a>[L4](m7-plan.md#pkg-l4) | A | 0.5 | 1.0 | 1.0 | [2.5](m7-integration.md#work-l4) | 0.0 | [2.5](m7-delivery.md#job-l4) | A06 | 16.0 | Reserve mandatory actor draws and retained plan storage first, then test atomic rejection across overlapping generations at the hero limit. |
| <a id="estimate-l5"></a>[L5](m7-plan.md#pkg-l5) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l5) | B04 | 5.5 | — |
| <a id="estimate-l6"></a>[L6](m7-plan.md#pkg-l6) | B1 | 3.5 | 0.5 | 1.5 | [5.5](m7-integration.md#work-l6) | 0.0 | [5.5](m7-delivery.md#job-l6) | B28 | 5.5 | Connect decoded corrective replay to the standing pass and check deep flexion geometry, exact outline words and mobile output refusal. |
| <a id="estimate-l7"></a>[L7](m7-plan.md#pkg-l7) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l7) | B07 | 16.5 | — |
| <a id="estimate-l8"></a>[L8](m7-plan.md#pkg-l8) | B1 | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-l8) | 0.0 | [5.0](m7-delivery.md#job-l8) | B06 | 5.5 | Wire shared field derivatives into contact rendering and compare transformed displacement, clamping and rejection against CPU readback on disputed cells. |
| <a id="estimate-l9"></a>[L9](m7-plan.md#pkg-l9) | B1 | 3.0 | 1.5 | 1.0 | [5.5](m7-integration.md#work-l9) | 0.0 | [5.5](m7-delivery.md#job-l9) | B27 | 9.0 | Separate transform reservations from shared textures, bind one held sample and reject stale geometry, competing drivers and duplicate paused advances. |
| <a id="estimate-l10"></a>[L10](m7-plan.md#pkg-l10) | B1 | 3.0 | 2.0 | 1.5 | [6.5](m7-integration.md#work-l10) | 0.0 | [6.5](m7-delivery.md#job-l10) | B04 | 114.0 | Add continuous geometric witnesses independent of field estimates and test hidden crossings, tangential drift and changes of provider or triangle. |
| <a id="estimate-l11"></a>[L11](m7-plan.md#pkg-l11) | B1 | 3.0 | 3.0 | 2.0 | [8.0](m7-integration.md#work-l11) | 0.0 | [8.0](m7-delivery.md#job-l11) | B28 | 14.0 | Integrate periodic decoded fitting and atomic revision checks, then test negative pivots, mask parity, singular approaches and exact keys. |
| <a id="estimate-l12"></a>[L12](m7-plan.md#pkg-l12) | B1 | 3.0 | 2.5 | 1.5 | [7.0](m7-integration.md#work-l12) | 0.0 | [7.0](m7-delivery.md#job-l12) | B04 | 5.5 | Split mass across both transfers and certify triangle intervals with cubic bounds, testing conservation and a violation missed by sampled heights. |
| <a id="estimate-l13"></a>[L13](m7-plan.md#pkg-l13) | B1 | 3.0 | 0.5 | 1.0 | [4.5](m7-integration.md#work-l13) | 0.0 | [4.5](m7-delivery.md#job-l13) | B30 | 47.5 | Reuse fixed-goal coefficients for enabled chains and verify subdivided impulses, invalid mass handling and blended volume across four rates. |
| <a id="estimate-l14"></a>[L14](m7-plan.md#pkg-l14) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-l14) | B05 | 133.5 | — |
| <a id="estimate-l15"></a>[L15](m7-plan.md#pkg-l15) | B1 | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-l15) | 0.0 | [5.0](m7-delivery.md#job-l15) | B29 | 9.5 | Time directional propagation against direct scans only after matching disconnected masks, then measure complete actor costs with changed eligibility. |
| <a id="estimate-l16"></a>[L16](m7-plan.md#pkg-l16) | B1 | 6.5 | 3.5 | 2.0 | [12.0](m7-integration.md#work-l16) | 0.0 | [12.0](m7-delivery.md#job-l16) | B29 | 9.5 | Optimize adjacent anchor pairs under one draw cap, retain certified incumbents and compare shrinking masks with exhaustive results across detail levels. |
| <a id="estimate-l17"></a>[L17](m7-plan.md#pkg-l17) | B1 | 3.0 | 1.0 | 0.5 | [4.5](m7-integration.md#work-l17) | 0.0 | [4.5](m7-delivery.md#job-l17) | B27 | 34.0 | Gate bucket eligibility on current measured exposure and verify lost markers and unexpected motion restore visibility without moving fitted anchors. |
| <a id="estimate-l18"></a>[L18](m7-plan.md#pkg-l18) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l18) | B30 | 32.5 | — |
| <a id="estimate-l19"></a>[L19](m7-plan.md#pkg-l19) | B1 | 0.5 | 0.5 | 1.0 | [2.0](m7-integration.md#work-l19) | 0.0 | [2.0](m7-delivery.md#job-l19) | B03 | 32.5 | Isolate physical history from anchor changes and repeat fitted seam penetration checks using the decoded inner binding. |
| <a id="estimate-l20"></a>[L20](m7-plan.md#pkg-l20) | B1 | 3.0 | 2.0 | 1.5 | [6.5](m7-integration.md#work-l20) | 0.0 | [6.5](m7-delivery.md#job-l20) | B06 | 32.5 | Integrate the four-wide cage refit and compare mixed shape extremes against dense fits for memory, speed, continuous clearance and rendered quality. |
| <a id="estimate-l21"></a>[L21](m7-plan.md#pkg-l21) | B1 | 6.5 | 2.5 | 2.0 | [11.0](m7-integration.md#work-l21) | 0.0 | [11.0](m7-delivery.md#job-l21) | B27 | 39.5 | Bind certificates to calibrated geometry, restrict directional propagation to valid grids and replay broken edges and hidden crossings against full checks. |
| <a id="estimate-l22"></a>[L22](m7-plan.md#pkg-l22) | B1 | 3.5 | 0.0 | 0.0 | 3.5 | 0.0 | [3.5](m7-delivery.md#job-l22) | B28 | 9.5 | — |
| <a id="estimate-l23"></a>[L23](m7-plan.md#pkg-l23) | B1 | 3.0 | 1.0 | 3.0 | [7.0](m7-integration.md#work-l23) | 0.0 | [7.0](m7-delivery.md#job-l23) | B01 | 39.5 | Join anchor and topology evidence to garment CI and rerun fitted layers, scratch usage, sleep and culling across the tier matrix. |
| <a id="estimate-l24"></a>[L24](m7-plan.md#pkg-l24) | B2 | 7.0 | 2.5 | 2.5 | [12.0](m7-integration.md#work-l24) | 0.0 | [12.0](m7-delivery.md#job-l24) | B29 | 24.5 | Align signed feature decoding with training and revision fallback, then check accumulator prefixes, seam continuity and held-out quality across integrated hosts. |
| <a id="estimate-l25"></a>[L25](m7-plan.md#pkg-l25) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-l25) | B02 | 123.0 | — |
| <a id="estimate-l26"></a>[L26](m7-plan.md#pkg-l26) | B2 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l26) | B04 | 114.0 | — |
| <a id="estimate-l27"></a>[L27](m7-plan.md#pkg-l27) | B2 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l27) | B07 | 119.0 | — |
| <a id="estimate-l28"></a>[L28](m7-plan.md#pkg-l28) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-l28) | B28 | 142.0 | — |
| <a id="estimate-l29"></a>[L29](m7-plan.md#pkg-l29) | B2 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l29) | B28 | 139.5 | — |
| <a id="estimate-l30"></a>[L30](m7-plan.md#pkg-l30) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-l30) | B02 | 41.0 | — |
| <a id="estimate-l31"></a>[L31](m7-plan.md#pkg-l31) | B1 | 3.0 | 2.5 | 2.0 | [7.5](m7-integration.md#work-l31) | 0.0 | [7.5](m7-delivery.md#job-l31) | B27 | 9.0 | Implement the shared eight-corner gradient and explicit sampling fallback, then check device parity and geometric clearance across seams and anisotropic morphs. |
| <a id="estimate-l32"></a>[L32](m7-plan.md#pkg-l32) | H | 3.0 | 4.0 | 2.5 | [9.5](m7-integration.md#work-l32) | 0.5 | [10.0](m7-delivery.md#job-l32) | H01 + H02 | 0.0 | Rebuild the pressure reference, bracket isolated solves and assign shared rings, then reproduce known failures and verify coupled forces and residuals. |
| <a id="estimate-l33"></a>[L33](m7-plan.md#pkg-l33) | H | 6.5 | 1.0 | 1.0 | [8.5](m7-integration.md#work-l33) | 0.0 | [8.5](m7-delivery.md#job-l33) | H04 | 0.5 | Split immutable coefficient and index planes, guard volume decoding and compare shader strides and decoded values across odd counts and morphs. |
| <a id="estimate-l34"></a>[L34](m7-plan.md#pkg-l34) | H | 7.0 | 3.0 | 2.5 | [12.5](m7-integration.md#work-l34) | 1.0 | [13.5](m7-delivery.md#job-l34) | H01 + H02 + H03 | 0.0 | Guard acceleration with eight orientation checks, add ordinary sweep recovery and compare paired pressure writes with full precision across backends. |
| <a id="estimate-l35"></a>[L35](m7-plan.md#pkg-l35) | H | 3.0 | 1.5 | 1.0 | [5.5](m7-integration.md#work-l35) | 0.5 | [6.0](m7-delivery.md#job-l35) | H01 + H02 | 0.0 | Reserve simultaneous swap resources before replacing shape epochs and verify the six-actor slab and restored bank ownership through catch-up. |
| <a id="estimate-l36"></a>[L36](m7-plan.md#pkg-l36) | H | 3.0 | 1.0 | 2.0 | [6.0](m7-integration.md#work-l36) | 0.5 | [6.5](m7-delivery.md#job-l36) | H01 + H02 | 0.0 | Extend soak reports with coupled residuals and total storage, then verify separate volume gates through cold starts and wakes on each backend. |
| <a id="estimate-l37"></a>[L37](m7-plan.md#pkg-l37) | B1 | 3.0 | 1.5 | 1.5 | [6.0](m7-integration.md#work-l37) | 0.0 | [6.0](m7-delivery.md#job-l37) | B30 | 14.0 | Stabilize spring evaluation and publish one validated tick sample, then compare four rates against the matrix reference and replay interrupted histories. |
| <a id="estimate-l38"></a>[L38](m7-plan.md#pkg-l38) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-l38) | B05 | 33.0 | — |
| **Track L** | — | 119.0 | 41.5 | 37.5 | 198.0 | 2.5 | 200.5 | — | — | — |

### [Track O](m7-plan.md#track-o)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-o0"></a>[O0](m7-plan.md#pkg-o0) | B1 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-o0) | B03 | 4.5 | — |
| <a id="estimate-o1"></a>[O1](m7-plan.md#pkg-o1) | B1 | 0.5 | 0.5 | 1.0 | [2.0](m7-integration.md#work-o1) | 0.0 | [2.0](m7-delivery.md#job-o1) | B01 | 0.0 | Isolate the two legacy layouts during migration and trace combined cover and snow buffers through rebinding and final frame fences. |
| <a id="estimate-o2"></a>[O2](m7-plan.md#pkg-o2) | B1 | 6.5 | 2.5 | 1.5 | [10.5](m7-integration.md#work-o2) | 0.0 | [10.5](m7-delivery.md#job-o2) | B27 | 7.0 | Separate fade and spring lanes, bound decay and replay dense ticks on divergence, checking scalar parity at crossings and sleep thresholds. |
| <a id="estimate-o3"></a>[O3](m7-plan.md#pkg-o3) | B1 | 3.0 | 2.5 | 1.5 | [7.0](m7-integration.md#work-o3) | 0.0 | [7.0](m7-delivery.md#job-o3) | B05 | 7.0 | Solve shared binocular fixation through decoded corrections and keyed zeros, then distinguish the rounded preview from the feasible depth interval. |
| <a id="estimate-o4"></a>[O4](m7-plan.md#pkg-o4) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-o4) | B28 | 34.5 | — |
| <a id="estimate-o5"></a>[O5](m7-plan.md#pkg-o5) | B1 | 3.0 | 0.5 | 1.0 | [4.5](m7-integration.md#work-o5) | 0.5 | [5.0](m7-delivery.md#job-o5) | B01 + B02 | 0.0 | Apply the shared fixation check after facial projection and inspect every released view for opposite-edge and partial occlusion failures. |
| <a id="estimate-o6"></a>[O6](m7-plan.md#pkg-o6) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-o6) | B02 | 1.0 | — |
| <a id="estimate-o7"></a>[O7](m7-plan.md#pkg-o7) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-o7) | B01 | 1.0 | — |
| <a id="estimate-o8"></a>[O8](m7-plan.md#pkg-o8) | B1 | 7.0 | 0.0 | 0.0 | 7.0 | 0.0 | [7.0](m7-delivery.md#job-o8) | B28 | 32.0 | — |
| <a id="estimate-o9"></a>[O9](m7-plan.md#pkg-o9) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-o9) | B27 | 32.0 | — |
| <a id="estimate-o10"></a>[O10](m7-plan.md#pkg-o10) | B1 | 0.5 | 1.5 | 1.0 | [3.0](m7-integration.md#work-o10) | 0.0 | [3.0](m7-delivery.md#job-o10) | B01 | 0.0 | Bind response data to rig revisions, restore fade progress and compare seek recovery with ordered playback through a blocker release. |
| <a id="estimate-o11"></a>[O11](m7-plan.md#pkg-o11) | B1 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-o11) | B03 | 102.5 | — |
| <a id="estimate-o12"></a>[O12](m7-plan.md#pkg-o12) | B1 | 3.0 | 0.5 | 1.0 | [4.5](m7-integration.md#work-o12) | 0.0 | [4.5](m7-delivery.md#job-o12) | B06 | 7.0 | Connect both dense speech sources to the current contact sample and verify jaw and tongue parity after catch-up and voice changes. |
| <a id="estimate-o13"></a>[O13](m7-plan.md#pkg-o13) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-o13) | B05 | 105.5 | — |
| <a id="estimate-o14"></a>[O14](m7-plan.md#pkg-o14) | B2 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-o14) | B06 | 34.5 | — |
| <a id="estimate-o15"></a>[O15](m7-plan.md#pkg-o15) | B1 | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-o15) | B03 | 26.5 | — |
| <a id="estimate-o16"></a>[O16](m7-plan.md#pkg-o16) | B1 | 3.0 | 3.5 | 2.0 | [8.5](m7-integration.md#work-o16) | 0.0 | [8.5](m7-delivery.md#job-o16) | B01 | 7.0 | Batch compliant solves, guard factor reuse with ordered fallback and pack transported frames, then compare mixed lengths, degenerate pins and upload costs. |
| <a id="estimate-o17"></a>[O17](m7-plan.md#pkg-o17) | B1 | 3.0 | 2.0 | 1.5 | [6.5](m7-integration.md#work-o17) | 0.0 | [6.5](m7-delivery.md#job-o17) | B01 | 7.0 | Track independent zone retirements and merge compatible dirty strips, then compare bytes and transfer costs against individual writes and padded copies. |
| <a id="estimate-o18"></a>[O18](m7-plan.md#pkg-o18) | B1 | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-o18) | B30 | 34.0 | — |
| **Track O** | — | 47.0 | 13.5 | 10.5 | 71.0 | 0.5 | 71.5 | — | — | — |

### [Track M](m7-plan.md#track-m)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-m0"></a>[M0](m7-plan.md#pkg-m0) | C | 0.5 | 1.0 | 1.0 | [2.5](m7-integration.md#work-m0) | 0.0 | [2.5](m7-delivery.md#job-m0) | B02 | 0.0 | Version support and damage ordering, reject incompatible schedules and replay held riders, stationary triggers and successive hits against one sealed update. |
| <a id="estimate-m1"></a>[M1](m7-plan.md#pkg-m1) | C | 3.0 | 2.0 | 1.5 | [6.5](m7-integration.md#work-m1) | 0.0 | [6.5](m7-delivery.md#job-m1) | B03 | 0.0 | Decouple ocean anchoring from views, revalidate visibility and retain conservative drawing while comparing GPU offsets with CPU packing across rebases. |
| <a id="estimate-m2"></a>[M2](m7-plan.md#pkg-m2) | C | 6.5 | 1.5 | 1.5 | [9.5](m7-integration.md#work-m2) | 0.0 | [9.5](m7-delivery.md#job-m2) | B03 | 0.0 | Wire shared window checks into streaming, invalidate road certificates and compare commit sweeps and cache bypasses with direct queries. |
| <a id="estimate-m3"></a>[M3](m7-plan.md#pkg-m3) | C | 6.5 | 1.5 | 1.5 | [9.5](m7-integration.md#work-m3) | 0.0 | [9.5](m7-delivery.md#job-m3) | B29 | 27.0 | Gate wheel shortcuts on containment and competing movers, then compare filtered cylinder winners across seams, steering margins and fractured roads. |
| <a id="estimate-m4"></a>[M4](m7-plan.md#pkg-m4) | C | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-m4) | B02 | 66.5 | — |
| <a id="estimate-m5"></a>[M5](m7-plan.md#pkg-m5) | C | 3.5 | 2.5 | 2.0 | [8.0](m7-integration.md#work-m5) | 0.0 | [8.0](m7-delivery.md#job-m5) | B28 | 27.0 | Gate swept traffic batches and differentiate held rider paths independently, then test sector conflicts, clock changes and infeasible ferry loads. |
| <a id="estimate-m6"></a>[M6](m7-plan.md#pkg-m6) | C | 7.0 | 0.0 | 0.0 | 7.0 | 0.0 | [7.0](m7-delivery.md#job-m6) | B07 | 66.0 | — |
| <a id="estimate-m7"></a>[M7](m7-plan.md#pkg-m7) | C | 3.0 | 1.5 | 1.0 | [5.5](m7-integration.md#work-m7) | 0.0 | [5.5](m7-delivery.md#job-m7) | B04 | 66.0 | Add a cook check for simultaneous wrist and visible hand reach and verify both errors across four ledges and missed probes. |
| <a id="estimate-m8"></a>[M8](m7-plan.md#pkg-m8) | C | 3.0 | 1.0 | 1.5 | [5.5](m7-integration.md#work-m8) | 0.0 | [5.5](m7-delivery.md#job-m8) | B30 | 62.0 | Preserve side-specific probes through transitions and reuse contact scoring to check moving handoffs, recovery timing and the legacy ease interval. |
| <a id="estimate-m9"></a>[M9](m7-plan.md#pkg-m9) | C | 7.0 | 4.5 | 3.0 | [14.5](m7-integration.md#work-m9) | 1.0 | [15.5](m7-delivery.md#job-m9) | B04 + B06 + B07 | 1.5 | Attribute remapped crush impulses, rebuild inertia and gate indexed wakes, then compare native tensors, publication costs and serial rollback behavior. |
| <a id="estimate-m10"></a>[M10](m7-plan.md#pkg-m10) | C | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-m10) | B06 | 50.0 | — |
| <a id="estimate-m11"></a>[M11](m7-plan.md#pkg-m11) | C | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-m11) | B03 | 87.0 | — |
| <a id="estimate-m12"></a>[M12](m7-plan.md#pkg-m12) | C | 3.0 | 3.0 | 2.5 | [8.5](m7-integration.md#work-m12) | 0.0 | [8.5](m7-delivery.md#job-m12) | B30 | 99.0 | Bind revisioned station predictors to the shared wave query, fit second moments and verify cold recovery, nine hull poses and righting forces. |
| **Track M** | — | 52.0 | 18.5 | 15.5 | 86.0 | 1.0 | 87.0 | — | — | — |

### [Track AN](m7-plan.md#track-an)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-an0"></a>[AN0](m7-plan.md#pkg-an0) | D | 0.5 | 1.5 | 1.5 | [3.5](m7-integration.md#work-an0) | 0.0 | [3.5](m7-delivery.md#job-an0) | B05 | 0.0 | Coordinate retirement of legacy World readers and verify reflected layouts and resource limits during resize and device loss. |
| <a id="estimate-an1"></a>[AN1](m7-plan.md#pkg-an1) | D | 3.0 | 3.5 | 2.5 | [9.0](m7-integration.md#work-an1) | 0.0 | [9.0](m7-delivery.md#job-an1) | B11 | 12.5 | Track submitted rig mirrors and pack adjacent slots together, then compare scalar accuracy and measured upload costs across cancellations and resets. |
| <a id="estimate-an2"></a>[AN2](m7-plan.md#pkg-an2) | D | 3.0 | 0.5 | 1.0 | [4.5](m7-integration.md#work-an2) | 0.0 | [4.5](m7-delivery.md#job-an2) | B02 | 1.0 | Guard shared pose culls with expanded hull bounds and compare coverage and previous transforms near clipping and distance thresholds. |
| <a id="estimate-an3"></a>[AN3](m7-plan.md#pkg-an3) | D | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-an3) | 0.0 | [5.0](m7-delivery.md#job-an3) | B09 | 24.0 | Invalidate reused poses on binding or history changes and verify ghost order against full posing through cuts and reversals. |
| <a id="estimate-an4"></a>[AN4](m7-plan.md#pkg-an4) | D | 6.5 | 3.0 | 2.5 | [12.0](m7-integration.md#work-an4) | 0.0 | [12.0](m7-delivery.md#job-an4) | B13 | 13.0 | Separate writable history layers and validate prepared handles against normal cached draws during eviction, layer rotation and device replacement. |
| <a id="estimate-an5"></a>[AN5](m7-plan.md#pkg-an5) | D | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-an5) | B08 | 21.5 | — |
| <a id="estimate-an6"></a>[AN6](m7-plan.md#pkg-an6) | D | 3.0 | 2.5 | 2.0 | [7.5](m7-integration.md#work-an6) | 0.0 | [7.5](m7-delivery.md#job-an6) | B16 | 20.0 | Recompute triangle haze bounds after deformation and exposure changes, then compare sky and diffuse lighting alternatives through matched camera moves. |
| <a id="estimate-an7"></a>[AN7](m7-plan.md#pkg-an7) | D | 3.5 | 0.5 | 1.0 | [5.0](m7-integration.md#work-an7) | 0.0 | [5.0](m7-delivery.md#job-an7) | B16 | 13.0 | Add a reference fallback and compare moving outline detail, scratch space and filter work on frames with identical poses. |
| **Track AN** | — | 25.5 | 12.5 | 11.5 | 49.5 | 0.0 | 49.5 | — | — | — |

### [Track FM](m7-plan.md#track-fm)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-fm0"></a>[FM0](m7-plan.md#pkg-fm0) | D | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-fm0) | B07 | 8.0 | — |
| <a id="estimate-fm1"></a>[FM1](m7-plan.md#pkg-fm1) | D | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-fm1) | 0.0 | [5.0](m7-delivery.md#job-fm1) | B01 | 0.0 | Freeze sample ownership at the cut and compare rebuilt strips with all sixteen samples of an unsplit take after edits and retries. |
| <a id="estimate-fm2"></a>[FM2](m7-plan.md#pkg-fm2) | D | 3.0 | 1.5 | 1.0 | [5.5](m7-integration.md#work-fm2) | 0.0 | [5.5](m7-delivery.md#job-fm2) | B16 | 10.5 | Add a dense Viterbi fallback and compare complete paths and rejection reasons through ties and blocked transitions. |
| <a id="estimate-fm3"></a>[FM3](m7-plan.md#pkg-fm3) | D | 3.0 | 1.5 | 1.5 | [6.0](m7-integration.md#work-fm3) | 0.0 | [6.0](m7-delivery.md#job-fm3) | B15 | 10.5 | Retain transformed face masks and shutter intervals, then check full-resolution flash windows across cuts and alternating patterns against the offline audit. |
| <a id="estimate-fm4"></a>[FM4](m7-plan.md#pkg-fm4) | D | 7.5 | 4.5 | 3.5 | [15.5](m7-integration.md#work-fm4) | 0.0 | [15.5](m7-delivery.md#job-fm4) | B10 | 9.0 | Implement ordered rounding, exact mean division and fenced fluid batches, then inspect backend arithmetic and compare every prefix against serial execution. |
| <a id="estimate-fm5"></a>[FM5](m7-plan.md#pkg-fm5) | D | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-fm5) | B08 | 10.5 | — |
| <a id="estimate-fm6"></a>[FM6](m7-plan.md#pkg-fm6) | D | 6.5 | 0.0 | 0.0 | 6.5 | 0.5 | [7.0](m7-delivery.md#job-fm6) | B01 + B02 | 0.0 | — |
| <a id="estimate-fm7"></a>[FM7](m7-plan.md#pkg-fm7) | D | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-fm7) | B01 | 104.5 | — |
| <a id="estimate-fm8"></a>[FM8](m7-plan.md#pkg-fm8) | D | 3.0 | 3.5 | 3.0 | [9.5](m7-integration.md#work-fm8) | 0.0 | [9.5](m7-delivery.md#job-fm8) | B05 | 77.0 | Produce conservative tile masks, redraw mixed depths and compare all output planes against dense delivery while measuring memory traffic and fences. |
| <a id="estimate-fm9"></a>[FM9](m7-plan.md#pkg-fm9) | D | 3.0 | 2.5 | 2.0 | [7.5](m7-integration.md#work-fm9) | 0.0 | [7.5](m7-delivery.md#job-fm9) | B16 | 77.0 | Bind rounded partial sums to completed reader fences and checkpoint identities, then interrupt batches and compare retries after device loss with single-worker output. |
| **Track FM** | — | 35.5 | 14.5 | 12.0 | 62.0 | 0.5 | 62.5 | — | — | — |

### [Track WL](m7-plan.md#track-wl)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-wl0"></a>[WL0](m7-plan.md#pkg-wl0) | E | 0.5 | 1.5 | 1.5 | [3.5](m7-integration.md#work-wl0) | 0.0 | [3.5](m7-delivery.md#job-wl0) | B05 | 0.0 | Guard precision and format selection before pipeline creation and check reflected resource counts and cascade depth against fragment evaluation across tiers. |
| <a id="estimate-wl1"></a>[WL1](m7-plan.md#pkg-wl1) | E | 6.5 | 2.0 | 1.5 | [10.0](m7-integration.md#work-wl1) | 0.0 | [10.0](m7-delivery.md#job-wl1) | B07 | 3.0 | Add eight-instance compaction and a guarded cone lookup, then check partial groups, pose swaps and the last animation frame. |
| <a id="estimate-wl2"></a>[WL2](m7-plan.md#pkg-wl2) | E | 3.0 | 5.0 | 2.5 | [10.5](m7-integration.md#work-wl2) | 0.5 | [11.0](m7-delivery.md#job-wl2) | B08 + B06 | 1.5 | Integrate backward scheduling with ramp reservations and settlement checks, then replay checkpoint decisions and committed steps against the tick oracle. |
| <a id="estimate-wl3"></a>[WL3](m7-plan.md#pkg-wl3) | E | 3.0 | 3.0 | 2.0 | [8.0](m7-integration.md#work-wl3) | 0.0 | [8.0](m7-delivery.md#job-wl3) | B11 | 25.0 | Pass actual stop times to service owners, recompute wash windows and compare compressed pulses with named reports under delayed or lost pulses. |
| <a id="estimate-wl4"></a>[WL4](m7-plan.md#pkg-wl4) | E | 7.5 | 5.0 | 3.0 | [15.5](m7-integration.md#work-wl4) | 1.0 | [16.5](m7-delivery.md#job-wl4) | B03 + B02 + B05 | 0.0 | Cook joint ford proxies and stage shadow refits, then test all 64 masks, geometry reuse limits and invalidation between turns. |
| <a id="estimate-wl5"></a>[WL5](m7-plan.md#pkg-wl5) | E | 3.0 | 1.5 | 1.5 | [6.0](m7-integration.md#work-wl5) | 0.0 | [6.0](m7-delivery.md#job-wl5) | B16 | 32.5 | Guard radius rejection and dirty row masks, then compare scalar coverage near half pixels and through damaged proxy swaps. |
| <a id="estimate-wl6"></a>[WL6](m7-plan.md#pkg-wl6) | E | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-wl6) | B16 | 20.0 | — |
| <a id="estimate-wl7"></a>[WL7](m7-plan.md#pkg-wl7) | E | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-wl7) | B07 | 3.0 | — |
| <a id="estimate-wl8"></a>[WL8](m7-plan.md#pkg-wl8) | E | 3.0 | 2.0 | 1.5 | [6.5](m7-integration.md#work-wl8) | 0.0 | [6.5](m7-delivery.md#job-wl8) | B15 | 17.5 | Retain the MH cover window across travel, coordinate snow and press updates and verify exact refill counts after buffer replacement. |
| <a id="estimate-wl9"></a>[WL9](m7-plan.md#pkg-wl9) | E | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-wl9) | B08 | 1.5 | — |
| <a id="estimate-wl10"></a>[WL10](m7-plan.md#pkg-wl10) | E | 3.0 | 1.5 | 2.5 | [7.0](m7-integration.md#work-wl10) | 0.0 | [7.0](m7-delivery.md#job-wl10) | B16 | 84.0 | Group crossing replays by committed history and compare timely deliveries, shortages and individual waits for 450,385 variable inputs and 853 full holds. |
| <a id="estimate-wl11"></a>[WL11](m7-plan.md#pkg-wl11) | E | 3.0 | 3.0 | 2.5 | [8.5](m7-integration.md#work-wl11) | 0.0 | [8.5](m7-delivery.md#job-wl11) | B14 | 51.5 | Repair bundle order after depth edits and align foliage views, then compare full sorts and shadow redraws through movement and regrowth. |
| <a id="estimate-wl12"></a>[WL12](m7-plan.md#pkg-wl12) | E | 7.0 | 3.5 | 2.5 | [13.0](m7-integration.md#work-wl12) | 0.0 | [13.0](m7-delivery.md#job-wl12) | B04 | 5.5 | Separate opening permissions and bind proxies to each audience, then test delayed cutovers, private changes and shelter continuity through rebases. |
| <a id="estimate-wl13"></a>[WL13](m7-plan.md#pkg-wl13) | E | 3.0 | 3.0 | 2.0 | [8.0](m7-integration.md#work-wl13) | 0.0 | [8.0](m7-delivery.md#job-wl13) | B04 | 5.5 | Condition lamp output on published delivery evidence and search viable acoustic routes, then check ambiguous endpoints and cache invalidation after rewind. |
| **Track WL** | — | 51.5 | 31.0 | 23.0 | 105.5 | 1.5 | 107.0 | — | — | — |

### [Track BI](m7-plan.md#track-bi)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-bi0"></a>[BI0](m7-plan.md#pkg-bi0) | F | 0.5 | 0.5 | 1.5 | [2.5](m7-integration.md#work-bi0) | 0.0 | [2.5](m7-delivery.md#job-bi0) | B14 | 7.0 | Gate nature writer migration on release comparisons and replay disabled features against four reflected layouts and the mobile sample union. |
| <a id="estimate-bi1"></a>[BI1](m7-plan.md#pkg-bi1) | F | 6.5 | 5.5 | 3.0 | [15.0](m7-integration.md#work-bi1) | 0.0 | [15.0](m7-delivery.md#job-bi1) | B12 | 14.5 | Integrate coastal inversion, phase reduction, seam subdivision and FFT recovery, then verify cold and predicted samples through moving ice and rebases. |
| <a id="estimate-bi2"></a>[BI2](m7-plan.md#pkg-bi2) | F | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-bi2) | 0.0 | [5.0](m7-delivery.md#job-bi2) | B03 | 3.0 | Publish matching bed and level revisions, invalidate stale crossings and replay the ford sequence against both wading and deck limits. |
| <a id="estimate-bi3"></a>[BI3](m7-plan.md#pkg-bi3) | F | 6.5 | 3.0 | 3.0 | [12.5](m7-integration.md#work-bi3) | 0.0 | [12.5](m7-delivery.md#job-bi3) | B14 | 14.0 | Add guarded cluster decoding and scalar fallbacks, then measure sparse masks and verify both tree passes through wind and cover changes. |
| <a id="estimate-bi4"></a>[BI4](m7-plan.md#pkg-bi4) | F | 4.5 | 3.5 | 2.5 | [10.5](m7-integration.md#work-bi4) | 0.0 | [10.5](m7-delivery.md#job-bi4) | B02 | 0.0 | Implement canonical border ownership, balanced cutout rings and deferred swaps, then compare morphed seams and both refits after edits and page loss. |
| <a id="estimate-bi5"></a>[BI5](m7-plan.md#pkg-bi5) | F | 6.5 | 1.0 | 1.5 | [9.0](m7-integration.md#work-bi5) | 0.0 | [9.0](m7-delivery.md#job-bi5) | B05 | 9.0 | Consume AN6 eligibility in the haze shader and check attenuation against fragment results at silhouettes, weak lamps and exposure changes. |
| <a id="estimate-bi6"></a>[BI6](m7-plan.md#pkg-bi6) | F | 6.5 | 2.0 | 2.5 | [11.0](m7-integration.md#work-bi6) | 0.0 | [11.0](m7-delivery.md#job-bi6) | B03 | 32.0 | Resolve shelter taps before wrapping, fall back to explicit loads and compare both precipitation modes through slab and cover changes. |
| <a id="estimate-bi7"></a>[BI7](m7-plan.md#pkg-bi7) | F | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-bi7) | B06 | 1.5 | — |
| <a id="estimate-bi8"></a>[BI8](m7-plan.md#pkg-bi8) | F | 6.5 | 5.5 | 3.0 | [15.0](m7-integration.md#work-bi8) | 1.0 | [16.0](m7-delivery.md#job-bi8) | B05 + B06 + B08 | 1.5 | Repair drainage across flats and changed outlets, preserve exterior scatter blockers and compare overflow recovery and undo with full solves. |
| <a id="estimate-bi9"></a>[BI9](m7-plan.md#pkg-bi9) | F | 3.0 | 3.0 | 2.0 | [8.0](m7-integration.md#work-bi9) | 0.0 | [8.0](m7-delivery.md#job-bi9) | B02 | 0.0 | Validate strokes and reopen affected scatter candidates, then compare whole cooks and peak worker storage through edits, undo and forced rebuilds. |
| <a id="estimate-bi10"></a>[BI10](m7-plan.md#pkg-bi10) | F | 3.0 | 0.5 | 3.5 | [7.0](m7-integration.md#work-bi10) | 0.0 | [7.0](m7-delivery.md#job-bi10) | B10 | 74.5 | Extend paired reporting and reconcile all 24 walks with repeated device captures, forced weather modes and separate cold recovery costs. |
| **Track BI** | — | 49.5 | 25.5 | 23.5 | 98.5 | 1.0 | 99.5 | — | — | — |

### [Track AK](m7-plan.md#track-ak)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-ak0"></a>[AK0](m7-plan.md#pkg-ak0) | G | 0.5 | 1.0 | 1.5 | [3.0](m7-integration.md#work-ak0) | 0.0 | [3.0](m7-delivery.md#job-ak0) | B09 | 8.0 | Separate rig and chooser generations, then verify binary replay, contraction settings and inclusive search costs across both architectures. |
| <a id="estimate-ak1"></a>[AK1](m7-plan.md#pkg-ak1) | G | 6.5 | 3.0 | 2.0 | [11.5](m7-integration.md#work-ak1) | 1.0 | [12.5](m7-delivery.md#job-ak1) | B11 + B02 + B05 | 0.0 | Validate rig bytecode, complete three operations and restore springs, then test invalid bindings, view isolation and restart costs after device loss. |
| <a id="estimate-ak2"></a>[AK2](m7-plan.md#pkg-ak2) | G | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-ak2) | B12 | 51.5 | — |
| <a id="estimate-ak3"></a>[AK3](m7-plan.md#pkg-ak3) | G | 6.5 | 1.5 | 2.0 | [10.0](m7-integration.md#work-ak3) | 0.0 | [10.0](m7-delivery.md#job-ak3) | B15 | 32.0 | Refine rotation and fade arithmetic, share breath timing and sweep adjacent floats and rapid spins against reference decay. |
| <a id="estimate-ak4"></a>[AK4](m7-plan.md#pkg-ak4) | G | 3.0 | 3.0 | 2.0 | [8.0](m7-integration.md#work-ak4) | 0.0 | [8.0](m7-delivery.md#job-ak4) | B06 | 24.5 | Separate speech matrices and checkpoint continuous filters, then test dense fallback, alias rejection and cue withdrawal across interrupted sample blocks. |
| <a id="estimate-ak5"></a>[AK5](m7-plan.md#pkg-ak5) | G | 6.5 | 3.5 | 3.0 | [13.0](m7-integration.md#work-ak5) | 0.0 | [13.0](m7-delivery.md#job-ak5) | B16 | 45.5 | Tighten keyed pruning and dense knot recovery, then test exhaustive winners, tag order, reconstruction misses and target timing on every wake. |
| <a id="estimate-ak6"></a>[AK6](m7-plan.md#pkg-ak6) | G | 3.0 | 2.0 | 1.5 | [6.5](m7-integration.md#work-ak6) | 0.0 | [6.5](m7-delivery.md#job-ak6) | B08 | 10.5 | Separate custody from attachment and load eligibility, then replay staggered transfer, cancellation and wet grip refusal with both final sockets. |
| <a id="estimate-ak7"></a>[AK7](m7-plan.md#pkg-ak7) | G | 3.0 | 3.5 | 2.0 | [8.5](m7-integration.md#work-ak7) | 0.0 | [8.5](m7-delivery.md#job-ak7) | B02 | 10.5 | Compile shared gaze prefixes from reachable outcomes, route conflicts to neutral marks and verify occlusion and slew around disclosure. |
| <a id="estimate-ak8"></a>[AK8](m7-plan.md#pkg-ak8) | G | 3.0 | 3.0 | 2.5 | [8.5](m7-integration.md#work-ak8) | 0.0 | [8.5](m7-delivery.md#job-ak8) | B12 | 53.5 | Add spin escapes, segment interpolation and crowd sharing guards, then check decoded bits across architectures and drift at both rate thresholds. |
| <a id="estimate-ak9"></a>[AK9](m7-plan.md#pkg-ak9) | G | 3.0 | 5.0 | 2.5 | [10.5](m7-integration.md#work-ak9) | 0.0 | [10.5](m7-delivery.md#job-ak9) | B14 | 30.0 | Extend motion checks to contact forces, joint moments and interval bounds, then independently reconstruct impossible loads and hidden midpoint failures. |
| <a id="estimate-ak10"></a>[AK10](m7-plan.md#pkg-ak10) | G | 3.0 | 1.0 | 2.5 | [6.5](m7-integration.md#work-ak10) | 0.0 | [6.5](m7-delivery.md#job-ak10) | B01 | 10.5 | Add reload and query traces to the tier harness and qualify both search layouts on separate banks with forced wakes and ties. |
| <a id="estimate-ak12"></a>[AK12](m7-plan.md#pkg-ak12) | Q | 18.0 | 2.5 | 2.5 | [23.0](m7-integration.md#work-ak12) | 0.0 | [23.0](m7-delivery.md#job-ak12) | B02 | 20.0 | Integrate transfer flags, continuation rescoring and visual warp restoration, then replay 22 drives with stale maps, slopes and reload failures. |
| <a id="estimate-ak13"></a>[AK13](m7-plan.md#pkg-ak13) | Q | 18.0 | 3.0 | 2.0 | [23.0](m7-integration.md#work-ak13) | 0.0 | [23.0](m7-delivery.md#job-ak13) | B05 | 22.5 | Implement hinge encoding and guarded spine construction, then round-trip every code and compare decoded anchors and spine joints through motion. |
| <a id="estimate-ak14"></a>[AK14](m7-plan.md#pkg-ak14) | R | 32.0 | 0.0 | 0.0 | 32.0 | 0.0 | [32.0](m7-delivery.md#job-ak14) | B01 | 10.5 | — |
| <a id="estimate-ak15"></a>[AK15](m7-plan.md#pkg-ak15) | Q | 20.0 | 1.5 | 2.0 | [23.5](m7-integration.md#work-ak15) | 0.0 | [23.5](m7-delivery.md#job-ak15) | B01 | 10.5 | Apply shared fixation checks to calibrated performers, align silent cuts and verify multilingual interruptions against source depth and latency limits. |
| <a id="estimate-ak16"></a>[AK16](m7-plan.md#pkg-ak16) | R | 16.0 | 2.5 | 2.0 | [20.5](m7-integration.md#work-ak16) | 0.0 | [20.5](m7-delivery.md#job-ak16) | B03 | 22.0 | Filter recovery takes by available hands, sweep elbows and restore presentation state, then replay blocked exits and turning deck transfers. |
| <a id="estimate-ak17"></a>[AK17](m7-plan.md#pkg-ak17) | R | 20.0 | 1.0 | 1.5 | [22.5](m7-integration.md#work-ak17) | 0.0 | [22.5](m7-delivery.md#job-ak17) | B02 | 20.0 | Connect rein clearance failures to approved poses and check grips, feet and saddle continuity through gait changes using CR2 results. |
| <a id="estimate-ak18"></a>[AK18](m7-plan.md#pkg-ak18) | R | 14.0 | 1.5 | 2.0 | [17.5](m7-integration.md#work-ak18) | 0.0 | [17.5](m7-delivery.md#job-ak18) | B05 | 0.0 | Apply ordered chooser masks and suppress withdrawn reactions, then compare every tag combination and inspect held beats for premature acknowledgement. |
| <a id="estimate-ak19"></a>[AK19](m7-plan.md#pkg-ak19) | R | 14.0 | 3.0 | 3.0 | [20.0](m7-integration.md#work-ak19) | 0.0 | [20.0](m7-delivery.md#job-ak19) | B04 | 16.0 | Charge overlapping banks and recovery work across both admission windows, then compare refusals and held poses under concurrent tier loads. |
| <a id="estimate-ak20"></a>[AK20](m7-plan.md#pkg-ak20) | S | 8.0 | 1.5 | 2.5 | [12.0](m7-integration.md#work-ak20) | 0.0 | [12.0](m7-delivery.md#job-ak20) | B01 | 0.0 | Join custody, gaze and contact evidence by generation and view, then replay both cameras across interrupted, refused and undecided handoffs. |
| **Track AK** | — | 201.0 | 43.0 | 39.0 | 283.0 | 1.0 | 284.0 | — | — | — |

### [Track VX](m7-plan.md#track-vx)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-vx0"></a>[VX0](m7-plan.md#pkg-vx0) | I | 0.5 | 1.5 | 1.5 | [3.5](m7-integration.md#work-vx0) | 0.0 | [3.5](m7-delivery.md#job-vx0) | B09 | 7.0 | Share lexer read limits across clones and preserve token history, then compare refusals and positions with independent scanner and shader checks. |
| <a id="estimate-vx1"></a>[VX1](m7-plan.md#pkg-vx1) | I | 3.5 | 1.0 | 1.0 | [5.5](m7-integration.md#work-vx1) | 0.0 | [5.5](m7-delivery.md#job-vx1) | B09 | 19.5 | Skip unused strip lighting and drain incompatible bindings, then inspect shader output and compare trail coverage and glare through transitions. |
| <a id="estimate-vx2"></a>[VX2](m7-plan.md#pkg-vx2) | I | 3.0 | 0.5 | 1.0 | [4.5](m7-integration.md#work-vx2) | 0.0 | [4.5](m7-delivery.md#job-vx2) | B08 | 19.5 | Align distortion and exclusion coverage with G5 and isolate refraction costs while replaying hitstop at the supported edge. |
| <a id="estimate-vx3"></a>[VX3](m7-plan.md#pkg-vx3) | I | 6.5 | 1.0 | 1.0 | [8.5](m7-integration.md#work-vx3) | 0.0 | [8.5](m7-delivery.md#job-vx3) | B15 | 8.5 | Carry legacy emitter defaults into compiled programs, reject lossy conversions and check distant opacity and mobile thinning after round trips. |
| <a id="estimate-vx4"></a>[VX4](m7-plan.md#pkg-vx4) | I | 6.5 | 5.0 | 3.0 | [14.5](m7-integration.md#work-vx4) | 1.0 | [15.5](m7-delivery.md#job-vx4) | B10 + B11 + B12 | 1.0 | Pair filtered DFG cooks with anisotropic shading, validate receiver keys and test precipitation binding retirement under both draw orders. |
| <a id="estimate-vx5"></a>[VX5](m7-plan.md#pkg-vx5) | I | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-vx5) | B02 | 1.0 | — |
| <a id="estimate-vx6"></a>[VX6](m7-plan.md#pkg-vx6) | I | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-vx6) | B12 | 40.5 | — |
| <a id="estimate-vx7"></a>[VX7](m7-plan.md#pkg-vx7) | I | 3.0 | 1.0 | 3.5 | [7.5](m7-integration.md#work-vx7) | 0.0 | [7.5](m7-delivery.md#job-vx7) | B11 | 93.5 | Extend material readback and bandwidth capture, then compare scattering references, sampling errors and mip quality across five scenes and device profiles. |
| **Track VX** | — | 29.0 | 10.0 | 11.0 | 50.0 | 1.0 | 51.0 | — | — | — |

### [Track AI](m7-plan.md#track-ai)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-ai0"></a>[AI0](m7-plan.md#pkg-ai0) | J | 0.5 | 1.0 | 1.0 | [2.5](m7-integration.md#work-ai0) | 0.0 | [2.5](m7-delivery.md#job-ai0) | B10 | 0.0 | Extend the G10 benchmark through clearance and commit, then check serial workspace fit and ordered results across 4,096 tiles. |
| <a id="estimate-ai1"></a>[AI1](m7-plan.md#pkg-ai1) | J | 7.5 | 4.5 | 3.5 | [15.5](m7-integration.md#work-ai1) | 0.0 | [15.5](m7-delivery.md#job-ai1) | B13 | 7.0 | Add portal seeding, bidirectional flow repair and Polyanya recovery, then compare against Dijkstra and validate both zones through migration. |
| <a id="estimate-ai2"></a>[AI2](m7-plan.md#pkg-ai2) | J | 3.5 | 5.0 | 3.0 | [11.5](m7-integration.md#work-ai2) | 0.0 | [11.5](m7-delivery.md#job-ai2) | B09 | 0.0 | Integrate six writers, certified floor merging and atomic serial cuts, then test rectangle parity, seam failures and exact operation limits. |
| <a id="estimate-ai3"></a>[AI3](m7-plan.md#pkg-ai3) | J | 6.5 | 1.5 | 1.0 | [9.0](m7-integration.md#work-ai3) | 0.0 | [9.0](m7-delivery.md#job-ai3) | B14 | 8.5 | Preserve actor identity and priority across masked lanes, then compare ragged cohorts and stacked floors with scalar decisions and independent lookups. |
| <a id="estimate-ai4"></a>[AI4](m7-plan.md#pkg-ai4) | J | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-ai4) | 0.0 | [5.0](m7-delivery.md#job-ai4) | B14 | 6.5 | Separate perception and continuation costs, restart invalidated queries within budget and rerun exhaustive tie checks after movement and door edits. |
| <a id="estimate-ai5"></a>[AI5](m7-plan.md#pkg-ai5) | J | 6.5 | 3.0 | 2.5 | [12.0](m7-integration.md#work-ai5) | 0.0 | [12.0](m7-delivery.md#job-ai5) | B07 | 0.0 | Use WL13 routes with phase-specific snapshots and disclosure checks, then replay alternate openings, actor replacement and insufficient grants. |
| <a id="estimate-ai6"></a>[AI6](m7-plan.md#pkg-ai6) | J | 3.0 | 1.5 | 3.0 | [7.5](m7-integration.md#work-ai6) | 0.0 | [7.5](m7-delivery.md#job-ai6) | B07 | 48.5 | Instrument actual lane dependencies and compare Bronze Watch decisions with the existing oracle across report, custody and refuge changes. |
| **Track AI** | — | 30.5 | 17.5 | 15.0 | 63.0 | 0.0 | 63.0 | — | — | — |

### [Track UX](m7-plan.md#track-ux)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-ux0"></a>[UX0](m7-plan.md#pkg-ux0) | K | 0.5 | 0.5 | 1.0 | [2.0](m7-integration.md#work-ux0) | 0.0 | [2.0](m7-delivery.md#job-ux0) | B25 | 4.0 | Combine existing spike workloads with burst rejection and verify the pitch boundary across retained offsets and refill stalls. |
| <a id="estimate-ux1"></a>[UX1](m7-plan.md#pkg-ux1) | K | 3.5 | 3.5 | 2.0 | [9.0](m7-integration.md#work-ux1) | 0.0 | [9.0](m7-delivery.md#job-ux1) | B25 | 6.5 | Add tiled damage tracking, indexed row recycling and consistent color transforms, then compare full redraws, focus removal and linear scans. |
| <a id="estimate-ux2"></a>[UX2](m7-plan.md#pkg-ux2) | K | 3.0 | 2.0 | 1.5 | [6.5](m7-integration.md#work-ux2) | 0.0 | [6.5](m7-delivery.md#job-ux2) | B25 | 6.5 | Implement deterministic transitions for three damping regimes and verify interrupted trajectories and unchanged activation timing under reduced motion. |
| <a id="estimate-ux3"></a>[UX3](m7-plan.md#pkg-ux3) | K | 6.5 | 1.5 | 1.5 | [9.5](m7-integration.md#work-ux3) | 0.0 | [9.5](m7-delivery.md#job-ux3) | B26 | 31.0 | Separate replacement leases and route both signs through runtime shaping, then verify actionable controls at double scale. |
| <a id="estimate-ux4"></a>[UX4](m7-plan.md#pkg-ux4) | K | 3.0 | 5.5 | 3.5 | [12.0](m7-integration.md#work-ux4) | 0.0 | [12.0](m7-delivery.md#job-ux4) | B27 | 36.5 | Add scoped focus traps, validated tree activation and fair native updates, then test each bridge for revocation, settlement and stale callbacks. |
| <a id="estimate-ux5"></a>[UX5](m7-plan.md#pkg-ux5) | K | 7.5 | 4.5 | 3.0 | [15.0](m7-integration.md#work-ux5) | 0.0 | [15.0](m7-delivery.md#job-ux5) | B26 | 4.0 | Reserve whole cue groups and prioritize revocations in the scheduling wheel, then compare playheads, tails and onset misses under stalls. |
| <a id="estimate-ux6"></a>[UX6](m7-plan.md#pkg-ux6) | K | 3.5 | 2.0 | 1.5 | [7.0](m7-integration.md#work-ux6) | 0.0 | [7.0](m7-delivery.md#job-ux6) | B28 | 31.5 | Add atomic caption compaction and occurrence leases, then extend the existing acknowledgment sweep with capacity failures and withdrawal during replacement. |
| <a id="estimate-ux7"></a>[UX7](m7-plan.md#pkg-ux7) | K | 3.0 | 1.5 | 2.5 | [7.0](m7-integration.md#work-ux7) | 0.0 | [7.0](m7-delivery.md#job-ux7) | B27 | 85.0 | Gate timed profiles on native readiness and speech retirement, then sweep poll phases, contrast thresholds and score drift during menu pauses. |
| <a id="estimate-ux8"></a>[UX8](m7-plan.md#pkg-ux8) | Q | 4.5 | 0.0 | 0.0 | 4.5 | 0.0 | [4.5](m7-delivery.md#job-ux8) | B26 | 14.0 | — |
| <a id="estimate-ux9"></a>[UX9](m7-plan.md#pkg-ux9) | Q | 6.5 | 0.0 | 0.0 | 6.5 | 0.0 | [6.5](m7-delivery.md#job-ux9) | B30 | 14.0 | — |
| <a id="estimate-ux10"></a>[UX10](m7-plan.md#pkg-ux10) | R | 5.5 | 0.0 | 0.0 | 5.5 | 0.0 | [5.5](m7-delivery.md#job-ux10) | B26 | 16.5 | — |
| <a id="estimate-ux11"></a>[UX11](m7-plan.md#pkg-ux11) | R | 4.5 | 0.0 | 0.0 | 4.5 | 0.0 | [4.5](m7-delivery.md#job-ux11) | B29 | 0.0 | — |
| <a id="estimate-ux12"></a>[UX12](m7-plan.md#pkg-ux12) | Q | 6.0 | 2.5 | 2.5 | [11.0](m7-integration.md#work-ux12) | 0.0 | [11.0](m7-delivery.md#job-ux12) | B28 | 5.5 | Invalidate acoustic rows and resolve ambiguous routes before publishing ramps, then compare all 255 ranges and test rapid reversals on devices. |
| **Track UX** | — | 57.5 | 23.5 | 19.0 | 100.0 | 0.0 | 100.0 | — | — | — |

### [Track ED](m7-plan.md#track-ed)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-ed12"></a>[ED12](m7-plan.md#pkg-ed12) | A | 6.5 | 0.5 | 1.5 | [8.5](m7-integration.md#work-ed12) | 0.0 | [8.5](m7-delivery.md#job-ed12) | A07 | 11.0 | Guard optional code generation and compare both Luau modes on shipping toolchains while checking interpreter use and replay isolation. |
| <a id="estimate-ed13"></a>[ED13](m7-plan.md#pkg-ed13) | A | 3.0 | 1.0 | 1.5 | [5.5](m7-integration.md#work-ed13) | 0.0 | [5.5](m7-delivery.md#job-ed13) | A08 | 14.0 | Extend retail pack checks to private studies and hidden tables, then inspect linked outputs and verify authorized refusal and silence. |
| <a id="estimate-ed14"></a>[ED14](m7-plan.md#pkg-ed14) | A | 3.0 | 1.5 | 3.5 | [8.0](m7-integration.md#work-ed14) | 0.0 | [8.0](m7-delivery.md#job-ed14) | A07 | 11.5 | Pin archive and backend expectations separately, then rerun revision crossings, Windows binaries, Metal recaptures and clean extraction checks. |
| <a id="estimate-ed0"></a>[ED0](m7-plan.md#pkg-ed0) | L | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-ed0) | B25 | 10.5 | — |
| <a id="estimate-ed1"></a>[ED1](m7-plan.md#pkg-ed1) | L | 3.5 | 1.5 | 1.0 | [6.0](m7-integration.md#work-ed1) | 0.0 | [6.0](m7-delivery.md#job-ed1) | B25 | 30.5 | Reconstruct prefab overrides from shared journal images and compare interrupted cross-cell edits, component removal and reload against clean compilation. |
| <a id="estimate-ed2"></a>[ED2](m7-plan.md#pkg-ed2) | L | 6.5 | 4.5 | 2.5 | [13.5](m7-integration.md#work-ed2) | 0.5 | [14.0](m7-delivery.md#job-ed2) | B25 + B26 | 0.0 | Add isolated preview branches, revision-bound acceptance and resumable journal repair, then stress redo preservation, stale approvals and allocation limits. |
| <a id="estimate-ed3"></a>[ED3](m7-plan.md#pkg-ed3) | L | 9.0 | 4.0 | 3.5 | [16.5](m7-integration.md#work-ed3) | 0.0 | [16.5](m7-delivery.md#job-ed3) | B25 | 0.0 | Publish pinned LiveLink leaves and connect ST2 shard updates, then verify retained readers, boundary splits and both migration paths across 50 zones. |
| <a id="estimate-ed4"></a>[ED4](m7-plan.md#pkg-ed4) | L | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-ed4) | 0.0 | [5.0](m7-delivery.md#job-ed4) | B28 | 7.0 | Snapshot published spans privately and race rollover against serial capture to exclude incomplete intervals and isolate capture overhead. |
| <a id="estimate-ed5"></a>[ED5](m7-plan.md#pkg-ed5) | L | 6.5 | 0.5 | 2.0 | [9.0](m7-integration.md#work-ed5) | 0.0 | [9.0](m7-delivery.md#job-ed5) | B26 | 32.0 | Record depth and lattice costs during tier reruns and verify override lifetimes, median press coverage and matched foliage weather. |
| <a id="estimate-ed6"></a>[ED6](m7-plan.md#pkg-ed6) | L | 3.0 | 1.0 | 2.5 | [6.5](m7-integration.md#work-ed6) | 0.0 | [6.5](m7-delivery.md#job-ed6) | B28 | 32.0 | Exercise ED2 repair across all precommit and postcommit mixtures and add graph checks for deliberate decline under remapping and revocation. |
| <a id="estimate-ed7"></a>[ED7](m7-plan.md#pkg-ed7) | Q | 5.0 | 6.0 | 3.0 | [14.0](m7-integration.md#work-ed7) | 0.5 | [14.5](m7-delivery.md#job-ed7) | B25 + B26 | 0.0 | Reconstruct private replay witnesses, verify minimal repairs across uncertain subsets and test export isolation, flood outcomes and offline work lookups. |
| **Track ED** | — | 49.5 | 21.5 | 22.0 | 93.0 | 1.0 | 94.0 | — | — | — |

### [Track CG](m7-plan.md#track-cg)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-cg0"></a>[CG0](m7-plan.md#pkg-cg0) | M | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-cg0) | B12 | 0.5 | — |
| <a id="estimate-cg1"></a>[CG1](m7-plan.md#pkg-cg1) | M | 3.0 | 2.0 | 1.5 | [6.5](m7-integration.md#work-cg1) | 0.0 | [6.5](m7-delivery.md#job-cg1) | B23 | 44.0 | Validate compact ranks and sort inverted priorities with full arbitration fallback, then compare shuffled grants and denials against scalar order. |
| <a id="estimate-cg2"></a>[CG2](m7-plan.md#pkg-cg2) | M | 6.5 | 4.5 | 2.5 | [13.5](m7-integration.md#work-cg2) | 0.0 | [13.5](m7-delivery.md#job-cg2) | B21 | 9.5 | Reopen competitive utility scores, revalidate cached plans and implement bounded repairs, then check expansion limits, tie ordering and both shade sequences. |
| <a id="estimate-cg3"></a>[CG3](m7-plan.md#pkg-cg3) | M | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-cg3) | B19 | 39.0 | — |
| <a id="estimate-cg4"></a>[CG4](m7-plan.md#pkg-cg4) | M | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-cg4) | B18 | 9.5 | — |
| <a id="estimate-cg5"></a>[CG5](m7-plan.md#pkg-cg5) | M | 7.0 | 0.0 | 0.0 | 7.0 | 0.0 | [7.0](m7-delivery.md#job-cg5) | B22 | 44.0 | — |
| <a id="estimate-cg6"></a>[CG6](m7-plan.md#pkg-cg6) | M | 3.5 | 1.0 | 1.0 | [5.5](m7-integration.md#work-cg6) | 0.0 | [5.5](m7-delivery.md#job-cg6) | B10 | 27.0 | Require refreshed utility scores before blending and verify a previously masked winner against exhaustive selection on both architectures. |
| <a id="estimate-cg7"></a>[CG7](m7-plan.md#pkg-cg7) | M | 3.0 | 0.5 | 2.0 | [5.5](m7-integration.md#work-cg7) | 0.0 | [5.5](m7-delivery.md#job-cg7) | B16 | 76.0 | Connect existing utility, planning and shade controls to integrated replay and verify both maker orders under changing supplies and appointments. |
| **Track CG** | — | 29.5 | 8.0 | 7.0 | 44.5 | 0.0 | 44.5 | — | — | — |

### [Track CC](m7-plan.md#track-cc)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-cc0"></a>[CC0](m7-plan.md#pkg-cc0) | N | 0.5 | 0.5 | 1.0 | [2.0](m7-integration.md#work-cc0) | 0.0 | [2.0](m7-delivery.md#job-cc0) | B08 | 4.0 | Gate slot reuse on legacy retirement and trace lattice, upload and surviving window references through their final fences. |
| <a id="estimate-cc1"></a>[CC1](m7-plan.md#pkg-cc1) | N | 3.5 | 1.5 | 1.0 | [6.0](m7-integration.md#work-cc1) | 0.0 | [6.0](m7-delivery.md#job-cc1) | B22 | 31.5 | Validate DNA deltas against the base revision and compare full-record recovery across 64 actors with missing bases and oversized edits. |
| <a id="estimate-cc2"></a>[CC2](m7-plan.md#pkg-cc2) | N | 7.0 | 2.5 | 2.0 | [11.5](m7-integration.md#work-cc2) | 0.0 | [11.5](m7-delivery.md#job-cc2) | B20 | 31.5 | Publish appearance facts independently of visual swaps and verify five consumers across both journal modes, culling and delayed uploads. |
| <a id="estimate-cc3"></a>[CC3](m7-plan.md#pkg-cc3) | N | 3.0 | 2.5 | 1.5 | [7.0](m7-integration.md#work-cc3) | 0.0 | [7.0](m7-delivery.md#job-cc3) | B16 | 41.5 | Bind existing grip and gaze checks to body revisions and verify wrist rejection, individual eye spacing and narrow occlusion. |
| <a id="estimate-cc4"></a>[CC4](m7-plan.md#pkg-cc4) | N | 6.5 | 0.0 | 0.0 | 6.5 | 0.0 | [6.5](m7-delivery.md#job-cc4) | B23 | 52.0 | — |
| <a id="estimate-cc5"></a>[CC5](m7-plan.md#pkg-cc5) | N | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-cc5) | B18 | 39.0 | — |
| <a id="estimate-cc6"></a>[CC6](m7-plan.md#pkg-cc6) | N | 3.0 | 0.5 | 2.0 | [5.5](m7-integration.md#work-cc6) | 0.0 | [5.5](m7-delivery.md#job-cc6) | B10 | 80.5 | Join body and garment revisions in the existing swap runs and verify custody timing, pupil visibility and refitted skin clearance. |
| **Track CC** | — | 26.5 | 7.5 | 7.5 | 41.5 | 0.0 | 41.5 | — | — | — |

### [Track SO](m7-plan.md#track-so)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-so0"></a>[SO0](m7-plan.md#pkg-so0) | O | 0.5 | 0.0 | 0.0 | 0.5 | 0.0 | [0.5](m7-delivery.md#job-so0) | B12 | 0.5 | — |
| <a id="estimate-so1"></a>[SO1](m7-plan.md#pkg-so1) | O | 3.0 | 4.0 | 2.0 | [9.0](m7-integration.md#work-so1) | 0.5 | [9.5](m7-delivery.md#job-so1) | B17 + B18 | 0.5 | Track reversible support per witness and reader, then check duplicate deliveries, withdrawal across the 64-key boundary and donor anonymity. |
| <a id="estimate-so2"></a>[SO2](m7-plan.md#pkg-so2) | O | 3.0 | 3.5 | 2.0 | [8.5](m7-integration.md#work-so2) | 0.5 | [9.0](m7-delivery.md#job-so2) | B19 + B20 | 1.0 | Maintain chunk indexes through eviction and rebasing, batch authorized queries and compare winners with scalar recall through 100,000 writes. |
| <a id="estimate-so3"></a>[SO3](m7-plan.md#pkg-so3) | O | 6.5 | 3.5 | 2.0 | [12.0](m7-integration.md#work-so3) | 0.0 | [12.0](m7-delivery.md#job-so3) | B21 | 30.5 | Extend rule evaluation and paired fitting commits, then replay every fitting history with reversed senders and withdrawn evidence. |
| <a id="estimate-so4"></a>[SO4](m7-plan.md#pkg-so4) | O | 7.0 | 4.0 | 2.5 | [13.5](m7-integration.md#work-so4) | 0.0 | [13.5](m7-delivery.md#job-so4) | B20 | 28.5 | Recheck directed access and cumulative disclosure for each audience, including paired transcripts where even refusing a question reveals protected information. |
| <a id="estimate-so5"></a>[SO5](m7-plan.md#pkg-so5) | O | 3.0 | 2.5 | 1.5 | [7.0](m7-integration.md#work-so5) | 0.0 | [7.0](m7-delivery.md#job-so5) | B14 | 43.5 | Freeze venue membership before merging rumor pulses and compare each delivery and callback against individual rounds interrupted by withdrawals. |
| <a id="estimate-so6"></a>[SO6](m7-plan.md#pkg-so6) | O | 3.0 | 1.0 | 1.0 | [5.0](m7-integration.md#work-so6) | 0.0 | [5.0](m7-delivery.md#job-so6) | B18 | 12.0 | Invalidate pending consent and observations when actors change, then resume interrupted transfers under a successor or changed audience. |
| <a id="estimate-so7"></a>[SO7](m7-plan.md#pkg-so7) | O | 3.0 | 1.0 | 3.0 | [7.0](m7-integration.md#work-so7) | 0.0 | [7.0](m7-delivery.md#job-so7) | B14 | 19.5 | Connect independent audience histories to acceptance replay and verify recall quality, disclosure isolation and all 4,096 workshop combinations across scheduled builds. |
| **Track SO** | — | 29.0 | 19.5 | 14.0 | 62.5 | 1.0 | 63.5 | — | — | — |

### [Track WS](m7-plan.md#track-ws)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-ws0"></a>[WS0](m7-plan.md#pkg-ws0) | P | 0.5 | 1.5 | 1.0 | [3.0](m7-integration.md#work-ws0) | 0.0 | [3.0](m7-delivery.md#job-ws0) | B12 | 5.0 | Trial occupation ranks for new bookings, compare batched lookups with existing readers and reject scans one evaluation short. |
| <a id="estimate-ws1"></a>[WS1](m7-plan.md#pkg-ws1) | P | 6.5 | 6.5 | 3.5 | [16.5](m7-integration.md#work-ws1) | 0.0 | [16.5](m7-delivery.md#job-ws1) | B17 | 0.5 | Integrate deadline ordering, ticket splits, persistent needs and private resident rebuilds, then check grouped service against individual decisions through rollover and exhaustion. |
| <a id="estimate-ws2"></a>[WS2](m7-plan.md#pkg-ws2) | P | 4.0 | 3.5 | 2.5 | [10.0](m7-integration.md#work-ws2) | 0.0 | [10.0](m7-delivery.md#job-ws2) | B09 | 0.0 | Extend interrupted searches to wider costs, validate shared quay routes against independent solves and check joint moves under delayed reports. |
| <a id="estimate-ws3"></a>[WS3](m7-plan.md#pkg-ws3) | P | 3.5 | 4.0 | 2.0 | [9.5](m7-integration.md#work-ws3) | 0.5 | [10.0](m7-delivery.md#job-ws3) | B11 + B08 | 0.5 | Reconstruct each scheduled nonresident, stage transfers under both maps and check reverse replay and age lookup after mask replacement. |
| <a id="estimate-ws4"></a>[WS4](m7-plan.md#pkg-ws4) | P | 3.0 | 2.0 | 3.5 | [8.5](m7-integration.md#work-ws4) | 0.0 | [8.5](m7-delivery.md#job-ws4) | B09 | 33.5 | Link four visit histories to individual tickets and compare both forty-year continuations with scalar decisions and committed bytes across worker counts. |
| **Track WS** | — | 17.5 | 17.5 | 12.5 | 47.5 | 0.5 | 48.0 | — | — | — |

### [Track WK](m7-plan.md#track-wk)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-wk0"></a>[WK0](m7-plan.md#pkg-wk0) | Q | 6.5 | 7.5 | 4.0 | [18.0](m7-integration.md#work-wk0) | 1.0 | [19.0](m7-delivery.md#job-wk0) | B09 + B10 + B11 | 0.0 | Integrate rate barriers, independent reservations, guest recovery, private undo and sparse replay, then compare failure paths with fresh guests and synchronous replay. |
| **Track WK** | — | 6.5 | 7.5 | 4.0 | 18.0 | 1.0 | 19.0 | — | — | — |

### [Track FD](m7-plan.md#track-fd)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-fd0"></a>[FD0](m7-plan.md#pkg-fd0) | Q | 3.0 | 1.0 | 1.5 | [5.5](m7-integration.md#work-fd0) | 0.0 | [5.5](m7-delivery.md#job-fd0) | B19 | 24.0 | Fence overlapping scratch and publication lifetimes, then measure the complete slot schedule under simultaneous reaction spill and impulse masks. |
| <a id="estimate-fd1"></a>[FD1](m7-plan.md#pkg-fd1) | Q | 5.0 | 3.0 | 2.0 | [10.0](m7-integration.md#work-fd1) | 0.0 | [10.0](m7-delivery.md#job-fd1) | B21 | 18.0 | Select tiles from opening samples, constrain the two-wind shortcut and compare mass and signed flux with dense traversal through saturation. |
| <a id="estimate-fd2"></a>[FD2](m7-plan.md#pkg-fd2) | Q | 6.5 | 3.5 | 2.0 | [12.0](m7-integration.md#work-fd2) | 0.0 | [12.0](m7-delivery.md#job-fd2) | B19 | 24.0 | Separate due cells from occupancy, extend wake propagation across brick boundaries and compare stale coverage recovery against direct physics queries. |
| <a id="estimate-fd3"></a>[FD3](m7-plan.md#pkg-fd3) | Q | 6.0 | 0.0 | 0.0 | 6.0 | 0.0 | [6.0](m7-delivery.md#job-fd3) | B23 | 28.0 | — |
| <a id="estimate-fd4"></a>[FD4](m7-plan.md#pkg-fd4) | Q | 5.5 | 1.0 | 1.0 | [7.5](m7-integration.md#work-fd4) | 0.0 | [7.5](m7-delivery.md#job-fd4) | B21 | 24.0 | Consume HI7’s ordered impulses independently of visual selection and verify collision and route updates through slot reuse and rebasing. |
| <a id="estimate-fd5"></a>[FD5](m7-plan.md#pkg-fd5) | R | 4.0 | 0.0 | 0.0 | 4.0 | 0.0 | [4.0](m7-delivery.md#job-fd5) | B17 | 26.5 | — |
| <a id="estimate-fd6"></a>[FD6](m7-plan.md#pkg-fd6) | Q | 3.5 | 2.0 | 2.5 | [8.0](m7-integration.md#work-fd6) | 0.0 | [8.0](m7-delivery.md#job-fd6) | B16 | 73.5 | Trace forecast bounds backward, then rerun sight and impulse checks with changed gusts, partial masks and the live HI7 provider. |
| **Track FD** | — | 33.5 | 10.5 | 9.0 | 53.0 | 0.0 | 53.0 | — | — | — |

### [Track OB](m7-plan.md#track-ob)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-ob0"></a>[OB0](m7-plan.md#pkg-ob0) | Q | 3.0 | 1.5 | 1.5 | [6.0](m7-integration.md#work-ob0) | 0.0 | [6.0](m7-delivery.md#job-ob0) | B20 | 19.5 | Define packed storage and quote terms, reserve trading scratch separately and compare both sides of a 255-order margin with sorted fills. |
| <a id="estimate-ob1"></a>[OB1](m7-plan.md#pkg-ob1) | Q | 7.0 | 4.0 | 2.5 | [13.5](m7-integration.md#work-ob1) | 0.0 | [13.5](m7-delivery.md#job-ob1) | B20 | 19.5 | Implement bounded relocation and private rebuilds, check clustered refusals against full keys and compare offline expiry with literal queues. |
| <a id="estimate-ob2"></a>[OB2](m7-plan.md#pkg-ob2) | Q | 6.0 | 0.0 | 0.0 | 6.0 | 0.0 | [6.0](m7-delivery.md#job-ob2) | B17 | 21.5 | — |
| <a id="estimate-ob3"></a>[OB3](m7-plan.md#pkg-ob3) | R | 4.5 | 1.0 | 1.0 | [6.5](m7-integration.md#work-ob3) | 0.0 | [6.5](m7-delivery.md#job-ob3) | B21 | 48.5 | Stage material debits as one recipe commit and verify both cutting orders preserve remaining supplies after cancellation and reload. |
| <a id="estimate-ob4"></a>[OB4](m7-plan.md#pkg-ob4) | Q | 5.5 | 5.0 | 3.0 | [13.5](m7-integration.md#work-ob4) | 0.0 | [13.5](m7-delivery.md#job-ob4) | B18 | 8.0 | Revalidate route rankings, allocate marginal fills and commit goods with fees and receipts, checking retries and conservation across interleaved payers. |
| <a id="estimate-ob5"></a>[OB5](m7-plan.md#pkg-ob5) | R | 5.0 | 0.0 | 0.0 | 5.0 | 0.0 | [5.0](m7-delivery.md#job-ob5) | B09 | 0.0 | — |
| <a id="estimate-ob6"></a>[OB6](m7-plan.md#pkg-ob6) | R | 3.5 | 2.5 | 2.5 | [8.5](m7-integration.md#work-ob6) | 0.0 | [8.5](m7-delivery.md#job-ob6) | B15 | 36.0 | Restore reservations, ledger and retry state together, then compare future refusals and verify a restored ferry award charges exactly once. |
| **Track OB** | — | 34.5 | 14.0 | 10.5 | 59.0 | 0.0 | 59.0 | — | — | — |

### [Track BS](m7-plan.md#track-bs)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-bs0"></a>[BS0](m7-plan.md#pkg-bs0) | R | 4.0 | 1.5 | 1.0 | [6.5](m7-integration.md#work-bs0) | 0.0 | [6.5](m7-delivery.md#job-bs0) | B24 | 17.5 | Validate cooked growth profiles and pin both census banks through publication, testing invalid folds and overlapping readers before replacement. |
| <a id="estimate-bs1"></a>[BS1](m7-plan.md#pkg-bs1) | R | 6.5 | 4.5 | 2.5 | [13.5](m7-integration.md#work-bs1) | 0.0 | [13.5](m7-delivery.md#job-bs1) | B13 | 21.0 | Integrate separate stage floors, rotating source allocations and synchronized migration rounds, then compare blocked chains and stocking with a sorted sweep. |
| <a id="estimate-bs2"></a>[BS2](m7-plan.md#pkg-bs2) | R | 11.5 | 4.0 | 3.0 | [18.5](m7-integration.md#work-bs2) | 0.0 | [18.5](m7-delivery.md#job-bs2) | B24 | 17.5 | Compare two sparse meshing paths against dense geometry and reconstruct neighboring quads for exhaustive boundary contact and halo checks. |
| <a id="estimate-bs3"></a>[BS3](m7-plan.md#pkg-bs3) | S | 11.5 | 0.0 | 0.0 | 11.5 | 0.0 | [11.5](m7-delivery.md#job-bs3) | B12 | 40.5 | — |
| <a id="estimate-bs4"></a>[BS4](m7-plan.md#pkg-bs4) | R | 8.0 | 0.0 | 0.0 | 8.0 | 0.0 | [8.0](m7-delivery.md#job-bs4) | B10 | 13.5 | — |
| <a id="estimate-bs5"></a>[BS5](m7-plan.md#pkg-bs5) | R | 7.0 | 0.0 | 0.0 | 7.0 | 0.0 | [7.0](m7-delivery.md#job-bs5) | B15 | 30.5 | — |
| <a id="estimate-bs6"></a>[BS6](m7-plan.md#pkg-bs6) | R | 4.0 | 1.5 | 2.5 | [8.0](m7-integration.md#work-bs6) | 0.0 | [8.0](m7-delivery.md#job-bs6) | B19 | 34.5 | Connect phased census publication to restore and flock updates, then test torn generations, migration ties and orchard order across scheduled builds. |
| **Track BS** | — | 52.5 | 11.5 | 9.0 | 73.0 | 0.0 | 73.0 | — | — | — |

### [Track PL](m7-plan.md#track-pl)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-pl0"></a>[PL0](m7-plan.md#pkg-pl0) | Q | 2.5 | 0.0 | 0.0 | 2.5 | 0.0 | [2.5](m7-delivery.md#job-pl0) | B18 | 25.5 | — |
| <a id="estimate-pl1"></a>[PL1](m7-plan.md#pkg-pl1) | Q | 6.0 | 2.0 | 1.5 | [9.5](m7-integration.md#work-pl1) | 0.0 | [9.5](m7-delivery.md#job-pl1) | B19 | 9.5 | Derive offers from settled freight and crew records, then replay alternate visits, shortfalls and retries against the same close. |
| <a id="estimate-pl2"></a>[PL2](m7-plan.md#pkg-pl2) | R | 4.0 | 2.5 | 1.5 | [8.0](m7-integration.md#work-pl2) | 0.0 | [8.0](m7-delivery.md#job-pl2) | B17 | 1.0 | Evaluate five law tiers at both dates and test reversed duties, unrelated stays and disputed jurisdiction. |
| <a id="estimate-pl3"></a>[PL3](m7-plan.md#pkg-pl3) | R | 4.0 | 3.5 | 2.5 | [10.0](m7-integration.md#work-pl3) | 0.0 | [10.0](m7-delivery.md#job-pl3) | B23 | 10.5 | Separate filing and service checks against live evidence, then compare all 6,144 enforcement outcomes and challenge unavailable or retracted roots. |
| <a id="estimate-pl4"></a>[PL4](m7-plan.md#pkg-pl4) | R | 5.5 | 5.0 | 3.0 | [13.5](m7-integration.md#work-pl4) | 0.0 | [13.5](m7-delivery.md#job-pl4) | B20 | 17.0 | Add demolition preflight, safe seed arithmetic and joint ford proxy selection, then verify all masks under occlusion and stale releases. |
| <a id="estimate-pl5"></a>[PL5](m7-plan.md#pkg-pl5) | R | 2.5 | 1.0 | 2.5 | [6.0](m7-integration.md#work-pl5) | 0.0 | [6.0](m7-delivery.md#job-pl5) | B11 | 22.0 | Replay live warrants after court transfers and verify recognition and access separately when water levels return to earlier values. |
| **Track PL** | — | 24.5 | 14.0 | 11.0 | 49.5 | 0.0 | 49.5 | — | — | — |

### [Track PR](m7-plan.md#track-pr)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-pr0"></a>[PR0](m7-plan.md#pkg-pr0) | Q | 2.0 | 0.0 | 0.0 | 2.0 | 0.0 | [2.0](m7-delivery.md#job-pr0) | B23 | 18.0 | — |
| <a id="estimate-pr1"></a>[PR1](m7-plan.md#pkg-pr1) | Q | 5.0 | 2.5 | 2.0 | [9.5](m7-integration.md#work-pr1) | 0.0 | [9.5](m7-delivery.md#job-pr1) | B23 | 18.0 | Separate releasable predictions from demonstrated skill and replay compatible report histories, disclosure through silence and charges for refused lessons. |
| <a id="estimate-pr2"></a>[PR2](m7-plan.md#pkg-pr2) | R | 5.5 | 1.5 | 1.0 | [8.0](m7-integration.md#work-pr2) | 0.0 | [8.0](m7-delivery.md#job-pr2) | B08 | 0.0 | Group rules over one opening snapshot and compare ties and conflicting consequences with the ordered fallback. |
| <a id="estimate-pr3"></a>[PR3](m7-plan.md#pkg-pr3) | Q | 3.0 | 3.0 | 1.5 | [7.5](m7-integration.md#work-pr3) | 0.0 | [7.5](m7-delivery.md#job-pr3) | B12 | 7.0 | Reserve recruitment capacity atomically and split apprenticeship runs at attendance changes, testing stale sheets, conflicting offers and retained youth restrictions. |
| <a id="estimate-pr4"></a>[PR4](m7-plan.md#pkg-pr4) | Q | 2.0 | 1.0 | 1.0 | [4.0](m7-integration.md#work-pr4) | 0.0 | [4.0](m7-delivery.md#job-pr4) | B08 | 18.0 | Guard batched recovery at phase changes and compare skips against existing scalar timers at ties and saturation. |
| <a id="estimate-pr5"></a>[PR5](m7-plan.md#pkg-pr5) | R | 2.0 | 2.0 | 2.0 | [6.0](m7-integration.md#work-pr5) | 0.0 | [6.0](m7-delivery.md#job-pr5) | B10 | 42.0 | Reserve surveyors before matching volunteers, recompute assignments after withdrawals and compare live recruitment against exhaustive small duty boards. |
| **Track PR** | — | 19.5 | 10.0 | 7.5 | 37.0 | 0.0 | 37.0 | — | — | — |

### [Track IM](m7-plan.md#track-im)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-im0"></a>[IM0](m7-plan.md#pkg-im0) | Q | 3.0 | 0.0 | 0.0 | 3.0 | 0.0 | [3.0](m7-delivery.md#job-im0) | B22 | 13.5 | — |
| <a id="estimate-im1"></a>[IM1](m7-plan.md#pkg-im1) | Q | 4.5 | 0.0 | 0.0 | 4.5 | 0.0 | [4.5](m7-delivery.md#job-im1) | B09 | 11.0 | — |
| <a id="estimate-im2"></a>[IM2](m7-plan.md#pkg-im2) | Q | 6.5 | 4.0 | 2.5 | [13.0](m7-integration.md#work-im2) | 0.0 | [13.0](m7-delivery.md#job-im2) | B13 | 7.0 | Bound culture diffusion storage, reserve rumor evidence atomically and test distant edges, audience limits and revoked recall permissions. |
| <a id="estimate-im3"></a>[IM3](m7-plan.md#pkg-im3) | R | 5.5 | 2.0 | 1.5 | [9.0](m7-integration.md#work-im3) | 0.0 | [9.0](m7-delivery.md#job-im3) | B24 | 15.5 | Enforce pin limits during ring compaction and compare restored dates and counts after tied observations, withdrawal and saturation. |
| <a id="estimate-im4"></a>[IM4](m7-plan.md#pkg-im4) | R | 7.0 | 5.0 | 3.0 | [15.0](m7-integration.md#work-im4) | 0.0 | [15.0](m7-delivery.md#job-im4) | B13 | 0.0 | Bound signed price jumps and phase-aware cycle detection by external events, then replay interrupted walks, tied deadlines and exhausted quotas. |
| <a id="estimate-im5"></a>[IM5](m7-plan.md#pkg-im5) | Q | 5.0 | 4.5 | 2.5 | [12.0](m7-integration.md#work-im5) | 0.0 | [12.0](m7-delivery.md#job-im5) | B22 | 32.0 | Implement ordered age transfers with reversible shifts and compare every birth and overflow binding against ordinary rollback through ten exchanges. |
| <a id="estimate-im6"></a>[IM6](m7-plan.md#pkg-im6) | R | 3.5 | 1.5 | 3.0 | [8.0](m7-integration.md#work-im6) | 0.0 | [8.0](m7-delivery.md#job-im6) | B10 | 32.5 | Check overflow reservations and recovery at verified boundaries, then compare live skip traces across disclosures, promotions, birthdays and seasonal cuts. |
| **Track IM** | — | 35.0 | 17.0 | 12.5 | 64.5 | 0.0 | 64.5 | — | — | — |

### [Track MD](m7-plan.md#track-md)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-md0"></a>[MD0](m7-plan.md#pkg-md0) | S | 2.5 | 1.5 | 2.0 | [6.0](m7-integration.md#work-md0) | 0.0 | [6.0](m7-delivery.md#job-md0) | B21 | 57.0 | Add roster admission and capability checks, then measure overlapping loads and retained memory separately while testing prohibited guest operations. |
| <a id="estimate-md1"></a>[MD1](m7-plan.md#pkg-md1) | S | 7.5 | 5.0 | 3.0 | [15.5](m7-integration.md#work-md1) | 0.0 | [15.5](m7-delivery.md#job-md1) | B12 | 30.5 | Revalidate dispatch authority and fuel, restore warm guest state selectively and compare failed calls and boundary writes against fresh instances. |
| <a id="estimate-md2"></a>[MD2](m7-plan.md#pkg-md2) | S | 4.5 | 0.0 | 0.0 | 4.5 | 0.0 | [4.5](m7-delivery.md#job-md2) | B17 | 44.5 | — |
| <a id="estimate-md3"></a>[MD3](m7-plan.md#pkg-md3) | S | 4.5 | 4.5 | 3.0 | [12.0](m7-integration.md#work-md3) | 0.0 | [12.0](m7-delivery.md#job-md3) | B11 | 43.0 | Integrate dated rebases, quarter barriers and ordered frame output, then compare saved bytes across architectures and worker counts on adverse histories. |
| <a id="estimate-md4"></a>[MD4](m7-plan.md#pkg-md4) | S | 5.5 | 3.0 | 2.0 | [10.5](m7-integration.md#work-md4) | 0.0 | [10.5](m7-delivery.md#job-md4) | B09 | 3.0 | Connect versioned edits to drainage repair and export, then check full rebuilds, distant ties, retained tickets and founder ages after reopening. |
| **Track MD** | — | 24.5 | 14.0 | 10.0 | 48.5 | 0.0 | 48.5 | — | — | — |

### [Track GK](m7-plan.md#track-gk)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-gk0"></a>[GK0](m7-plan.md#pkg-gk0) | Q | 5.5 | 0.0 | 0.0 | 5.5 | 0.5 | [6.0](m7-delivery.md#job-gk0) | B08 + B09 | 0.0 | — |
| **Track GK** | — | 5.5 | 0.0 | 0.0 | 5.5 | 0.5 | 6.0 | — | — | — |

### [Track SL](m7-plan.md#track-sl)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-sl0"></a>[SL0](m7-plan.md#pkg-sl0) | Q | 2.5 | 1.0 | 1.5 | [5.0](m7-integration.md#work-sl0) | 0.0 | [5.0](m7-delivery.md#job-sl0) | B21 | 22.0 | Define nomination and owner deadline boundaries, then compare wheel and heap costs including cancellations, tie scratch and nested stack. |
| <a id="estimate-sl1"></a>[SL1](m7-plan.md#pkg-sl1) | Q | 6.0 | 3.5 | 2.0 | [11.5](m7-integration.md#work-sl1) | 0.0 | [11.5](m7-delivery.md#job-sl1) | B22 | 17.0 | Project needs with residuals and validate voluntary replies and dispatch receipts, testing shift thresholds, preemption and expiry ties. |
| <a id="estimate-sl2"></a>[SL2](m7-plan.md#pkg-sl2) | Q | 6.0 | 5.0 | 3.0 | [14.0](m7-integration.md#work-sl2) | 0.0 | [14.0](m7-delivery.md#job-sl2) | B24 | 27.0 | Integrate wage deduplication and renewal preflight with stable wheel rebuilds, checking cancellation, the 32-bit boundary and tie ordering against literal cascades. |
| <a id="estimate-sl3"></a>[SL3](m7-plan.md#pkg-sl3) | R | 6.5 | 4.5 | 2.5 | [13.5](m7-integration.md#work-sl3) | 0.0 | [13.5](m7-delivery.md#job-sl3) | B08 | 14.0 | Wire staffing, fiscal rows and bench reservations into wage settlement, then compare withdrawn offers and long harvest forecasts with explicit stock. |
| <a id="estimate-sl4"></a>[SL4](m7-plan.md#pkg-sl4) | R | 6.0 | 1.5 | 1.0 | [8.5](m7-integration.md#work-sl4) | 0.0 | [8.5](m7-delivery.md#job-sl4) | B14 | 18.5 | Check witnessed role qualifications and daily availability, then replay freight dates after departure, refusal and wrong-role instruction. |
| <a id="estimate-sl5"></a>[SL5](m7-plan.md#pkg-sl5) | R | 5.0 | 0.0 | 0.0 | 5.0 | 0.0 | [5.0](m7-delivery.md#job-sl5) | B12 | 8.0 | — |
| <a id="estimate-sl6"></a>[SL6](m7-plan.md#pkg-sl6) | R | 4.0 | 1.5 | 1.0 | [6.5](m7-integration.md#work-sl6) | 0.0 | [6.5](m7-delivery.md#job-sl6) | B16 | 27.5 | Separate rest and washing from chair reservations and replay withdrawals before and after allocation without disturbing purchases or deadlines. |
| <a id="estimate-sl7"></a>[SL7](m7-plan.md#pkg-sl7) | R | 4.0 | 2.5 | 3.0 | [9.5](m7-integration.md#work-sl7) | 0.0 | [9.5](m7-delivery.md#job-sl7) | B10 | 14.0 | Reconcile committed receipts and carry basket reserves across succession, checking restored rent, standby refunds, failed returns and individual earnings. |
| **Track SL** | — | 40.0 | 19.5 | 14.0 | 73.5 | 0.0 | 73.5 | — | — | — |

### [Track GP](m7-plan.md#track-gp)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-gp0"></a>[GP0](m7-plan.md#pkg-gp0) | Q | 2.5 | 1.5 | 1.0 | [5.0](m7-integration.md#work-gp0) | 0.0 | [5.0](m7-delivery.md#job-gp0) | B21 | 22.0 | Bind reports and hearings to charter and revision, testing duplicate support, missing dates and disclosure across charters. |
| <a id="estimate-gp1"></a>[GP1](m7-plan.md#pkg-gp1) | R | 6.5 | 4.0 | 2.5 | [13.0](m7-integration.md#work-gp1) | 0.0 | [13.0](m7-delivery.md#job-gp1) | B12 | 6.0 | Connect public votes to installation holds and optimize eligible bylaws, testing dissent and expiry separately from exhaustive policy comparisons. |
| <a id="estimate-gp2"></a>[GP2](m7-plan.md#pkg-gp2) | R | 6.5 | 1.0 | 1.0 | [8.5](m7-integration.md#work-gp2) | 0.0 | [8.5](m7-delivery.md#job-gp2) | B13 | 18.5 | Run sparse propagation over fixed opening state in signed edge order and compare mandates under reversed inputs and threshold ties. |
| <a id="estimate-gp3"></a>[GP3](m7-plan.md#pkg-gp3) | R | 5.0 | 3.5 | 2.0 | [10.5](m7-integration.md#work-gp3) | 0.0 | [10.5](m7-delivery.md#job-gp3) | B11 | 24.0 | Separate capped goods and fee carries at commit, then verify requotes and compare witness coverage with literal matching across 64 loads. |
| <a id="estimate-gp4"></a>[GP4](m7-plan.md#pkg-gp4) | R | 5.0 | 0.0 | 0.0 | 5.0 | 0.0 | [5.0](m7-delivery.md#job-gp4) | B23 | 25.0 | — |
| <a id="estimate-gp5"></a>[GP5](m7-plan.md#pkg-gp5) | R | 5.5 | 1.0 | 1.0 | [7.5](m7-integration.md#work-gp5) | 0.0 | [7.5](m7-delivery.md#job-gp5) | B15 | 19.5 | Isolate private preferences during cascades and compare authorized observations and public declarations after a single threshold change. |
| <a id="estimate-gp6"></a>[GP6](m7-plan.md#pkg-gp6) | R | 5.0 | 1.5 | 3.0 | [9.5](m7-integration.md#work-gp6) | 0.0 | [9.5](m7-delivery.md#job-gp6) | B08 | 7.5 | Restrict staffing advice to public filings and replay council withdrawals, installer payments, 90 bakery orders and succession against independent records. |
| **Track GP** | — | 36.0 | 12.5 | 10.5 | 59.0 | 0.0 | 59.0 | — | — | — |

### [Track SC](m7-plan.md#track-sc)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-sc0"></a>[SC0](m7-plan.md#pkg-sc0) | Q | 2.5 | 1.0 | 1.5 | [5.0](m7-integration.md#work-sc0) | 0.0 | [5.0](m7-delivery.md#job-sc0) | B22 | 21.5 | Separate example writes from host authority, reject incompatible guests before grants and compare callback behavior across retained SDK versions. |
| <a id="estimate-sc1"></a>[SC1](m7-plan.md#pkg-sc1) | Q | 5.5 | 3.0 | 2.5 | [11.0](m7-integration.md#work-sc1) | 0.0 | [11.0](m7-delivery.md#job-sc1) | B22 | 49.5 | Filter hidden targets before indexing and bind both Luau readers to host clocks, then replay loss masks and overlapping relay retries. |
| <a id="estimate-sc2"></a>[SC2](m7-plan.md#pkg-sc2) | Q | 6.0 | 2.5 | 2.0 | [10.5](m7-integration.md#work-sc2) | 0.0 | [10.5](m7-delivery.md#job-sc2) | B18 | 18.0 | Validate merged focus, input origin and caption leases, then test protected dialogue and combined script effects through the shared compositor. |
| <a id="estimate-sc3"></a>[SC3](m7-plan.md#pkg-sc3) | R | 6.5 | 2.5 | 2.0 | [11.0](m7-integration.md#work-sc3) | 0.0 | [11.0](m7-delivery.md#job-sc3) | B22 | 16.5 | Validate all district subjects before hunger writes and test stale batches, oversized co-op epochs and speech disclosure under muffled reception. |
| <a id="estimate-sc4"></a>[SC4](m7-plan.md#pkg-sc4) | S | 5.0 | 1.5 | 1.0 | [7.5](m7-integration.md#work-sc4) | 0.0 | [7.5](m7-delivery.md#job-sc4) | B26 | 30.5 | Resolve selections within viewer snapshots and test fresh handle checks after reordering, revocation and actor replacement in both hosts. |
| <a id="estimate-sc5"></a>[SC5](m7-plan.md#pkg-sc5) | S | 4.5 | 1.0 | 2.5 | [8.0](m7-integration.md#work-sc5) | 0.0 | [8.0](m7-delivery.md#job-sc5) | B17 | 0.0 | Split public and synthetic Gate 12 reporting and rerun live sandbox benchmarks with allocation tracking, refusal cases and mutation comparisons. |
| <a id="estimate-sc7"></a>[SC7](m7-plan.md#pkg-sc7) | R | 14.0 | 4.0 | 2.0 | [20.0](m7-integration.md#work-sc7) | 0.0 | [20.0](m7-delivery.md#job-sc7) | B20 | 57.0 | Extend existing verifier checks for operand ownership and weighted emissions, then compare ordered sparse reductions against dense results across masks and tails. |
| <a id="estimate-sc8"></a>[SC8](m7-plan.md#pkg-sc8) | R | 5.5 | 2.0 | 1.5 | [9.0](m7-integration.md#work-sc8) | 0.0 | [9.0](m7-delivery.md#job-sc8) | B20 | 57.0 | Fence citizen snapshots before reads and verify signed wealth comparisons, aliased buffers, expired leases and separate scratch and register charges. |
| <a id="estimate-sc9"></a>[SC9](m7-plan.md#pkg-sc9) | S | 7.5 | 4.0 | 2.5 | [14.0](m7-integration.md#work-sc9) | 0.0 | [14.0](m7-delivery.md#job-sc9) | B26 | 25.5 | Preflight district proposals and pack whole eligible chunks, then verify atomic overflow, command positions and fuel through reversed dispatch and rollback. |
| <a id="estimate-sc10"></a>[SC10](m7-plan.md#pkg-sc10) | S | 6.0 | 1.0 | 1.5 | [8.5](m7-integration.md#work-sc10) | 0.0 | [8.5](m7-delivery.md#job-sc10) | B18 | 25.5 | Extend existing cross-ISA runs with sparse cancellations and ordered commands, demoting mismatched objects before activation. |
| <a id="estimate-sc11"></a>[SC11](m7-plan.md#pkg-sc11) | S | 4.5 | 1.0 | 1.5 | [7.0](m7-integration.md#work-sc11) | 0.0 | [7.0](m7-delivery.md#job-sc11) | B19 | 27.0 | Route parallel effects through the shared display guard and compare alternating regions, register costs and mobile timing with serial execution. |
| **Track SC** | — | 67.5 | 23.5 | 20.5 | 111.5 | 0.0 | 111.5 | — | — | — |

### [Track CB](m7-plan.md#track-cb)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-cb0"></a>[CB0](m7-plan.md#pkg-cb0) | Q | 2.5 | 0.0 | 0.0 | 2.5 | 0.0 | [2.5](m7-delivery.md#job-cb0) | B26 | 41.5 | — |
| <a id="estimate-cb1"></a>[CB1](m7-plan.md#pkg-cb1) | Q | 5.5 | 1.5 | 1.5 | [8.5](m7-integration.md#work-cb1) | 0.0 | [8.5](m7-delivery.md#job-cb1) | B24 | 30.0 | Bind hit selection to the published scene revision and compare full-scan retries against near-tangent sweeps and reversed changed-cell queries. |
| <a id="estimate-cb2"></a>[CB2](m7-plan.md#pkg-cb2) | Q | 5.0 | 0.0 | 0.0 | 5.0 | 0.0 | [5.0](m7-delivery.md#job-cb2) | B19 | 30.0 | — |
| <a id="estimate-cb3"></a>[CB3](m7-plan.md#pkg-cb3) | R | 5.0 | 0.0 | 0.0 | 5.0 | 0.0 | [5.0](m7-delivery.md#job-cb3) | B21 | 30.0 | — |
| <a id="estimate-cb4"></a>[CB4](m7-plan.md#pkg-cb4) | Q | 3.5 | 0.0 | 0.0 | 3.5 | 0.0 | [3.5](m7-delivery.md#job-cb4) | B25 | 74.0 | — |
| <a id="estimate-cb5"></a>[CB5](m7-plan.md#pkg-cb5) | R | 4.5 | 0.0 | 0.0 | 4.5 | 0.0 | [4.5](m7-delivery.md#job-cb5) | B21 | 31.5 | — |
| <a id="estimate-cb6"></a>[CB6](m7-plan.md#pkg-cb6) | S | 4.5 | 1.0 | 1.5 | [7.0](m7-integration.md#work-cb6) | 0.0 | [7.0](m7-delivery.md#job-cb6) | B22 | 22.5 | Hold closed routes across tactical pause and verify promotion preserves steering phase and soldier counts through rewind on both floors. |
| **Track CB** | — | 30.5 | 2.5 | 3.0 | 36.0 | 0.0 | 36.0 | — | — | — |

### [Track BT](m7-plan.md#track-bt)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-bt1"></a>[BT1](m7-plan.md#pkg-bt1) | R | 6.0 | 2.0 | 1.5 | [9.5](m7-integration.md#work-bt1) | 0.0 | [9.5](m7-delivery.md#job-bt1) | B17 | 7.5 | Bind due steering packets to shared navigation fields, block closures during repair and compare both floors against fresh searches after rewind. |
| <a id="estimate-bt2"></a>[BT2](m7-plan.md#pkg-bt2) | S | 5.5 | 4.5 | 2.5 | [12.5](m7-integration.md#work-bt2) | 0.0 | [12.5](m7-delivery.md#job-bt2) | B17 | 0.0 | Extend dungeon proofs to sockets and timed returns, serialize Craft requests and retain per-tile propagation if grouped supports fail comparison. |
| <a id="estimate-bt3"></a>[BT3](m7-plan.md#pkg-bt3) | R | 3.5 | 0.0 | 0.0 | 3.5 | 0.0 | [3.5](m7-delivery.md#job-bt3) | B17 | 66.5 | — |
| <a id="estimate-bt4"></a>[BT4](m7-plan.md#pkg-bt4) | R | 4.0 | 0.5 | 1.5 | [6.0](m7-integration.md#work-bt4) | 0.0 | [6.0](m7-delivery.md#job-bt4) | B18 | 38.0 | Bind crafting callbacks to the shared floor owner and replay competing requests, late preparation and single publication through rewind. |
| **Track BT** | — | 19.0 | 7.0 | 5.5 | 31.5 | 0.0 | 31.5 | — | — | — |

### [Track NV](m7-plan.md#track-nv)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-nv0"></a>[NV0](m7-plan.md#pkg-nv0) | Q | 2.5 | 0.0 | 0.0 | 2.5 | 0.0 | [2.5](m7-delivery.md#job-nv0) | B18 | 26.5 | — |
| <a id="estimate-nv1"></a>[NV1](m7-plan.md#pkg-nv1) | R | 5.5 | 3.0 | 1.5 | [10.0](m7-integration.md#work-nv1) | 0.0 | [10.0](m7-delivery.md#job-nv1) | B17 | 1.0 | Check every reachable input against funded response and delivery time, then test interior gaps, voluntary Leave and the untimed route. |
| <a id="estimate-nv2"></a>[NV2](m7-plan.md#pkg-nv2) | R | 5.0 | 1.5 | 1.5 | [8.0](m7-integration.md#work-nv2) | 0.0 | [8.0](m7-delivery.md#job-nv2) | B17 | 0.0 | Gate delivery progress on understood recipient receipts and verify delayed, private and refused warnings preserve report origins without awarding progress. |
| <a id="estimate-nv3"></a>[NV3](m7-plan.md#pkg-nv3) | Q | 5.5 | 0.0 | 0.0 | 5.5 | 0.0 | [5.5](m7-delivery.md#job-nv3) | B19 | 33.5 | — |
| <a id="estimate-nv4"></a>[NV4](m7-plan.md#pkg-nv4) | R | 5.0 | 3.0 | 2.0 | [10.0](m7-integration.md#work-nv4) | 0.0 | [10.0](m7-delivery.md#job-nv4) | B23 | 33.5 | Resume acknowledged topics with fresh audience checks and compare dated proofs against independent search across recognition states and impossible histories. |
| <a id="estimate-nv5"></a>[NV5](m7-plan.md#pkg-nv5) | S | 4.0 | 0.5 | 3.0 | [7.5](m7-integration.md#work-nv5) | 0.0 | [7.5](m7-delivery.md#job-nv5) | B26 | 22.0 | Instrument reading and input separately, rerun schedule boundaries across device modes and verify both hosts discard withdrawn evidence after resumption. |
| **Track NV** | — | 27.5 | 8.0 | 8.0 | 43.5 | 0.0 | 43.5 | — | — | — |

### [Track CR](m7-plan.md#track-cr)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-cr0"></a>[CR0](m7-plan.md#pkg-cr0) | R | 3.5 | 1.0 | 1.5 | [6.0](m7-integration.md#work-cr0) | 0.0 | [6.0](m7-delivery.md#job-cr0) | B15 | 28.0 | Coordinate reader retirement with the release layout and verify pass bindings, pipeline counts and mobile bank limits across tiers. |
| <a id="estimate-cr1"></a>[CR1](m7-plan.md#pkg-cr1) | R | 7.5 | 3.0 | 2.0 | [12.5](m7-integration.md#work-cr1) | 0.0 | [12.5](m7-delivery.md#job-cr1) | B06 | 50.5 | Extend packed pose search to every required foot, audit source vectors and test wing resets, empty masks and species index costs. |
| <a id="estimate-cr2"></a>[CR2](m7-plan.md#pkg-cr2) | S | 7.5 | 4.0 | 2.5 | [14.0](m7-integration.md#work-cr2) | 0.0 | [14.0](m7-delivery.md#job-cr2) | B03 | 40.5 | Refine the inclined rein solver and ribbon subdivision, then verify dense chord accuracy, portal rotations and restored flight under drag. |
| <a id="estimate-cr3"></a>[CR3](m7-plan.md#pkg-cr3) | R | 5.0 | 5.5 | 3.0 | [13.5](m7-integration.md#work-cr3) | 0.0 | [13.5](m7-delivery.md#job-cr3) | B06 | 62.5 | Preflight swarm separation, restore proxy ownership and add the optional VAT cook and reader, checking clustered overload, exact anchors and legacy fallback. |
| <a id="estimate-cr4"></a>[CR4](m7-plan.md#pkg-cr4) | R | 5.0 | 1.5 | 1.5 | [8.0](m7-integration.md#work-cr4) | 0.0 | [8.0](m7-delivery.md#job-cr4) | B04 | 74.5 | Bind shared transparent and shadow layouts, retain scalar deformation and compare all sixty edge lengths and moving shadow coverage. |
| <a id="estimate-cr5"></a>[CR5](m7-plan.md#pkg-cr5) | S | 4.0 | 0.5 | 3.0 | [7.5](m7-integration.md#work-cr5) | 0.0 | [7.5](m7-delivery.md#job-cr5) | B06 | 36.0 | Separate timed controls from full output capture and rerun steering, dive recovery and optional bank decoding with cold uploads across tiers. |
| **Track CR** | — | 32.5 | 15.5 | 13.5 | 61.5 | 0.0 | 61.5 | — | — | — |

### [Track HI](m7-plan.md#track-hi)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-hi0"></a>[HI0](m7-plan.md#pkg-hi0) | Q | 4.0 | 2.0 | 1.5 | [7.5](m7-integration.md#work-hi0) | 0.0 | [7.5](m7-delivery.md#job-hi0) | B15 | 29.5 | Unify World bindings and reject incompatible asset layouts, then expand existing reflection checks across shader stages and legacy readers. |
| <a id="estimate-hi1"></a>[HI1](m7-plan.md#pkg-hi1) | R | 8.5 | 7.0 | 4.0 | [19.5](m7-integration.md#work-hi1) | 0.0 | [19.5](m7-delivery.md#job-hi1) | B07 | 61.5 | Integrate paired probe publication, ranked uploads and authorized wall lighting, then verify rounding, faint paths and shadow redraws against independent references. |
| <a id="estimate-hi2"></a>[HI2](m7-plan.md#pkg-hi2) | Q | 7.5 | 2.5 | 2.0 | [12.0](m7-integration.md#work-hi2) | 0.0 | [12.0](m7-delivery.md#job-hi2) | B11 | 9.0 | Bound temporal history and rework glare and bloom, then check saturated highlights, PQ routing and mobile traffic through the return pass. |
| <a id="estimate-hi3"></a>[HI3](m7-plan.md#pkg-hi3) | Q | 6.5 | 1.0 | 1.0 | [8.5](m7-integration.md#work-hi3) | 0.0 | [8.5](m7-delivery.md#job-hi3) | B03 | 56.5 | Key wave reuse by swimmer and phase, then test independent sampling and lens resets across crossings, cuts and restores. |
| <a id="estimate-hi4"></a>[HI4](m7-plan.md#pkg-hi4) | R | 5.5 | 3.5 | 2.5 | [11.5](m7-integration.md#work-hi4) | 0.0 | [11.5](m7-delivery.md#job-hi4) | B06 | 11.5 | Connect the new sky tables to both readers and compare diffuse response, silhouettes and device timings through cuts and resume. |
| <a id="estimate-hi5"></a>[HI5](m7-plan.md#pkg-hi5) | S | 7.0 | 3.0 | 2.0 | [12.0](m7-integration.md#work-hi5) | 0.0 | [12.0](m7-delivery.md#job-hi5) | B04 | 60.5 | Integrate bounded Rice decoding and row permutations, then verify scalar parity, reject truncated escapes and rerun bridge approaches with WL11. |
| <a id="estimate-hi6"></a>[HI6](m7-plan.md#pkg-hi6) | S | 5.5 | 0.5 | 1.5 | [7.5](m7-integration.md#work-hi6) | 0.0 | [7.5](m7-delivery.md#job-hi6) | B09 | 59.0 | Reset both histories together and extend the existing BI6 runs to check resume, storm hashes and unresolved device results. |
| <a id="estimate-hi7"></a>[HI7](m7-plan.md#pkg-hi7) | R | 5.5 | 3.5 | 2.0 | [11.0](m7-integration.md#work-hi7) | 0.0 | [11.0](m7-delivery.md#job-hi7) | B15 | 7.5 | Clip decal coverage and add ordered impulse scans with a scalar fallback, then compare edge cases, slot reuse and overflow bitwise. |
| <a id="estimate-hi8"></a>[HI8](m7-plan.md#pkg-hi8) | R | 7.5 | 2.0 | 1.5 | [11.0](m7-integration.md#work-hi8) | 0.0 | [11.0](m7-delivery.md#job-hi8) | B02 | 0.0 | Separate snow and cover projections and wire mobile page resets, then check rectangular refills and resource lifetimes against the existing snow baseline. |
| <a id="estimate-hi9"></a>[HI9](m7-plan.md#pkg-hi9) | S | 8.0 | 4.0 | 3.0 | [15.0](m7-integration.md#work-hi9) | 0.0 | [15.0](m7-delivery.md#job-hi9) | B05 | 56.5 | Rebuild occlusion masks and refit the checkerboard BVH, then isolate packing error and measure dense scenes against scalar tracing on target devices. |
| **Track HI** | — | 65.5 | 29.0 | 21.0 | 115.5 | 0.0 | 115.5 | — | — | — |

### [Track NW](m7-plan.md#track-nw)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-nw0"></a>[NW0](m7-plan.md#pkg-nw0) | Q | 3.0 | 1.5 | 1.5 | [6.0](m7-integration.md#work-nw0) | 0.0 | [6.0](m7-delivery.md#job-nw0) | B29 | 40.0 | Persist agreed delay changes across correction and sweep response deadlines for hidden credit gaps, expired grants and missing approvals. |
| <a id="estimate-nw1"></a>[NW1](m7-plan.md#pkg-nw1) | S | 6.5 | 1.5 | 1.0 | [9.0](m7-integration.md#work-nw1) | 0.0 | [9.0](m7-delivery.md#job-nw1) | B30 | 51.5 | Reserve receipt storage separately from undo and verify independent header, tick and byte exhaustion while confirmed controls continue draining. |
| <a id="estimate-nw2"></a>[NW2](m7-plan.md#pkg-nw2) | R | 6.5 | 12.0 | 5.0 | [23.5](m7-integration.md#work-nw2) | 0.0 | [23.5](m7-delivery.md#job-nw2) | B25 | 0.0 | Write layout 12, format 6 and the restore of a running world. Coordinate receipt release, rollback fences and credited rejoin transfers, then verify 481 splits, 256 cache cuts and interrupted loans under packet loss. |
| <a id="estimate-nw3"></a>[NW3](m7-plan.md#pkg-nw3) | R | 4.0 | 0.0 | 0.0 | 4.0 | 0.0 | [4.0](m7-delivery.md#job-nw3) | B29 | 26.5 | — |
| <a id="estimate-nw4"></a>[NW4](m7-plan.md#pkg-nw4) | R | 4.5 | 1.5 | 1.5 | [7.5](m7-integration.md#work-nw4) | 0.0 | [7.5](m7-delivery.md#job-nw4) | B29 | 34.5 | Apply shared regional recovery rules during migration and reject stale or misplaced leaves across size, owner and schema changes. |
| <a id="estimate-nw5"></a>[NW5](m7-plan.md#pkg-nw5) | S | 4.5 | 3.5 | 2.5 | [10.5](m7-integration.md#work-nw5) | 0.0 | [10.5](m7-delivery.md#job-nw5) | B25 | 3.0 | Pin verified chunks and factor copy edges within the index limit, then compare candidate costs and measure the complete signed transfer. |
| **Track NW** | — | 29.0 | 20.0 | 11.5 | 60.5 | 0.0 | 60.5 | — | — | — |

### [Track ST](m7-plan.md#track-st)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-st0"></a>[ST0](m7-plan.md#pkg-st0) | Q | 3.0 | 0.5 | 1.0 | [4.5](m7-integration.md#work-st0) | 0.0 | [4.5](m7-delivery.md#job-st0) | B26 | 44.5 | Instrument the existing actor spike to compare tree widths, full scans and cached edits against monolithic output. |
| <a id="estimate-st1"></a>[ST1](m7-plan.md#pkg-st1) | R | 4.5 | 4.0 | 2.5 | [11.0](m7-integration.md#work-st1) | 0.0 | [11.0](m7-delivery.md#job-st1) | B30 | 30.0 | Integrate checkpointed replay, private query sessions and reviewed edits, then test hidden rows, grant changes and divergence followed by agreement. |
| <a id="estimate-st2"></a>[ST2](m7-plan.md#pkg-st2) | R | 6.5 | 2.5 | 1.5 | [10.5](m7-integration.md#work-st2) | 0.0 | [10.5](m7-delivery.md#job-st2) | B28 | 75.5 | Persist canonical digests through asynchronous edits and rebuild after watcher loss, then compare interrupted shard moves with fresh cooks. |
| <a id="estimate-st3"></a>[ST3](m7-plan.md#pkg-st3) | R | 5.5 | 4.0 | 2.5 | [12.0](m7-integration.md#work-st3) | 0.0 | [12.0](m7-delivery.md#job-st3) | B27 | 0.0 | Extend narrative lint to reason from each participant’s observations and replay conflicting choices, seat shortages and delayed reports in the editor. |
| <a id="estimate-st4"></a>[ST4](m7-plan.md#pkg-st4) | R | 5.0 | 0.0 | 0.0 | 5.0 | 0.0 | [5.0](m7-delivery.md#job-st4) | B28 | 37.0 | — |
| <a id="estimate-st5"></a>[ST5](m7-plan.md#pkg-st5) | R | 5.5 | 0.0 | 0.0 | 5.5 | 0.0 | [5.5](m7-delivery.md#job-st5) | B29 | 47.5 | — |
| <a id="estimate-st6"></a>[ST6](m7-plan.md#pkg-st6) | S | 4.5 | 1.5 | 1.5 | [7.5](m7-integration.md#work-st6) | 0.0 | [7.5](m7-delivery.md#job-st6) | B27 | 45.0 | Separate sampling populations and automate winter replay selection, then verify both coverage minima independently across all 8,192 openings. |
| <a id="estimate-st7"></a>[ST7](m7-plan.md#pkg-st7) | S | 4.0 | 1.5 | 1.5 | [7.0](m7-integration.md#work-st7) | 0.0 | [7.0](m7-delivery.md#job-st7) | B25 | 3.0 | Adapt the shared replay minimizer to preserve mandatory crash evidence and test deletion proofs, capacity limits and failed redaction. |
| <a id="estimate-st8"></a>[ST8](m7-plan.md#pkg-st8) | R | 5.5 | 4.0 | 3.5 | [13.0](m7-integration.md#work-st8) | 0.0 | [13.0](m7-delivery.md#job-st8) | B26 | 0.0 | Audit flash transitions before pixel aggregation and gate narration and captions, then verify field offsets, red histories and revocation during pause. |
| **Track ST** | — | 44.0 | 18.0 | 14.0 | 76.0 | 0.0 | 76.0 | — | — | — |

### [Track IS](m7-plan.md#track-is)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-is0"></a>[IS0](m7-plan.md#pkg-is0) | Q | 2.5 | 0.0 | 0.0 | 2.5 | 0.0 | [2.5](m7-delivery.md#job-is0) | B18 | 32.5 | — |
| <a id="estimate-is1"></a>[IS1](m7-plan.md#pkg-is1) | R | 5.5 | 3.0 | 2.0 | [10.5](m7-integration.md#work-is1) | 0.0 | [10.5](m7-delivery.md#job-is1) | B18 | 24.0 | Invalidate light and hearing caches selectively, preserve separate evidence stages and test lost middle routes and interrupted sign visibility after rewind. |
| <a id="estimate-is2"></a>[IS2](m7-plan.md#pkg-is2) | R | 6.0 | 0.0 | 0.0 | 6.0 | 0.0 | [6.0](m7-delivery.md#job-is2) | B26 | 38.5 | — |
| <a id="estimate-is3"></a>[IS3](m7-plan.md#pkg-is3) | R | 4.5 | 0.0 | 0.0 | 4.5 | 0.0 | [4.5](m7-delivery.md#job-is3) | B21 | 10.5 | — |
| <a id="estimate-is4"></a>[IS4](m7-plan.md#pkg-is4) | R | 5.5 | 0.0 | 0.0 | 5.5 | 0.0 | [5.5](m7-delivery.md#job-is4) | B19 | 7.5 | — |
| <a id="estimate-is5"></a>[IS5](m7-plan.md#pkg-is5) | R | 4.5 | 0.0 | 0.0 | 4.5 | 0.0 | [4.5](m7-delivery.md#job-is5) | B22 | 30.0 | — |
| <a id="estimate-is6"></a>[IS6](m7-plan.md#pkg-is6) | S | 4.5 | 2.5 | 1.5 | [8.5](m7-integration.md#work-is6) | 0.0 | [8.5](m7-delivery.md#job-is6) | B17 | 0.0 | Commit breach reservations with topology changes and test stranded occupants, expired leases and worker ordering through rewind. |
| <a id="estimate-is7"></a>[IS7](m7-plan.md#pkg-is7) | R | 4.5 | 2.0 | 1.5 | [8.0](m7-integration.md#work-is7) | 0.0 | [8.0](m7-delivery.md#job-is7) | B19 | 22.0 | Share rest-water revisions and combine loads by support, then compare thaw gradients and odd weight splits across tile boundaries. |
| <a id="estimate-is8"></a>[IS8](m7-plan.md#pkg-is8) | S | 3.5 | 2.5 | 2.5 | [8.5](m7-integration.md#work-is8) | 0.0 | [8.5](m7-delivery.md#job-is8) | B17 | 0.0 | Apply shared observation checks to Bronze Watch commitments and rerun both tides, blackout gaps and keeper conflicts across both scripting engines. |
| **Track IS** | — | 41.0 | 10.0 | 7.5 | 58.5 | 0.0 | 58.5 | — | — | — |

### [Track PX](m7-plan.md#track-px)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-px0"></a>[PX0](m7-plan.md#pkg-px0) | Q | 2.5 | 0.0 | 0.0 | 2.5 | 0.0 | [2.5](m7-delivery.md#job-px0) | B19 | 40.0 | — |
| <a id="estimate-px1"></a>[PX1](m7-plan.md#pkg-px1) | R | 5.5 | 0.0 | 0.0 | 5.5 | 0.0 | [5.5](m7-delivery.md#job-px1) | B18 | 0.0 | — |
| <a id="estimate-px2"></a>[PX2](m7-plan.md#pkg-px2) | R | 5.0 | 3.0 | 2.0 | [10.0](m7-integration.md#work-px2) | 0.0 | [10.0](m7-delivery.md#job-px2) | B24 | 36.5 | Pin authorized audio snapshots and route uncertain searches off the callback, then compare all 255 ranges and arrival ties against independent walks. |
| <a id="estimate-px3"></a>[PX3](m7-plan.md#pkg-px3) | R | 5.5 | 0.0 | 0.0 | 5.5 | 0.0 | [5.5](m7-delivery.md#job-px3) | B18 | 17.5 | — |
| <a id="estimate-px4"></a>[PX4](m7-plan.md#pkg-px4) | R | 5.0 | 0.0 | 0.0 | 5.0 | 0.0 | [5.0](m7-delivery.md#job-px4) | B18 | 9.0 | — |
| <a id="estimate-px5"></a>[PX5](m7-plan.md#pkg-px5) | R | 5.0 | 0.0 | 0.0 | 5.0 | 0.0 | [5.0](m7-delivery.md#job-px5) | B21 | 56.5 | — |
| <a id="estimate-px6"></a>[PX6](m7-plan.md#pkg-px6) | S | 4.5 | 1.0 | 1.0 | [6.5](m7-integration.md#work-px6) | 0.0 | [6.5](m7-delivery.md#job-px6) | B25 | 3.0 | Pin the mod graph during replay reduction, reject broken dependencies and compare first divergence with replay from tick zero. |
| <a id="estimate-px7"></a>[PX7](m7-plan.md#pkg-px7) | S | 3.5 | 0.0 | 2.5 | [6.0](m7-integration.md#work-px7) | 0.0 | [6.0](m7-delivery.md#job-px7) | B25 | 18.0 | Extend five-platform sign-off with live four-control playback, revoked grants and rotated portals while measuring full callback costs in larger rooms. |
| **Track PX** | — | 36.5 | 4.0 | 5.5 | 46.0 | 0.0 | 46.0 | — | — | — |

### [Track LC](m7-plan.md#track-lc)

| ID | Phase | Prior | Build | Verify | Base | Coordination | Planned | Slots | Float | Reason for added work |
|---|---|---:|---:|---:|---:|---:|---:|---|---:|---|
| <a id="estimate-lc0"></a>[LC0](m7-plan.md#pkg-lc0) | Q | 12.0 | 2.0 | 1.5 | [15.5](m7-integration.md#work-lc0) | 0.0 | [15.5](m7-delivery.md#job-lc0) | B23 | 22.0 | Bind sorted habitat slots and study permissions, then test page limits and shadow reservations against the dense market and census. |
| <a id="estimate-lc1"></a>[LC1](m7-plan.md#pkg-lc1) | R | 16.0 | 1.0 | 1.0 | [18.0](m7-integration.md#work-lc1) | 0.0 | [18.0](m7-delivery.md#job-lc1) | B24 | 18.5 | Connect paid observations to pattern choices and verify that repair restores service without transferring an absent teacher’s skill. |
| <a id="estimate-lc2"></a>[LC2](m7-plan.md#pkg-lc2) | R | 16.0 | 4.0 | 2.5 | [22.5](m7-integration.md#work-lc2) | 0.0 | [22.5](m7-delivery.md#job-lc2) | B19 | 10.5 | Check interval capacity and reserved seats across possible choices, then compare early promises, withdrawals and accessible routes against literal seating. |
| <a id="estimate-lc3"></a>[LC3](m7-plan.md#pkg-lc3) | R | 18.0 | 1.0 | 1.5 | [20.5](m7-integration.md#work-lc3) | 0.0 | [20.5](m7-delivery.md#job-lc3) | B23 | 12.0 | Gate the crossing on the published bloom, permission and flooding, then retest replanting and the lawful ridge detour. |
| <a id="estimate-lc4"></a>[LC4](m7-plan.md#pkg-lc4) | R | 16.0 | 5.5 | 3.5 | [25.0](m7-integration.md#work-lc4) | 0.0 | [25.0](m7-delivery.md#job-lc4) | B16 | 27.5 | Reuse IM3 pin limits while rebuilding authenticated counts and comparing paired updates with individual calls across withdrawals, damaged saves and reloads. |
| <a id="estimate-lc5"></a>[LC5](m7-plan.md#pkg-lc5) | R | 16.0 | 7.5 | 4.5 | [28.0](m7-integration.md#work-lc5) | 0.0 | [28.0](m7-delivery.md#job-lc5) | B15 | 24.5 | Integrate packed cohorts, generation checks and atomic veto replay, then compare three readers and both arithmetic shortcuts across sweep phases. |
| <a id="estimate-lc6"></a>[LC6](m7-plan.md#pkg-lc6) | R | 14.0 | 4.5 | 2.5 | [21.0](m7-integration.md#work-lc6) | 0.0 | [21.0](m7-delivery.md#job-lc6) | B20 | 11.5 | Bound rounded growth for exact and minimum orders, then verify every planting and replay interrupted forecasts against dated visits. |
| <a id="estimate-lc7"></a>[LC7](m7-plan.md#pkg-lc7) | R | 20.0 | 6.0 | 3.5 | [29.5](m7-integration.md#work-lc7) | 0.0 | [29.5](m7-delivery.md#job-lc7) | B13 | 18.0 | Compile advice from arrivals and permitted silence, handle overlapping retries and verify loan choices against full histories with duplicate and lost signals. |
| <a id="estimate-lc8"></a>[LC8](m7-plan.md#pkg-lc8) | R | 32.0 | 5.0 | 3.5 | [40.5](m7-integration.md#work-lc8) | 1.0 | [41.5](m7-delivery.md#job-lc8) | B10 + B11 + B12 | 0.0 | Stage winter commitments and a separate afternoon itinerary, then replay carrier delays, changed dispatch and accessible alternatives without revealing private receipts. |
| <a id="estimate-lc10"></a>[LC10](m7-plan.md#pkg-lc10) | R | 20.0 | 2.0 | 1.5 | [23.5](m7-integration.md#work-lc10) | 0.0 | [23.5](m7-delivery.md#job-lc10) | B18 | 9.0 | Validate birth buckets before seeking packed histories and test neighboring IDs, unavailable backing, death and the comparison limit. |
| <a id="estimate-lc11"></a>[LC11](m7-plan.md#pkg-lc11) | R | 18.0 | 3.0 | 2.5 | [23.5](m7-integration.md#work-lc11) | 0.0 | [23.5](m7-delivery.md#job-lc11) | B23 | 29.0 | Track observations per neighbor and compare guarded skips against literal watches, including blind seconds, purchase eligibility and restored offers. |
| <a id="estimate-lc12"></a>[LC12](m7-plan.md#pkg-lc12) | R | 20.0 | 2.0 | 1.5 | [23.5](m7-integration.md#work-lc12) | 0.0 | [23.5](m7-delivery.md#job-lc12) | B24 | 35.0 | Recheck permission on dialogue resumption and verify that lessons, accepted shifts and witnessed favors retain distinct consequences after interruptions. |
| <a id="estimate-lc13"></a>[LC13](m7-plan.md#pkg-lc13) | R | 20.0 | 2.5 | 2.0 | [24.5](m7-integration.md#work-lc13) | 0.0 | [24.5](m7-delivery.md#job-lc13) | B22 | 28.0 | Track knot choices and material costs, then reconcile basket custody and meals across restored harvests while limiting visitor accounts. |
| <a id="estimate-lc14"></a>[LC14](m7-plan.md#pkg-lc14) | R | 18.0 | 1.5 | 1.5 | [21.0](m7-integration.md#work-lc14) | 0.0 | [21.0](m7-delivery.md#job-lc14) | B21 | 39.5 | Bind local cues to publication dates and generations, then compare hidden histories and suppress stale ford and quay notices. |
| <a id="estimate-lc15"></a>[LC15](m7-plan.md#pkg-lc15) | R | 22.0 | 4.0 | 2.5 | [28.5](m7-integration.md#work-lc15) | 0.0 | [28.5](m7-delivery.md#job-lc15) | B14 | 32.0 | Use BS1 escrow to apportion cohort changes and apply orchard growth once, checking every recipe input, rotating ties and extinction. |
| <a id="estimate-lc16"></a>[LC16](m7-plan.md#pkg-lc16) | R | 22.0 | 4.0 | 3.0 | [29.0](m7-integration.md#work-lc16) | 0.0 | [29.0](m7-delivery.md#job-lc16) | B08 | 7.5 | Join dated settlement receipts and sack permissions, then replay flood outcomes and compare isolated basket shortages, expiry and recalls against FIFO histories. |
| <a id="estimate-lc17"></a>[LC17](m7-plan.md#pkg-lc17) | R | 20.0 | 5.5 | 3.0 | [28.5](m7-integration.md#work-lc17) | 0.0 | [28.5](m7-delivery.md#job-lc17) | B09 | 0.0 | Find lost menu choices by mobility profile and compile independent counter rules, then replay conflicting walks and verify which repairs preserve offers. |
| <a id="estimate-lc9"></a>[LC9](m7-plan.md#pkg-lc9) | S | 8.0 | 2.5 | 4.5 | [15.0](m7-integration.md#work-lc9) | 1.0 | [16.0](m7-delivery.md#job-lc9) | B08 + B09 + B10 | 0.0 | Connect live commuter and visit records, then verify winter reversals, two forty-year continuations, restored commitments and a second player’s rejoin. |
| **Track LC** | — | 328.0 | 63.5 | 46.0 | 437.5 | 2.0 | 439.5 | — | — | — |

## Paid interfaces

These assignments draw from the parent totals above. Each has its own lead and prerequisites.

| Interface | Parent | Phase | Included effort | Slot | Float |
|---|---|---|---:|---|---:|
| R3.mobile | [R3](#estimate-r3) | A | [1.5](m7-delivery.md#job-r3.mobile) | A05 | 1.5 |
| I20.capture | [I20](#estimate-i20) | A | [2.0](m7-delivery.md#job-i20.capture) | A05 | 1.5 |
| L22.base | [L22](#estimate-l22) | B1 | [0.5](m7-delivery.md#job-l22.base) | B30 | 26.0 |
| L22.bands | [L22](#estimate-l22) | B1 | [0.5](m7-delivery.md#job-l22.bands) | B06 | 9.5 |
| L37.packet | [L37](#estimate-l37) | B1 | [0.5](m7-delivery.md#job-l37.packet) | B06 | 11.0 |
| D7.interface | [D7](#estimate-d7) | B1 | [0.5](m7-delivery.md#job-d7.interface) | B05 | 8.0 |
| ED3.schema | [ED3](#estimate-ed3) | B1 | [0.5](m7-delivery.md#job-ed3.schema) | B25 | 3.5 |
| L11.skeleton_v2 | [L11](#estimate-l11) | B1 | [0.5](m7-delivery.md#job-l11.skeleton_v2) | B27 | 22.0 |
| L17.axis_schema | [L17](#estimate-l17) | B1 | [0.5](m7-delivery.md#job-l17.axis_schema) | B02 | 45.5 |
| L38.reaction_schema | [L38](#estimate-l38) | B1 | [0.5](m7-delivery.md#job-l38.reaction_schema) | B05 | 32.0 |
| O2.face_vocab | [O2](#estimate-o2) | B1 | [0.5](m7-delivery.md#job-o2.face_vocab) | B03 | 4.5 |
| Q21.audio_profile | [Q21](#estimate-q21) | B1 | [0.5](m7-delivery.md#job-q21.audio_profile) | B05 | 10.5 |
| R12.cloth_schema | [R12](#estimate-r12) | B2 | [0.5](m7-delivery.md#job-r12.cloth_schema) | B03 | 13.5 |
| M3.vehicle | [M3](#estimate-m3) | C | [0.5](m7-delivery.md#job-m3.vehicle) | B06 | 8.0 |
| M2.colliders | [M2](#estimate-m2) | C | [0.5](m7-delivery.md#job-m2.colliders) | B03 | 0.0 |
| M2.spcol_schema | [M2](#estimate-m2) | C | [0.5](m7-delivery.md#job-m2.spcol_schema) | B06 | 1.5 |
| M5.traffic_pods | [M5](#estimate-m5) | C | [0.5](m7-delivery.md#job-m5.traffic_pods) | B28 | 11.5 |
| M9.changeset | [M9](#estimate-m9) | C | [0.5](m7-delivery.md#job-m9.changeset) | B07 | 1.5 |
| M12.water_query | [M12](#estimate-m12) | C | [0.5](m7-delivery.md#job-m12.water_query) | B06 | 23.5 |
| AN2.ink_param | [AN2](#estimate-an2) | D | [0.5](m7-delivery.md#job-an2.ink_param) | B05 | 0.0 |
| AN3.cadence_schema | [AN3](#estimate-an3) | D | [0.5](m7-delivery.md#job-an3.cadence_schema) | B10 | 17.0 |
| AN4.post_contract | [AN4](#estimate-an4) | D | [0.5](m7-delivery.md#job-an4.post_contract) | B08 | 8.0 |
| FM4.delivery_manifest | [FM4](#estimate-fm4) | D | [0.5](m7-delivery.md#job-fm4.delivery_manifest) | B07 | 10.5 |
| WL2.crowd_flow_api | [WL2](#estimate-wl2) | E | [0.5](m7-delivery.md#job-wl2.crowd_flow_api) | B08 | 4.5 |
| WL3.smart_slot | [WL3](#estimate-wl3) | E | [0.5](m7-delivery.md#job-wl3.smart_slot) | B09 | 4.5 |
| WL4.grid_schema | [WL4](#estimate-wl4) | E | [0.5](m7-delivery.md#job-wl4.grid_schema) | B12 | 8.0 |
| WL8.clipmap_schema | [WL8](#estimate-wl8) | E | [0.5](m7-delivery.md#job-wl8.clipmap_schema) | B08 | 16.5 |
| WL12.schema | [WL12](#estimate-wl12) | E | [0.5](m7-delivery.md#job-wl12.schema) | B05 | 2.0 |
| WL13.attenuation | [WL13](#estimate-wl13) | E | [0.5](m7-delivery.md#job-wl13.attenuation) | B05 | 4.0 |
| BI4.terrain_schema | [BI4](#estimate-bi4) | F | [0.5](m7-delivery.md#job-bi4.terrain_schema) | B12 | 13.0 |
| BI8.schema | [BI8](#estimate-bi8) | F | [0.5](m7-delivery.md#job-bi8.schema) | B10 | 7.0 |
| BI6.sim_weather | [BI6](#estimate-bi6) | F | [0.5](m7-delivery.md#job-bi6.sim_weather) | B10 | 11.5 |
| AK3.blend_api | [AK3](#estimate-ak3) | G | [0.5](m7-delivery.md#job-ak3.blend_api) | B06 | 46.5 |
| AK4.prosody_schema | [AK4](#estimate-ak4) | G | [0.5](m7-delivery.md#job-ak4.prosody_schema) | B07 | 48.5 |
| VX1.shader_slots | [VX1](#estimate-vx1) | I | [0.5](m7-delivery.md#job-vx1.shader_slots) | B07 | 7.0 |
| AI1.snav_v4_schema | [AI1](#estimate-ai1) | J | [0.5](m7-delivery.md#job-ai1.snav_v4_schema) | B08 | 0.0 |
| AI3.blackboard_schema | [AI3](#estimate-ai3) | J | [0.5](m7-delivery.md#job-ai3.blackboard_schema) | B14 | 6.5 |
| AI5.sensory_types | [AI5](#estimate-ai5) | J | [0.5](m7-delivery.md#job-ai5.sensory_types) | B09 | 2.5 |
| UX3.text_schema | [UX3](#estimate-ux3) | K | [0.5](m7-delivery.md#job-ux3.text_schema) | B26 | 36.0 |
| ED1.prefab_schema | [ED1](#estimate-ed1) | L | [0.5](m7-delivery.md#job-ed1.prefab_schema) | B25 | 28.0 |
| ED2.spline_schema | [ED2](#estimate-ed2) | L | [0.5](m7-delivery.md#job-ed2.spline_schema) | B25 | 30.5 |
| ED6.platform_trait | [ED6](#estimate-ed6) | L | [0.5](m7-delivery.md#job-ed6.platform_trait) | B26 | 42.5 |
| CG1.affordance_schema | [CG1](#estimate-cg1) | M | [0.5](m7-delivery.md#job-cg1.affordance_schema) | B17 | 9.5 |
| CG2.keys | [CG2](#estimate-cg2) | M | [0.5](m7-delivery.md#job-cg2.keys) | B08 | 0.5 |
| CG4.director_hook | [CG4](#estimate-cg4) | M | [0.5](m7-delivery.md#job-cg4.director_hook) | B18 | 21.0 |
| CG5.proposal | [CG5](#estimate-cg5) | M | [0.5](m7-delivery.md#job-cg5.proposal) | B10 | 2.0 |
| CG6.policy_schema | [CG6](#estimate-cg6) | M | [0.5](m7-delivery.md#job-cg6.policy_schema) | B19 | 49.5 |
| CC1.save_tlv | [CC1](#estimate-cc1) | N | [0.5](m7-delivery.md#job-cc1.save_tlv) | B17 | 4.5 |
| CC2.appearance_schema | [CC2](#estimate-cc2) | N | [0.5](m7-delivery.md#job-cc2.appearance_schema) | B19 | 45.0 |
| CC3.body_rev_schema | [CC3](#estimate-cc3) | N | [0.5](m7-delivery.md#job-cc3.body_rev_schema) | B18 | 23.5 |
| SO3.intent_schema | [SO3](#estimate-so3) | O | [0.5](m7-delivery.md#job-so3.intent_schema) | B10 | 0.5 |
| SO6.legality_schema | [SO6](#estimate-so6) | O | [0.5](m7-delivery.md#job-so6.legality_schema) | B10 | 0.5 |
| WS1.wtopo_schema | [WS1](#estimate-ws1) | P | [0.5](m7-delivery.md#job-ws1.wtopo_schema) | B22 | 5.0 |
| WK0.contracts | [WK0](#estimate-wk0) | Q | [0.5](m7-delivery.md#job-wk0.contracts) | B22 | 13.5 |
| ED7.causal_trace_api | [ED7](#estimate-ed7) | Q | [0.5](m7-delivery.md#job-ed7.causal_trace_api) | B25 | 37.5 |
| GK0.schema | [GK0](#estimate-gk0) | Q | [0.5](m7-delivery.md#job-gk0.schema) | B11 | 22.0 |
| FD1.field_view | [FD1](#estimate-fd1) | Q | [0.5](m7-delivery.md#job-fd1.field_view) | B10 | 24.0 |
| IM1.presence_schema | [IM1](#estimate-im1) | Q | [0.5](m7-delivery.md#job-im1.presence_schema) | B18 | 23.0 |
| IM2.discourse_schema | [IM2](#estimate-im2) | Q | [0.5](m7-delivery.md#job-im2.discourse_schema) | B11 | 13.5 |
| IM5.morph_schema | [IM5](#estimate-im5) | Q | [0.5](m7-delivery.md#job-im5.morph_schema) | B18 | 34.5 |
| OB1.container_api | [OB1](#estimate-ob1) | Q | [0.5](m7-delivery.md#job-ob1.container_api) | B24 | 19.5 |
| UX9.lens_schema | [UX9](#estimate-ux9) | Q | [0.5](m7-delivery.md#job-ux9.lens_schema) | B27 | 20.0 |
| SL2.tenure_schema | [SL2](#estimate-sl2) | Q | [0.5](m7-delivery.md#job-sl2.tenure_schema) | B08 | 24.5 |
| BS2.volume_handle | [BS2](#estimate-bs2) | R | [0.5](m7-delivery.md#job-bs2.volume_handle) | B20 | 17.5 |
| IM4.celestial_schema | [IM4](#estimate-im4) | R | [0.5](m7-delivery.md#job-im4.celestial_schema) | B11 | 24.5 |
| NW4.migration_schema | [NW4](#estimate-nw4) | R | [0.5](m7-delivery.md#job-nw4.migration_schema) | B29 | 73.5 |
| SL6.companion_schema | [SL6](#estimate-sl6) | R | [0.5](m7-delivery.md#job-sl6.companion_schema) | B08 | 58.5 |
| GP2.schema | [GP2](#estimate-gp2) | R | [0.5](m7-delivery.md#job-gp2.schema) | B08 | 49.0 |
| FD5.sensor_schema | [FD5](#estimate-fd5) | R | [0.5](m7-delivery.md#job-fd5.sensor_schema) | B19 | 40.5 |
| SL4.civic_schema | [SL4](#estimate-sl4) | R | [0.5](m7-delivery.md#job-sl4.civic_schema) | B14 | 49.0 |
| SL5.manifest_schema | [SL5](#estimate-sl5) | R | [0.5](m7-delivery.md#job-sl5.manifest_schema) | B08 | 25.5 |
| SC3.idl | [SC3](#estimate-sc3) | R | [0.5](m7-delivery.md#job-sc3.idl) | B24 | 30.5 |
| BS3.schema | [BS3](#estimate-bs3) | S | [0.5](m7-delivery.md#job-bs3.schema) | B10 | 59.0 |
| L33.stet_schema | [L33](#estimate-l33) | H | [0.5](m7-delivery.md#job-l33.stet_schema) | H01 | 0.0 |
