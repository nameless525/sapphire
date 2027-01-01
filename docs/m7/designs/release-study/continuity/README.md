# How much faster can Sapphire M7 ship?

[Explore 288 schedules offline](explorer.html) · [Active qualification plan](../../m7-qualification.md) · [Current booking guide](../README.md) · [Reproduce the analysis](#reproduce)

**The 8/30/4 plan targets 105.8–107.8 weeks at ten hours and 75.8–77.8 at the conditional 20-hour pace.** Five weeks come from earlier engineering readiness and 2.4 from assigning review by working day. This keeps the release order, every engineering package, all 58 participants, 4,237 active hours, 1,012 hours of core reading and every acceptance decision. Rehearse the production and reading schedules before counting these savings. They rely on more qualified people at specific times.

**For Continuity, compare two ways to book 13 weeks.** Four one-hour sessions on six days finish in week 13 with three spare days. Five on five finish in 12 weeks and leave a full week of contingency if booked for 13. The first keeps the daily load of the 20-hour option. The second preserves two days away each week. They test different risks to a long-lived world. Neither has validated equivalence. A timetable alone cannot establish that either is appropriate.

**The binding decision may come before implementation starts.** Even 20 hours is conditional. The [active plan](../../m7-life-trials.md#continuity-pace) uses ten. The earlier 8/24/4 plan projected 113.2–115.2 weeks. At the faster engineering date, a fresh ten-hour comparison must begin by **week 4.1–5.1**, less all preparation and analysis, even if the common lock can wait until S readiness. An appropriate early build is unproven. Keep ten if there is no timely independent approval. Production and review improvements alone then target **105.8–107.8 weeks**.

## Decision table

Elapsed weeks from verified M6 handoff. The first timing column uses the same basis as 83.2–85.2. The endpoints change recall from seven to fourteen days for each wave. They are scenarios, not confidence intervals. All twenty checkpoints remain open.

| Option | Content days / middle engineers | S / H readers | Continuity h/week | Comparison | Saved vs 20 h reference | Weekday example¹ |
|---|---|---|---:|---:|---:|---:|
| Historical 20 h comparison | 59 / 24 | 12 / 20 weekly | 20 | 83.2–85.2 | — | 87.19–89.19 |
| Faster production alone | 34 / 30 | 12 / 20 weekly | 20 | 78.2–80.2 | 5.0 | 82.19–84.19 |
| Smaller staffing increase | 40 / 29 | 12 / 20 daily | 20 | 77.8–79.8 | 5.4 | 81.05–83.05 |
| Keep the reader pool | 34 / 30 | 12 / 20 daily | 20 | 76.6–78.6 | 6.6 | 80.05–82.05 |
| **First target** | **34 / 30** | **12 / 28 daily** | **20** | **75.8–77.8** | **7.4** | **79.33–81.33** |
| Four starts, six days | 34 / 30 | 12 / 28 daily | 24 | 71.8–73.8 | 11.4 | 74.05–76.05 |
| Five starts, five days | 34 / 30 | 12 / 28 daily | 25 | 69.8–71.8 | 13.4 | 73.33–75.33 |
| Six starts, five days, stress test only | 34 / 30 | 12 / 28 daily | 30 | 65.8–67.8 | 17.4 | 69.33–71.33 |

¹ The [weekday replay](study.py) uses Monday starts, main reference execution, other parallel lanes and three illustrative one-day holds per wave. See [what moves the date](#calendar). Compare like columns. Adding only the two main runs to 75.8–77.8 gives **76.99–78.99**. All columns assume full availability and timely approvals. Charge further waits on their actual dependencies. The 24 and 25 h plans require separate pre-lock validation. Thirty hours remains outside the plan. Use the [daily dispatch](../../m7-qualification.md#reader-dispatch) for the approved plan. No option authorizes recruitment.

## Why 900 hours cannot be divided by the size of the team

One player in rehearsal (S) and two fresh, independent players in final (H) each carry a single household for 300 active hours. H already runs its two histories together. Each wave also contains 100-hour studies, five in S and 26 in H. Those people stay at ten hours per week. The remaining 24 short histories retain their clocks. With a common Continuity cap `p` the lower bound in whole play weeks is

```text
per wave = max(ceil(300 / p), 10)
finish   = engineering days / 5 + total review days / 5
           + 2 × play weeks per wave + 2 to 4 recall weeks
```

The bound is attained by the modeled appointments below. At 20 h the two waves consume 30 play weeks. Even infinite Continuity speed can save **at most ten** of them. Advancing only the H long players could save at most five if everything else stayed put. With the fixed gate order, starting them early earns zero. Above 30 h all 31 other long histories still bind.

**The release path at the first target** is S readiness at week 36.1 → two days of script reading → 15 weeks of play → 1–2 weeks to last recall → joint admission and four days of reading → S signatures at 53.3–54.3 → 25.5 engineering days through L36 → H seal at 58.4–59.4 → one day of script reading → 15 weeks of play → 1–2 weeks to last recall → joint admission and six days of reading → final decision at 75.8–77.8. At 24 h, signed S moves to 51.3–52.3 and H seal to 56.4–57.4. These are comparison dates. Each real transition needs its own ordered timestamp and all applicable receipts.

The [study rules](../../m7-life-trials.md#continuity-pace) test whether a real person still cares, remembers and can act after returning. Each starts as a local baker on widespread ML Android. In each successive 100 hours preserve visits to a person or successor, place and personal project, a new method or decision and a retained consequence. Keep 1,080,000 active seconds per player, cold returns on both sides of hour 150, twelve private checkpoints every 25 hours, sixty private five-minute S123 draws and an isolated, uncued follow-up. Score each history against all original thresholds. Preserve the first failure. Menus, waits, automated replay, skipped years, repeated lost work and observer time earn no play credit. Save branching, rotating players, shorter proxies and borrowing S evidence would change the question being tested.

## The Continuity choice

[Appointment generator](cadence.py) · [Protected recalls](recall.py) · [Day-loss calculation](risk.py)

| Hours | Starts × days | Play weeks | Days played per person | Spare active hours per person | Observers S / H | Interviewers S / H | Peak weekly starts S / H |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 | 4 × 5 | 15 | 75 | 0 | 5 / 14 | 2 / 6 | 64 / 230 |
| 24 | 4 × 6 | 13 | 75 | 12 | 6 / 18 | 3 / 6 | 74 / 270 |
| 25 | 5 × 5 | 12 | 60 | 0 | 5 / 16 | 2 / 4 | 77 / 284 |
| 30 | 6 × 5 | 10 | 50 | 0 | 5 / 18 | 2 / 6 | 90 / 340 |

These new schedules favor resilience. Reserve a dedicated device for every history, 14 in S and 44 in H including 2 and 7 ML Android units, plus spares and separate control rigs. This removes between-player device reset dependencies. The prior lean 20 h bookings used 10 / 28 devices and 3 / 10 observers. Pay for the difference. None of these counts include staff for validation, animation, breaks beyond the modeled gaps, relief outside the specified shifts, interpretation or adjudication.

* **Preserve rest and separation.** Allow 15 minutes of observer turnover per active hour, 30 minutes between a player's sessions after any checkpoint interview, distinct interviewers, at most five booked days per staff member per week and a separate Saturday shift. Long players begin at 09:00 UTC in this example. At 24 h a normal day starts sessions at 09:00, 10:30, 12:00 and 13:30. Shift later starts 15 minutes for a checkpoint. At 25 h add a fifth start. At 30 h the facility must cover through 18:00. Any extra time needed extends the day or the finish. Confirm local hours, consent, breaks, access and stop rights individually.
* **Reserve the end before the start.** At 24 h, 12 full weeks supply 288 hours. The last 12 finish Wednesday. Hold Thursday through Saturday for at most three lost days per Continuity participant. Keep all shorter histories on weekdays. Rebuild each affected calendar from actual seconds, move checkpoint and capture times by active time and keep sealed draws fixed. No overtime to recover slippage. A fourth lost day extends play.
* **Hold two recall appointments, use only one.** The separate backup exercise schedules a first slot 168.5 hours after the actual last second and a backup two days later, rolling weekend backups to Monday. The backup remains inside 336 hours. It can cover a missed appointment before contact. Never retry a question, replace a first answer or override a failure. All 58 reserves cost 29 additional interviewer-hours. Combined checkpoint and follow-up reservations are 25 h S and 86 h H. At 24 h the allocator needs up to 2 / 7 interviewers across the tested alternatives. Retain at least 3 / 7 plus qualified relief, check real conflicts and rebook before relying on any change. The examples reassign staff across alternatives. They do not guarantee a live replacement.


### How much calendar risk does one day create?

Suppose, purely for sensitivity, each available play day has an independent 2% chance of being lost in full. A player can use at most the booked daily hours. With `n` available days, `k` required and daily loss probability `q`, the chance of fitting is `P(Binomial(n, q) ≤ n − k)`. The H finish is the later of its two histories, so square the one-player cumulative probability. Convolve that distribution with S to count combined play weeks. The shared-site case instead gives both H players the same lost dates. Weeks are reservation buckets. A single day spilling over Friday need not cost seven elapsed days.

| Pace | Both waves fit their nominal play reservations | Expected extra week reservations | 90th percentile of combined play weeks | Both waves fit with one more week each |
|---:|---:|---:|---:|---:|
| 20 | 1.06% | 1.75 | 32 | 98.37% |
| 24 | 80.06% | 0.21 | 27 | 100.00% rounded |
| 25 | 2.63% | 1.62 | 26 | 99.42% |
| 30 | 4.83% | 1.51 | 22 | 99.76% |

**Compare the same deadline.** At 13 weeks each, 25 h has five spare weekdays and fits 99.42% of these hypothetical three-player calendars, versus 80.06% for 24 h. The apparent advantage of 24 h in the first column comes from reserving a longer window. The 25 h option gives up fifteen separate days of returning to the world, adds an hour on every attended day and may select a different group. Use pilot evidence to decide whether that trade is acceptable. At 20 h, reserve week 16 as relief even if the nominal target remains 15.

**Saturday is the weak point.** At 24 h each player needs 75 of 78 dates, so even perfect weekday attendance requires ten Saturdays. With weekday losses held at 2%, increasing Saturday losses to 5%, 10% or 20% reduces the three-player fit to **65.60%, 40.35% or 8.51%**. This calculation separately counts missed dates among 65 weekdays and 13 Saturdays. Check who would be excluded before selecting the six-day study. If two H players instead share all losses at a site with a uniform 2% rate, the two-wave fit is 86.22%. A closure spanning several days needs a separate scenario.

At 30 h, adding the other 31 long histories means all 34 need 50 of 50 days. Under the same independent losses their joint fit is `0.98^1700`, approximately `1.2 × 10⁻¹⁵`. Reserve more time. This calculation assumes free rescheduling within caps, no attrition, no short-study failures and no adverse change in behavior. These are illustrations of capacity, **never release probabilities**.

### What would justify changing pace?

Spacing was associated with performance in [observational game data](https://journals.plos.org/plosone/article?id=10.1371/journal.pone.0275843). A [longitudinal role-playing study](https://pubmed.ncbi.nlm.nih.gov/23363226/) found enjoyment changed across sessions. Neither establishes how a 300-hour household study responds. Equal play seconds may conceal material differences in forgotten intentions, attachment, perceived repetition or ability to return after time away.

1. **Before validation recruitment**, independently preregister the margins, precision, missing-data and withdrawal analyses, access criteria, adverse findings and stop rules. Use full-duration randomized groups against the ten-hour control, comparable devices, builds, languages, player experience and follow-up delays. Test feasibility at 15 first. If justified, use concurrent randomization with a shared ten-hour group across eligible arms. Only share controls that are genuinely comparable and concurrent. Prespecify multiplicity handling, arm selection and power for each comparison. Never select the fastest arm just because a difference was nonsignificant. See [equivalence testing](https://pmc.ncbi.nlm.nih.gov/articles/PMC5502906/).
2. **Measure what the clock changes.** Alongside all current outcomes, privately link each already observed choice to the first spontaneous recognition of its consequence. Record intervening active hours, real days away and cold returns. Compare the three 100-hour intervals separately, including the late return to a person, place or project, first action after an absence, agency, fatigue, access, ability to stop, completion and unprompted recall. Prespecify how missing returns count. Avoid new hints or forced tasks. Count participants as the independent units. Do not count 60 clips or twelve ratings as independent people.
3. **Keep validation separate.** No shared players, revealed material, ratings or qualification credit. Each additional ten validation players cost 3,000 active player hours plus observation, interviews and review. A concurrent study can avoid serial 31–32-week control periods only with prospective independent authorization. If timeliness requires a different build, establish representativeness before relying on it. Three qualifying players cannot validate a pace.
4. **Set a hard decision point.** Every critical interval must fit its independently chosen bounds with no new disqualifying failures or access problems. The study lead and LC17 record the exact approved calendar, rest, relief and accessibility policy before recruitment and the common lock. A 20 h approval cannot authorize 24, 25 or 30. If inconclusive, follow the [registered fallback](../../m7-life-trials.md#continuity-pace). No switching after S or mid-study. A changed common lock reopens both waves.

**Work backward from the real deadline.** With 34-day production, S readiness is week 36.1, LC8 starts at 28.7 and LC9 at 34. A 31–32-week control plus two illustrative weeks of analysis must start by week **2.1–3.1** even with the latest possible deadline. If a representative build first exists at LC8 start, approval at weeks 61.7–62.7 leaves **25.6–26.6 weeks** uncovered against S readiness. Waiting would consume most of the 30 weeks that 20 h saves against ten. If 20 h is already validated on time, 24 h can afford less than four additional critical weeks and 25 h less than six. If 24 h is ready, 25 h buys only two more. Do not delay an already scheduled lock to bank speculative savings. Any alternative lock date itself requires approval.

## Five weeks from production and engineering

The [production replay](production.py) reconstructs all 411 packages, 75 interfaces and 2,714 dependency edges. It checks the active assignments against the manifest, then runs the independent staffing auditor for each alternative. All 20 ordered receipts and each integration finish are no later than in the previous 59-day production schedule. The model keeps eight opening and four final engineers. Production has its own staff.

| Content days | Middle skill counts¹ | Writers / art / translators | Peak production staff² | Engineering days | Owner-days | Finish at 20 h with weekly review |
|---:|---|---|---:|---:|---:|---:|
| 59 | 6 / 7 / 6 / 1 / 4 | 8 / 8 / 16 | 32 | 231 | 3,334.5 | 83.2–85.2 |
| 51 | 6 / 7 / 6 / 3 / 4 | 10 / 8 / 16 | 34 | 223 | 3,334.5 | 81.6–83.6 |
| 40 | 6 / 9 / 8 / 2 / 4 | 14 / 16 / 24 | 54 | 212 | 3,334.5 | 79.4–81.4 |
| 35 | 7 / 9 / 8 / 2 / 4 | 16 / 17 / 32 | 65 | 207 | 3,334.5 | 78.4–80.4 |
| **34** | **7 / 9 / 8 / 2 / 4** | **17 / 17 / 32** | **66** | **206** | **3,334.5** | **78.2–80.2** |
| 31 | 7 / 10 / 9 / 2 / 4 | 21 / 17 / 32 | 70 | 203 | 3,338 | 77.6–79.6 |
| 27 | 7 / 10 / 9 / 2 / 5 | 25 / 27 / 64 | 109 | 199 | 3,340.5 | 76.8–78.8 |

¹ [Skill order](../../m7-acceleration.md#staffing-for-the-active-plan) follows adjacent pillar qualifications. The 51-day row uses a revised distribution that also protects O integration. ² Peak excludes studios. All alternatives keep nine independent text reviewers. English uses one studio except the 27-day case, which uses two.

**Why stop at 34?** With today's division of engineering work, the precedence bound in working days is `max(206, 172 + production days)`. Signed local S107.Q cannot precede day 109.5. Add production, 26.5 days for LC8, 10.5 for LC9 and 25.5 for H. At 34 days both LC9 and AK20 finish on day 180.5. Faster production alone buys nothing. Middle engineering peaks at 30, averages 21.93 and raises full engineering capacity reservations from 4,426 to 4,681 person-days. The current engineering effort and 20% reserve come to 4,001.4. No individual is simultaneously counted on production or assessment.

**Test the actual handoffs.** Deliver complete sets at working days +6, +10, +15 and +19 after the LC0, ED7 and GK0 signatures. The [writing and asset queues](production.py) retain whole tasks. Writing is 68 / 70 / 77 / 75 person-days and art and sound 60 / 64 / 56 / 48. Each batch assumes 24,000 words per translation target and 400 accepted English lines. Finish the last downstream work at +23 and keep all eleven days of final review. This pays 1,129 production person-days and sixteen English studio days. It assumes the words, line readings and assets can actually be partitioned that way. Rehearse a route, linked neighboring content, two locale handoffs and a complete recording cycle. Validate specialist throughput, key stability, retakes, localized performances, alignment and cross-batch changes before committing. Require all final locale reviews and dependent recooks. If the pilot misses, price 40 days or retain 59.

The 31-day experiment adds parallel work on NV2, NW2, OB5, PR2, PX1 and UX11 for 0.6 week beyond 34. At 27 days add BT2, ST3 and ST8, simultaneous last deliveries and two 80-art-day sets exceeding today's 64-day batch limit. This extreme capacity test needs a revised delivery contract. Its extra 1.4 weeks against 34 are poor value for the peak staffing and integration risk.


## Shorter review queues with full reads

[Reader assignments and conflict checks](readers.py) · [Current review contract](../../m7-campaign.md#assign-independent-readers)

Budget four reading hours per working day, no more than twenty per week, with breaks and separate relief. Start scripts only after all references. Start human reading only after all follow-ups in both arms and joint packet admission. Preserve independent judgments, masked ratings, reconciliation and escalation. Stage-specific reader IDs assume separate pools. Check returning personnel against every actual prior exposure.

| Roster | Script readers S / H | Human readers S / H | Days for S scripts / S human / H scripts / H human | Reserved core-window hours | Time saved |
|---|---|---|---|---:|---:|
| Previous weekly | 6 / 6 | 12 / 20 | 5 / 5 / 5 / 10 | 1,280 | — |
| Same pools, daily | 12 / 20 | 12 / 20 | 2 / 4 / 2 / 9 | 1,168 | 1.6 weeks |
| **Expanded, daily** | **12 / 24** | **12 / 28** | **2 / 4 / 1 / 6** | **1,056** | **2.4 weeks** |
| High headcount | 24 / 24 | 12 / 52 | 1 / 4 / 1 / 4 | 1,216 | 3.0 weeks |

**Why 28 H readers?** Each of 24 campaigns requires eleven hours per reader. Each of two Continuity histories requires thirteen. A reviewer can handle at most two of those in six days. At 26 readers all must take two. Even two campaigns plus a five-hour One town read need 27 hours. With fixed pairs, the next size is 28. Twelve pairs each take two campaigns on different routes and one two-hour history. Two pairs each take a Continuity, One town and two short histories. The peak is 24 h, all replicates have different pairs and script assignments exclude the matching human path and policy. S still peaks at thirteen. Only the same readers continue a campaign across service weeks.

**Keep reserve funded.** The faster windows retain only 44 person-hours above the 1,012 required. Keep at least the prior 1,280-hour envelope, reserve the 224-hour difference separately for coverage and extensions, and price training, language specialists, replacement reads, breaks and adjudication on top. Run masked dry trials by language, including missing and contradictory evidence. A failed handoff means more time. Never substitute an automated summary or let a replacement finish someone else's read. The 52-reader option gains just three further workdays and needs twelve additional S script readers.

<a id="calendar"></a>
## What moves the date

The [weekday experiment](study.py) uses a Monday 09:00 UTC M6 start, engineering in eight-hour weekdays, no holidays, next-morning service after handoffs and Monday play starts. It inserts strict ordering at each transition. Book 24 independent continuously running machines per seal for the 24 main 100-hour references. Extra seeds, controls, both outcomes, branches, eligibility, calendar proof and sealed draws remain mandatory. Twelve machines require a second batch. No human clock is accelerated.

Three illustrative weekdays **per wave** allow for outstanding pre-play work, admission and approval. Replace them with actual elapsed needs. The signed time follows the latest of four independent lanes plus the approval hold. Recompute for shared resources or unavailable material.

* **History.** Use actual appointment endpoints, both packets, all reads and both S108 decisions. At 24 h with 34-day content and expanded review, the protected first slots give 74.05 weeks. Using every backup instead gives 75.33. Consuming the three spare days for each long player gives 75.33 with first slots and 75.48 using all backups. These are separate scenarios. Never count backup answers twice.
* **Natural motion.** Even waiting for every last capture, two annotators at four hours per weekday can classify 160 and 640 five-minute draws in two and seven days respectively at playback speed. Allow another one and two days for 130 and 580 blind judgments at three illustrative minutes each across five independent reviewers. At 24 h a single classifier moves the early date from 74.05 to 74.62. At 20 h the shift is 79.33 to 80.19. Price alignment, rewatching, findings and added exposures separately.
* **Route review.** A different five-person panel at four hours daily for 13,200 ballots at three minutes takes 33 working days from available material. Add each required device, uninterrupted primary, worst case, branch and unresolved finding. Repeat all [eight animation fixtures](../../m7-animation.md#ak20) at final. The 480 S120 first-exposure viewers across Q/S/H remain separate.
* **Long tests and other holds.** Reserve the [43.8-day serial example](../../m7-acceptance.md#long-horizon-verification) in parallel at each seal. Preserve prior forty-year evidence. Invalidation can expose 175.2 days, enough to dominate either study. Keep S39, S44, S47, all other applicable tests, Exits 63–64 before S125, all non-H signatures before H and all final gates including Exits 62 and 65. No unmeasured test is waived.

**Earlier engineering can squeeze test time.** At 34 days the Q acting inputs finish on day 126, just six and a half days before the ordered Q receipt versus 40.5 with 59-day production. An illustrative independent stress run charges one day after L, nine after O, nine for P, ten for Q and four for R, overlapping the shorter independent runs within each phase. R then clears at day 174, leaving only 6.5 workdays to S. With 59-day production, ending on the first possible day leaves V1 to V3 for late, and the same stress run slips S by eight days. One more engineering day brings them back. Test real throughput, rigs and the viewer calendar. A later signature on the critical path consumes savings directly.

**Avoid a repeat before buying more throughput.** Before sealing, replay disjoint diagnostics on the actual low-tier path. Cover cold restore just before and after hour 150, consequence persistence across households, changes of career, ordinary repeat activity, annual transitions, save recovery and interrupted capture. Privately verify clocks, continuity and custody during collection without cues or early human judgments. Keep every draw and original. A same-lock H repair to one campaign can require seven fresh histories, including a possible 300-hour draw under the [registered sampling rule](../README.md#4-a-single-repeat-can-cost-more-than-the-review-savings). At 20 h a single such long repeat costs at least 16–17 weeks through recall before repair and review. A changed common lock can reopen both stages. Preserve full impact closure, withdrawal rights, first failures and the two-rerun limit.

## Which structural changes deserve investigation?

**Explore advancing physics implementation before increasing daily study burden.** The [counterfactual audit](phase.py) changes the phase boundary on an in-memory copy. Under 34-day production, four qualified middle slots become available at day 135.5. They could cover L32, L33.stet_schema, L33, L34 and L35 through 156, before LC9 begins on 170. Keep the spike stop before cooker and solver. Move all 38 owner-days including coordination, keep L36's five working days and 6.5 owner-days after signed S, and still seal and qualify a fresh final candidate. This brings the 20 h target to **71.7–73.7** without additional play hours per day. Combining it with the unapproved 24 h schedule gives **67.7–69.7**. The ceiling is 4.1 additional weeks before recertification or rework.

**No credit under the current order.** The [acceptance register](../../m7-acceptance.md#L569) explicitly requires signed S before L32. The original auditor rejects early implementation in every tested case. The alternative passes staffing and dependency checks only under revised phases. It needs explicit redesign of the phase contract, spike dispositions, dependencies, timestamps, tests and tracker. Prove subskills, shared shader and cooker behavior, fallback and device coverage. Recheck S21, S24, S43, S39, S47 and all affected evidence on the final artifacts. Bind content and platform inputs before S, compare clean build outputs and restored behavior, and test deliberate changes to shared data. Keep full final verification. An opt-in desktop solver still shares skinning, assets and tick orchestration with mobile. Only pursue this if all additional serial work costs less than 20.5 days and the revised safeguard is independently accepted.

**Reject overlapping S and H studies.** Both rely on the outcome of S, including its last recall, both S108 decisions, independent animation review and S125. Starting H on a speculative build would expose the final cohort before the rehearsal could protect it. Matching bytes cannot restore that safeguard. Keep the [release order](../../m7-campaign.md#study-start), new participants, separate controls and strict candidate timestamps intact.

**Keep weekday staffing.** [Replaying the historical 8/24/4 queues](shifts.py) on fixed five-day weeks moved 740.5 person-days to weekends for just a day and a half saved, 323 to 321.5. Holding seat order, Monday handoff and weekday production fixed, relaxing all but one engineer's calendar while imposing the ten-half-day rolling constraint gives a lower bound of 321 days across its 21 possible masks. The result assumes a whole-week S wait and leaves Sunday handoff conflicts unpriced. It cannot be added to the other savings. Continuous seven-day relays would require different package ownership, overlap and handoff pricing.

## Decisions in order

1. **Release and study leads at M6 handoff.** Establish the real lock deadline and admissible validation build first. If the control calendar cannot fit, protect the default. Keep any new pace experiment separate from qualification.
2. **Engineering and content leads before S107.Q.** Prove the 34-day handoffs, actual specialists, ordered evidence and spare equipment. Fall back to the 40- or 59-day plan if needed. Do no qualifying production before joint approval.
3. **Independent review and lab leads before dispatch.** Rehearse 12 / 28 readers, reserve relief, two motion classifiers and first and backup interview capacity. Test the actual experience on ML Android, paid setup and excluded time. Keep weekly holds if day-level service fails.
4. **Release chair at every gate.** Use actual latest completion, investigate missing evidence, and recalculate the remaining path. No predicted finish changes an open decision.

## Reproduce

From the kit root, use Python 3.11 or later. All planning code uses the standard library. The optional browser test uses an installed Playwright browser. No personal data or engine execution is required.

```sh
cd designs/release-study/continuity
python3 -ISB check.py
python3 -ISB study.py --json > /tmp/m7-comparisons.json
python3 -ISB production.py --full > /tmp/m7-production.json
python3 -ISB cadence.py --json > /tmp/m7-appointments.json
python3 -ISB recall.py > /tmp/m7-backups.json
python3 -ISB render.py --check
node browser.cjs chromium
node browser.cjs webkit
```

The comparisons cover seven production schedules under the existing phase order plus five counterfactual phase schedules, six common paces and four review plans. The production export includes all engineer and content assignments. The cadence export includes every active session and interview for the two recall endpoints. Backup minutes are UTC minutes from the first Monday midnight. Alternate phase job records retain the solver's slot and half-day units. Run [render.py](render.py) after deliberate assumption changes. Use the live qualification plan and tracker for execution. The historical weekly roster, 30-hour stress test, early physics and other exploratory cases carry no scheduling authority.

