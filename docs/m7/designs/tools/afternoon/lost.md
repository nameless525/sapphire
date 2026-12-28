# Three bags when two messages are lost

[Morning timetable](interrupt.md) · [Run the proof](lost.py) · [Rust compiler](silence.rs) · [Luau reader](keeper.luau) · [Cross-checks](../test_m7_silence.py)

A clerk can advise the visitor without finding out whose delivery is late. The practical change is small. Put a third bag under the counter.

* **Shuttle and lap** leave room for a problem with the loom or the lens.
* **Shuttle and awl** cover the loom and the star workshop.
* **Lap and awl** cover the lens and the star workshop.

The visitor wants to keep all three crafts available and will choose one later. Each bag omits exactly one tool. The corresponding workshop must already have it. A player can always refuse the loan. The choices and the guarantees here concern packing alone. Promising a break to Dad or declaring an actual delay would need [different information](interrupt.md#receiving-late-news).

## What changes in one tick?

Every traveler sends one message when leaving. The clerk knows who sent a received message and the tick it arrived. Each can be delayed independently from zero through L ticks. Up to e may never arrive. There is no indication which messages went missing. A tick ends after processing all arrivals. The clerk has no view of the crossing or the other player's intentions.

Let the player interrupt the gate for any duration from 1 to 528 ticks. Keep the original launch policy. Allow **two losses**. These three histories give the clerk the same record through tick 1,463 if L is 84. Only ticket 2 has reported, at tick 180.

| Request and duration | What the author knows is missing | Reports lost in this example | Next possible news on this trace |
|---|---|---|---|
| 265 and 528 | Shuttle | 1 and 4 | Ticket 3 at 1,464 |
| 769 and 528 | Lap | 1 and 4 | Ticket 3 at 1,884 |
| 181 and 528 | Awl | 1 and 3 | Ticket 4 at 1,884 |

Any pair of mornings has a common safe bag. The three together defeat every choice. At 1,464 a message **or continued silence** changes the answer. On the last two traces silence now rules out the shuttle shortage. Take the lap and awl. The guarantee at this tick holds for *all* delays and losses within budget.

Raise L to 85. Try requests 265, 769 and 181 with durations 445, 109 and 528. Lose reports 1 and 4 on each. Let 2 arrive at 180 and 3 at 1,381. This time **the same record can persist forever**.


**How many names does the clerk actually need?** The [channel search](channels.md) finds a common three-label system for every solvable lag and loss budget. A reader with two bits of decision state reaches the same first guaranteed tick. Try it at the [counter](../../m7-afternoon.html#counter).

## The cost of a two-message limit

There are 450,385 inputs to the [expanded gate](interrupt.md#count-every-morning). The middle column gives the first tick when some advice rule always works, allowing all three bag names. The last column restricts the clerk to a fixed pair of names chosen before the crossing. Each signal is a single answer on a fixed schedule. There is no extra information in the timing of the answer. A dash means no deadline works.

| Maximum losses | Three bags | Best pair of bags |
|---|---|---|
| 0 | 516 + L up to L = 696 | 516 + L through 444, then min(792,264 + L) + L through 545 |
| 1 | 792 + L up to L = 228 | 1,296 at L = 0 only |
| 2 | 1,380 + L up to L = 84 | 1,380 at L = 0 only |
| 3 or 4 | — | — |

**Why is a third answer worth the space?** With reliable eventual delivery and L = 696, reopening 516 forces lap and awl. Reports from (265,445) and (769,109) can agree forever, forcing shuttle and lap. Reports from (115,528) and (181,1) can also agree forever, forcing shuttle and awl. These are three *different* records. A third answer lets the clerk finish at tick 1,212. Two answers fail even with unlimited time.

The [control](../test_m7_silence.py) also projects the input onto each of the three pairs and compares the best deadlines with the last column. One fixed bag always fails. If the clerk is allowed three names but the gate can **only** be interrupted for the full 528 ticks or run undisturbed, the bounds change again.

| Maximum losses | Earliest packing decision with full holds only |
|---|---|
| 0 | 264 + L through L = 1,535 |
| 1 | 768 + L through 444, then 852 + 2L through 503 |
| 2 | 1,380 + L through 444 |
| 3 or 4 | — |


The limits above assume passive reporting. Letting a traveler decide whether and how to signal from **their own launch time** gives a different problem. The [local sender rule](dispatch.md) tolerates two absent pulses with delays of 1,020 ticks for an answer by noon.

## A certificate for an arbitrary set of actions

Let each legal history forbid any subset of the actions. Under a given observation a choice is safe exactly when **none** of the histories that could have produced it forbids that choice. A failed observation thus needs at most one witness per action. The witnesses may repeat. For a given tuple call ticket i *wide* if its latest launch in the tuple exceeds its earliest by more than L.

1. Every ticket that is not wide can arrive for everyone at its latest launch. Until then everyone can be silent on that coordinate.
2. A wide ticket cannot have a common arrival. It must remain silent. By tick t that costs a loss on exactly those histories whose launch plus L is at or before t. Every other history may delay that ticket, all the way to its own launch plus L if necessary.
3. For each history take the **(e+1)th earliest launch among wide tickets**, or infinity if there are too few. The first tick with no common observation is the *smallest* of those ranks plus L. Indeed, a single history that now needs more losses than permitted breaks the tuple. Before that tick the construction in steps 1–2 makes the observations identical.
4. Take the maximum over tuples covering all actions. If one action is never forbidden, return tick zero. A finite positive result has both a tight negative example and a constructive reader. Union the prohibitions of the remaining histories and choose any action outside that union.

This handles an important difference between a binary fact and several safe actions. With a fact, look for an indistinguishable pair with opposite labels. For three actions a pair can be too small a test. This formulation assumes reliable identities, discrete clocks, independent allowed delays, a loss budget **per possible history** and one common observation site. Independent visitors with private lamps instead need the [two-counter check](../bells/carts.md).

### Check the timetable by hand

There are only six families with a shortage. In the following formulas coordinates are in ticket order. Put v = max(480, x+84).

| Name | Launch ticks | Shortage | Parameter |
|---|---|---|---|
| N | y+588, y, y+672, y+84 | Shuttle | y = 625…708 |
| P | b, 180, b+84, 264 | Shuttle | b = 1,213…1,296 |
| C | 768, 180, c, 264 | Lap | c = 1,381…1,800 |
| R | x, v+504, v, v+588 | Awl | x = 300…432 |
| D | z, 180, z+84, z+588 | Awl | z = 685…1,212 |
| F | f, f+504, f+1,092, f+588 | Lap and awl | f = 433…516 |

Let S be either shuttle family. Every minimal obstruction is one of the following. The four spreads are **lower** bounds. The last three entries are upper bounds on the separating rank *before adding lag*.

| Families | Spread 1 | Spread 2 | Spread 3 | Spread 4 | No losses, L ≤ 696 | One loss, L ≤ 228 | Two losses, L ≤ 84 |
|---|---:|---:|---:|---:|---:|---:|---:|
| F, S | 697 | 229 | 145 | 229 | 516 | 792 | 1,104 |
| C, S, R | 781 | 804 | 865 | 804 | 180 | 264 | 768 |
| C, S, D | 445 | 0 | 85 | 1,009 | 264 | 768 | 1,380 |

For the first row use F's first ticket, S's tickets 2 and 4 and F's tickets 1, 2 and 4 respectively. For the second use C's tickets 2, 4 and 1 in order. In the last use C's 4, then 1. S has 1, 3 and 4 by 1,380.

For the reverse inequalities F(516) and N(708) attain 516 and 792. At lag 697, F(516) and N(625) can agree forever. At lag 229, F(433) and N(708) need only lose ticket 1 to do so. The worked example above supplies the last bound and the first permanent three-way failure. At three losses all but ticket 2 can vanish.

With fixed holds only C(1,800), D(1,212), P(1,296) and all 84 N rows have shortages. C and D must both appear. Adding P gives spreads (528,0,504,1536). Adding N gives (y−180,y−180,504,1536). At y−180 ≤ L < 504 only the last two coordinates remain wide. Their second rank is y+672, maximized at y = 180+L in the binding interval. This accounts for the term with twice the lag.


## Pay for the proof offline

The [Rust solver](silence.rs) builds a balanced tree for each action from the histories forbidding it. Each node bounds the launch times below it. A product of nodes covers a family of witness tuples. For every coordinate the latest lower endpoint minus the earliest upper endpoint is a lower bound on the spread. Count only coordinates certainly wide. Use the nodes' upper endpoints for their launch ticks. Dropping coordinates and raising times can only increase a rank. If this upper bound cannot beat the strongest actual witness at any requested lag, skip the entire product. Otherwise split the widest remaining node, or save the witness at a leaf.

The ranks change only at spread boundaries. For each loss budget, the value before adding L is nondecreasing in L. Use a tree of prefix maxima at the requested lags. A real witness at one lag is a lower bound for every higher lag. Publish a valid witness for each answer. The solver makes no minimum-ID promise.

For the expanded gate, 168 × 504 × 745 possible witness tuples reduce to **2,845 node products, including 564 terminal tuples** for the 7,685 queries below. Median solve time was 0.999 ms over 31 fresh processes on an Apple M5. The 185-record full-hold catalog took 0.213 ms. This includes index construction and gathering answers, excluding reading, parsing and writing. The product can still grow exponentially with the number of actions. The tool caps typed input at 16 tickets, 16 actions, 262,144 histories, 262,144 forbidden-action entries, 65,536 queries and 64 MiB. It refuses beyond a charged search budget of 2²⁸. That charge counts action-coordinate entries and loss curves per search segment. It excludes preprocessing, memory management, sorting and prefix operations. Do not treat an error as evidence of an impossible scene.

## Read six histories in play

**Order the launch records into chains.** Within each chain all launch times are nondecreasing. Each received message puts an upper bound on that ticket's launch. Find the last row satisfying all those upper bounds. Moving forward to that row cannot break a lower bound imposed by lag. It can only reduce how many missing messages must be counted as lost. Desk stock can only decrease. The last eligible row therefore contributes **every** prohibition that any earlier eligible row could contribute. If it fails, there is no eligible row in the chain.

The [Python index](silence.py) greedily orders the actual launches and uses binary search per chain. The [strict Luau example](keeper.luau) evaluates the six families directly, including the fully stocked openings. For N extend the parameter to 180…299 and 517…708. For P and C start at 769 and 1,273. A single upper endpoint per family is enough. The six launches at (265,528), (769,528), (181,528), (97,528), (0,433) and (0,300) are pairwise incomparable. No partition into fewer monotone chains covers them. This is a lower bound for chain covers only.

Call `serve(t, L, e, r1, r2, r3, r4)`. A receipt is a local arrival tick, or −1 if absent. The result is the intersection of possible desk stock. A set bit names a tool that can be omitted. Choose one and pack the other two. Zero means there is no safe pair yet. Minus one means malformed input or an impossible prefix. In both cases withhold the guarantee. Keep the mask private to the clerk. Revealing an answer, its absence or its timing requires separate audience approval. This is a pure Luau example using synthetic trusted inputs. No new host calls or shipping permissions are assumed.

On the same M5, eight fresh Luau 0.740 processes per mode ran five timed repetitions of the same 512 queries after warm-up. The median of the process medians was about **0.739 µs per query** in the interpreter, against 77.81 µs scanning the rows. With native code generation it was about 0.074 vs 9.74 µs. Each pair checks the same answer sum. This compares two readers on a fixed model with the table already built. It excludes delivery, authority, adaptation to a changed schedule and the rest of a game tick.


## Reproduce

Run from the kit root. A recent Rust compiler, Python 3.9+ and the optional Luau analyzer and interpreter are sufficient.

```sh
base=designs/tools/afternoon
scratch=$(mktemp -d)
python3 -ISB "$base/lost.py" --lag 84 --lost 2
python3 -ISB "$base/lost.py" --lag 85 --lost 2
rustc --edition=2021 -D warnings -O -C overflow-checks=yes \
    "$base/silence.rs" -o "$scratch/silence"
python3 -ISB "$base/lost.py" --cases > "$scratch/all"
python3 -ISB "$base/lost.py" --fixed --cases > "$scratch/fixed"
"$scratch/silence" --bench < "$scratch/all" > "$scratch/deadlines"
"$scratch/silence" --bench < "$scratch/fixed" > "$scratch/legacy"
python3 -ISB designs/tools/test_m7_silence.py --deep --native "$scratch/silence"
```

With Luau 0.740 on the path the following also exercise the reader.

```sh
luau-analyze "$base/keeper.luau" "$base/keeper_check.luau"
luau -O2 "$base/keeper_check.luau" -a bench
luau -O2 --codegen "$base/keeper_check.luau" -a bench
python3 -ISB designs/tools/test_m7_silence.py --deep \
    --native "$scratch/silence" --luau "$(command -v luau)"
```

The solver reads a header `m7-silence 1 K A N`, followed by N rows of a forbidden-action bitmask and K launch ticks, then any supported list of `L e` queries. It returns each query with the first guaranteed tick or `inf` and one one-based history ID per action. The records agree through the previous tick or forever for `inf`. Zero IDs accompany tick zero. Launch ticks and lags are unsigned 32-bit integers. The result may require more than 32 bits. See [the tests](../test_m7_silence.py) for independent upper bounds and checks of every witness.
