# Exact need changes between appointments

A tired passenger can recover on the ferry. Looking only at the final energy bar can erase the earlier alarm that changed who took a shift. [This Rust kernel](lib.rs) finds the **first** such second, all seven bars with their residuals, and every alarm at that instant. It can skip repeated changes of rate even when the bars saturate and reverse.

**Scope.** This is an offline [D24](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md) candidate for WS1. It answers a private question about one person or one already homogeneous run. It never advances the calendar, books a seat, spends a work unit on behalf of the caller or publishes a decision. Existing service, admission, save and replay rules stand. The kernel has no dependencies beyond Rust core.

## Run from the kit root

```sh
python3 -ISB designs/tools/test_m7_life_time.py -v
```

The [wrapper](../test_m7_life_time.py) uses a temporary directory. It builds the library, [13 native tests](tests.rs) and a [standalone command](main.rs), then runs eight Python checks. No network or engine checkout is needed. It uses the host rustc, optimized with checked overflow, and also checks assembly on installed iOS, Android, Windows and Linux targets. Only the host runs the program.

For elapsed measurements run these separately with the machine idle. Keep the JSON and compare all rows, including adverse ones.

```sh
python3 -ISB designs/tools/test_m7_life_time.py --bench > /tmp/life_time.json
python3 -ISB designs/tools/test_m7_life_time.py --report /tmp/life_time.json
```

The report checks the Rust source hashes and output fingerprints. Each case has three processes, each with a full untimed comparison followed by 12 alternating timed pairs. Entries in `pairs_ns` are always [scalar, candidate] in nanoseconds regardless of execution order. Each entry measures one workload, except `mh-99-runs` which repeats 128 workloads to reduce timer error. The report divides by the recorded batch count. It gives both median times, the median of the paired percentage savings and the number of faster pairs. No timing controls test success. Concurrent development timings are excluded.

## Calling contract

1. Pin the actor, opening state, exact origin, owner revisions, rate recipe and armed predicates. Count whole seconds from the **original** clock. Use a nonempty period of positive `u64` durations with a checked sum and seven signed `i16` rates per second. For each lane set the inclusive interval in which it stays quiet. For a low alarm at `q ≤ 4096`, set `lo = 4097`. For an upper alarm at `q ≥ 64000`, set `hi = 63999`. Handle always-armed predicates at the owner. Invalid ranges are rejected.
2. Set `through` to the latest whole second reached at the earliest outside cut. Include appointments, revocations, a change of weather, policy or prices, an age boundary, an external observation, RNG, script or coupled predicate, any unresolved dependency and the end of funding. Include saturation as an alarm when it has a side effect. Only pure, fully known rate changes may be internal. Fall back to funded scalar service on unknown dependencies. No skip crosses an unmodeled effect.
3. Build `Pattern::new` once per pinned input. For a window no longer than a period, `pattern.direct(input)` needs no summary. Longer direct calls return `NeedsPlan`. For repeated periods, share `let plan = pattern.prepare()` and call `pattern.project(&plan, input)` per owner. The plan borrows its immutable source. Another pattern, even with identical bytes, returns `Stale`. The pointer check is local to the borrow. The caller must still reject changes to actors, reservations, negative lookups or world epochs, discard speculative results and rebind on restore.
4. Inspect `Stop { at, q, hit }`. A set bit marks an armed lane at the opening or the earliest crossing. The order is hunger, energy, hygiene, social, comfort, fun, safety. At `at == through` retain any outside deadline too. The caller resolves exact order and revalidates every affected decision after each effect. Acknowledge or change an armed guard before resuming. A quiet return has zero mask and reaches the requested end.
5. Keep the precise crossing and the service date separately. Only [normal cold rows](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md#resident-map) round the wheel nomination to a multiple of four seconds. `normal_cold_due()` returns `None` on overflow. Integrate through the actual split. Hot rows, escapes and fixed appointments keep exact dates.

[D25](../../subsystems/03-living-world/m7-d25-worldsim-governor-platform.md) owns rational crossing order. At an outside instant `w + a/r` funding units from the current cut, add `w*b + floor(a*b/r)` to the current numerator of the queried clock of rate `b`, then take completed seconds using denominator `60 × 2^32`. Keep the actual rational date and carry with the owner. Two dates that nominate one integral unit can still reverse the decision. Use the exact crossing first, then phase, realm, kernel, durable identity and sequence. Revoke before dependent grants on a true tie. Neither a paused control nor a [D31 jump](../../subsystems/03-living-world/m7-d31-presence-discourse-cycles-morphology.md#clock-and-skip-contract) supplies gameplay steps.

The standalone `--project` interface reads one decimal line per query. Supply origin, now, through, seven opening values, seven low/high pairs and one or more groups of duration plus seven rates. Each response is JSON with the stop, visits and skipped periods. The parser belongs to the offline harness. Invalid input exits with status 2.

## Why a whole period can be skipped

Let `M = 65,280` and `x = 256 × byte + residual`. The scalar update over a constant segment of length `t` is `clamp(x + r t, 0, M)`. A nonzero integer rate reaches a rail from any input within M seconds. Using `min(t,M)` in the product preserves the answer and avoids overflowing even at `u64::MAX`. The magnitude including the opening fits `i32`, since `32,768 × M = 2,139,095,040` and the largest positive rate is 32,767. The clock still advances by the uncapped duration.

Represent a lane by a map `F(x) = clamp(x+d, L, H)`, where `L=F(0)`, `H=F(M)`, and by an interval `I=[u,v]` of starts for which **every prefix** is quiet. Use `[1,0]` for the empty interval. For a single segment the opening and closing values suffice by monotonicity in time. For A followed by B,

```text
L = B(A(0))                 H = B(A(M))
d = 0 if L == H else dA + dB
I = IA ∩ A⁻¹(IB)
```

The image of A is an interval. Translation followed by another clamp clips its shifted endpoints and leaves the interior slope one. Thus the form is closed under composition. A nonconstant map has `|d| < M`. For `IB=[s,t]`, an empty or disjoint interval has empty preimage. Otherwise the lower bound is zero if `L_A ≥ s`, else `s−dA`. The upper bound is M if `H_A ≤ t`, else `t−dA`. In the latter branches the overlap and canonical endpoints place each difference in range. The prefix condition follows by testing A and then testing B from A's result. This also proves associativity.

After one period `y=F(x)` lies inside the image. At the start of period k, counting from zero, the value for `k ≥ 1` is `clamp(y + (k−1)d,L,H)`. Iteration in this interval moves in only one direction until it stops. The earliest **failing period index** follows directly.

| Condition, first matching row | Index |
|---|---:|
| x outside I | 0 |
| y outside I | 1 |
| d positive and H above v | `2 + floor((v−y)/d)` |
| d negative and L below u | `2 + floor((y−u)/(−d))` |
| Otherwise | no failure |

Take the minimum across the seven lanes and the requested full periods. Apply that many periods to *all* bars. For the value calculation alone cap `k−1` at M and use `i64`. The elapsed time is bounded by the requested interval. Within a suspect segment the first exit from an inclusive band is `1 + floor(distance to the approached edge / |r|)`. Take the earliest, update all bars at that second, and recompute the mask for ties.

For P segments the validation pass reads P records. Preparation reads P again and composes seven lanes per record. A query visits **at most 2P segments** including the search for the opening phase, checks at most one seven-lane period summary and evaluates at most one whole-period jump. It walks only the opening partial period and either a final partial period or the first failing one. The bound holds even on a cold start at an arbitrary phase. Account for input validation, the seven initial guard checks, the extra evaluation at a crossing and all owner work separately.

## What the fixtures show

The [scalar baseline](scalar.rs) already advances one constant-rate segment at a time and finds alarms by integer ceiling. Separate tests compare second-by-second stepping, wide `i128` products, all 65,536 rates, all 65,281 opening values on four patterns, 147,015 small guard cases, 20,000 generated splits, and shared read-only queries on 1–8 workers. Restoration discards the old certificate. Tests compare the first resumed second and the full continuation. The worker test creates threads in the harness only.

[The CLI](main.rs) compares the exact second, seven full values and tied mask **for every row**. A fingerprint is a secondary repeatability check. The counts below cover one copy of each workload. Segment visits include skipped input records while locating the opening phase. They exclude validations, summary construction, period checks and other owner costs. They are not elapsed speedups.

| Workload | Queries | Summary builds | Alarms | Scalar visits | Candidate visits | Period checks | Periods skipped |
|---|---:|---:|---:|---:|---:|---:|---:|
| Night, aligned | 25,000 | 1 | 11,954 | 480,717 | 18,246 | 25,000 | 154,157 |
| Night, staggered | 100,000 | 1 | 47,805 | 2,094,100 | 457,840 | 100,000 | 545,420 |
| Four MH waves, 100,000 people | 99 | 1 | 0 | 2,376 | 0 | 99 | 792 |
| 183 seconds, prepared / direct | 25,000 | 1 / 0 | 0 | 25,000 | 25,000 | 0 | 0 |
| One period | 25,000 | 1 | 0 | 75,000 | 0 | 25,000 | 25,000 |
| First-second alarm | 25,000 | 1 | 25,000 | 25,000 | 25,000 | 25,000 | 0 |
| Replace every 64 queries | 25,000 | 391 | 17,345 | 414,807 | 24,123 | 25,000 | 130,228 |
| Replace every query | 25,000 | 25,000 | 17,330 | 414,882 | 24,078 | 25,000 | 130,268 |
| Replace every query, 183 seconds, prepared / direct | 25,000 | 25,000 / 0 | 0 | 25,000 | 25,000 | 0 | 0 |
| Two-second drift stress | 64 | 1 | 64 | 4,084,992 | 64 | 64 | 2,042,464 |

The synthetic night from 20:15 to 08:15 spans `2^32` and eight 90-minute cycles with 45, 30 and 15 minute rate segments. The private replacement cases alternate the opening rate. Both arms pay for validation, replacements, projection, counters and output stores. The prepared arm pays for compilation. Input generation, buffer allocation, comparisons, fingerprints and the independent per-ID expansion audit are outside timing. The two-second stress isolates the arithmetic. With opening 32,000, quiet [100, 64,900] and alternating −19, +18, the first 31,882 periods pass. The first second of period 31,883 reaches 99 at second 63,765. A +19 return instead keeps all 131,072 periods quiet.

Two fixture joins use existing owners. In [Valley's inn](../../m7-campaign.md#campaign) an authored choice for this test makes the player call out if a low-bar alarm arrives through 08:15. A difference of one residual unit changes who finishes the shift. [Inn.morning](../test_m7_campaign_arcs.py) pays one worker. After buying a berth and interpreter, the player has either one unit left after rent or a one-unit shortfall. A separate [governor test](../test_m7_governor.py) supplies an outside rate change just before, exactly on and just after the alarm in one funding unit. On the [last ferry](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md#last-ferry) the [existing booking owner](../test_m7_market_routes.py) preserves rider 23's withdrawal, the courier's last seat when lit, the guest's refusal and all seven charged operators through restore. A need alarm confers no grant.

## Memory, admission and remaining evidence

* On 64-bit targets each segment is 24 B, the borrowed pattern 56 B and the prepared view 96 B including 84 B of maps. A query is 40 B, the stop 24 B and the counters 24 B. These sizes are compile-time checks. Share a prepared recipe only across identical inputs. Rebuilding alongside old readers needs both extents. There is no per-person cache or new save field. No spare bytes are assumed in the [capacity ledger](../../m7-capacity.md#universal-living-world-budgets).
* On this development host, rustc 1.99.0 aarch64-apple-darwin with the wrapper flags emitted 5,868 B of object text. The successful evaluation and walk frames nest to 288 + 160 B. Preparation used 208 B. Recheck the linked code, caller frames, stack high-water marks, scratch and allocator guard on each target. The benchmark's 100,000 input rows plus two result arrays alone take 8,800,000 B outside simulation.
* The 25k and 100k individual workloads are private projection sweeps. A fixed step cannot service an entire city for free. The separate MH fixture projects 25 Micro runs and 74 nonresident runs, no more than 1,024 members each. Four authored waves have 25, 25, 25 and 24 runs. Both arms use the same grouping. The audit expands all 100,000 IDs. At a single deadline 99 runs would exceed both 64 MH and 96 DA operators. Preserve the ML cap of 48, the independent 48/56 MC/DA work-unit ceilings and all seat pools, exceptions, hooks, notifications and rollback costs.
* Require identical reconstructed bars, phase, rates, bands, eligibility and outside cuts for one run projection. Equal residuals alone fail. Adding two to 65,279 and 65,023 changes shared residual 255 into 0 and 1. Reserve splits or exact individual storage before divergence. Keep ticket order, membership, generation, service time and ownership with WS1. A million addressable identities do not imply a million scheduled rows.
* Keep scalar service for short, unshared, frequently invalidated or early-exit workloads unless full owner measurements justify a different choice. Rebuilding on every short query adds a full pass without skipping any work. Use the direct path for eligible short windows only when funded and competitive. Select by a qualified profile, never by the live wall clock. A failed check, a missed dependency or an unfunded operation cannot mutate state or defer an existing obligation.
* [Acceptance](../../m7-acceptance.md) still needs S46 full service and expanded equality at all residency tiers, S59 exact cut and skip parity, S104/S108 actual shifts, and S110 [observed and background residents](../../m7-native-life.md#neighbors). Repeat through load, promotion, rollback, partial clocks, wakes and interruptions. Compare authoritative state, queues, RNG, receipts, claims, carries and the first resumed tick. Require zero lateness, measured [full-step budgets](../../m7-capacity.md#simulation-and-world-physics), and zero allocation under the [engineering rules](../../m7-plan.md#engineering-rules). No device or campaign gate is cleared here.
