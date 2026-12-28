# The day-seven exchange

A bellreed sale takes a work site out of service. A picker misses the morning ride two days in a row. A colleague notices and offers a job exchange. Let the same two people accept or decline, then ask **who actually travelled** years later.

Both choices close **3,986,648,903 rides** with identical departure grants, fares, fee carries, watch history and orchard record. They assign **87,564 different tickets** to the two people. On **5,648** of those journeys the answers to “did I travel?” differ. [The comparison](audit.rs) reopens their tickets by permanent ID. A test of totals alone would miss every difference.

This is a native M7 research control for one newly authored routine. [D24](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md) still requires disjoint raw ID intervals in its existing booking format. The trial needs a **different, indexed booking representation** at founding. It changes no issued schedule, save, platform cap or release gate.

## Run from the repository root

Use Python 3.9+, a recent Rust compiler and a C++17 compiler on a POSIX host. The [driver](../test_m7_commute.py) uses standard libraries, builds in a temporary directory and runs the five checks.

```sh
python3 -ISB designs/tools/test_m7_commute.py -v
```

For a shorter run, select `Commute.test_four_histories Commute.test_guards`. The full run also checks the [C++ orchard and independent reader](orchard/README.md), a 40-year calendar control, and both long continuations. There is no elapsed-time assertion.

### The four histories

The 100,000 people have three visits per 86,400-second day. The first 28 days contain 84 visits, **8,400,000 individual decisions per history**, and 24,192 ecology closes. A visit is one opportunity per person. Issue, departure and arrival are distinct commitments.

| History | Sale completes | Picker at day-five departure | Next worker | Private letter | Exchange | Completed rides |
|---|---|---|---|---|---|---:|
| Protect | No | Boards | Waits | No | No | 7,634,617 |
| Sell | Yes | Waits | Waits | Yes | Yes | 7,634,616 |
| Withdraw | No | Calls out | Boards | Yes | Yes | 7,634,617 |
| Decline | Yes | Waits | Waits | Yes | No | 7,634,616 |

1. At absolute second 4,294,771,200 the plot opens with six units of adult bellreed and three of adult glasswings. At +100 seconds the same harvest request is either withdrawn or completed for three units. [The Rust reader](plot.rs) checks every committed C++ row, next wheel date, W15 LC5 decoding and re-encoding, W9 growth, masses, pollination and debit. Only an actual debit supports the W8 sale. No goods are credited against a projected yield.
2. The picker has the 59th ticket at the quay. Morning capacities for the first six days are 59, 59, 58, 59, 58 plus one conditional site, and 58. At day five +1,500 seconds the protected plot can support the additional site. The cut plot cannot. In Withdraw the picker has separately authorized an energy call-out. It occurs at this same second for ticket **1,287,645**, so the next ticket takes the seat.
3. In the [transport owner](history.rs) the uncontested journey lasts 480 seconds. Check the departure, cutoff and call-out ticket again at arrival. An institutional payer buys completed journeys under one order per venue. W8 charges `65,537 + job` raw Q16 units per ride at fee rate 2,048. The separate sale pays `2 × 65,536 + 5` per unit at rate 733. The scalar verifier recomputes all five balances and each carry from integer gross amounts. The [separate gangway control](../gangway/quay.rs) consumes quay tickets for a physical crossing test.
4. On six watched mornings [the observer](../watch/motif.rs) records the settled match or miss. Two matches in the older three and then match, miss, miss prompt a letter. Only two standing acceptances authorize the change. In Decline one is absent. The watch has no power to sign.
5. Before issuing the first day-seven tickets, all 18 earlier visits are closed. The cursor is 1,800,001. The two workers at IDs `0x80000cc5` and `0x80000cc6` exchange jobs 7 and 30 at zero-based ranks 58 and 51. The integer IDs are adjacent, so transposing them preserves ascending order in each list. The [career check](booking.rs) reads both sides of the W15 dated deltas, verifies neighbors and transfers the two exact prior histories. Each bar projection follows its owner from the owner's last service time.
6. In the same check, [the WS5 age and resident-map trial](../age_transfer/README.md) installs these people in Micro slots 1 and 2. The former owners `0x80018000` and `0x80018001` return to nonresident ranks 74,998 and 74,999. The incoming ranks were 3,269 and 3,270. The trial moves 71,731 extension destinations and exercises a hold, install, reverse and replay. Its age log is 32 bytes. W15 supplies no births here. Ages are synthetic and the exchange receipt does not replace the map, ages or undo backing.

### The two long continuations

Extend the already settled Sell and Decline histories without moving any timer. Recheck all 192 W11 recurrences against the new horizon. The trial follows the transport and need schedules, with no further staffing decisions, interruptions or eligibility changes. The **28-day orchard record stays closed**. There is no continuing D44 forecast, age progression or survival assumption derived from the habitat.

Forty 365-day years give 43,800 visits, 8,409,600 timer fires and **4,380,000,000** individual decisions in each trajectory. The separate CalendarOnly control omits the orchard and the six special mornings and completes 3,986,656,905 rides. All three finish at cursor 4,380,000,001. Ticket 4,294,967,296 belongs to ID 2,147,606,041 at zero-based visit 42,949. The tested low-second rollover and low-ticket rollover occur on different dates.

From visit 18 onward each exchanged worker has a different job and full ticket on every visit. Both have a place within the first cohort, so only a closure can deny either one in the regular timetable. Their two distinct closure phases each occur 1,412 times in the remaining 43,782 visits, affecting 2,824 visit dates. Thus `2 × 43,782 = 87,564` assignments and `2 × 2 × 1,412 = 5,648` boarding decisions differ. The comparison also checks these values directly from every reconstructed receipt.

## Why the old rows fail here

All 64 venues can have their tickets outstanding simultaneously. At seed 7 the [W15 biographies](../world_sim_v2/polities_society_camp.rs) assign jobs across four occupied high-ID cohorts of 32,768, 32,768, 9,464 and 25,000 people. The last set initially occupies the Micro slots. There is a gap before it. The [existing appointment projection](../experiments/world.py) allows at most 1,024 disjoint runs and 25,000 total riders and individuals. A masked hole requires its own rider. Even a generous relaxation fails.

| Grouping of the same people | Consecutive raw-ID blocks | Lower bound with arbitrary masks and lengths |
|---|---:|---:|
| Four classes by job modulo four | 75,213 | 55,028 |
| Job | 98,454 | 89,796 |
| Home | 99,610 | 94,923 |

[The linear dynamic program](index.rs) ignores ticket order, the mask budget, length limits and service work. Within one cohort let `D[i]` be the least row count for the first i labels. Let `C_c(i)` count label c there. An interval `[s,i)` of class c costs one row plus `i − s − C_c(i) + C_c(s)` holes. Leading or trailing holes can be paid as singletons at the same cost. Thus for current label c at zero-based i it suffices to update

```text
B[c]   = min(B[c], D[i] − i + C_c(i))
D[i+1] = min(D[i] + 1, B[c] + i + 2 − C_c(i+1))
```

Start each cohort at `D[0] = 0` with all B infinite. The native test compares every string of up to nine labels over three classes with a search over all intervals and labels. The bound concerns this population and concurrent offer. It places no limit on other authored schedules.

## The indexed alternative

Order a fresh issue by wave, job, then unsigned permanent ID. Each job has four founding intervals in occurrence rank. [W4 bisection](booking.rs) runs on one-based local ordinals under this new owner. No ordinal is published as a citizen ID. Permanently isolate the picker, the next ticket, the other worker and both outgoing owners. This yields **263** booking pieces. A requested cutoff through a piece is refused. Each piece can share one cumulative ride count because its members have had the same outcome every visit. Singleton counts move with their owners.

[The index](index.rs) stores 64 unsigned 16-bit counts at each of 50 cohort-local page ends. Pages contain at most 2,048 raw IDs. To locate, add the earlier count and regenerate this page through the target. To select, find the first end count above the wanted rank and regenerate up to that occurrence. Both paths need at most **2,048 W15 founding evaluations per lookup**. Optional six-bit occupancy planes cost `1,563 × 6 × 8 = 75,024` more bytes. They use equality masks, popcounts and a masked tail, with at most 33 six-word reads for locate and 32 for select.

The fused version records four named positions and their two neighbors apiece. These 12 entries cost **96 bytes**. A full immutable founding scan checks every ID, rank and job. A hit costs at most 12 comparisons. An unrelated query takes the checked prefix path after that search. The fixture regenerates no founding labels for its named operations. Dated biographies for the career proposal still require eight W15 reads. Full population checks, cooking and recovery remain separate.

| History | Identity lookups | Prefix labels | Largest single date | Logical plane words | Fused comparisons |
|---|---:|---:|---:|---:|---:|
| Protect | 6 | 7,332 | 1,222 | 720 | 12 |
| Sell | 28 | 24,562 | 17,230 | 2,496 | 149 |
| Withdraw | 29 | 25,784 | 17,230 | 2,616 | 151 |
| Decline | 6 | 7,332 | 1,222 | 720 | 12 |

The peak exchange uses 137 fused comparisons in place of 17,230 regenerated labels. This comparison counts operations of different kinds. Arbitrary on-demand reads can still dominate a deadline. A full scan by repeated prefix queries should be costed separately from one ordered founding pass.

### Many readers on one date

[The batched reader](panel.rs) takes up to 64 independent lookups against one immutable posting. Apply the same identity transposition to every key, use verified named hits and sort only the unresolved request positions by founding ID. For each occupied page the exact W15 cost is one plus the largest requested offset. Sum those values **before** doing any cold evaluation. If the allowance is short, return no rows. Sorting and hot probes still cost work. Otherwise copy the preceding counts and scan each needed page once. Equal IDs reuse the answer. Restore the original order before returning any result.

| 64 simultaneous reads | Prefix evaluations | With named cache | Batched with cache | Six-plane words |
|---|---:|---:|---:|---:|
| Four named people, sixteen times each | 39,168 | 0 | 0 | 4,416 |
| Last 64 IDs on one full page | 129,056 | 129,056 | 2,048 | 12,672 |
| Ends of all 50 pages plus 14 near the ends | 128,658 | 128,658 | 100,000 | 12,450 |

The optional call uses 256 bytes of mapped IDs, 64 bytes of order, 128 bytes of counts and 256 bytes of answer slots, plus counters, sort scratch and caller storage. Its worst case still walks the population. The tests cover both sides of the exchange, duplicate keys, page tails, a missing ID, 65 readers, a budget one label short and all 100,000 reconstructed positions. Sequential hooks or a change to any observed state require a new cut.

### Exact alarm and need state

[The authored opening](needs.rs) gives each durable ID seven Q8.8 bars. Low bytes are common by lane, high bytes differ. During every hour the seven rates are `v = (−1,−2,−1,+1,+1,−1,+1)` for 1,500 seconds, then `−v` for 1,500, then zero for 600. For elapsed seconds modulo 3,600 equal to p, the displacement is `s = min(p, max(0,3000−p))`. Thus the exact value at any second is `opening(ID) + s v`. Every opening high byte lies in 84 through 159. A displacement of at most 3,000 units cannot reach a rail. All low bytes in any single projection remain shared.

[The compact reader](cohorts.rs) cooks seven lane minima, seven maxima, the first minimum-energy rank, the runner-up energy **with multiplicity**, and interval length. The [alarm library](../alarms/README.md) advances both endpoint vectors with the real [life-time recipe](../life_time/lib.rs). Each independent lane is monotone in its opening value, so the endpoints suffice for the first exit. Both projected endpoints must have the same displacement. Synthetic extrema cannot own a ticket.

At day-five opening the special lower band applies only to job 7, through its exact departure. The picker opens at 21,540 and reaches 18,540. Raising the lower bound from 18,540 to 18,541 causes the first exit on that final second. Approval checks the unique rank, the second minimum and the preceding second. An earlier or tied exit needs a new plan and fails this one. The independent dense group resolves all 501 members of the affected interval when the alarm fires.

There are 256 initial and ten precomputed child summaries. The exchange activates six additional intervals, carrying each previous absolute clock. Different schedules, clipped values, new occupations or multiple call-outs require a new proof and backing before issue. No approximation is used on failure.

### A bounded decision journal

For visit n and job j let `k = (n + 13j) mod 31`. Phase zero closes. The following visit grants the whole list after a closure. Otherwise phases one through four grant the first two cohorts, five through seven grant the first three, and the remaining phases grant everyone. At founding, jobs 12 and 43 have phase one without an earlier closure. The six special quay mornings can change the answer but never close. They create no new phase-zero successor.

At close the [journal](journal.rs) compares all 64 grants with the regular timetable. It can store exceptions only for those two founding jobs and six mornings. It keeps the number of closed visits, the used entry count and eight triples of 16-bit visit, job and actual grant. A grant records an exclusive cutoff and a possible withdrawal at the named rank. The ninth change, a duplicate close, a gap or a count overflow fails privately. The **52-byte** journal requires the original rule, verified index and career owner. It cannot encode arbitrary play. Use `state.receipt(census, visit, id)` for a closed visit. Before resolving the historical ID, this checks the current posting, the exchange and up to eight exceptions against the chosen history. One test crosses two career owners with identical grants. A second swaps the Sell and Withdraw journals. The workers have the same jobs in both, but the holder of ticket 1,287,646 boards only in Withdraw. Both tests reject the mismatched histories.

For a historical ID use its job at that visit, add all earlier venues in the same issue order, then its zero-based rank. The first ticket of visit n is `1 + 100,000n`. [The verifier](audit.rs) retains a separate outcome array of 10,752 bytes per month or 5,606,400 bytes for the long run. It reopens every grant and checks every scalar boarding decision. The first month also compares all seven bars and ticket assignments for every person at service, and every cumulative count at arrival. Long continuations compare individual counts and bars again at the end.

## Pressure, recovery and costs

[W11 timers](agenda.rs) expose 24 dates at offsets 600 through 1,980 seconds in 60-second increments, with eight jobs each. The first eight issue, the next eight select and the last eight settle. Each date has a distinct set of eight recurring timer owners. The host steps between exact dates. It issues no gameplay ticks, catch-up credits or platform timings.

* The booking trial counts 16 competing WS1 operators, eight pools and every permanent piece due in that wave. One extra notification is reserved at the guarded date. The maximum is 60, rising from 59 on the ordinary busiest wave. A separate 56-operator wave with four interior exceptions reaches 64. One more notification fails.
* [The work-unit check](pressure.rs) quotes four date classes before issue, including the potential post-transfer splits even if the exchange is declined. The period is divisible by 100, so habitat coincidences repeat. The trial charges one whole unit per wheel visit, venue owner, projected need interval, settlement order, archive close, observation, guard and coincident habitat half-sweep. At a busy departure that gives `1 + 8 + 34 + 2 = 45`. Three more units fit the 48-unit trial. Four fail. Giving each notice a separate receiving dispatch raises the peak to **53**. Even CalendarOnly goes from 41 to 49. The exact same booking schedule can therefore pass WS1 and fail a work-unit test.
* This indexed representation has no registered tariff. The quotes cover only transport dates. Also fund every other habitat appointment, the day-five arming, first sale, staffing and age transfer, full kernel costs, subscribers, conflicts and retries. The [D25 governor](../../subsystems/03-living-world/m7-d25-worldsim-governor-platform.md) requires complete reservations and measured ceilings.
* [The queue control](lease.rs) checks receipt generation, full ticket, payload, owner, issue and due times. Holding each issue until service and each grant until settlement fills all 64 slots even when the earlier eight are retired before reuse. One unrelated lease prevents admission. Replacing a full wave before retiring it would require 72. The alternate consumer acknowledges all eight on the original date. It permits 56 other occupied slots. Both consumers retire the private guard synchronously before the eight grants. Gross sends can reach nine at that date. A changed last lease must leave even the first one intact. The 64 full owners and lease references stay allocated. Every publication still retains the pending departures and W11 dates.
* [The recovery control](resume.rs) interrupts each history at 15 points, including the call-out and both sides of the transfer. The trusted outer cut and immutable inputs authorize replay from founding. A 64-byte comparison record cannot authorize or reconstruct a save on its own. Each history replays 6,205 earlier dates across those checks. Every byte mutation, truncation and extension fails comparison. Full private copies and a repeated next step reject a changed ticket high word, fees, owners, command, revision or a repeated confirmation. The first resumed state and the final result match the uninterrupted run.

### Measured host layout

On the 64-bit development host `size_of` reports the following. Run the driver for the local layout. Inside the 19,136-byte state the queue costs 4,136, W11 costs 3,768, booking partitions 2,944, departures 1,536, need cells and counters 6,168, and the journal 52 bytes. The rest includes balances, the career receipt, plot and counters.

| Allocation or value | Bytes |
|---|---:|
| Census with 6,400-byte prefix, pointers and work counters | 6,456 |
| Twelve named entries | 96 |
| 266 immutable need summaries | 5,320 |
| One active state | 19,136 |
| Two prepared plans and two recipes | 464 |
| Offer and counts | 568 |
| Sum of these objects | **32,040** |

Only the immutable lookup and summary payloads total **11,816 bytes**. The fused cook reads all 100,000 W15 founders and all openings once, with further founding checks. The host also uses the static recipe, stack and temporary values, allocator storage, world kernel inputs, separate age and map fixtures, and several complete private banks during validation. The C++ evidence files are 2,007,936 bytes **each**. The expanded verifier also allocates 1,400,000 bytes for explicit need values, actor records and a dense history. These costs prevent interpreting either subtotal as a pool fit, a full save size or a device budget.

To generalize, first fund the new row owner, occupancy and individual hooks, immutable source and fallback lookup costs, all queue consumers, complete world-step reservations, recovery and migration. Then compare ordered committed effects and timing on the negotiated targets. This control supplies no S46 credit.

## Optional host comparison

Run [the benchmark driver](bench.py) without flags for the deterministic comparison and work counters. To collect timings, choose an idle host and keep the sources unchanged through reporting.

```sh
d=$(mktemp -d)
python3 -ISB designs/tools/commute/bench.py --bench > "$d/commute.json"
python3 -ISB designs/tools/commute/bench.py --report "$d/commute.json"
```

[The Rust harness](bench.rs) checks full outputs before timing. It compares the prefix, six-plane and named-cache paths. For a 64-request panel it adds the batched named-cache reader. The exchange uses the actual visit-17 closing layout and includes the WS5 host audit inside the posting call. The month uses the full Sell replay with the external plot already available. It includes decoding and W9 checks, and omits C++ generation, opening cook and the expanded month verifier.

Each process takes 24 rounds of each case, cycling every permutation of the variants. The report uses three processes. Each sample repeats the complete operation twice for the exchange, once for the month, 64 times for the named reads or 16 times for each cold panel. The harness consumes the outputs and checks measured work totals after every sample. These are repeated warm requests with instrumentation on the development host. Measure other requests, cold sources, the live world join and devices independently.

On one Darwin arm64 host with rustc 1.99.0, the medians in microseconds per complete operation were as follows. The two panels with uncached reads use the exact same population as the exchange.

| Operation | Prefix | Six planes | Named cache | Named cache and batched reader |
|---|---:|---:|---:|---:|
| Exchange including age audit | 1,477.281 | 1,440.781 | 1,437.062 | — |
| Sell over all 28 days | 6,186.270 | 6,125.167 | 6,124.334 | — |
| 64 requests for the four known IDs | 95.447 | 1.596 | 0.258 | 0.165 |
| 64 uncached on one page | 317.781 | 4.062 | 314.368 | 6.509 |
| 64 uncached across all pages | 317.510 | 4.182 | 311.294 | 272.354 |

Relative to the direct prefix path, the 96-byte cache gave a median paired ratio of 1.028× for the exchange (faster in 68 of 72 rounds) and 1.011× for the month (67 of 72). Most of the total cost survives faster identity reads. Pooling simultaneous cold lookups gave 48.876× locally and 1.167× across all pages, each faster in 72 of 72 rounds. The extra plane storage bought a much lower cost on scattered demand. A profile with arbitrary hot reads has to pay for that access pattern or decline requests before the cold scan begins.
