# Can I still leave?

A [Ward Guide](../test_m7_narrative_capture.py) authoring check for the [D37 response window](../../subsystems/04-gameplay-and-scripting/m7-d37-branching-narrative-quests-voice.md#capture-window). The public sign says the road is open or closed. Both worlds offer **Light** and **Leave**. A player can follow the sign or leave unconditionally. The test requires a fresh owner action for either choice. It distinguishes committing Leave from reaching the identical terminal node by timeout.

Run from the repository root with Python 3.9+ and the kit's Rust compiler.

```sh
python3 -ISB designs/tools/test_m7_opportunity.py
python3 -ISB designs/tools/test_m7_opportunity.py --report
python3 -ISB designs/tools/test_m7_opportunity.py --measure
```

The first command includes a [native differential](probe.rs) against the existing Ops crate. The two JSON commands use Python and the measured constants only. Rerun the differential after any kernel change. To review another bounded profile, import [audit.py](audit.py) from the repository root.

```python
from designs.tools.opportunity.audit import Offer, Schedule, Service, review

case = review(Schedule(), Service(120), Offer())
print(case.first, case.witnesses, case.minimum_duration)
for failure in case.witnesses:
    assert failure.phase.cut(failure.service) == failure.slot.cut
```

## What the author can change

The menu opens at gameplay step 100. It needs six steps of reading. Duration 10, opening lead 1 and allowance 8 close it at 119 inclusive. In the base schedule, control 106 first meets the minimum. Its confirmed release leaves 108 first unsealed. Require a current focused Light and a current semantic Leave with direct native bindings. An announcement alone supplies neither.

* With the previous poll's batch coincident just before release, a coincident capture cutoff and no additional acknowledgment delay, polling at 30/60/120 Hz first permits rows 114/113/112. Waiting eight periods gives 122/121/120. All miss. A held reader can let the late press seal and then be refused. A promptly released timeout can remove the target before seal.
* A **noncoincident** 120 Hz example has the previous batch at −1,333 µs, first poll at 7,000⅓ µs and last capture 10,000 µs before release. The poll at 65,333⅔ µs is one integer microsecond short of eligibility. Focus arrives at 73,667 µs. Earliest row 113, delayed row 121. The aligned trace understates the cost by one.
* To keep **119** on the base schedule over every integer 30–240 Hz, use an existing screen whose stable workload proves six naturally empty polls before release, at most 16 changed labels including the two actions, caption available on poll zero and at most 4,166⅔ µs additional acknowledgment. With five empty polls the bound is zero. For a 0–2 ms contract, six is minimal. A 17th label requiring a second batch breaks it even at zero acknowledgment. Never postpone a pending update, reset the limiter or delay a withdrawal to manufacture quiet polls. If these conditions cannot be guaranteed, this remedy is unavailable.
* A stopped cutoff **inside** a response window can lose a fresh activation even when both endpoints work. With credit stopped on pump 16, the missing cutoff is 9 after release. Changing duration alone cannot repair this. Defer incompatible lead cuts before seal. Use a separately admitted untimed definition where appropriate. Require a new gesture on a usable route. Never backdate a press or change a live deadline.

### General profile

The [test family](../test_m7_opportunity.py) crosses 18 opening leads (0–17), nine complete-group agreement gaps (0–8) and four leading pause counts (0–3), then adds one correction schedule. Each of the 649 schedules crosses all 211 integer poll rates, independent real clock phases and a continuous 0–2 ms additional acknowledgment. The last pre-release poll emits a batch. The caption is ready by poll zero. These are synthetic bounds. Neither the eight-period response example nor the acknowledgment range is a human or device threshold.

| Changed singleton labels | Smallest new duration | One shorter fails at input control | Gameplay at settlement | Earliest sufficient exclusive H12 expiry in a separate willing-pair test |
|---:|---:|---:|---:|---:|
| 16 | 25 | 135 | 133 | 143 |
| 17 | 31 | 141 | 139 | 149 |

In both rows, one shorter passes 648 schedules. The losing schedule has opening lead 0, gap 8 and two pauses. The latest control is in a different schedule with lead 17 and three pauses. Never combine maxima from incompatible histories. The H12 column is a conditional admission requirement for independently approved, already armed terms. A new grant requires fresh authority.

## Proof and replay

[phase.py](phase.py) takes release as time zero. Write `U = 1,000,000`, poll rate `h` and capture period `T = U/60` µs. The first usable poll candidate is at `q/h` with real `0 ≤ q ≤ U`, covering either order at coincidence. The release clock has fractional timestamp `δ ∈ [0,1)` µs. Poll i's integer limiter stamp is `floor((q + iU)/h + δ)` up to a common integer. Differences depend only on `r = floor(q + hδ) mod h`. Every physical q admits every residue by varying δ. Evaluate all h residues. Starting at the last nonempty batch, jump to the first poll at least 66,667 integer µs later. Repeat for each 16-label batch. The measured screen has a root, a new focused child, zero to 46 changed siblings and the final decline child. No other dirty work, structural changes or focus churn occur.

For each residue, let i be the later of the final label poll and caption poll. Add acknowledgment interval `[a,b]` after both are current, owner response `[0,wT]` and release age `[0,T)` since the last capture. The exact report time relative to that cutoff spans

```text
[iU/h + a, (i+1)U/h + b + (w+1)T)
```

The sum is connected because its coordinates vary independently. Take every index `1 + floor(time/T)` in this interval. A tie belongs to the next cutoff. The upper endpoint is open. Endpoints and cutoff boundaries are integers in units of 1/(120h) µs. Each nonempty intersection therefore contains an integer representative. Invert it into q, acknowledgment, age and response, then choose δ for the required residue. The report encodes all five values in those units. Physical poll time uses `q120`, and `clock` affects only the limiter. For a **contiguous** safe prefix ending at cutoff k, subtract the supremum at zero response from kT for the exact extra acknowledgment budget. In the base case k = 4 since 111 + 8 = 119.

[timeline.py](timeline.py) separately projects capture, lead, agreement, paid work, receipts and release at one pump per scheduled cutoff. Prepaid four-row groups, eight retained groups, eight receipt slots, at most four new executions, eight total attempts and four releases per pump. The direct neutral choice has reserved command and pending-bank space. A single change may lower the lead or raise it without existing debt. Capture-only refill remains live. A skipped or stopped cutoff expires an attempted optional press. In the correction fixture six private controls 104–109 are discarded. A newly learned pause at 104 moves the minimum to 107. Rebuild six and debit one new control on pump 11. Release 104–107 once with 112 first unsealed. The native ring also holds reader 103 through replacement.

For each funded row u, find the first carry at or after u. Its gameplay step g charges one plus all carries strictly between the minimum and u. Require both `max(g at first opportunity) + 8` and `max(g over the whole response interval) + delivery` to fit the original deadline. This counts overlapping time once. Set `Offer.delivery` for any additional disjoint gameplay reserve, zero in the table. For fixed schedules and stable bindings, the two inequalities are necessary and sufficient for these timing promises. Subtract 100, the **opening** lead and allowance 8 in each schedule to obtain its minimum authored duration. The maximum over schedules is tight. Use only Cartesian products in `envelope`. Split correlated families before union. A missing finite contract, invalid domain or unproved settlement raises `Unknown`. Any credit hole or screen fault withholds duration repair.

The [H12 bank](../test_m7_decision_wire.py) has its own exclusive control expiry. A paused press can settle at control 139, gameplay 108. Expiry 139 fails and 140 suffices given two fresh willing owners. Withdrawal or either missing approval still prevents commitment. No dialogue row grants consent. The ordinary Leave route remains independent. Preserve immediate local suppression and the separately funded first-unsealed withdrawal route even if this optional profile fails.

## Resource and evidence limits

The O5 slab has 7,168 payload bytes. Its supplied Japanese line uses 159 UTF-8 bytes, 155 stored. The two alternative signs use 54 and 57 stored bytes. With 45 old copies both fit separately. With 46, neither fits. At twice the O5 advance proxy the signs need 610 and 644 px. A 643 px single-line slot fails. A generic bell fits but merges the worlds and loses the conditional decision. These checks assume exact public text and stable authorization. Verify actual shaping, disclosure, occlusion, speech, reflow, trusted input, comprehension and voluntary action separately.

The verifier caps inputs at 1,024 schedules and 768 services. Each service has at most 240 residues, three batches, nine polls to caption, 250 ms acknowledgment, 16 response periods and at most 51 candidate cutoffs. The two unions retain one witness per cutoff each. Each schedule needs 160 pump rows, at most 160 carry indices and two lists of at most 51 slots. Work is bounded by two scans of the service residues and cutoff ranges, then one projection and at most 102 binary searches per schedule. Only the first failing review and current work need remain live. The JSON measurement times one untraced envelope, then separately measures Python allocations with prebuilt inputs. Exclude interpreter baseline, inputs, compilation and the native differential. All costs are offline. There is no change to shipping state, clocks, grants, network service or kit budgets.
