# M7 delivery with 8/30/4 staffing

[Active assignments](m7-delivery.md) · [Qualification](m7-qualification.md) · [Master plan](m7-plan.md) · [Integration order](m7-schedule.md#release-sequence) · [Estimates](m7-estimates.md) · [Parallel work register](tools/integration/parallel.tsv) · [Solver](tools/m7_acceleration.py)

## Decision

**Book eight engineers for A, 30 for B1–S and four for H.** The [delivery schedule](m7-delivery.md) assigns a lead to every job and 39 helper assignments across [28 split packages](#how-the-work-splits). Reserve separate content and qualification staff at D0. Prove the [34-day production plan](#deliver-content-in-parallel) and [daily reading schedule](#change-review-capacity-first) before relying on the dates.

**Plan for 104.7–106.7 weeks from a verified M6 handoff, plus uncovered waits.** At the default ten active hours per week, earlier engineering readiness saves five weeks and daily reading saves another 2.4 against the previous 112.1–114.1. The range varies only recall delay. Each faster [Continuity pace](#validate-the-pace-before-the-common-lock) requires independent approval before recruitment and the common lock. Keep all 20 [checkpoints](m7-qualification.md#checkpoints) open until actual evidence clears them.

| Quantity | Five-owner comparison | Previous 8/24/4 | Active 8/30/4 |
|---|---:|---:|---:|
| Packages / interfaces / graph edges | 411 / 75 / 2,707 | 411 / 75 / 2,707 | 411 / 75 / 2,707 |
| Engineering effort, owner-days | 3,306 | 3,325.5 | 3,325.5 |
| Full-stage engineering capacity, person-days | 3,517.5 | 4,382 | 4,637 |
| First to last assignment, person-days | 3,326.5 | 3,544 | 3,662 |
| Engineering critical path, unlimited staff | 232.5 days | 200.5 days | 200.5 days |
| Constructed schedule, engineering alone | 703.5 days | 219.5 days | 200.5 days |
| Production overlap from signed local S107.Q | 59 days | 59 days | 34 days |
| Working days including production | 703.5 | 225.5 | **200.5** |
| Weeks before separate qualification waits | 140.7 | 45.1 | **40.1** |

Count five working days per week. In the [five-owner comparison](m7-schedule.md#workload-and-timing), production could begin on day 382.5 with immediate signatures and LC8 on day 402.5. That leaves 20 days where production takes 59, so the calendar with production in it signs earlier, on day 242.5, and ends on the same day. Both end on the 703.5-day bound, so neither can be shorter. In the active plan the first possible start is day 104 and every day of production matters. S readiness moves to day 175. Count the last **25.5 engineering days only after signed S**. After L36, repeat qualification on the sealed final candidate with fresh participants.

Compared with the previous assignment, budget 255 additional full-stage person-days or 118 additional first-to-last days. Engineering effort stays at **3,306 direct owner-days plus 19.5 for coordination**. Add a separate 20% reserve of 665.1 for a budget of **3,990.6 owner-days**. Check actual personnel, tools, devices, approvals and repair time before committing to dates.

## Staffing for the active plan

| Stage | Staffing | Engineering days | Effort | Full-stage capacity |
|---|---|---:|---:|---:|
| A | Six character/physics, one Studio/operations, one qualified in both | 32.5 | 127.5 | 260 |
| B1–S | 30 engineers with two qualifications each | 142.5 including the production overlap | 3,153.5 | 4,275 |
| H | Four physics engineers booked after S sign-off | 25.5 | 44.5 | 102 |

The middle roster is seven character/physics + rendering, nine rendering + living world, eight living world + gameplay, two gameplay + Studio and four Studio + character/physics. Each person occupies one slot. Work uses the owning design's pillar. Validate the exact subskills on each assignment, including language, hardware, toolchain, archive and code ownership. A pillar label alone cannot establish competence. These bookings allow people to rotate at both barriers. Reserve the returning H owners before releasing the middle team.

**Why two qualifications?** Holding A and H staffing fixed, separate pillar teams with 24 middle slots and no package splits took 286.5 days. Allowing one neighboring qualification each cut that to 240.5 days, at the same staff count and prices. At 16 the two results were 356.5 and 298.5 days. These comparisons exclude production waits. Hard partitions can strand idle specialists while another queue grows. Dedicated teams can still be appropriate for protected platforms, approval work and tasks requiring rare expertise.

Compare the [production alternatives](release-study/continuity/README.md#five-weeks-from-production-and-engineering) with the same 28 parallel packages. Read skill counts in the order above. A and H retain eight and four slots. V1–V4 are the earliest ordered rehearsal opportunities in working days before evidence waits.

| Content days | Middle slots | Skill pair counts | V1 | V2 | V3 | V4 | Finish | Full-stage person-days |
|---:|---:|---|---:|---:|---:|---:|---:|---:|
| 59 | 24 | 6 / 7 / 6 / 1 / 4 | 124 | 132 | 132 | 200 | 225.5 | 4,382 |
| 40 | 29 | 6 / 9 / 8 / 2 / 4 | 106 | 113 | 113 | 181 | 206.5 | 4,668.5 |
| **34** | **30** | **7 / 9 / 8 / 2 / 4** | **103** | **109** | **109** | **175** | **200.5** | **4,637** |

If the pilot or specialist bookings fail, replan with **40 days and 29 middle engineers** or **59 days and 24**. The 40-day alternative reaches V1 three days later and V2 and V3 four, and finishes six days later. The 59-day one reaches V1 twenty-one days later and V2 and V3 twenty-three. Rebuild the assignments, signature and device calendars together. Neither fallback guarantees enough people for testing. The matching precedence bound establishes the active finish only at the given task lengths and constraints.

### Stage the bookings inside each interval

Keep each engineer from first assignment through last, including gaps. The [booking windows](m7-delivery.md#bookings) total **3,662 person-days**, including 336.5 internal gap days. Up to 975 person-days of full-stage capacity remain available to other teams if engineers can rotate without delaying handoffs.

- A needs 175.5 booked person-days across the eight slots. Arrange training and device access in advance.
- B1–S needs 3,429 booked person-days. Twelve slots start on day 32.5. Increase to 24 by day 42 and to 30 on day 50. All 30 windows overlap for 76 days. The four Studio/physics slots finish on days 126, 127, 132 and 133.5. Average active staffing is 22.13, with a peak of 30.
- H needs 57.5 booked person-days. Reserve the four-way overlap for two working days relative to actual H start. Shift the whole block if S evidence is delayed.

Protect support, onboarding, leave, handovers, review and incident coverage separately. Maintain access to the actual owners for downstream defects.

## How the work splits

The [52 candidate splits](tools/integration/parallel.tsv) specify serial preparation, the lead's main job, up to two separate helper jobs, serial verification, the exact work and a merge check. The 75 early interfaces draw 38.5 owner-days from their parent budgets, including 1.5 days from Q7. Every other interface takes half a day. A slice or interface never earns independent acceptance. The original requirements and the [implementation register](m7-integration.md) control any omission in a short work description.

The lead freezes a small contract **after all normal prerequisites clear**. Helpers start together on that frozen revision. Each owns separate implementation or test artifacts. The lead remains assigned through integration. For head `h`, lead work `m`, helper work `s` and `e`, and verification `v`, require `m ≥ s ≥ e` and `h + m + s + e + v` equal the residual budget. Duration becomes `h + m + v + c × helpers`. The active schedule charges `c = 0.5` day of additional lead work per helper. Its 39 helper assignments add 19.5 days. Every verification tail retains at least the entire added verification estimate and at least one day. Original checks, review independence and reruns still apply.

| Example | Residual days | Scheduled duration | Division and release check |
|---|---:|---:|---|
| [D1](m7-plan.md#pkg-d1) | 10.5 | 7.5 | Freeze the bridge layout. Separate the prepaid contact pools and the exact order of hits. Compare the promise of each patch, the bench with bodies and failure limits, on one thread. |
| [D3](m7-plan.md#pkg-d3) | 17.5 | 10.5 | Separate the step, query migration and the checksum with its recordings. ED12–14 come ahead of the final half-day, and I11 reruns the D1 link checks. |
| [I11](m7-plan.md#pkg-i11) | 6.5 | 5.5 | Build the mass and map probes and the report of each build apart from the cue, pose and rollback harness. Rejoin at the shipping controls, the rollbacks and the phones. |
| [WK0](m7-plan.md#pkg-wk0) | 17.5 | 11 | Keep the governor writer, save/delta codecs and dirty tracking separate until the same replay and restoration checks agree. |
| [LC8](m7-plan.md#pkg-lc8) | 40.5 | 26.5 | Keep a central importer. Prepare winter and afternoon fixtures separately. Reserve ten days to join and rehearse every route. |
| [LC9](m7-plan.md#pkg-lc9) | 15 | 10.5 | Split live wiring, long-run comparison tooling and evidence custody. The continuations, actual play and both independent decisions retain their full durations. |
| [L34](m7-plan.md#pkg-l34) | 12.5 | 8.5 | Split solver sweeps, tiled contact handling and skinning output. Rejoin both modes and check pressure, volume, drift, barriers and timing on three backends. |

**The active plan freezes [these 28 package assignments](m7-delivery.md#parallel-packages).** A uses D1, D3, D5, I1, I4, I5 and I11. The middle uses AK1, BI8, ED2, ED7, FM6, GK0, LC8, LC9, M9, O5, SO1, SO2, VX4, WK0, WL2, WL4 and WS3. H uses L32, L34, L35 and L36. Every other package remains whole after any paid interface.

Do not add the local gains. A's longest chains run through I1, I4 and I5. From there one goes on through D5 and I18, and one through I6 to I10, with Q5 and the first pair of clips beside I10. They grew half a day longer when I6 took on a day and D5 half a day, and the finish with them. D6 and I20.capture follow half a day behind, R3.mobile two days, and D1, D3 and I9 two and a half, so speeding up one of those chains alone gains nothing. D2 has six and a half days of float. O5's helper shortens nothing. It costs half a day of coordination and buys only float. In the middle, L0, L5, L6, L8, L12, D7, WL12, WL13 and UX12 lead to GK0 with no float since L12 and D7 took on a day and a half more. Anything those nine run over moves production and the finish. ED3 can wait on the rendering branch, WK0 on world simulation and LC9 on several independent producers. The content branch through LC8 and LC9 ties the AK20 branch on day 175. The bound with the active splits is `max(200.5, 166.5 + production days)`. GK0 cannot finish before day 104. After production allow 26.5 days for LC8, 10.5 for LC9 and 25.5 for H, with the S wait charged separately. Shortening production below 34 days alone buys no further time. L33 still has to finish even though L34 controls its join. Splitting all 52 candidates with 34-day production also reaches 200.5 days and costs 17.5 more owner-days. It brings V1 to day 101, leaves V2 on day 109 and moves V3 to day 113.5. Keep those extra splits as options for rehearsal pressure.

## Deliver content in parallel

**Require a pilot before committing to the 34-day window.** Rehearse a representative route, linked neighboring content, two locale handoffs and a complete recording cycle. Use separate pilot material before approval. Verify specialist throughput, stable keys, retakes, localized performances, alignment and cross-delivery changes. An engineer cannot simultaneously serve as writer, observer or independent reviewer.

**Start only after joint local S107.Q.** Reserve personnel, tools, studios and equipment at D0. LC0, ED7 and GK0 finish on days 97, 99.5 and 104 respectively. Obtain all three signatures before production or LC1–LC17. This local gate leaves the full ordered Q review in place. No qualifying content or evidence comes from early practice.

**Deliver four complete sets.** Count working days from actual signature. Keep each writing and asset task whole. In every set reserve 24,000 English words per translation target and 400 accepted English lines. Verify that stable story and asset IDs can actually be grouped this way before using the [assignment model](tools/m7_production.py).

| Set | Approved handoff | Writer-days | Art and sound days | Art and sound done | Translation and English recording done |
|---|---:|---:|---:|---:|---:|
| 1 | +6 | 68 | 60 | +14 | +10 |
| 2 | +10 | 70 | 64 | +18 | +14 |
| 3 | +15 | 77 | 56 | +23 | +19 |
| 4 | +19 | 75 | 48 | +23 | +23 |

Book **17 writers, 17 art and sound producers and 32 translators** at peak, plus one English studio. Four translators per target at 1,500 words per person-day complete each set in four working days across eight languages. Record 100 accepted English lines per day. Keep all nine independent locale reviewers for eleven working days after the last downstream work at +23. The [campaign](m7-campaign.md#production) and [life studies](m7-life-trials.md#additional-production-and-elapsed-time) cost 290 writing, 228 art and sound, 512 translation and 99 review person-days, **1,129 in total plus 16 English studio days**. Price further recordings, eight alignment suites, animation assets, retakes and integration separately.

**Admit LC8 at +34, day 138 at earliest.** Require all four approved deliveries and all final locale reviews on one revision. A changed common key invalidates dependent translations, recorded lines, staging, coverage and review. Recook affected assets, reassemble all routes, recheck both closures and rerun every affected control. Preserve LC8 integration through day 164.5 and LC9 live checks through day 175.

| Replan | Writers / art and sound / translators | Handoffs from signed local S107.Q | Start final locale review | LC8 earliest | Engineering finish |
|---|---|---|---:|---:|---:|
| 40 days, 29 middle engineers | 14 / 16 / 24 | +6, +12, +18, +23 | +29 | 144 | 206.5 |
| 59 days, 24 middle engineers | 8 / 8 / 16 | +10, +20, +30, +40 | +48 | 163 | 225.5 |

Each fallback retains the studio and eleven final review days. Keep the actual work and re-estimate from remaining dependencies if a delivery slips. A fresh schedule from D0 cannot absorb a late miss automatically.

### What can move the finish

These [solver](tools/m7_acceleration.py) scenarios keep the active 8/30/4 staffing and 28 split packages. Each varies one assumption unless stated otherwise. Working days exclude study and review waits.

| Assumption | Working days | Change |
|---|---:|---:|
| Four production deliveries in 34 days, half-day coordination | **200.5** | — |
| One production delivery in 83 days, two translators per target | 249.5 | +49 |
| One delivery in 115 days, one translator per target | 281.5 | +81 |
| Four deliveries but wait for full Q readiness | 222.5 | +22 |
| Full Q readiness and a single 83-day delivery | 271.5 | +71 |
| One day of lead coordination per helper | 210.5 | +10 |
| Two days per helper | 232.5 | +32 |
| Three days per helper | 254.5 | +54 |

If a helper needs sustained pairing, recalculate costs and assignments before changing the split. Three coordination days per helper would take longer than keeping every job whole with the same 34-day content wait (251.5 days). Reassess after D1, the D3 join, I11, the first production delivery and each rehearsal.

### Control the release date

**Book independent checks early.** The latest direct Q soak input lands on day 105 (WS4), and R inputs for S47 and S86 land by day 127 (NW2). Compare with cumulative Q and R engineering readiness on days 126 and 164.5. Use the [provider checks](tools/m7_soak_window.py) before occupying a machine. An early input date permits diagnostics. Admit only a matching run at the required checkpoint. Protect rebuild time and a dedicated signed input for each run.

S120.Q inputs finish on day 126, and so does Q's engineering. The Q receipt then waits for the viewing. In the [illustrative stress case](release-study/continuity/README.md#calendar), sequential approvals charge one day after L, nine after O, nine after P, ten after Q and four after R, with independent checks in parallel inside each phase. R then clears on day 168.5, leaving 6.5 days to S. Replace these assumptions with actual viewer, test and approval calendars.

## How much time remains after engineering speeds up?

**Keep ten active hours a week as the default.** [S108](m7-life-trials.md#additional-production-and-elapsed-time) needs 58 independent histories and 4,237 active hours. One 300-hour Continuity run in S and two concurrent ones in final H set the pace. At ten hours each wave needs 30 play weeks. Allow uncued recall 168–336 hours after each player’s last active second. Adding participants cannot divide a history.

The [release order](m7-campaign.md#study-start) puts the S wait between all non-H work and L32. Seal the S build, verify both arms, sign both S108 decisions, then sign S125 after Exits 63–64 and independent animation review. Only then can H engineering begin. After L36 seal the final candidate and repeat with fresh people. Keep the common campaign lock, stage-specific seals, witnessed records and strict UTC order. Before each enrollment check the 24 reference schedules and life calendars and seal the S123 draws. Verify controls and consent before play. Require Exit 61 and G1–G10 evidence for S108.

### Change review capacity first

Reserve readers for four hours per working day and at most twenty per week. After every required reference is complete, assign one four-hour check per script before enrollment. Only after all follow-ups in both arms and joint admission may two independent readers judge each complete history. Keep script exclusions, masked judgments, different pairs for replicates, reconciliation and escalation. The original pair continues an assignment across service weeks.

| Wave | Script readers × working days | Paired history readers × working days | Core hours | Scheduled hours |
|---|---:|---:|---:|---:|
| S | 12 × 2 | 12 × 4 | 96 + 156 | 288 |
| H | 24 × 1 | 28 × 6 | 96 + 664 | 768 |

The [assignments](m7-qualification.md#reader-dispatch) keep **1,012 hours of reading** in 13 working days instead of 25. In H, twelve pairs each handle two campaigns on different routes and one two-hour history. Two more pairs each handle a Continuity, One town and two short histories. The maximum is 24 hours per reader. Verify language coverage and all prior exposures. Rehearse masked cases with missing and contradictory evidence.

**Fund 1,280 reader-hours.** The scheduled 1,056 include only 44 hours beyond the work. Reserve 224 more separately for relief and extensions. Budget training, breaks, language support and disputes on top. Choose weekly relief before dispatch for either wave if daily service cannot be covered. Each relief roster starts with six script readers for one week. Ten S readers for one further week add 0.8 weeks to S overall. Eighteen H readers for two further weeks add 1.6 weeks to H overall. Using both adds 2.4 weeks. Preserve actual exclusions after dispatch. Restart any replaced read in full and extend dates if needed.

| Continuity hours/week | Play weeks per wave | Wait before L32 | Wait after L36 | Total wait | Weeks from handoff |
|---|---:|---:|---:|---:|---:|
| **10 · default** | **30** | **32.2–33.2** | **32.4–33.4** | **64.6–66.6** | **104.7–106.7** |
| 15 · validate first | 20 | 22.2–23.2 | 22.4–23.4 | 44.6–46.6 | 84.7–86.7 |
| 20 · conditional | 15 | 17.2–18.2 | 17.4–18.4 | 34.6–36.6 | 74.7–76.7 |
| 24 · conditional | 13 | 15.2–16.2 | 15.4–16.4 | 30.6–32.6 | 70.7–72.7 |
| 25 · conditional | 12 | 14.2–15.2 | 14.4–15.4 | 28.6–30.6 | 68.7–70.7 |

Each wait counts script reading, play, one or two recall weeks and human reading. Add both waits once to 40.1 engineering weeks. At ten hours, S can close after 35 + (32.2–33.2) = 67.2–68.2 weeks if every other gate clears. Then allow 5.1 weeks through L36 and 32.4–33.4 for H qualification. The comparison excludes reference execution and uncovered waits. At 24 machines per seal the main runs alone bring the default to **105.89–107.89 weeks**. Use actual timestamps and account for weekends, holidays and missed bookings.

### Validate the pace before the common lock

**Test 15 hours first.** Only the three Continuity histories can change pace. Keep the other 55 at ten hours or fewer. Require a [separate randomized, full-duration comparison](m7-life-trials.md#continuity-pace) against ten hours with prespecified margins, power, access and stop rules. Measure sustained enjoyment, agency, delayed consequences, unprompted recall, fatigue and withdrawal. Require independent approval for the exact calendar before qualification recruitment and the common lock. Approval of one pace cannot authorize another. If evidence is missing, inconclusive or late, use ten. No switching an active cohort or counting validation participants, hours or exposures toward qualification.

**Work backward from the deadline.** A 300-hour control at ten hours weekly takes 31–32 weeks through recall. Even if lock can wait until week 35, start by week 4 for seven-day recall or 3 for fourteen days. Allow earlier preparation and shift starts earlier for analysis, approval or an earlier lock. A representative build that early is unproven. If 20 hours is already approved, another four weeks of delay erases the gain from 24 and six erases the gain from 25. Avoid delaying the lock for speculative savings.

**Book actual appointments.** Preserve every active second, twelve checkpoints, sixty private draws and cold returns on both sides of hour 150 per Continuity history. Confirm consent, access, breaks and stop rights. Keep one-hour sessions with observer turnover, separate interviewers and at most five booked days per staff member. Price additional setup, pauses and excluded time. Rebuild affected calendars from actual seconds after any loss. Never compress rest or exceed caps to recover time.

- **10 and 15 hours.** Use the [buffered calendars](m7-integrated-review.md#book-the-human-trials) with two or three weekday starts. Verify device resets and reserve relief. At 15 hours seven H observers have only two spare starts across twenty weeks.
- **20 hours.** Four starts each weekday cover 75 play days. Hold week 16 for delays.
- **24 hours.** Four starts Monday through Saturday reach 288 hours in twelve weeks. Finish Wednesday in week 13, leaving Thursday through Saturday for up to three lost days. A fourth extends play. Staff Saturday separately and test access.
- **25 hours.** Five starts each weekday finish in twelve weeks on 60 play days. Check fatigue and the effect of fifteen fewer returns. Offer a voluntary reserve week 13, outside the nominal comparison. At the same 13-week reservation this gives five spare weekdays.

At 20, 24 and 25 hours use [dedicated equipment and protected recalls](m7-life-trials.md#additional-production-and-elapsed-time). Reserve 14 S and 44 H devices including 2 and 7 ML Android units, plus spares and separate control rigs. Leave 30 minutes for the player after play or a checkpoint interview. Book a first recall at +168.5 hours and a backup two days later, moving weekend backups to Monday within 336 hours. Reserve the extra 29 interviewer-hours across all 58 players. Use the backup only for a missed appointment before contact. Preserve the first answer. Recheck real conflicts and coverage before accepting any changed calendar.

### Protect the remaining dates

- **Content can delay R.** Replan using the [40- or 59-day fallback](#deliver-content-in-parallel) if four signed sets remain possible. For a single delivery allow 40 working days for eight writers, then 32 days in parallel for eight artists, two translators per target and English recording, then eleven days for nine locale reviews. That is **83 working days** from usable inputs. One translator per target raises it to 115.
- **Run controls in parallel on matching verification builds.** Each stage requires [24 continuous 100-hour traces](m7-campaign.md#prove-the-alternatives). At one active hour per wall hour on 24 independent machines running continuously, add 100 hours per stage before script review, or **1.19 weeks total**. Twelve machines double it. Add branches, [two held-out seeds per pair](m7-native-life.md#depth), life controls, setup, storage and replay costs from measurements.
- **Run independent animation work alongside play.** Per stage [S125](m7-animation.md#ak20) requires at least 240 primaries and 13,200 ballots. At an illustrative three minutes per ballot including viewing, five reviewers at 20 hours/week need 6.6 weeks before extra devices, worst cases and branches. Reserve [S120](m7-animation.md#ak15) separately with 160 fresh viewers in each of Q, S and final. [S123](m7-life-trials.md#motion-sampling) follows actual play through the last draws, with 160 / 640 intervals and at least 130 / 580 judgments. Charge remaining scoring, packet checks, disputes and signatures at the join. Repeat all eight animation trials on the final build.
- **Protect the soak machines.** At [200 µs per step](m7-acceptance.md#long-horizon-verification), allow 12 calendar days for each 1,000-day S44 run in O/P/Q and 4.38 days per serial S47 year in P/Q/R. The [five-owner reorder](m7-integrated-review.md#optional-earlier-engineering-inputs-for-the-long-soaks) advances Q/R inputs by 21/56.5 working days with unchanged finish. Recalculate from actual provider finishes. Start the serial ten-year S47 seed only on sealed S. Its 43.8 days fit alongside the studies on separate machines. Final needs its own rerun. Allow 16.4 hours only with 64 workers and exact checkpoint matches, with up to another 43.8 days to regenerate after failure. Preserve prior 40-year evidence and both standalone six-hour S39 soaks at L and final.
- **Count waits where they block.** Use the latest completion of concurrent paths at each gate. Add uncovered recruitment, enrollment, device queues, sign-off, breaks and repairs. One [same-lock fix](m7-campaign.md#record-and-decide) affecting one H cell requires that cell plus six sampled others. A Continuity repeat through recall takes 31–32, 21–22, 16–17, 14–15 or 13–14 weeks at 10, 15, 20, 24 or 25 hours respectively. Preserve failures, the two-rerun limit and full affected S125 repeats. Replacing signed S evidence invalidates bound H results. Changing the common lock reopens both waves in order.

Use the [qualification checks](m7-checks.md#trial-calendars) for all five calendars. The assignments and appointment exports are separate commands.

```sh
python3 -ISB designs/tools/m7_qualification.py --json
python3 -ISB designs/tools/m7_qualification.py --assignments
python3 -ISB designs/tools/m7_qualification.py --appointments 24
python3 -ISB designs/tools/m7_soak_window.py
```

## Verify the plan at each gate

1. **Start small.** At D0 verify the actual M6 tag, component locks and open holds. Before using a second workstream, require the current owner to identify disjoint outputs, deterministic test inputs and a single merger. Keep the original single-owner estimate and recovery path. Time the first D1 split and compare integrated bytes, device behavior and independent review effort. A slip changes the estimate, never the acceptance threshold.
2. **Keep the original evidence chain.** Run [focused checks](m7-checks.md#implementation-checks) on each private change. Give shared files one landing order. Integrate only after all contributing branches pass on the same input revision. Run full upstream and affected downstream tests on the joined changes. Preserve every negative case, all 38 spike dispositions, 128 scenarios, 10 invariants and 66 exits. Keep the physical iOS and Android A gate, all 75 interfaces, the ED12–14 join and all manual reviews. Use the real owners for reruns. Never substitute an interim fixture for live evidence.
3. **Budget for mistakes.** Record head, helper, lead, merge, blocked and retest time independently. On divergence, hold the affected merge, restore the last accepted revision, withdraw invalid evidence in consumer-first order and retest producer-first. Use [impact reports](m7-checks.md#impact-reports) for the actual change set. A failed fallback that removes a required capability keeps the gate open. Continue only on independent work.
4. **Keep dates conditional.** The schedules assume every specialist is ready on the day shown. Verify person-by-person calendars, context switches, mentor time, hardware access, replacements and release reviewers. At 85% available engineering time, simply stretching the whole 200.5-day schedule uniformly gives about 236 working days, even allowing the production clock to stretch too. This example tests a uniform slowdown. It gives no probability of finishing on time. Never reserve the same person for two active roles.

## Where additional engineers help

For this comparison only, isolate engineering and assume any slot can perform any assignment. Price all interfaces inside their parent budgets. Each job uses one uninterrupted lead. The last two columns allow one or two helpers inside selected jobs. These are feasible assignment lengths in working days, with zero additional evidence waits.

| Engineers throughout | Whole packages, paid interfaces | Split A and H only | Split 43 packages for shortest path |
|---:|---:|---:|---:|
| 5 | 703.5 | **688.5** | 695.5 |
| 8 | 468 | **451** | 455.5 |
| 12 | 340.5 | **323.5** | 324 |
| 16 | 278.5 | 261.5 | **260.5** |
| 20 | 246.5 | 229.5 | **225.5** |
| 22 | 235 | 218 | **212.5** |
| 24 | 232 | 215 | **203** |
| 28 | 232 | 215 | **187** |
| 32 | 232 | 215 | **181.5** |

- **At five people, protect the middle.** Work alone takes 661.2 days of perfectly filled capacity. The [existing staffing proof](m7-schedule.md#workload-and-timing) reaches 703.5 days at fixed prices and 702.5 with another positive interface allocation. With the changed package model, split only A and H. Reuse the five-owner priced middle unchanged, shifting it six and a half days earlier. A takes 34.5 days, the middle 628.5 and H 25.5, which is the table's 688.5. This preserves early rehearsals at 199, 269, 314 and 663. The table's own assignment comes from a finish-only optimizer, which bunches those reviews together on day 663. Reject such an assignment for execution.
- **Between eight and sixteen people, start with those same 11 splits.** The middle is still labor-limited, and at sixteen the longer list gains just a day. More split work increases the coordination load. Pooling is an optimistic comparison, especially for rendering, physics, scripting and device qualification.
- **Beyond 24 fully interchangeable people the original dependency structure dominates.** Extra people alone cannot beat 232 days at the priced allocation. The 43-split case reaches 181.5 days with 32 interchangeable engineers. Its three intervals are 32.5, 123.5 and 25.5 days. This is a 21.9% reduction from the 232.5-day parent path. It assumes immediately available content, while the active plan includes a production wait.
- **Treat dates as opportunities to present evidence.** An early build does not pass an exit. Keep V1–V4, each ordered review and all fixture repeats. Choose the schedule on first usable builds as well as finish time.

## Reproduce and challenge the results

The [solver](tools/m7_acceleration.py) reads the live work index. The [independent auditor](tools/m7_acceleration_audit.py) reconstructs costs and rejects missing work, overlaps, unqualified assignments, wrong merge timing and premature release. The scenario solver reports JSON jobs in half-day ticks from M6 handoff. The [active assignment table](m7-delivery.md#assignments) and delivery section of the [manifest](m7-manifest.json) use working days. The slot IDs restart at each hard barrier. The output includes the lead, helper slots, exact split, eligible people, zero-float ties and phase receipts. The solver schedules engineering independently of an eventual H wait. Shift all H work by the actual signed S wait.

- **Critical path.** Recompute earliest finish forward and remaining duration backward. A normal edge requires the producer to finish before the consumer starts. ED12–14 gate only D3's last half-day. Add the 34-day content wait to the latest required campaign input before LC8. Charge A and H separately. Full-Q mode strengthens the campaign gate for sensitivity.
- **Testing alternative splits.** Keep only jobs saving time at the selected overhead. Revert each proposal in turn if the fastest precedence finish remains attainable without it. A retained set is inclusion-minimal for that path and deletion order. Multiple subsets may work. `focus` adapts to the scenario. The default CLI option `pilot` keeps the 28 active choices for comparable stress tests.
- **Feasibility.** The lead holds the whole interval. Assistants start at the same offset and have nested shifts. At a candidate start, require at least one person available throughout, two during the longer helper shift and three during the shorter when present. Because every eligible person can take any of these three roles within the assigned pillar, these counts suffice. Intersect availability over all starts with bit operations. The [tests](tools/test_m7_acceleration.py) check this against exhaustive assignment on 500 small calendars. A different skill set per role would require a new matching check.
- **Bounds.** Take the maximum of precedence, effort per available skill subset and a time-window capacity bound. For each proposed deadline count each interval at every tick it could cover between its earliest start and latest finish. Cap that count at team size. If its sum cannot supply the work, the deadline is impossible. Add the bounds across the three serial intervals. The solver compares deterministic path and phase priorities with virtual rehearsal deadlines, and nudges each of those with fixed draws where an interval ends within a day of its bound. A positive gap is unresolved. Even zero gap proves only the specified model.
- **Review alternatives.** `--slack 10` allows five working days for earlier cumulative F, L, P, Q and R receipts. `--team search` moves one slot at a time among five two-pillar pairs. It searches up to four neighborhoods. The active roster is reproducible with the commands below.

From the kit root, run the following commands separately.

```sh
python3 -ISB designs/tools/m7_acceleration.py
python3 -ISB designs/tools/m7_acceleration.py --json
python3 -ISB designs/tools/m7_acceleration.py --team pool --staff 5 --model parent --content-days 0
python3 -ISB designs/tools/m7_acceleration.py --team pool --staff 32 --model focus --content-days 0
python3 -ISB designs/tools/m7_acceleration.py --team search --staff 30 --model focus
python3 -ISB designs/tools/m7_acceleration.py --counts 6 9 8 2 4 --content-days 40
python3 -ISB designs/tools/m7_acceleration.py --counts 6 7 6 1 4 --content-days 59
python3 -ISB designs/tools/m7_acceleration.py --content-days 83 --strict-q
python3 -ISB designs/tools/m7_acceleration.py --charge 2
python3 -ISB designs/tools/m7_focus.py --suite acceleration --suite acceleration_audit --run
```

Use the [delivery schedule](m7-delivery.md) for assignments. Alternative runs leave that schedule unchanged. Before changing the allocation, verify owner qualifications, split contracts, costs, independent review and production throughput. Require all original acceptance evidence on the integrated build.
