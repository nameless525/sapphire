# The ferry opens one tick early

[Try it on the quay](../../m7-afternoon.html#gate) · [Original morning](README.md) · [Reopening policy](holds.py) · [Verification](../test_m7_holds.py)

A player takes the gangway at 11:59:20. The town expects to wait 8.8 seconds. Let it reopen **one fifth of a second early**. The keeper changes the order of travel, and now the observatory and the glasshouse both miss setup. Keep the gate closed one more tick and **every workshop opens**.

The same trick matters when helping someone. If a messenger says “I can't tell you which delivery is late yet, but take the lap and awl,” can a player trust them? Could the keeper fix the problem by sending someone else first? Who waits longer?

## Reproduce the turn

From the kit root, run the following. The two reports differ by a single tick. Every tick is 1/60 s. Times in the tables count from 11:59:20.

```sh
python3 -ISB designs/tools/afternoon/interrupt.py --request 0 --duration 516 --delay 400
python3 -ISB designs/tools/afternoon/interrupt.py --request 0 --duration 517 --delay 400
python3 -ISB designs/tools/afternoon/interrupt.py --check
python3 -ISB designs/tools/test_m7_holds.py --deep
```

| Hold | Carrier order | Shuttle at desk | Lap at desk | Awl at desk | Flag at 264 |
|---|---|---:|---:|---:|---|
| 516 | 1 2 4 3 | 1,056 | **2,112** | **1,608** | Dark |
| 517 | 2 4 1 3 | 1,645 | 1,693 | 1,105 | Dark |
| 528, requested at tick 97 | 2 4 1 3 | **1,753** | 1,801 | 1,213 | Dark |
| Last accepted stop | | 1,752 | 1,884 | 1,296 | |

The third row needs the one backup that the first row has no space for. The [original flag](README.md) still works on its 854 inputs. It fails as soon as the allowed durations include 516 through 528. Even perfect information cannot make one loan slot suffice for the first row.

## Count every morning

Keep the [four-ticket rules](../gangway/README.md). The player can ask for the crossing at any tick 0–852 and keep it for 1–528 ticks. The gate learns the length only on release. Its budget before the request must still allow 528. The four unopposed starts are 2 at 180, 4 at 264, 1 at 768, 3 at 852. A request wins a tie. Any traveler on deck can finish. The 504 ticks until deck clearance are separate from the final walk to a receiving desk.

A launch at `s` cannot be changed by a later request. Group rows by the number already launched and by the exact reopening `x`. For a particular prefix, let `c` be the last launch plus 504, or zero for the empty prefix. A request `q` belongs to that group precisely when it lies in the prefix's row below and `x−528 ≤ max(q,c) < x`. Its duration is `x−max(q,c)`. Hence each group is a consecutive interval of request ticks. Keep the two endpoints and recover every input. Resume the original gate with an empty deck and no remaining interruptions.

Write `y=max(x,180)` and `v=max(x+84,480)`. The suffix lists tickets in launch order. Earlier tickets keep their original starts.

| Request | Reopening | Suffix | New starts in suffix order | Missed setup |
|---|---|---|---|---|
| 0–180 | 1–299 or 517–708 | 2 4 1 3 | y, y+84, y+588, y+672 | Shuttle if x ≥ 625 |
| 0–180 | 300–432 | 1 3 2 4 | x, v, v+504, v+588 | Awl |
| 0–180 | 433–516 | 1 2 4 3 | x, x+504, x+588, x+1,092 | Lap and awl |
| 181–264 | 684 + duration | 1 3 4 | x, x+84, x+588 | Awl |
| 265–768 | 768 + duration | 1 3 | x, x+84 | Shuttle if duration ≥ 445 |
| 769–852 | 1,272 + duration | 3 | x | Lap if duration ≥ 109 |

Why the one-tick cliff? Ticket 2 must leave by 1,020. Ticket 1 can take the tie only if ticket 2 can follow 504 ticks later. Exactly at 516 it can. At 517, ticket 2 has to go first.

**450,385 inputs**, including one uninterrupted crossing, reduce to 2,293 reopenings and 2,113 distinct launch records. The unopposed day shares a launch record. Weight each reopening by its request count. All arrive on time on 285,570 inputs. The shuttle alone misses on 45,906, lap alone on 35,280, awl alone on 68,425, and both lap and awl on 15,204. Counts describe authored possibilities. No probability model for players is assumed.

## One public bit, three separate tests

Use the same proposed public bit in three alternate designs. They share the supply gate. Their purses, loans and seats remain separate. **Amber** must include every late awl and exclude every late shuttle. A fully stocked morning can be either color. This is advice about a safe action. Reporting an actual delay requires the stricter rule that amber means a late awl exactly.

| What the visitor wants to preserve | Amber | Green |
|---|---|---|
| [Any workshop](README.md) at the square | Pack lap and awl | Pack shuttle and lap |
| [Ten minutes with Dad](../bells/README.md) before the setup bulletin | Ask for E | Ask for L |
| [Two lanterns](../bells/carts.md) at separate counters | If East's private lamp is dark, East asks first. Otherwise second | East asks second |

For the garden use ordinary walks and the revised 12:59 first bell. A missing shuttle forces L. A missing awl forces E or M. This proves the separation requirement. For the carts, West always takes the first call. East alone gets the post, keeping its own **punctual** awl-stop comparison at 1,212. That lamp is dark only on a late awl or on a late shuttle from a pre-first hold. Amber therefore resolves the ambiguity exactly. If the private lamp might also be delayed, use the factual awl report instead and ignore the lamp.

### A single snapshot

When the only observation is whether one ticket has launched by a given tick, the [two-slot interval calculation](README.md) still applies. A tool can be needed after a yes when its earliest witness has launched. It can be needed after a no while any witness still has to launch. A history missing two tools contributes to both sets. For Dad separate every late shuttle from every late awl.

| Ticket | Two slots only | All three tests |
|---|---|---|
| 1 | [768, 1213) | [1212, 1213) |
| 2 | Empty | Empty |
| 3 | [1380, 1381) | Empty |
| 4 | [792, 1021) | [792, 1021) |

Ticket 4 at tick 906 can directly settle the awl question even with ±114 ticks of sampling error. One more tick of uncertainty can make an early and a late awl indistinguishable. A stop observation follows the same table shifted by the ticket's travel time, 540 ticks for tickets 1 and 2 or 504 for 3 and 4.

## Receiving late news

Give each launch its own unknown delay from zero through L ticks. The clerk gets one reliable arrival per ticket with its identity and **arrival time**. There is no source timestamp or request ID. The arrivals may change order. Process the whole tick before announcing the answer. Delays here model information within the game. They do not change simulation authority or permit retroactive commands.

| Maximum delay L | Earliest certain awl report | Earliest safe advice |
|---|---:|---:|
| 0–336 | 516 + L | 516 + L |
| 337–444 | 264 + 2L | 516 + L |
| 445–527 | 264 + 2L | 264 + 2L |
| 528–545 | 792 + L | 792 + L |
| 546 or more | Impossible | Impossible |

With L = 400, the player can take a safe action at 916. A definite public statement about the awl must wait until 1,064. At L = 545 the town can still answer at 1,337, before the carts seal at 2,340.

### The clerk's rule

Use the time from the chosen column. Light **amber** if both tests pass.

1. Ticket 1 reported by `516+L` or ticket 2 reported by `180+L`.
2. Ticket 4 has yet to report, or the report of ticket 1 preceded that of ticket 4 by **more than 42 ticks**.

The clerk can use two early indicators and a 42-tick timer. Start the timer when 1 reports. On receipt of 4 record whether that timer had already expired **strictly before this tick**. A timeout and a report on the same tick do not qualify. The [reference implementation](holds.py) reads only the observed prefix.

**Sufficiency.** On every late awl, 1 departs at least 588 ticks before 4. The table also puts either 1 at or before 516, or 2 at 180. Even with 545 ticks of delay the reports stay at least 43 ticks apart in the right order. If the awl is on time, 4 departs at least 504 ticks before 1. Its report cannot trail 1 by more than 41. To finish the proof, check when a timely 4 must already have reported.

* A report of 1 by `516+L` puts the true launch of 4 at or before `12+L`. Even adding L again meets the cutoff.
* A report of 2 by `180+L` leaves only two possibilities. Either 4 left at 264, or 4 left at `y+84` with `y ≤ 180+L`. For L < 337 this forces y ≤ 299. For advice alone we can ignore rows with neither shortage. The shuttle misses in this branch only when y ≥ 625, impossible until L reaches 445. For larger delays, `y+84 ≤ min(792,264+L)`.

At L = 545, a timely awl can trail report 1 by at most 41 ticks. A late awl trails it by at least 43. With equality classified as normal, both 41 and 42 work as thresholds. Only 42 leaves a positive margin on both sides.

**Necessity.** Compare two true launches of one ticket at a and b. If their distance is at most L they can arrive at the same tick. Otherwise they can both be absent until the earlier launch plus L. With independent delays, indistinguishable choices for each ticket combine into an indistinguishable prefix. So two mornings first become distinguishable at

```text
L + min { min(aᵢ,bᵢ) for every ticket i with |aᵢ−bᵢ| > L }.
```

An empty minimum means never. Take the maximum over pairs requiring opposite answers. This is also sufficient for a binary question since no delivered prefix can still belong to both classes. For general advice with more than two incompatible alternatives, pairs alone may miss a conflict. The proof here uses the special two colors.

* For the `516+L` branch use request 0 with duration 516, versus request 0 with duration 517 for a factual post or request 97 with duration 528 for advice. The latter always requires the other bag. Neither side need report through `515+L`.
* For the later branch set `y=min(708,180+L)`. Compare the first row of the launch table at x=y with the hold requested at 181 for 528. Tickets 1, 2 and 3 can have identical receipt times. Ticket 4 must separate them, first at `y+84+L`. In the advice branch y is at least 625, so opposite actions are forced.
* At L = 546 compare (115,528) with (181,1). The launches in ticket order are (1231,643,1315,727) and (685,180,769,1273). All four pairs can share the later receipt. The first requires a late break with Dad, the second an early one. Even storing the full arrival history cannot help.

The [tests](../test_m7_holds.py) construct every tight pair. In `--deep` mode they also push the clerk's rule in both adverse directions for every record and L. For a fixed reporting tick the answer can only move away from amber if 1 or 2 arrives later or 4 arrives earlier. Ticket 3 is ignored. The two extremes therefore cover the entire box of arrival times.

**If only the bag matters**, the clerk can do better. Allow three possible packing recommendations. The [lost-message test](lost.md) proves that all three crafts can remain available with up to 696 ticks of independent delay. At 546 ticks no pair of fixed bags can do this. The new advice does not give Dad a break time.

## Who pays if the town keeps the old flag?

Consider a separate counterfactual. Keep all earlier launches, the original two bags, a flag at 264 that must also decide Dad's break, and sufficient service for a person with just **one** loan slot who can check the four stop lamps once. The second visitor may choose the time of this single glance in advance. Never change a start until the player has actually released the gangway.

At reopening, try every remaining FIFO order at its earliest legal starts. Preserve the original when it works. Among repairs first minimize how many people leave later, then total positive delay, then how many starts change. Just two bands change. Both precede the first launch.

| Reopening x | Before | After | New launch times in travel order | Person kept waiting |
|---|---|---|---|---|
| 433–516 | 1 2 4 3 | 2 4 1 3 | x, x+84, x+588, x+672 | Ticket 1 waits 588 more ticks |
| 625–708 | 2 4 1 3 | 2 1 3 4 | x, x+504, x+588, x+1092 | Ticket 4 waits 1,008 more ticks |

The first change breaks an actual tie differently. The second waits for a reversal even though 4 could depart. At x=708 the new last launch is exactly the permitted 1,800. A dark flag now allows only an awl shortage. Carry shuttle and awl and ask Dad for E. On a lit flag carry shuttle and lap and ask for L. East's punctual private lamp alone now resolves the carts.

The new order changes **18,774 mornings**. One person waits longer on each. Total positive delay over the test set is 12,538,512 ticks. A particular traveler can lose **16.8 seconds**. A single stop-lamp observation restores the one-slot offer in [1308,1753). This loses the original late window on the broader input set. The gate has no license to impose these costs on a player. Prefer the information fix for two slots.

**Price under these commitments.** Keep the original preemption policy through the hold. The hold at 181 for 528 ticks then forces 1, 3, 4 to leave at 1212, 1296, 1800. A dark flag must therefore protect an early break and cannot permit a missed shuttle. At 625–708 starting with 1 would strand 2 past its launch deadline. Sending 2,4 first misses the shuttle. Sending 2,1,4 first puts 3 past its deadline. Only 2,1,3,4 remains. Thus 4 must lose at least 1,008 ticks. At 433–516 sending 1 first either fails a deadline or loses two tools even at the earliest starts. Of the remaining orders 2,1,3,4 delays two people by at least 504 apiece. The sole feasible way to delay only one is 2,4,1,3, costing at least 588 ticks. Each lower bound holds even if the keeper is allowed to insert waits.

**Fewer people moved.** Let ticket 3 keep its original appointment in the first band. The lap is now the only missing item on those mornings. Change the dark bag to lap and awl. The number of altered traveler starts falls from 71,526 to **56,322** across all inputs, with the same delayed people and peak loss. The one-slot window narrows to [1644,1753). In fact for a preselected glance at t in [1308,1753), retain that appointment exactly where `x+1128 ≤ t` so ticket 1 has visibly arrived. Any earlier glance would leave only lamps 2 and 4 on, just as in a shuttle shortage. The [counterfactual](holds.py) keeps this alternative separate. A faster total or a larger opportunity count is insufficient grounds to replace a town's timetable.

## Preserve every timely kit

There is a better trade if the same flag can wait. Ask at **792** whether ticket 4 has launched, 8.8 seconds later than the old sample. Preserve every kit that made setup on the same input. Apply either change below only at pre-first reopenings x = 433–516. Leave every other departure alone.

| Goal | Launch tickets and times | New wait | What each visitor can count on |
|---|---|---|---|
| Limit each delay | 2 at x, 1 at x+504, 3 at x+588, 4 at x+1092 | 1 and 4 each wait 8.4 seconds longer | The lap makes setup. The awl still misses. |
| Fewer people waiting | 2 at x, 4 at x+84, 1 at x+588, 3 at x+672 | Only 1 waits longer, by 9.8 seconds | Both kits make setup. |

Both schedules restore the one-slot glance in [1308,1753). Every formerly on-time tool stays on time. A dark flag means precisely that the awl is late. Keep the original two packing lists, ask Dad for E on dark and L on lit. At the carts West can ask first and East can ask first on dark, second on lit. The private comparisons are unnecessary.

With the fixed gate before the hold, the preceding lower bound at x=516 rules out a peak below 504 ticks even with free information. The two displayed choices attain the minimum peak and the minimum total positive delay respectively. The second adds 8,939,952 ticks across all inputs, compared with 15,325,632 for the first. This is still a cost to a real person on each changed trip.

**Why 792?** For the maximal hold at request 180, the on-time awl requires 2,4,1,3. Ticket 4 leaves no earlier than 792. The shuttle misses, forcing L. For the next request, ticket 4 leaves at 1,800, forcing E or M. No earlier launch comparison of that carrier separates those obligations. In both proposed policies, all timely awls have left by 792 and all late awls start at 1,068 or later. The town still needs permission to announce even this single fact.

## What if the clerk can only ask yes or no?

The [question compiler](questions.py) has a different cost model from the timer. Each question asks if one ticket has reported by one **fixed** tick. The clerk can schedule all questions before the crossing, or consult a saved record and choose the next question from the previous answers. A clerk without permission to look back cannot use the latter scheme. The goal is a factual awl post before the carts seal. A single event-based timer like the one above is outside this question language.

| Maximum delay L | Fewest fixed checks | Fewest answers on the longest path with saved records |
|---|---:|---:|
| 0–228 | 1 | 1 |
| 229–281 | 2 | 2 |
| 282–480 | 3 | 2 |
| 481–504 | 4 | 3 |
| 505–524 | 5 | 3 |
| 525 | 6 | 3 |
| 526–532 | 7 | 3 |
| 533–536 | 9 | 4 |
| 537–538 | 11 | 4 |
| 539–540 | 13 | 4 |
| 541 | 17 | 5 |
| 542 | 19 | 5 |
| 543 | 25 | 5 |
| 544 | 35 | 6 |
| 545 | 69 | 7 |
| 546 or more | Impossible | Impossible |

**Check the lower bound with no optimizer.** Take two histories with different answers. One ticket with launches u < v separates them exactly for question ticks in [u+L,v). If none of the chosen tests lies in such an interval, each ticket can give identical answers in both histories. Even for multiple questions on the same ticket choose equal arrivals where the arrival intervals overlap. Otherwise use the two nearest endpoints. With no separating threshold between them, all answers agree. A question about a stop can be normalized by subtracting its travel age under the same delay contract.

Write N(y) for the normal reopening with y in 517…708 and D(z) for the late opening after ticket 2 has left, z in 685…1,212. Their launches, this time in **ticket** order, are

```text
N(y) = (y + 588,   y, y + 672, y +  84)
D(z) = (z,       180, z +  84, z + 588)
```

**Short delays.** Up to L = 228, ticket 4 by 1,020 is decisive. At 229…281 ask if 1 reported by 767. If so the awl is late. Otherwise call it normal if 4 reported by 792 + L. Every late opening puts the fourth launch at least 588 after the first. A late row passing the second check therefore reported 1 by 204 + 2L ≤ 766. For necessity, N(708) against reopening 433 requires ticket 1. Request 265 with duration 528 against D(1,212) requires ticket 4. At 282…480 those requirements still hold. But N(708) against D(1,212) and opening 180 against 486 both defeat any ticket 1 check. Their respective ticket 4 thresholds must be ≥ 792 + L and ≤ 1,073. Two checks no longer suffice.

**Long delays.** Start at L = 282 with three checks. If 4 reported by 980 call it normal. Otherwise if 1 reported by 1,104 call it late. Of the remainder, 4 by 1,272 guarantees normal. These cover all rows through L = 480. For larger L, before calling the rest late, cover the tail of N(y) starting at y = 1,189 − L. Divide it into blocks of width w = 1,092 − 2L, truncating the last. At each block start a, test whether 1 reported by a + 587 and 4 by a + 1,175 − L. NO then YES guarantees normal. Each N(y) in the block gives this pattern. Every D(z) either gives the first YES or the second NO. If a > 180 + L replace the remaining tests by one question. A NO on ticket 2 by 180 + L is normal.

For L = 481…545 the following opposite pairs have **disjoint sets of possible separating questions**. Substitute the launch tuples into the interval rule above, or check the sets in [verify_lower](../test_m7_holds.py).

* Compare opening 433 to 299, then to 517. Compare N(97 + L) to D(685).
* At each block start compare N(a) to D(a + L − 504). This needs ticket 1 in [a + 2L − 504, a + 587] or ticket 3 shifted 84 ticks later. At the one-question tail, 2 in [180 + L, a − 1] is also available. Stop there.
* For a full two-question step also compare N(a) to D(a + 588 − L). This needs 4 in [a + 84 + L, a + 1,175 − L]. Both principal ranges have width w and advance by w per block.

**Saved records.** A depth h binary tree has at most 2ʰ − 1 internal questions. Asking them all on a fixed schedule bounds the optimum F for that model. Thus at least ⌈log₂(F+1)⌉ answers are needed on some path. Place all the ticket 1 questions in order, appending the ticket 2 question if present. Add an imaginary NO to the left and YES to the right. Ask at the lower midpoint and keep a half between a NO and a YES. When the two become adjacent, their gap selects the corresponding ticket 4 check, starting with 980 and 1,272. A left NO from ticket 2 already proves normal. The search requires no global ordering of the actual answers. This meets the depth bound. The deep test follows *both* branches whenever uncertainty permits, for all 546 feasible delay limits and every launch record.


## Reproduce the receipt bound

The [Rust solver](clock_filter.rs) accepts arbitrary labeled histories with one to sixteen independent receipts on a common clock. Feed it the factual awl labels, or substitute your own small scene. From the kit root run the following with a Rust 2021 compiler.

```sh
scratch=$(mktemp -d)
rustc --edition=2021 -D warnings -C overflow-checks=yes -O \
    designs/tools/afternoon/clock_filter.rs -o "$scratch/clock"
python3 -ISB designs/tools/afternoon/interrupt.py --cases > "$scratch/quay"
"$scratch/clock" --cases < "$scratch/quay" > "$scratch/deadlines"
tail -4 "$scratch/deadlines"
python3 -ISB designs/tools/test_m7_holds.py --deep --native "$scratch/clock"
"$scratch/clock" --bench-cases < "$scratch/quay"
```

The header is `m7-clock 1 K N LMAX`. Give N rows in history ID order, each a 0 or 1 label and K unsigned 32-bit event ticks. The solver returns the earliest tick that always determines the label and a pair proving that tick necessary, for every integer delay from 0 through LMAX. Ties choose the lowest pair of one-based IDs, label 0 first. `inf` means a permanent collision. With a single label there is nothing to learn and the tick and both IDs are zero. All receipts must eventually arrive under one bound. Lost reports, correlated latencies and clock drift need their own model.

**Skip an entire family only with a proof.** Index the less frequent label by recursive median splits of its widest time interval. Keep each opposing history intact as a query. For a query tick x and a node interval [a,b] on one axis, let u = min(x,b) and d = max(0, max(x,a) − u). Until lag d, *every* history below this node is distinguished by tick u + L at the latest. Compare u to the best known lower bound after subtracting L, using the node's lowest ID for ties. That lower bound never decreases with lag. A successful comparison therefore certifies all the way to d − 1. Jump to the largest certified d. Descend if no axis works. At an actual pair, the exact cost before adding L is the minimum earlier event among axes with gap strictly greater than L. A Fenwick tree stores running prefix maxima for the lag sweep. No table of history pairs or absolute times is needed.

On the quay this examines **8,785 actual pairs** and 13,526 node bounds out of 1,019,160 possible pairs. It can still take quadratic time. The solver limits the request to 262,144 histories, 65,536 lags and 64 MiB of input. It charges the full axis count for each scan up to 2²⁸ and reports an error before returning any partial curve if that allowance runs out. Parsing, index construction and prefix queries cost additional work. Never interpret refusal as an impossible promise.

**Memory and timing.** On the Apple M5, rustc 1.99.0, one warm run and nine rotated passes over the quay gave 0.325 ms for the tree and 3.068 ms for the fastest direct method, which sorts the separating events. Both include constructing the working vectors and reading the answers. They exclude parsing, printing and validation. All 547 answers and witness IDs agree. The tree needs 77,996 B of vectors beyond the shared 143,684 B input. The direct control needs 6,564 B. The tree lost on the wide 16-event cloud (3.887 vs 2.374 ms) and with a single minority record (34.2 vs 14.5 µs). Keep the direct method. Use `--bench` on the synthetic controls and `--bench-cases` on the scene before choosing.

## Could a different opening avoid the waits?

Let the keeper change even the unopposed plan. Keep FIFO, the same launch windows and clearances, and the right to request a full hold on any tick 0–852. A decision may use only what has already happened. These conditions **force ticket 2 at 180** if no request has come yet.

The first launch s must precede tick 493. A request then would otherwise reopen at 1,021, too late for ticket 2. Now request at s+1 and hold for 528. Reopening is at s+1,032. Sending 1 first strands 2. Sending 2 first leaves only the order 1,3,4, since reopening is at least 1,212. The last start must satisfy s+1,032+588 ≤ 1,800. This forces s = 180.

Preserving every formerly timely kit forces **4 at 264** and **1 at 768** too. These are their first legal starts. Postpone 4 and request at 265 for 528. Reopening at 1,212 loses the awl. Postpone 1 and request at 769 for 528. Reopening at 1,297 loses the shuttle. The final unopposed start can still move.

Thus each of the 15,204 inputs that caused a double shortage interrupts the gate before its first launch, even with the wider choice of plans. For each of the six FIFO orders, inserting waits can only make each subsequent start later. It cannot improve a setup deadline, the number delayed, the worst delay or the sum of positive delays. The [independent check](../test_m7_holds.py) tries every possible first launch and prices each earliest continuation. On each double shortage, requiring at most one backup leaves the same two possibilities at earliest starts, with peak and total delays of (504, 1,008) or (588, 588) ticks. The bounds on those costs and the 792 launch sample for ticket 4 therefore apply to all such causal plans. A count of *changed* starts needs separate care since a wait can cancel an advance.

## What does it cost to announce the fact immediately?

At L = 527, a timely awl can report at 1,319. The clerk must answer at **1,318** to match the earliest certain report. At L = 528, both times become **1,320**. One more tick of possible delay actually **saves one question** under this moving deadline.

Use `questions.tree(L, earliest=True)` or `questions.bulletin(L, ask, earliest=True)` for the original town order. Keep the same fixed comparisons and saved-record permissions as before. Every comparison must now be available at the earliest factual reporting tick T. The clerk processes that whole tick before publishing. The default still allows until the carts seal.

| L | Fewest fixed checks by T | Fewest saved answers on the longest path |
|---|---:|---:|
| 0–294 | 3 | 2 |
| 295–378 | 3 | 3 |
| 379–504 | 4 | 3 |
| 505–525 | 6 | 3 |
| 526–527 | 8 | 4 |
| 528–545 | Same as before | Same as before |
| 546 or more | Impossible | Impossible |

**How to ask.** Write “4 by T” for the receipt comparison. The following trees serve both purposes. A fixed schedule asks all the questions in the tree.

* Through 294 ask about 2 by S = max(180+L, 2L−72). On YES, 4 by T means normal, otherwise late. Here S ≤ 516 excludes the entire 517–708 band, and every late awl reports after T. On NO, 1 by T means late, otherwise normal. A timely awl with 1 by T would require y ≤ L−72 in the opening table, forcing 2 by S.
* At 295–378 a late awl still cannot report by T ≤ 1,020. If 4 is absent, use the clerk's two early indicators. A YES from either means late.
* At 379–504 ask about 2 by 180+L. On YES, 4 by T means normal, otherwise late. The only late possibility is D(z), where 4 leaves at 1,273 or later and T ≤ 1,272. On NO, call it late exactly when 1 reported by 516+L and 4 did not report by 980. This excludes D(z). A normal opening with 1 that early must have y ≤ 299 and 4 by 980.
* From 505 use the previous long-delay tree, clipping each ticket-4 threshold to T. Through 527 include the final ticket-2 question even when the last block reached 708. Clipping can only hurt a normal opening whose fourth receipt may come after T. That requires N(y) with y > 180+L. Every ticket-1 boundary then gives NO, and 2 by 180+L also gives NO, proving normal. At 528 and above every normal fourth receipt is already due.

**Why no fewer fixed checks?** Intersect each pair's allowed thresholds with [0,T]. Through 480 take these three pairs. Write U = N(708), V = D(1,212), A = (request 0, duration 516) and B = (request 265, duration 528).

* U against A requires 1 at or after 516+L.
* N(max(517,181+L)) against V requires 2 between 180+L and max(516,180+L), inclusive.
* B against V requires 4. From 337 use N(180+L) against V instead, forcing 4 exactly at T.

At 379–480 compare openings 299 and 433 as well. A ticket-1 threshold would need to be at most 886, while 516+L ≥ 895. The forced ticket-2 threshold is too early and T ≥ 1,022 is too late for 4. This fourth pair needs a separate check. From 481 keep the previous disjoint pairs. At 505–524 and 526–527 add N(181+L) against V. Only 2 at 180+L works, outside every earlier pair's allowed set. At 525 the previous construction already needs this question.

**Why three saved answers at 295–378?** A depth-two tree would have exactly three questions, one each on tickets 1, 2 and 4 with the bounds above. U against V requires 2. Starting with 1 leaves U, B and V together on NO, needing both 2 and 4. Starting with 4 leaves U, A and V together on NO, needing both 1 and 2. Starting with 2 requires 4 on YES for B and V, leaving 1 on NO for U and A. But the normal opening y = min(299,L−72) can give the same NO then YES as A. Its second receipt can be as late as y+L > max(516,180+L) and its first as early as y+588 ≤ 516+L.

Every other row attains the binary-tree counting bound. The [checks](../test_m7_holds.py) also try every distinct first split on six histories for the exceptional range. In `--deep` mode they verify both deadlines over every feasible lag, launch record and possible answer branch.
