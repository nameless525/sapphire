# Who steps onto the quay when the player rings the bell?

At tick 264 the second walker on bank B is about to step onto the ramp. Ring now and the first B walker clears the deck. The gate then serves both A walkers before the second B walker. Ring one tick later and the second B walker has committed. Both B walkers clear the deck before the gate closes. No one slides back into line.

Try the [four-person crossing](../../m7-valley-lab.html#gangway). This [M7 D14](../../subsystems/02-rendering-and-world/m7-d14-dense-worlds-crowds-life.md#gangway) experiment checks access to an already granted trip during private replay. The signal governs **new launches**. A request always waits for the occupied throat to drain. It cannot make a collapsing bridge safe.

## Reproduce

From the kit root, use Rust 1.99.0 or compatible. The independent [game](oracle.py) and [Studio export](studio.py) use Python 3.9+. The [Quay trial](quay.rs) adds the POSIX C++17 orchard emitter and the existing Rust [commute driver](../test_m7_commute.py). No Cargo packages are needed.

```sh
src=designs/tools/gangway
work=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes -D warnings "$src/main.rs" -o "$work/gate"
"$work/gate"
for checks in no yes
do
    rustc --edition=2021 -O -C overflow-checks="$checks" -D warnings \
        --test "$src/main.rs" -o "$work/test"
    "$work/test" --test-threads=1
done
python3 -ISB designs/tools/test_m7_gangway.py
python3 -ISB "$src/studio.py" --check --native "$work/gate"
python3 -ISB "$src/verify.py" --date
"$work/gate" --bench
```

Only the final command times the kernels. The no-argument binary checks both sides of the one-tick decision and a separate, full 128-rider service.

## Four people, six fixed orders

A rider may start on any integer tick of their inclusive launch window. The two FIFO lines share one narrow crossing. Tickets are unique 64-bit values that order each side. Direction A and direction B use separate waiting and landing lanes on each bank. The clock runs at 60 Hz and the trial assumes 1× world time.

| Side | Ticket | First launch | Last launch |
|---|---:|---:|---:|
| A | 1 | 300 | 1,320 |
| A | 3 | 480 | 1,860 |
| B | 2 | 180 | 1,020 |
| B | 4 | 180 | 1,800 |

Same-direction starts here need 84 ticks of separation. A reversal needs 504. Allow one player request for up to C ticks of exclusive access. A request beats a launch on ties. The [independent tick game](oracle.py) lets every fixed order retime its launches freely after a request.

| Order | Largest guaranteed C |
|---|---:|
| AABB | 0 |
| ABAB | Already fails without a hold |
| ABBA | 48 |
| BAAB | 108 |
| BABA | 168 |
| BBAA | 132 |
| Choose the next head from live information | **528** |

At 528 the adaptive guarantee is **8.8 seconds**. With no request the launches are 2@180, 4@264, 1@768, 3@852. A request at 264 closes the strip on [684, 1212). The new sequence is 2@180, 1@1212, 3@1296, 4@1800. A request at 265 closes it on [768, 1296) instead, giving 2@180, 4@264, 1@1296, 3@1380.

**Why 529 fails.** Request one tick after the first launch. If A opens, the gate cannot reopen before tick 1,333, past ticket 2's deadline. If B opens, it cannot reopen before 1,213. Ticket 4 going next would force ticket 1 past 1,320. Serving 1 then 4 then 3 would put ticket 3 at or after 2,221. That leaves 1 then 3 then 4. Ticket 4 cannot start before 1,213 + 84 + 504 = 1,801.

## The scheduling invariant

In the [native solver](plan.rs), a cut P = (i,j) counts committed launches from each side. The head on side n has release rₙ and deadline dₙ. After side p starts at s, the next start must wait Hₚₙ ticks. H is 72 plus the follower's reaction lag of 8–18 ticks for the same side, or T = 504 for the opposite side. All earlier launches clear the shared throat by s + T.

Up to k further holds may arrive, each lasting 1…C ticks. For an empty gate let Bₖ(P) be the latest safe current time. For a gate with last launch on side p let Lₚₖ(P) be the latest safe value of s evaluated at that launch. A side without a launch cannot be the previous side. Terminal values are unbounded because the request contract ends at the last launch. The bodies still finish their walks. A missing continuation has bound −∞.

```text
D = +∞ if k = 0, otherwise Bₖ₋₁(P) − C
uₙ = min(dₙ, Lₙₖ(P + eₙ), D)
Drop any absent head or uₙ < rₙ.
Bₖ(P) = maxₙ uₙ
Lₚₖ(P) = min(D − T, maxₙ (uₙ − Hₚₙ))
```

**Necessity.** Follow the no-request branch of any successful policy to its first proposed launch n at time t. It must meet its window and leave a viable successor. A player can preempt exactly at t. The worst restart is max(t, s + T) + C, or t + C when empty. Thus t ≤ D and, if a walker has launched, s + T ≤ D. Eliminating t from these upper bounds and the minimum headway yields the recurrence.

**Sufficiency.** Choose the earliest feasible start among the retained heads and break ties by ticket. A launch reaches the certified successor. An interruption consumes one hold, launches nobody and restarts with the same FIFO prefixes by Bₖ₋₁(P). An earlier or shorter hold cannot hurt because the gate can wait. During an existing closure, simultaneous or additional requests queue behind its end. Induct on remaining launches plus remaining holds. The guarantee covers all choices within these rules. It makes no claim about minimum mean waiting time.

Only the two u values need storage at each site. Negative times collapse to −1. Finite bounds fit signed 16 bits against the 21,600-tick input limit. The dense compiler sweeps backwards using one 65-entry row for L on A and a scalar for B. [Online checks](plan.rs) reject late inputs and revalidate each proposed launch before emitting any motion. [Replay](sweep.rs) rebuilds a prefix in a private gate. A complete replay checks for omissions too. Neither a trace nor an ordinal establishes identity independently of the supplied offer.

## Rebuild only the next sixteen launches

In [the smaller solver](strips.rs), a hold never changes q = i + j. A launch always increments it by one. Save each nonterminal diagonal at q = 16, 32, …, 112. Their maximum lengths sum to 263 sites. Starting at a reached prefix on a checkpoint, every possible prefix before the next checkpoint lies in the triangle of 1 + 2 + … + 16 = 136 sites. Fill that triangle backwards from the next saved diagonal, computing all hold counts at every site. Clipping it to the actual rectangle preserves every successor. When the next checkpoint is reached, replace the triangle. Induction gives the same two limits at each query and therefore identical launch and hold decisions.

The open pass also uses this triangle as an in-place diagonal buffer. In order of increasing i, both child slots i and i + 1 are still available before overwriting i. The answer store is (263 + 136) × 3 × 4 = **4,788 bytes**, versus 65 × 65 × 3 × 4 = **50,700 bytes** dense. At full width, subsequent work is at most seven rebuilds of 136 sites and three hold counts each. A checkpoint burst is part of the cost. Holds at an unchanged prefix cause no rebuild.

For two lines of up to N people, spacing checkpoints b launches apart uses O((K+1)(N²/b + b²)) answer storage. Taking b on the order of N^(2/3) yields O((K+1)N^(4/3)) storage and at most O((K+1)Nb) additional work over a whole service. The concrete widths above are fixed by the trial.

## Explain a refusal

Ask [the author diagnostic](explain.rs) for the largest supported duration and a losing response to **each** possible next head. For the four-person trial this command reports 528 and prints a ten-node proof of failure at 529.

```sh
printf '%s\n' '2 2 1 529 1 300 1320 12 3 480 1860 12 2 180 1020 12 4 180 1800 12' | "$work/gate" --explain
```

Every edge either consumes a hold or launches a rider. A node merges incoming times at their smallest lower bound. Preempting at a later proposal can only delay the restart. Allowing a later launch can only delay the next decision. Consequently a single proof from that lower bound covers all later choices. The checker reads the input and proof, without consulting the solver table. It requires both available head cases, legal responses, reachable lower bounds and a missed window at every leaf. Tests remove a branch, delete a child and alter its time. This diagnostic allocates a separate host graph. It is outside the runtime cost.

[The text controls](wire.rs) accept one case per line. Begin with `A B K C` followed by A then B rows of `ticket release deadline lag` on that same line. Each line holds at most 64 people per direction. Tickets increase per line, are globally unique and fit nonzero u64. Releases and launch deadlines lie in 0…21,600, lag in 8…18, K in 0…2 and C in 1…21,600.

* `--explain` also prints the uninterrupted schedule on success.
* `--oracle` emits B, L on A and L on B for each k, i, j in ascending order. Terminal infinity is 2,147,483,647.
* `--trace` appends a request count up to K and that many nondecreasing tick dates. All use duration C. It returns ticket and launch tick pairs, or DENY.
* `--sample` appends the same requests, then a sample count up to 256 and arbitrary u16 times. It returns x,z pairs in time, side and queue order.

The text controls use temporary owner ordinals. The Quay adapter separately checks actual resident IDs.

## How the line actually moves

[Motion](motion.rs) uses a spacing unit d = 0.8 m. In these units let x increase along an actor's direction, starting from x = 0 at the near mouth. The far mouth is x = 12. Rider j in a line of M people waits at −j. After launch the rider travels Dⱼ = 12 + M − j and stops at age Eⱼ = 36(Dⱼ + 1) ticks. Nobody disappears to make room.

For τ = age / 72, the single-step displacement g is 0 before the step, 2τ² up to τ = ½, 1 − 2(1 − τ)² until τ = 1, and 1 afterwards. Launch displacement f starts identically up to tick 36, cruises at 2τ − ½ until Eⱼ − 36, then uses Dⱼ − g(Eⱼ − age). Here g takes ticks as its argument. Position and speed agree across all joins. Peak longitudinal speed is 1⅓ m/s. Steering adds lateral speed.

Let Pⱼ be the cumulative reaction delay from the front, with P₀ = 0. A committed launch r at sᵣ sends one step down the waiting line. Before launch, rider j has

```text
xⱼ(t) = −j + Σ g(t − Pⱼ − θᵣ)       over committed r < j
θᵣ = sᵣ − Pᵣ
```

Only committed launches contribute. Successive θ values are separated by at least 72 ticks, even across a turn or interruption. Each person has at most one partial step. A binary search counts started steps for one rider. For a whole frame, compute launched riders up to the first waiter, then move the step cursor **backwards** as t − Pⱼ decreases down the line. Each side costs linear work and needs no per-tick history. Integer ticks give x exactly in units d/2,592. The lateral cubic below is also exact in signed integer units d / (4 × (3 × 2,592)³).

**Same-side clearance.** While both wait, every common step is at least as advanced for the leader. Once the leader starts, its displacement dominates the follower's delayed final step. At the follower's launch the gap is at least f(72) = 1.5. Until the leader brakes it cannot be caught. To minimize the gap take the earliest hypothetical follower 72 ticks behind. During the leader's braking this follower is still cruising, so the smallest gap in this interval is at the leader's stop. From then on the two final places differ by exactly one. The follower can only approach that spacing from above.

**Opposite directions and holds.** In world space reflect x to 12 − x for side B. Set u = clamp(min(x,12 − x)/3, 0, 1) and z = ±¾(1 − 3u² + 2u³), positive for A. By age 504 each launch has reached at least x = 13 in its own frame. Thus opposing sides cannot both be in the common throat. Against a waiting or exiting body outside a mouth, either longitudinal separation is already at least one or u ≤ ⅓ and the lateral separation is at least 47/36. During a hold all centers remain outside the open interval (0,12). The exclusive strip [1,11] stays at least one spacing from them.

**Between samples.** [The independent sweep](sweep.rs) expands all queue pulses and landing trajectories into quadratic pieces and merges adjacent riders' knot times. On an overlap of duration h let g₀,g₁ denote endpoint gaps **minus** the required spacing and v₀,v₁ their derivatives. Require both endpoint gaps nonnegative. For v₀ < 0 < v₁ also require 2g₀(v₁ − v₀) ≥ h v₀² by minimizing the quadratic. All comparisons use exact integers. [One regression](tests.rs) has gap Q + 2t² − 2t on [0,1] with Q = 2,592. Both integer samples pass but the interior fails. The offline sweep is quadratic in line length. The continuous argument applies to the ideal paths and discs of radius 0.4 m. Hand, luggage, rig and whole-body clearance need separate checks.

## Does the booked person travel?

[The adapter](quay.rs) uses the unchanged [D24 selection, settlement and history](../commute/history.rs). On each Quay selection it resolves every admitted original rank to the posted resident and full ticket. In a fresh queue the original rank divided by 128 selects the ramp and parity selects the bank. A withdrawal leaves a hole in ticket space. Waiting places are contiguous from the start of the trial. Standing in line and the final two minutes of the 480-second trip are explicit assumptions. Gathering the line and downstream movement have no physical proof here.

Release is a steward signal at 15 × (resident ID mod 4). Reaction delay is 8 + (resident ID mod 11). These values are authored variations. At queue place j, launch by min(3,300 + 240j, 21,600 − Eⱼ). The first term constrains how long a head may wait. The second leaves at least 120 seconds for the rest of the route. Each occupied ramp accepts up to two holds of at most 528 ticks. The replay requests full holds at relative ticks 84 and 5,040 where the contract is still open.

A full Quay service has **1,548 bookings**. Even ignoring turns, holds, start eligibility and extra landing travel, one crossing needs at least 1,547 × 80 + 504 = 124,264 ticks. The entire trip has only 28,800. The example requires **thirteen independently usable ramps**. This is an authored capacity assumption. The study does not minimize the ramp count. A full pair needs standing space out to 64 spacings past each mouth. With body margins and 2.6 m pitch, thirteen parallel copies require about 112.8 m by 33.8 m of unobstructed space including the queues.

Across all four 28-day histories the dense and compact policies agreed on the entire sequence for each active ramp. Every start and landing passed the sweep. Every posted person then matched or missed a closed receipt as required, including people with no seat. Times in this table are counts of 60 Hz ticks from the service opening.

| History | Quay seats | Day-five result at the disputed place | Holder of ticket 1,887,645 on day seven |
|---|---:|---|---:|
| Protect | 108,972 | 1,287,645 starts at 7,279 and stops at 7,783 | 2,147,486,917 |
| Sell | 108,971 | No place | 2,147,486,918 |
| Withdraw | 108,972 | 1,287,646 starts at 7,699 and stops at 8,203 | 2,147,486,918 |
| Decline | 108,971 | No place | 2,147,486,917 |

Each history has 84 Quay visits, three empty visits, 909 occupied ramp services and 1,759 accepted holds. Together that gives **435,886 walks and 520,128 receipt checks**. The latest observed start was 14,021 and the latest stop 14,525. The diagnostic field `reorder` counts launch positions occupied by a different ticket compared with the same policy without requests.

## A bounded forty-year claim

[The envelope](envelope.rs) fills both lines, delays every release until tick 45 and gives every follower the longest lag of 18. At the launch deadlines 3,300 + 240j, even the latest possible stop is 18,924. With C = 528 the latest safe initial times for zero, one and two remaining holds are 2,256, 1,374 and 432. With two holds, C = 721 succeeds with an initial bound of 46. At 722 it fails.

This gives a conservative existence proof for any two fresh queues in that range. Map each actual queue to the first places of the corresponding full one. Shorter lags, earlier signals and shorter walks cannot invalidate the schedule. Simulate the full policy in the proof, replacing missing tail launches by waits. Dropping tail actions never reduces the elapsed time between retained launches. If the retained actions change side, the full path already contains at least one turn. Any shorter actual drain allows waiting to match the simulated clock. Real riders preserve their own identities and ticket order.

[The long control](long.rs) uses the [conditional transport continuation](../commute/history.rs) after day 28, with no new ecology inputs or career changes. On every visit it checks the ticket translation, date, decision, ownership at rank 58, and equality of the selected and settled grant. Within each immutable founding, equal roles and grant identify equal ordered rider recipes up to that translation. The first occurrence of each such pair gets a complete owner and lane audit. There were ten classes for Sell and six for Decline.

Each history covered 43,800 visits, 1,413 empty visits, 512,817 occupied ramp services and **61,643,609 Quay grants** including 1,199,817 tickets above 32 bits. Rank 58 traveled 42,370 times after the exchange date. The grant journals agree while the person in that place differs.

**Fixed intervention replay.** The same two requested holds at 84 and 5,040 allow a stronger statement than feasibility. Replay each occupied ramp of each distinct class and verify the continuous sweep. That took 62 representative ramp replays for Sell and 32 for Decline. Every subsequent occurrence has the identical ordered IDs, lags, release offsets, deadlines and holds. All tickets move by the same checked additive shift, preserving the tie order. Thus the first launch or interruption is identical up to date and ticket translation. Induct on those actions to recover every launch, wave, root path and stop. Both histories give 991,729 accepted holds and 2,458,120 turns. The date sums in the diagnostic use u128 and serve only as regression checks.

The proof uses the actual repeated inputs, without evolving another forty years of orchard, age or career decisions. The existing timetable, compressed grant journal and sole authorized career change bind the owner on each date. Changing those assumptions or supplying different player inputs invalidates the repeated trajectory proof. The separate 28-day trial above explicitly iterates every Quay grant.

## Recover one date

[The date check](query.rs) discards the representative class records first. Given the final transport state, the immutable census, resident ID, ticket and absolute tick, recover the visit by dividing ticket minus one by the fixed 100,000 issues per visit. The historical receipt must match the job, owner, ticket, accepted place and time. Rebuild the roles from that visit, recover the grant and solve only its ramp up to the requested person's launch. Later launches cannot affect that person's trajectory. Refuse dates outside the modeled access interval, an omitted seat, another owner or a truncated ticket.

Run `python3 -ISB designs/tools/gangway/verify.py --date` to inspect **ticket 4,294,987,645** on zero-based visit 42,949. Both histories depart at world second 5,531,703,900.

| History | Resident ID | Absolute launch tick | Absolute stop tick |
|---|---:|---:|---:|
| Sell | 2,147,486,918 | 331,902,241,280 | 331,902,243,008 |
| Decline | 2,147,486,917 | 331,902,241,279 | 331,902,243,007 |

At tick 331,902,241,280 one body stands exactly at launch and the other has advanced 1/2,592 of a pitch. The check reconstructs both coordinates including the tiny lateral turn. It also seeks out of order to founding, the exchange, both sides of the ticket carry and the final service. Every occupied post-exchange first ramp has the same 128 places. The one-tick shift of 70 launches there, explained below, changes the sum of launch ticks and the sum of stop ticks by 70 × 42,370 = **2,965,900 ticks** each.

The class audit has a hard ten-entry limit, 208 B per entry on the measured ABI plus a 24 B vector header. An eleventh class stops that proof. The random read adds no stored row per date and visits at most 128 launches and two holds. Its two 64-rider buffers, vector headers, checkpoint bank and gate occupy 4,096 + 48 + 4,788 + 1,152 = **10,084 B** before temporary values and allocator overhead. The final transport state, including the existing 52 B journal, the host's materialized census index and the exact trajectory recipe must remain available.

## Planted feet and visible consequences

The [Studio walking sampler](../valley/studio/gangway-walk.js) places each foot in its own local tangent frame. In half-step k one foot stays at anchor k while the other swings from max(0,k−1) to min(D,k+1) by the cubic S(u) = u²(3 − 2u). Its lift is 0.068 × 16u²(1−u)² m. Both feet are planted at either end. Every one-pitch queue pulse starts with the same leading foot on that side. No foot anticipates an uncommitted launch.

The largest root-to-anchor discrepancy on the opening or closing half-step is max(S(u) − u²/2) = 125/216 pitch. Interior swings have a smaller discrepancy and stance stays within half a pitch. In metres the shoulder centerline v has |v′| ≤ 3/8 and Lipschitz derivative with constant 5/8. With hip and ankle offsets of 0.095 m, the horizontal reach is bounded by 0.8 × (125/216) × (√(1 + (3/8)²) + 0.095 × 5/8) < 0.522 m. The smooth lower of the two hip-height ceilings keeps both chords below 0.930 m. A pair of 0.470 m segments can meet each ankle without moving a planted foot.

**Continuous boot bound.** Use a projected 0.23 × 0.11 m rectangle centered 0.045 m forward of the ankle, including a raised foot. From a lane anchor each boot point has tangent offset between −0.07 and 0.16 m and normal offset b with |b| between 0.04 and 0.15 m. Its radius is at most ρ = √(0.16² + 0.15²). For F(x,z) = z − v(x), Taylor's remainder bounds the error from b√(1 + v′²) by 5ρ²/16 = 0.01503125 m, also across joins.

* Opposite feet in the same lane have opposite signs of F. Divide their F separation by √(1 + (3/8)²) to get at least **46 mm** of clearance.
* For matching feet in one lane, delayed queue pulses preserve at least one pitch of anchor spacing. The launch's first swing matches that of a queue step and its second swing travels at least as far. For launches two half-steps apart, swing parity agrees, stance anchors differ by two pitches and both clipped swing endpoints differ by at least one. A later follower can only help. At rest the spacing is one pitch. This yields at least 0.8 − 2ρ > 0.361 m longitudinal gap.
* For different lanes, by age 504 all foot anchors of the earlier entrant are past the far mouth. At least one opposing anchor is always on an outside shoulder. Their reference lateral gap is at least 0.60 m, leaving over 0.161 m.
* The analytic half-width 0.64 + |v(x)| leaves at least 0.64 − 0.15√(1 + (3/8)²) − 0.01503125 > 0.464 m of lateral clearance. This requires support through the queue and stopping zones. The 0.2 m planks in the scenery approximate the shape.

Run the optional [Node comparison](check-gangway-walk.cjs) with the full native check.

```sh
python3 -ISB designs/tools/gangway/verify.py --date --node "$(command -v node)"
```

The synthetic trial compared 389,242 root samples and 65,448 committed-prefix queries. At quarter-tick resolution it checked 433,134 poses and 758,752 successive planted feet with zero measured translation or yaw drift. It then compared 395,609 actor samples for 746 first-ramp appointments across days five and seven. On day five, 58 common riders launch identically in Protect and Withdraw. The different lane lengths move 29 stops 36 ticks earlier and 29 stops 36 ticks later. On day seven, Sell and Decline have identical ticket lists. The owner at ticket 1,887,645 changes. The reaction lag increases from 12 to 13 and the release moves from 15 to 30. Crossing these two variations independently shows the lag alone delays **69 of the other 127 people by one tick**. The remaining 58 keep their times.

## Evidence and costs

[Python](oracle.py) models every waiting tick and every possible previous start explicitly in bitsets. It compares 75 games, 2,625 bounds, 2,281 traces and 33,634 rational actor samples, including all single-request dates 0…1,861 in the four-person case. The [Rust checks](tests.rs) visit 104,976 small-game bounds and compare 2,351,755 checkpoint and dense answers, counting repeated triangle visits. They also exercise clock and ticket limits, short scratch, releases, malformed histories, same-tick preemption and exact queue waves.

Local single-thread [timings](bench.rs) on shared macOS arm64 with Rust 1.99.0, optimized with overflow checks. The synthetic 128-person offer has two full holds, five direction changes and 17,189 adjacent sweep intervals. Four warmup rounds precede 24 measured batches with rotated order. Preallocate both policy stores. Times include input checks for opening, and exclude compilation, the commute owner, diagnostics, rendering and serialization.

| Operation | Repetitions per batch | Median µs | Range of batch means µs |
|---|---:|---:|---:|
| Dense open | 64 | 34.090 | 33.680–34.908 |
| Checkpoint open | 32 | 31.126 | 30.050–31.622 |
| Prepared dense service decisions | 1,024 | 1.011 | 0.984–1.063 |
| Dense open and all decisions | 64 | 35.033 | 34.542–35.781 |
| Checkpoint open and all decisions | 32 | 40.014 | 38.598–42.152 |
| Full frame, binary searches | 4,096 | 0.616 | 0.600–0.637 |
| Full frame, linear cursor | 4,096 | 0.271 | 0.260–0.291 |
| Dense replay and continuous sweep | 8 | 106.383 | 104.136–110.792 |

The smaller table costs extra service time. On this ABI each rider uses 32 B. The dense plan and current gate use 576 B each. The checkpoint gate uses 1,152 B including its inline offsets and launch phases. For all 13 concurrent ramps, 1,548 packed input rows plus the fixed gates and tables total 126,756 B checkpointed or 723,612 B dense, before alignment between banks and allocator overhead. A fully provisioned 128-rider frame adds 2,048 B, a 130-event audit log 6,240 B. Opening also uses a 1,024 B ID array and the dense compiler uses a 260 B row. Offline sweeps allocate two knot lists. Peak stack and device costs remain unmeasured.

**Limits.** The trial checks a fixed physical offer during private replay. A live route needs authorized sources, revision and lifetime fences, preflight before grants, active closure handling and funded publication of booking and movement together. Recheck the exact ordered prefix when the world changes. A third flow, a broken deck, changed bodies or timing, and holds beyond the published contract require fresh authority. Neither the presentation sampler nor this host replay grants WS1 operator credit, changes a booking or proves the final downstream journey.
