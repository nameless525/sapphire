# What if nobody needs to sign the message?

[Try the counter](../../m7-afternoon.html#counter) · [Named reports and the deadline proof](lost.md) · [Search](channels.py) · [Two-bit reader](chime.luau) · [Verify it](chime.py)

A visitor is waiting at the counter. Can the clerk keep every craft available without keeping a log of who went where?

**One extra report can make the wait longer.** Suppose every carrier sends the same pulse. Delays are independent, at most 109 ticks, and nothing is lost. Compare two interruptions.

| Request, duration | Launches in time order | Missing at setup |
|---|---|---|
| 97, 528 | 625, 709, 1,213, 1,297 | Shuttle |
| 0, 516 | 516, 1,020, 1,104, 1,608 | Lap and awl |

In the first case ticket 2 can report at 625. In the second ticket 1 can report at 625. Either way that can be the **only pulse through tick 817**. There is no bag that works for both. The first guaranteed answer is at 818.

Now ask the traveler with ticket 2 to send nothing. Even with indistinguishable pulses the clerk can answer at **625**, 193 ticks earlier, on *every* legal crossing. The new pulse used to obscure the old one. Once reports are distinguishable a listener can simply ignore unwanted ones. This effect depends on what is mixed before the listener sees it.

## Choose the service first

Use the [gate with variable interruptions](interrupt.md). A code has one position per ticket in order 1, 2, 3, 4. A letter means send one pulse of that kind at launch. A dot means never send. Equal letters are indistinguishable. Count simultaneous pulses separately. No source time, sequence number, retransmission or change in the launch policy. Up to e of the pulses actually sent can disappear. Each survivor arrives after 0 to L ticks. The visitor gets one bag recommendation at a fixed decision tick.

| Losses tolerated | Last possible L | Earliest guaranteed answer | Fewest pulses | Fewest labels | A plan attaining both |
|---|---:|---:|---:|---:|---|
| 0 | 696 | 516 + L | 2 | 2 | `A..C` |
| 1 | 228 | 792 + L | 3 | 3 | `AB.C` |
| 2 | 84 | 1,380 + L | 3 | 2 | `A.AC` |

Minima are for retaining **all** deadlines in that row with a fixed code. At three losses even four names can fail. There are 52 codes up to renaming, counting the completely silent one. If the town wants to wire the crossing **once** and set the loss budget at the start of each shift, just three codes retain every deadline in all three rows. They are `ABAC`, `ABBC` and `ABCD`. So three labels and four transmissions are necessary and sufficient in this family. The two travelers who share A in `ABAC` leave from the same bank.

If the town will tolerate later service, `A.AC` preserves the entire range of solvable delays across all three loss budgets. It takes 1,104 + L ticks with one loss, 312 ticks longer. Using one label per shore (`ABAB`) preserves the earliest deadlines until L reaches 145 with one loss. At that point the guaranteed tick jumps from 936 to 1,166, even though the allowed delay increased by one tick.

With four identical pulses (`AAAA`) the earliest times are as follows. Beyond each row's range there is a permanent ambiguity. These results assume the clerk observes local receipt times.

| Losses | L from 0 through 108 | L from 109 through 192 | L from 193 through 209 |
|---|---|---|---|
| 0 | 516 + L | 600 + 2L | 792 + L |
| 1 | 792 + L | 1,188 + 2L | Impossible |
| 2 | 1,380 only at L = 0 | Impossible | Impossible |

Timing can identify people even when names are absent. These are information requirements for making an offer. Authorize the entire exchange separately, including any withheld response.

## A clerk with two bits of memory

Use `ABAC` or the row-specific plan above. Start the register at zero. On each local arrival keep the **maximum** of the register and that event's value. Unlisted events contribute zero. Process the last tick completely and read once. Lend the other two tools after omitting the indicated one.

| Loss budget | Value 1 | Value 2 | Value 3 | Omit at register 0, 1, 2, 3 |
|---|---|---|---|---|
| 0 | — | C | A | Lap, —, awl, shuttle |
| 1 | B through 708 + L | C | A | Shuttle, lap, awl, shuttle |
| 2 | A at 1,213…1,380 | A after 1,380 or C through 876 | — | Shuttle, lap, awl, — |

The [six shortage families](lost.md#check-the-timetable-by-hand) explain why it works.

* **No loss.** A by the decision rules out a shuttle shortage. In either shuttle family the first A launches no earlier than 1,213. Without A, both families with an early first ticket (R and F) are excluded. C now rules out D as well, since its fourth launch is at least 1,273. Without C the lap-only shortage is impossible.
* **One loss.** A and C by the decision individually rule out a shuttle and awl shortage respectively. The latest possible decision is 1,020. The earliest ticket 4 in any awl shortage leaves at 1,021. If neither A nor C arrived, the lap-only shortage would require two losses. B by 708 + L excludes the double shortage because its B would launch at 937 or later. With none of these events, a shuttle shortage would require losing both B and C.
* **Two losses.** In a shuttle shortage both A launches lie in 1,213…1,380 and C leaves by 792. All three would signal in time. At least one must survive. An A arrival in 1,213…1,380 rules out either lap shortage. A later A through the last possible decision at 1,464 rules out every awl shortage. Even the latest A from D arrives by 1,380, and F's second A cannot arrive until at least 1,525. C by 876 also rules out all awl shortages.

The merge is associative, commutative and idempotent. A batch of receipts can be reduced locally and combined in any order **after** filtering by the local arrival ticks. Merging different clocks, budgets or openings has no such justification. The [two-bag impossibility](lost.md#the-cost-of-a-two-message-limit) forces at least three outputs under one fixed budget and tick. A reader answering solely from its stored state at that tick therefore needs at least two binary bits. This counts retained decision information. Luau numbers, the host clock, dispatch, validation and the code itself take additional space.

Use the [strict reader](chime.luau) only for a trusted stream satisfying the model. Call `push(state, e, lag, label, receiptTick)` for each pulse through `deadline(e, lag)`. Reject a negative result before merging. Call `read` at that deadline. Zero means decline. No source history reaches the reader. It cannot check whether a pulse was forged, reconstruct a cause, prove that another bag would fail or give a certain statement about the missing item. Use [the named reader](keeper.luau) when the clerk needs the set of all safe choices or an earlier answer.

**When the gate can change its behavior**, move the timing test to each plate. The [sender experiment](dispatch.md) gets the largest two-loss delay bound for a noon decision up to 1,020 ticks, against 84 for passive sensing. It also shows how to retain the decision when two batches overlap.

## How the search works

1. Enumerate each subset of senders and each partition into pulse kinds. Equivalently partition the four senders and a fifth symbol for silence. The block containing that symbol stays quiet.
2. Choose up to e erased senders in each history. Within each label sort the remaining launches, then pad missing ranks with a common time strictly beyond all real deliveries. Compare *ranks* of arrivals as if each rank had its own name. There are no further erasures.
3. This works even when messages overtake. If earlier launch x and later launch y have arrivals b and a with a ≤ b, swapping the arrivals stays within both delay windows since x ≤ y ≤ a ≤ b ≤ x + L ≤ y + L. Swap until sorted. This preserves every observed prefix. Conversely, any compatible observed prefix of ranks can be realized with pulses. Sort any crossing assignments, then hide the ranks. A differing number of delivered pulses eventually separates the histories at the first unmatched real deadline. Equal padding never separates them.
4. Merge equal rank rows by taking the union of forbidden omissions. Remember a separate original witness for each bit. Drop rows with no prohibition only during the search. Run [the ordinary solver](silence.rs) with zero additional losses. Read back one original crossing per forbidden action and independently match the real pulses, earliest compatible launch first. The same exchange argument justifies greedy matching. A skipped expired launch costs a loss.
5. For each tuple, the deadline before adding L is nondecreasing in L, because widening the allowed delay only removes separating coordinates. The maximum over tuples shares that property. Removing names can never beat the named deadline. Thus equality at the largest solvable L proves equality throughout that row. The fast check takes 156 extreme queries. The deep check tests all 52,728 queries through the first impossible lag, including the extreme cases.

The [reader audit](chime.py) propagates the minimum number of losses to reach each register value after each launch. It checks every reachable answer against all 2,113 launch rows. For zero or one loss a result at smaller L can also occur at the largest lag by delaying each arrival by the difference. With two losses keep all arrivals through the decision unchanged and shift later arrivals past the new deadline. This preserves every effective score. The deep test also checks this inclusion for each local launch and lag.

```sh
base=designs/tools/afternoon
scratch=$(mktemp -d)
rustc --edition=2021 -D warnings -O -C overflow-checks=yes \
  "$base/silence.rs" -o "$scratch/silence"
python3 -ISB "$base/channels.py" --native "$scratch/silence" --deep
python3 -ISB "$base/channels.py" --native "$scratch/silence" --code AAAA --lag 109 --lost 0
python3 -ISB "$base/chime.py"
python3 -ISB designs/tools/test_m7_silence.py --deep --native "$scratch/silence"
```

With Luau 0.740, `luau-analyze` the two `chime*.luau` files and run `luau -O2 designs/tools/afternoon/chime_check.luau`. It exercises 11,178,756 valid-time transitions plus refusal and read checks. Add `--codegen` to repeat with native code generation.
