# An afternoon of your own

[Visit the town](../../m7-afternoon.html) · [Decision algorithm](menu.md) · [Checks](../test_m7_afternoon.py) · [Other studies](../../m7-valley.md)

**Can you make up your mind after lunch?** There are three workshops, two slots in your bag and one uncertain delivery. You have time to try a craft after folding paper fish at the square. You also want ten minutes under the willows. You don't know yet whether you'll feel like sewing, polishing glass or tracing stars.

Try **Save both coins**, borrow a shuttle and a lap, and walk to the square. Then open **Studio**. Move the interruption from tick 264 to 265. Try carrying the awl instead. Find one bag that lets you decide between all three crafts at the square, whatever happens on the gangway.

There isn't one. Two small changes each restore the missing choice.

- **Show one fact before packing.** By the end of tick 264, did the second carrier from the east set off? If yes, borrow the shuttle and lap. If no, borrow the shuttle and awl.
- **Give the sail loft 1.4 more seconds.** Then the shuttle always arrives in time. Borrow the lap and awl. One tick less fails.

This [LC17](../../m7-native-life.md#depth) authoring study tests the freedom to change plans. The menu is the set of outings that one preparation can still support. The visitor will do only one of them. No activity has to be affordable *after* doing a competing activity.

**Let a report go missing.** Take a shift at the [loan counter](../../m7-afternoon.html#counter). See which bag is safe with [two lost messages](lost.md), then switch on the [two lamps](channels.md). The same lamps cover the entire range of delays for which a recommendation is possible, using the best of three prepared bags.

**How early can you give the gate back?** This page and the Visitor and Studio tabs use a 528-tick hold or no hold. The [Gate tab](../../m7-afternoon.html#gate) accepts every duration. At request 0 an interruption lasting 516 ticks makes two deliveries late together. At 517 both get through. The original packing flag can now fail. The [expanded test](interrupt.md) finds the first safe advice, the first certain announcement and the cost to each traveler of five possible dispatch rules.

## How the parts meet

The two histories share a clock here. Tickets 1, 3 and 4 carry the workshop kits in [the four-person gangway problem](../gangway/README.md). Ticket 2 is an ordinary traveler. Someone else can request the 528-tick hold. The visitor orders at [the market from Two minutes](../valley/regulars.py) and cannot see the supply ramp from the counter. The visitor has no right to another person's intent or to Studio's record of the crossing.

| Winter day seven | What happens | What the visitor can use |
|---|---|---|
| 11:00 to 11:59 | Confirm the original morning, then optionally request ochre. | Two coins, one packet currently in stock and the published morning. |
| 11:59:20 | Start the crossing at 60 ticks per second. | Only the public signal if enabled. |
| Noon | Resolve both orders in the original priority. The other buyer can pass. | Own receipt, coins, pigment and remaining stock. |
| 12:02 | Leave the loan rack. | A bag of up to two tools and the market receipt. |
| 12:07 to 12:20 | Fold paper fish. This is the chosen first activity. | The workshop postings become visible before the next choice. |
| 12:20 | Pick an outing. | Use its on-site tool or the one brought. Painting spends the ochre. Paddling spends two coins. |
| By 13:15 | Walk back to the free garden and finish ten minutes of rest. | A completed route and the items actually left. |

Only the original morning and crossing come from the other studies. The roles, cutoffs, flag and walking graph are authored here. The visitor uses a public footbridge. The study assumes confirmed accessible postings, reversible paths, fixed travel times and free loans.

### One tick can move the shortage across the water

Delivery requires a **stop** at the desk. From [the motion law](../gangway/motion.rs), the first traveler in each queue needs 540 ticks after launch, the second 504. Compare each stop to its inclusive setup cut in order of shuttle, lap, awl.

| Request tick | Launch ticks | Stop ticks | Missing kit |
|---|---|---|---|
| 264 | 1,212 · 1,296 · 1,800 | 1,752 · 1,800 · 2,304 | Awl |
| 265 | 1,296 · 1,380 · 264 | 1,836 · 1,884 · 768 | Shuttle |
| 769 | 768 · 1,800 · 264 | 1,308 · 2,304 · 768 | Lap |
| **Setup cuts** | | **1,752 · 1,884 · 1,296** | |

The [replay](day.py) checks every request at ticks 0 through 852 and the uninterrupted run. The 854 histories have 185 distinct launch records. Ninety-eight have all kits. Of the remaining histories, 588 miss the shuttle, 84 the lap and 84 the awl. The counts describe authored inputs. They cannot predict how often a player sees a shortage.

Call the three crafts A, B and C. Borrowing two tools amounts to leaving one behind. The cells list the options still open.

| Missed setup | Leave A | Leave B | Leave C |
|---|---|---|---|
| A | BC | ABC | ABC |
| B | ABC | AC | ABC |
| C | ABC | ABC | AB |

Every row has two perfect bags. Every pair of rows has a common perfect bag. Every pair of crafts can be promised across all rows. **Yet no single column promises all three.** With n crafts and n−1 slots this construction defeats every test restricted to a proper subset of either crafts or failure cases.

## How to keep a choice

[The compiler](visit.py) keeps the order of decisions. Pick whether to order pigment, learn the receipt and any authorized signal, pick a bag, learn workshop stock, then choose an outing. Collapse duplicate venues only **after** checking hours, walk, cost and return.

| Contract | Largest guaranteed number on the day | What can be promised by name |
|---|---:|---|
| Save the coins, no sign | 3 | Paddling plus any chosen pair of crafts |
| Request ochre, no sign | 3 | Any chosen pair of crafts. The other outing may be painting or paddling. |
| Save the coins, early flag | 4 | All three crafts plus paddling |
| Same flag after packing | 3 | The same offers as no sign |
| Save the coins, step-free, early flag | 3 | Sail, stars and paddling |

The ramp adds three minutes each way to an east-bank trip. Glass finishes at 13:17, two minutes too late. Paddling finishes at exactly 13:15. A later garden close restores glass. A second operator of the **same** activity at the west cart does too if work starts at 12:52 and finishes by 13:02. No second sign can make the same cart count twice.

**Preserve earlier promises.** For each start, initial choice, access profile and budget, every old maximal guaranteed menu must be contained in some new one. Merely counting options misses losses. Suppose the old choices were AB, AC, BC and D. Now offer ABD and ACD. The best size increases from two to three. Every single key still appears, yet BC has disappeared.

Containment is equivalent to never reducing the best total value for **every nonnegative additive weighting** of activities. In one direction every old offer has a replacement at least as valuable. In the other, give weight one to a lost menu's members and zero to the rest. It had full value before. Every new offer loses at least one point. [The check](../test_m7_afternoon.py) returns a smallest lost request without estimating any visitor's preferences.


## Where should the town put a sign?

For each possible answer, collect all tools that could be needed in histories giving that answer. The whole menu works exactly when each union fits the bag. Pack the corresponding union. A larger union forces a missed opportunity.

For any k+1 distinct potentially missing tools, take one witness history needing each. To carry only k tools, at least one observed sign must split those histories. Every witness tuple must be split. Conversely, a failed observation supplies such a tuple. Thus minimizing the cost of **fixed** signs reduces to a hitting-set problem. For up to r known erasures, require r+1 separate splits per tuple. This assumes all signs can be collected together without changing the opportunity. Wrong answers without a missing marker need a separate fault model.

### One question at an uncertain time

Suppose the office can publicly confirm whether an event happened by tick t. For each at-risk desk i let Lᵢ and Uᵢ be the earliest and latest event times on histories needing that tool. A yes answer can require tool i if Lᵢ ≤ t. A no can require it if Uᵢ > t. With m at-risk desks and k < m slots the exact safe interval is

`[(m−k)-th smallest U, (k+1)-th smallest L)`

with one-based ranks. A reversed or empty interval has no safe reading. This bounds when to sample the event. Keep the confirmed answer until packing.

| Carrier | Safe launch question, two slots | Safe stop question, two slots |
|---|---|---|
| 1 | [768, 1213) | [1308, 1753) |
| 2 | Empty | Empty |
| 3 | [1296, 1800) | [1800, 2304) |
| 4 | [264, 1800) | [768, 2304) |

At tick 263 the three troublesome runs above have identical public crossing histories. At the **end** of 264 the second departure from the east separates enough cases. For a stop lamp, sampling at 1,535 or 1,536 tolerates ±767 ticks of error with the same two responses. No single lamp here tolerates ±768.

### Four lamps can tell less a tick later

With **one** slot, a single glance at four current stop lights succeeds in two windows. Earlier observations are forgotten here. At 1,753, requests 97 and 769 show the same lights. One needs a shuttle and the other a lap. At 1,752 the shuttle carrier had yet to stop on request 97. Replacing a remembered observation with the current display can lose a choice.

| Glance t, inclusive | Smallest total extension of setup, ticks |
|---|---:|
| 0–767 | 504 |
| 768–1,307 | 84 |
| 1,308–1,752 | 0 |
| 1,753–1,883 | min(84, t−1,752) |
| 1,884–2,303 | 0 |
| 2,304–2,400 | 504 |

At 1,800 the repair costs exactly 48 ticks. In the rising segment, put d = min(84, t−1,752). Request 96+d misses the shuttle by d. It displays the same lights as request 769, which needs the lap and misses it by 420. Their common answer forces an extension of at least d. Extending the shuttle cut by d removes all such collisions.

The [sweep](signals.py) changes a history's observation class only when someone stops, at most four times per history. Each class has three bitsets, one per tool. Order histories separately by each tool's lateness. Its highest occupied bit gives the worst shortfall, including after a departure from the class. Move all simultaneous changes together before publishing a reading.

For a given class and bag, extend each uncarried desk by its worst shortfall. Any larger vector works too. To cover more classes, take componentwise maxima of their candidate vectors. Discard vectors dominated by a cheaper one in all components. This gives every minimal repair, useful if the workshops value seconds differently. For larger catalogues the set can grow combinatorially. End a capped search as unresolved.

### Ask fewer questions or distinguish fewer cases

The town can leave a confirmed **setup** posting at the loan rack. This is stronger than the latest arrival light. Among strategies using these three individual postings, the [decision search](signals.py) finds the following undominated totals. A read counts one posted answer. Distinctions count unordered pairs of input rows with different answer sequences. The measure depends on the authored inventory and gives no privacy guarantee.

| Slots | Questions | Reads over 854 rows | Pairs distinguished |
|---|---|---:|---:|
| 2 | Did the awl miss setup? | 854 | 64,680 |
| 1 | Did the shuttle miss? Otherwise ask about the lap. | 1,120 | 171,696 |
| 1 | Did the lap miss? Otherwise ask about the awl. | 1,624 | 122,304 |
| 1 | If separately authorized, did either the lap or the awl miss? If so ask about the lap. | 1,022 | 122,304 |

The first answer dividing two branches of a and b rows distinguishes exactly ab pairs. Sum at each split. The search ends a branch as soon as all possible missing tools fit. This avoids redundant questions. It cannot replace an unavailable public answer with a private order.

**A lower bound.** Here every history needs at most one backup. Sort the nonzero class counts in decreasing order. There are u further histories needing no backup. With k slots, any j final answers together can cover at most u plus the largest jk classes. Group the sorted classes in blocks of k and add all u to the first. This attains every prefix bound at once. For fixed total N, the number of separated pairs is (N² − Σ nᵢ²)/2. Concentrating rows in the larger answers maximizes the sum of squares. The least distinguishing answer sizes are therefore (770, 84) for two slots and (686, 84, 84) for one. In this town the corresponding questions are available without naming a traveler.

## Reproduce

Use Python 3.9+ from the kit root. The [offline page](../../m7-afternoon.html) needs the adjacent files. Both panels are Studio material. Never distribute these alternative histories as the permission boundary for a live visitor.

```sh
python3 -ISB designs/tools/afternoon/visit.py
python3 -ISB designs/tools/afternoon/visit.py --check
python3 -ISB designs/tools/test_m7_afternoon.py
python3 -ISB designs/tools/m7_native.py --rustc /path/to/rustc --cross
```

The optional [browser check](check.cjs) uses Node and Playwright with an installed browser. It tests five widths, keyboard input, all five outings, the setup change, the flag, both possible sales, both order decisions and every allowed bag against the launch boundaries. The [native differential](menu.md) also tests small and wide decision graphs unrelated to this town.

```sh
node designs/tools/afternoon/check.cjs chromium
node designs/tools/afternoon/check.cjs webkit
```

The [campaign protocol](../../m7-campaign.md) still needs many districts, real travel, assessed content, human choice and sustained play. A feasible afternoon cannot tell us whether someone enjoyed it.
