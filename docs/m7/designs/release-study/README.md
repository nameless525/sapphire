# M7 release timing study

[Qualification schedule](../m7-qualification.md) · [Offline calculator](calculator.html) · [Production and 300-hour study analysis](continuity/README.md) · [Delivery plan](../m7-delivery.md) · [Release order](../m7-schedule.md#release-sequence) · [Reproduce the analysis](#reproduce)

**Plan for 104.7–106.7 weeks from verified M6 handoff**, plus uncovered waits. At the unchanged ten-hour player week, 34-day content production and an 8/30/4 engineering team move readiness five weeks earlier. Booking independent readers by working day saves another 2.4 weeks. Together these reduce the previous 112.1–114.1 weeks by 7.4. Rehearse the handoffs and confirm actual availability. All 20 checkpoints remain open.

**Validate 15 hours first.** Only three 300-hour Continuity histories can change pace, one in rehearsal (S) and two in final (H). The other 55 stay at ten hours a week or less. Every faster option requires independent validation and approval of its exact calendar, access, rest and reserves **before qualification recruitment and the common lock**. Use one pace in both waves. Without timely approval keep ten.

These are first-pass projections under full engineering availability. This study records no bookings, qualifying runs or approvals. The endpoints vary only the seven- to fourteen-day recall delay per wave. They do not estimate uncertainty.

## Qualification calendars

| Continuity h/week | Starts × days | Play weeks per wave | Signed S | H seal after L36 | Comparable finish | With main reference runs¹ |
|---:|---:|---:|---:|---:|---:|---:|
| **10 default** | 2 × 5 | 30 | 67.2–68.2 | 72.3–73.3 | **104.7–106.7** | **105.89–107.89** |
| 15 | 3 × 5 | 20 | 57.2–58.2 | 62.3–63.3 | 84.7–86.7 | 85.89–87.89 |
| 20 | 4 × 5 | 15 | 52.2–53.2 | 57.3–58.3 | 74.7–76.7 | 75.89–77.89 |
| 24 | 4 × 6 | 13 | 50.2–51.2 | 55.3–56.3 | 70.7–72.7 | 71.89–73.89 |
| 25 | 5 × 5 | 12 | 49.2–50.2 | 54.3–55.3 | 68.7–70.7 | 69.89–71.89 |

¹ Twenty-four separate machines running the 24 continuous 100-hour references in each wave at real time, 24/7. Add 200/168 weeks in total before script reads. Twelve machines double this wait. The comparable column uses the same exclusions as the [historical projection](../m7-integrated-review.md#book-the-human-trials). Neither column pays for uncovered enrollment, extra seeds, branches, approvals, study validation, lost time or fixes. Add actual waits only where they delay a dependency. Do not stack these savings with the earlier review and pacing examples in [acceleration](../m7-acceleration.md).

### How the default reaches 104.7 weeks

* **Engineering to S** takes 175 working days, or 35 weeks, through LC9 and AK20. This includes [four production handoffs](../m7-acceleration.md#deliver-content-in-parallel).
* **Rehearsal** needs two days for scripts, 30 weeks of play, 1–2 weeks to last recall and four days of human reading after joint admission. At five working days per service week this takes 32.2–33.2 weeks. Sign only after every applicable gate clears.
* **H engineering** starts after signed S. L32 through L36 take 25.5 working days, or 5.1 weeks.
* **Final** needs one day for scripts, 30 weeks of play, 1–2 weeks to last recall and six days of human reading after joint admission. H's two Continuity players run concurrently. The wave takes 32.4–33.4 weeks.

Across both waves this gives 40.1 engineering weeks, 2.6 review weeks, 60 play weeks and 2–4 recall weeks. For each other common pace use the larger of ten weeks and `ceil(300 / pace)` per wave. At 24 hours, 12 weeks leave 12 active hours, so reserve week 13. At 30 hours the 100-hour studies also control the finish. The resulting 64.7–66.7 weeks are a stress test only. Mixed S/H rates are also outside qualification.

## 1. Spend capacity where the wait actually is

The [original campaign](../m7-campaign.md#production) and [life studies](../m7-life-trials.md#additional-production-and-elapsed-time) need **1,012 person-hours** of S108 review. Each of the 24 scripted comparisons costs four hours per wave. Each human history goes in full to two different people. Each reader budgets 11 hours per campaign, 13 per Continuity, five per One town and two per short study. S has 4, 1, 1 and 8 respectively. H has 24, 2, 2 and 16. That gives 96 + 156 hours for S and 96 + 664 for H.

### Daily dispatch and relief

[Primary and relief assignments](../tools/m7_qualification_dispatch.py) keep each reader at four hours per working day and at most 20 per week. Each script gets one complete four-hour check after all references and before enrollment. Each human pair independently reads its assigned histories after joint admission. A and B are separate people. Keep the same two readers across days and weeks.

| Primary reservation | Readers | Core hours | Peak hours per person across window | Working days | Hours reserved |
|---|---:|---:|---:|---:|---:|
| S scripts | 12 | 96 | 8 | 2 | 96 |
| S human | 12 | 156 | 13 | 4 | 192 |
| H scripts | 24 of 28 | 96 | 4 | 1 | 96 |
| H human | 28 | 664 | 24 | 6 | 672 |
| **Total** | | **1,012** | | **13** | **1,056** |

**Keep 1,280 reader-hours funded.** The primary windows leave only 44 hours above the core work. Reserve the other 224 separately for coverage and extensions. Add training, interpretation, breaks and adjudication. A second script read would add 192 core hours and require a new conflict check.

**Why 28 in H?** Each person can read at most two of the 26 campaigns and Continuity histories in 24 hours. With 26 readers all must take two long reads, leaving no one with five hours for One town. At 28, twelve pairs each take two different campaign routes plus a short study. The other two pairs each take Continuity, One town and two short studies. Every life replicate goes to a different pair. Script readers avoid matching human routes and magic policies. Only campaigns may cross service weeks.

**Choose relief before dispatch.** Require authorization and rebook that wave. In relief six of its human readers each check four scripts within a reserved five-day week. S uses ten human readers over five working days, H eighteen over ten. Recheck conflicts, qualifications, access, language coverage and availability. Honor actual prior exposures. If a replacement is necessary mid-read they restart the whole independent read. Budget overruns separately.

| Relief choice | S / H human readers | Added weeks | Review windows + standby hours | Finish at 10 h |
|---|---:|---:|---:|---:|
| Neither | 12 / 28 | 0 | 1,056 + 224 | 104.7–106.7 |
| S only | 10 / 28 | 0.8 | 1,088 + 192 | 105.5–107.5 |
| H only | 12 / 18 | 1.6 | 1,128 + 152 | 106.3–108.3 |
| Both | 10 / 18 | 2.4 | 1,160 + 120 | 107.1–109.1 |

### Historical weekly comparisons

The older 8/24/4 team and 59-day content plan required 45.1 engineering weeks. These archived scenarios retain that schedule. The 12/20 plan used six script readers per wave and held 1,280 hours. The four-reader comparison reserved 1,200 hours. Its projected finish with main runs was 123.29–125.29.

| Reviewers S / H | Weekly hours each | Script weeks S / H | Human weeks S / H | Total review weeks | Finish at 10 h play |
|---|---:|---:|---:|---:|---:|
| 4 / 4 historical | 20 | 2 / 2 | 2 / 9 | 15 | 122.1–124.1 |
| 6 / 8 | 28 | 1 / 1 | 1 / 3 | 6 | 113.1–115.1 |
| 6 / 12 | 30 | 1 / 1 | 1 / 2 | 5 | 112.1–114.1 |
| 10 / 18 | 20 | 1 / 1 | 1 / 2 | 5 | 112.1–114.1 |
| 12 / 20 previous | 20 | 1 / 1 | 1 / 2 | 5 | 112.1–114.1 |
| 6 / 26 | 28 | 1 / 1 | 1 / 1 | 4 | 111.1–113.1 |

**Why 10 and 18 are lower bounds.** S contains five histories each requiring over ten hours per person. Nobody can take two in one 20-hour week. Ten independent readers are necessary even though eight have 160 aggregate hours. H requires 664 hours in two weeks. Seventeen readers have the raw hours but each can take at most three of the 52 long reads in 40 hours. Eighteen are necessary. For a single 20-hour H week the same argument requires 52 readers. [Exact packing](reviews.py) finds feasible allocations at all three thresholds. It minimizes the peak over interchangeable, fixed pairs. The historical four-person calendar minimizes transfers after finding the fastest whole-week booking. Both yield the same dates.

Before enrollment use disjoint synthetic examples to calibrate reviewers against the sealed rubric. Include confusing near matches, missing evidence and contradictory accounts. Check blind independent agreement and timing by language, retrain or replace as needed. No participant outcomes enter training. During qualification, a separate custodian can check timestamps, hashes, missing logs, capture health and custody. Retain protected originals, the first failure and a reversible index of evidence. Keep ratings hidden for uncued memory matching. Human reading starts **only after the last recall and joint admission**. Record independent judgments before reconciliation. Escalate disagreements, leave unresolved cells open and budget the actual time. Machine assistance gets no credit toward the reads.

## 2. Test whether a faster human calendar is valid

The [appointment generator](../tools/m7_qualification_bookings.py) retains 14 S and 44 H histories, 879 + 3,358 active hours, every checkpoint and one separate follow-up per person. Only one S and two H Continuity players can exceed ten hours per week. The other 55 retain at most two one-hour sessions per day and ten hours per week. The table shows booking requirements across seven- and fourteen-day recall endpoints and the protected alternatives.

| Continuity h/week | Peak starts/week S / H | Observers S / H | Interviewers at endpoints | Interviewers to reserve¹ | Devices S / H | ML Android S / H |
|---:|---:|---:|---:|---:|---:|---:|
| 10 | 30 / 112 | 2 / 5 | 2 / 3 | 2 / 3 | 10 / 17 | 2 / 4 |
| 15 | 44 / 168 | 2 / 7 | 2 / 3 | 2 / 3 | 10 / 21 | 2 / 4 |
| 20 | 64 / 230 | 5 / 14 | 2 / 6 | 3 / 8 | 14 / 44 | 2 / 7 |
| 24 | 74 / 270 | 6 / 18 | 3 / 6 | 3 / 7 | 14 / 44 | 2 / 7 |
| 25 | 77 / 284 | 5 / 16 | 2 / 4 | 3 / 6 | 14 / 44 | 2 / 7 |

¹ Reserve the maximum across the alternatives plus qualified relief. Recheck actual availability and conflicts on any change. Keep observers, interviewers, control machines and spare devices separate. Each session needs 60 active minutes and 15 minutes of observer turnaround. Accommodate real setup, loading, breaks, cold returns and other excluded time. Rehearse each tier and extend the schedule when needed.

**At 10 and 15 hours**, share devices by tier and OS with isolation and verified resets between histories. H's shortest gap is 66 hours over a weekend with only 120 minutes of staffed weekday service. Time archiving, privacy reset, reinstall and verification or add devices. Keep observers at 24 starts per week or fewer. At 15 hours, seven H observers have only **two unused starts across all 20 weeks**. Fund separate relief. The [historical bookings](pace.py) also model shared devices at 20 and 25 hours. That lean 20-hour example used 10 / 28 devices and 3 / 10 observers.

**At 20, 24 and 25 hours**, assign a dedicated device per history. Keep at least 30 minutes between a player's sessions after any checkpoint interview. At 24 hours book a separate Saturday shift. Each long player needs 75 of 78 dates. Hold the final Thursday through Saturday for up to three lost days each. Rebuild the calendar from actual active seconds without changing sealed draws. At 25 hours each needs 60 of 60 weekdays. A thirteenth week would add five spare dates. Compare [calendar risks and absence scenarios](continuity/README.md) before choosing. Extra staff cannot recover missed play above a player's cap.

**Protect the first answer.** At the three dedicated-device paces, an alternative schedule holds the first slot 168.5 hours after each player's actual final second and a backup two days later, rolling weekend backups to Monday. Use the backup only for a miss before contact and within 336 hours. Never repeat an answer or erase a failure. These alternatives replace endpoint interviews. Hold 7 + 22 extra interviewer-hours across 58 backups, for a total of 25 / 86 hours including checkpoints and first slots. At 24 hours the generator verifies four S and sixteen H alternatives for lost final dates. They are mutually exclusive.

The 9,650 active person-hours include both sides of interviews and core review. Turnaround adds 1,059.25 hours, and the funded reader envelope adds 268 above core. At 20 hours the minimum observer breaks add 730 and backup holds add 29. That gives **11,736.25 hours** before longer gaps, training, administration and other uncovered needs. A modeled slot establishes no attendance or adequacy of rest.

### A decision rule that keeps the experiment honest

1. **Preregister the comparison before recruiting validation participants.** Define what would be an unacceptable change in sustained enjoyment, agency, unaided recall, voluntary revisits, missed sessions, access, fatigue and completion. Include delayed consequences, absence from the world and the ability to stop voluntarily. Have independent people choose defensible margins and a design with adequate precision. A nonsignificant difference alone cannot establish equivalence. See [Lakens on equivalence testing](https://pmc.ncbi.nlm.nih.gov/articles/PMC5502906/).
2. **Use a separate, representative study.** Start with feasibility of 15 h, then evaluate higher paces if justified. Compare randomized parallel groups with 10 h under matched builds, devices, language access, prior experience and recall delays. Avoid seeing the same story twice. Preserve uncued isolation and comparable distribution of sessions. Include participants who could be excluded by the faster cadence. Record withdrawals and failed starts. Preregister missing-data sensitivity and stop rules. A short dry run can reveal operational problems but cannot validate 300-hour retention. See [pilot study guidance](https://www.bmj.com/content/355/bmj.i5239).
3. **Keep the slow schedule if the evidence is inconclusive.** Require the prespecified intervals to fit the margins across critical outcomes, no new quality failures, and independent approval of pacing, rest, accessibility, comparability and sustainable voluntary participation for the chosen cap before the common lock. Three qualifying Continuity histories cannot establish this. Spacing affects delayed recall in [experiments on learning facts](https://pubmed.ncbi.nlm.nih.gov/19076480/). That motivates the comparison and supplies no game-specific effect size. Participation stays voluntary. No pilot hours, people, revealed materials or ratings count toward qualification.
4. **Charge the time.** A full parallel comparison with a ten-hour control takes at least 31–32 weeks through recall plus preparation and analysis. Even a deadline as late as S engineering readiness at week 35 would require a start by week **3–4**, earlier by all overhead. Work back from the actual common-lock deadline. The active plan starts LC8 at week 27.6 and finishes LC9 at week 35. A representative early build cannot be assumed. If approval waits on a new 31-week study starting at S readiness, the 30-week gain has already disappeared. Every ten additional control participants cost 3,000 active player hours plus observation alone.
5. **Set the fallback before any lock.** The 15 h option beats the default only if its extra critical wait is under 20 weeks. At 20, 24 and 25 hours the corresponding thresholds are 30, 34 and 36 weeks. If 20 hours already has timely approval, the 24 and 25 hour options save only four and six additional weeks. Select a single independently approved pace for S and H before the common lock or retain ten. Never switch pace for H alone, change an active cohort, cherry-pick outcomes or reuse S evidence after a lock change.

Use the actual final active second plus **168–336 hours** for each uncued recall. The modeled endpoints have no cushion on one side. Prefer an interior appointment with reserved backup inside the window if validated independently. Recompute collisions and release timing for real calendars, including holidays and delays. A missed recall cannot be replaced by cues, recordings or another participant.

## 3. Keep other work from replacing the bottleneck

Each wave needs its own sealed build. Before enrollment clear its scripted references, life calendars and sealed motion draws. Before play verify paired controls and capture permission. After all recalls, admit both packets, complete both reviews and sign both S108 arms. [S125](../m7-animation.md#ak20) requires the independent animation decision too. Retain Exits 63 and 64, the complete non-H approvals, every other exit and the ordered transition rehearsals. Only then start L32. After L36 seal the final candidate, enroll fresh participants and repeat all eight animation fixtures. Preserve strict timestamp order and the common lock.

**Book independent lanes with explicit deadlines.** Starting at each seal, the [timing model](study.py) takes the latest of the following elapsed times and then adds the uncovered approval time. It charges the 25.5 working days of H engineering between the waves. If lanes share staff or hardware, resolve the collision before taking a maximum.

| Lane | Earliest completion from that seal | How to protect it |
|---|---|---|
| S108 | Main references + script check + pre-play gap + play + recall + joint admission + independent reads | Reserve machines, witness coverage, full readers and separate adjudicators. No human reads before joint admission. |
| S125 route review | Time until reviewable material + actual panel service | Isolate a five-person panel from S108, acting viewers and participants. Track branch, worst-case, additional-device and follow-up work. |
| S123 natural motion | Through last play + unfinished capture processing and blind review | Validate integrity privately as material arrives. Leave final ranking, eligible blind comparisons and unresolved findings until all required material exists. |
| Other independent evidence | Time until the slowest applicable job completes | Protect dedicated hardware. Track S120, G1–G10, S39, S44, S47, S86, S101–S116, S117–S124 and the remaining exits individually. Input any uncovered waits. |

**Example.** With independently approved 20 h Continuity, the active review roster and 24 machines, the S108 lane takes 17.80–18.80 weeks after S seal and 18.00–19.00 after H seal. Add a week for extra controls and enrollment, half a week for admission and half a week for approvals **per wave**, and 75.89–77.89 becomes **79.89–81.89**. These placeholders show exposure to delay. They carry no measured probability. One additional week of panel backlog inside an existing two-week gap adds zero to release. A week after the last controlling approval moves the date a full week.

### Concrete capacity checks

* **Controls and clocks.** Keep the 4,800 main reference hours, both outcomes, alternative branches, refusal and recovery, the extra two seeds per pair, reciprocal checks, save/restore, language audits and [all admission trials](../m7-admission.md). Time one full reference on every relevant build. Once 24 main traces run concurrently, more machines can help other independent work but cannot divide a continuous trace. Never accelerate human, thermal or frame clocks.
* **S120 acting.** Reserve 160 fresh first-exposure viewers in each of Q, S and H, 480 total and 960 independent answer scorings before repeats. Keep groups disjoint, including from route viewers. Protect the Q booking before S production pressure displaces it. See [AK15](../m7-animation.md#ak15).
* **S125 route.** Each seal has at least 240 uninterrupted primaries and 13,200 ballots. Each additional device/tier adds 24 primaries and 1,320 ballots. At a hypothetical three minutes per ballot including viewing, five people at 20 h/week need 6.6 weeks per seal. The 15 play weeks alone allow an average of 6.82 minutes per ballot at the minimum matrix, less after late material or extra cases. Time the full run as well as segments. Never drop a long primary to fit the mean.
* **S123 natural play.** [Private draws](../m7-life-trials.md#motion-sampling) cover 160 and 640 five-minute sequences, or 13 h 20 min and 53 h 20 min. Budget at least 130 and 580 blinded judgments across early, late and additional Continuity windows. If H classification starts at last capture, one pass at real time by one 20-hour annotator followed by five independent readers at three minutes per judgment takes 2.96 weeks. H has only 2.2 weeks of overlap at early recall with six reading days. One annotator would delay this wave by about 0.76 week. Two annotators dividing independent material give 1.62 weeks under the same assumptions. Add repeat viewing, alignment, findings and required specialist checks. Keep the common private seed and all initial draws.
* **Long tests.** Protect the [serial runs and checkpoints](../m7-acceptance.md#long-horizon-verification), including S39 at L and final, S44 at O/P/Q and S47 yearly at P/Q/R. At 200 µs per step, ten years from sealed S take 43.8 days or 6.26 weeks. Confirm the candidate binding at final Exit 28. Budget full serial capacity again if needed. A 64-way repeat needs proven matching checkpoints and exact joins. The calculator conservatively reserves a parallel 43.8-day lane at each seal. This adds no wait while human qualification is longer. Preserve prior 40-year evidence. If invalidated, a fresh serial 175.2-day run could dominate the affected wave. Do not charge that contingency twice.

### Engineering and production sensitivity

The [delivery solver](../tools/m7_acceleration.py) retains the same 28 package splits, 75 interfaces and 3,325.5 owner-days. With 34 production days, LC9 and AK20 both finish on day 175. Faster production alone cannot advance S. Reserve eight opening, 30 middle and four final engineers separately from production and assessment.

After signed local S107.Q approval, deliver complete batches at working days +6, +10, +15 and +19. Reserve 17 writers, 17 art and sound staff, 32 translators, an English studio and nine independent locale reviewers. Finish downstream work by +23 and retain all eleven review days. Test neighboring content, translation handoffs, recordings, retakes and recooks before committing. Peak production staffing reaches 66 excluding the studio. Confirm ordered evidence too. Q acting inputs finish on day 126, the day of the ordered Q receipt, which then waits for the viewing.

| Production | Middle engineers | Engineering days | Finish at 10 h, primary review |
|---|---:|---:|---:|
| 34 days | 30 | 200.5 | 104.7–106.7 |
| 40-day fallback | 29 | 206.5 | 105.9–107.9 |
| 59-day fallback | 24 | 225.5 | 109.7–111.7 |

Rebook the whole affected schedule on fallback. See the [batch and staffing analysis](continuity/README.md). The 59-day fallback keeps daily review. The previous 112.1–114.1 weeks also used weekly review.

**Archived 51-day comparison.** This experiment used ten writers for four eight-day sets, a final eight-day downstream handoff and all 11 days of locale review. It held eight art/sound staff, 16 translators, nine text reviewers and a studio. The translators had no gap between 24,000-word batches.

| Team A / middle / H | Middle seat distribution in [plan order](../m7-acceleration.md) | Engineering days | Later ordered receipts vs 59-day schedule | AK15 finish → Q receipt |
|---|---|---:|---:|---|
| 8 / 24 / 4, 51-day content | 6, 7, 6, 1, 4 | 221 | 16 | 133 → 178 |
| 8 / 26 / 4, 51-day content | 6, 7, 7, 2, 4 | 217.5 | 0 | 135 → 136.5 |
| 8 / 26 / 4, 51-day content | 6, 8, 7, 1, 4 | 217.5 | 0 | 134 → 140.5 |

The second option leaves a day and a half after AK15 for Q acting and any other blocking evidence, and the third six and a half days. The best case gained 1.6 weeks against 225.5 days. All three lag the 200.5-day plan. Qualify specialists and prove each batch, including all nine text locales and voice work, before repricing. A later signature or failed Q session can consume the benefit.

## 4. A single repeat can cost more than the review savings

A changed common lock can reopen both waves. A replacement signed S record invalidates the H evidence bound to it. Isolate changes by actual dependencies and follow the [impact closure](../m7-schedule.md#impact--scope-change-closure) and [rerun rules](../m7-campaign.md#record-and-decide). Never narrow the impact set to save time. Preserve the first failure, reproduce it, fix the cause and use fresh people. No added respondents to dilute failed ratings. No more than two reruns per cell. A failed sampled cell voids the clearance for the remaining cells.

For **one affected campaign** with a genuine same-lock repair, no other affected cells and an exchangeable ordering of the sealed sample before the draw, the model gives the following exposure.

| Stage | Unaffected | Mandatory sample | Fresh histories in total | Chance a Continuity run is among them |
|---|---:|---:|---:|---:|
| S | 13 | 2 | 3 | 10.00% |
| H | 43 | 6 | 7 | **26.36%** |

The actual order is deterministic. Never redraw or inspect alternatives to optimize a schedule. In H there are 23 unaffected campaigns and 20 life studies including two Continuity runs. If the first six sorted entries include both arms they are the sample. Otherwise reserve one place for the first entry from the missing arm. For each possible life count in six draws without replacement, clamp it to 1–5, then weight the chance of including either long run. This yields 16,073,047 / 60,964,540. This is conditional on the stated repair, **not** the chance of a defect.

At ten hours, such an H repeat costs at least 11–12 weeks for the affected campaign or 31–32 with a long draw, before fixes, controls, repeat review and other reopened gates. For a long draw at an approved 15, 20, 24 or 25 hours, the respective minimums are 21–22, 16–17, 14–15 and 13–14 weeks. Reserve standby capacity without enrolling extra participants. An invalidated S may require the entire H wave again.

**Why prevention matters.** Suppose independently each rating has a 1% chance of being below three and all others are at least four. The pooled H count passes 94.59% of the time. Enforcing the per-run, hour-100 and final-checkpoint conditions drops that to 35.64%. S gives 65.49% under all those score rules. [The calculation](study.py) counts the zero-low and permitted single-low outcomes per history before applying the stage cap. Real responses cluster and the model omits crashes, other failures and intermediate scores. These are sensitivities, not release odds. A percentile forecast needs actual incidence, repair scope, delays and correlation.

## 5. What to do first

| When | Owner | Evidence that permits the next decision |
|---|---|---|
| M6 handoff | Release lead and qualification lead | Confirm dated engineering assumptions, reviewer skills and conflicts, device inventory, language coverage and availability. Fund relief separately. Keep ten hours as the default. |
| Before the common lock | Independent study lead | Determine whether a representative separate comparison exists early enough. Predefine acceptable bounds, recruitment, analysis, common-lock compatibility and the slower fallback. Abandon calendar credit if the comparison cannot finish in time. |
| Before S107.Q delivery work | Content lead and QA | Reserve the 34-day team and studio or reprice the fallback. Rehearse on unrelated material. Validate throughput, cross-batch changes and translation review. Start qualifying production only at the approved gate. |
| Before each seal | Operations and independent leads | Time masked review trials and device resets. Check all assignments, controls, access, enrollment restrictions, witness custody and alternative appointments. Repeat dry runs for low-tier devices and interrupted sessions. |
| At each signed boundary | Release chair | Compare actual completion by lane, evidence omissions, disagreements, calendar slip and applicable impact reports. Recompute the remaining path. Keep any unresolved condition open. |

Track per-wave remaining active hours on the slowest history, the latest eligible recall, script backlog, human hours by qualified pair, missing evidence, adjudication age, late animation minutes, device reset time and live holds. A count of players finished can reach 42 of 44 while both long H histories still control the date.

## Reproduce

Run from the kit root with Python 3.11 or later and the standard library. No participant records, network or engine binary are needed.

```sh
python3 -ISB designs/release-study/study.py --json > /tmp/sapphire-scenarios.json
python3 -ISB designs/tools/m7_qualification.py --appointments 24 > /tmp/sapphire-calendar.json
python3 -ISB designs/tools/m7_qualification.py --check /tmp/sapphire-calendar.json
python3 -ISB designs/tools/m7_qualification.py --assignments > /tmp/sapphire-dispatch.json
python3 -ISB designs/release-study/check.py
python3 -ISB designs/release-study/render.py --check
```

Use `review_plans.primary` and `assignments.S.primary` / `assignments.H.primary` in the scenario export. The `relief_S`, `relief_H` and `relief` plans change the indicated wave or both. The `fallback40` and `fallback59` plans keep primary readers. Historical `current` and `buffered` preserve four readers and the former 12/20 weekly plan respectively. The `separated_assignments`, `rosters` and `production` keys retain earlier research. Run `pace.py --buffered --json` and `reviews.py --pairs 5 6 9 10 13 26 --hours 20 28 30` from this folder with Python for legacy comparisons.

The calculator opens at ten hours. Presets restore primary readers and set one pace across both waves. The scenario export covers twelve schedules × eight pace combinations. Thirty hours appears only as an arithmetic stress test in this export. Choose one recall schedule per stage. Actual availability, holidays, interpretation, accessibility and excluded time can extend dates.

Rebuild with [render.py](render.py) after deliberate changes. With Playwright installed, run `node designs/release-study/browser.cjs chromium` and repeat with `webkit` to compare all 84 non-stress cases and the four dispatch choices. These tools make no bookings or approval decisions.
