# Two minutes by the kettle

An offline M7 [LC11](../../m7-native-life.md#neighbors) and [LC12](../../m7-native-life.md#conversation) experiment. Lise can miss a familiar face without knowing why. How far can her change of plans reach without a rumor, quest or automatic loss of trust?

## Follow the last packet of ochre

The [Valley opening](../valley/regulars.py) starts at 07:00. Lise attends the quay kettle for 40 minutes every morning. Kit's synthetic ferry visits start at +13,200 seconds and recur every 89,401 seconds for 3,842 seconds. The first 3,598 dates contain only this watch. The next nine dates add the [ridge workshop](../valley/society.py) and a [market ledger](../test_m7_market_settlement.py). This is a separate winter fixture.

* **Day six, 07:40.** Lise remembers two mornings without their two minutes together. She can teach Nell to take the bench so she can tend a later kettle. Nell agrees to the lesson. A failed fitting still spends the opportunity to offer tomorrow's freight slot. A prior freight commitment blocks this plan.
* **Day seven, 07:40.** A qualification lets Nell volunteer separately. Lise stays at the bench until relieved. On handover she spends one portion of charcoal to keep tea hot from 09:00 to 11:00, whether Kit comes or not. A private offer of the last cup needs a real encounter, a willing listener, current support and the right audience. No reply is presumed.
* **Day seven, 11:00.** Yuni, who installed the bench on day four, usually sketches with Nell from 09:30 to 10:00. The lesson and the relief shift cost them two breaks. Yuni can now spend both installation coins to paint alone. The player has an independent order at noon. Only one buyer gets the ochre. The two other workers retain two coins apiece. Eight opening coins balance across the guild, workers, stall and player.

| Change | Day-seven freight slot | Late tea | Ochre buyer |
|---|---|---|---|
| Ordinary opening | Spent on lesson | Yes | Yuni |
| Visits one second shorter, one blind second at the quay, no fuel, prior freight or lesson declined | Kept | No | Player |
| Failed fitting or relief withdrawn | Spent | No | Player |
| Nell misses a confirmed shift and both venues | Spent | No | Yuni |
| Kit skips the later kettle | Spent | Yes | Yuni |
| One blind second at the sketch table or Yuni keeps her wages | Spent | Yes | Player |

Nell can also decline the shift and miss the same sketch break. Yuni sees the same empty seat. Only the bench's independent confirmation against a live booking records a missed shift. Neither an ordinary miss nor an unknown close records a broken promise.

`advance` requires a confirmed time frontier. `revise` can supply the next decision while its window is open. For example, withdraw relief clearance before 09:00 or let Yuni decide after seeing the empty table. Bookings hold resources until settlement. The 11:00 cut posts the whole bench interval, then noon posts the orders. Replaying from a private save preserves the pending holds and the earlier decisions.

## First consequential close

Each directed edge has six signs, initially `??????`. A continuous shared spell of at least `r` earns `+`. Full attention without such a spell earns `-`, even if the two briefly cross. Incomplete coverage without a positive earns `?`. Unconfirmed backing stops evaluation. A cue needs at least two positives in the oldest three positions followed by `+--`. It only prompts reconsideration. The [Python implementation](./__init__.py) and [native kernel](motif.rs) stop at the **first** cue, including one across a change of inputs.

On a fully certified span use integral watches `[s+ip, s+ip+w)` and recognizable visits `[b+jq, b+jq+h)` with `0 < r ≤ w ≤ p`, `r ≤ h < q` and `0 ≤ b < q`. Include any visit underway at entry. For a watch opening at `a`, a visit must start in the closed range `[a+r−h, a+w−r]`. Thus

```
xᵢ = (s + ip − b + w − r) mod q
L  = min(q, w + h − 2r + 1)
positive iff xᵢ < L
```

Simulate at most five closes against the prior tail. For a word wholly in the span, reflect the phase to `(L−1−x) mod q` when the step exceeds half the circle. This preserves both signs and gives step `d = min(p mod q, (−p) mod q)`. Constant words never qualify. Write `x` for the **fourth** phase and `G = q−L`.

The final `+--` requires `max(0,L−d) ≤ x < min(L,q−2d)`. Either successor wrapping would land at or below `x`, another positive. A nonempty interval implies `G > d`. The preceding three positives, in reverse time, have predicates

```
x ≥ d
x ≥ 2d  or  x < 2d−G
x ≥ 3d  or  3d−q ≤ x < 3d−G
```

These follow by adding one period to each negative predecessor. A double wrap misses. At least two predicates hold for `x ≥ 2d`, for `d ≤ x < 2d` with `x < 3d−G`, or for `x < d` with `3d−q ≤ x < 2d−G`. Intersecting with the final three signs leaves **one interval**. When `q ≥ 4d`, the lower bound `L−d ≥ 3d−G` excludes both lower cases. When `3d ≤ q < 4d`, the upper bound excludes the highest and `L−d ≥ 2d−G` excludes the lowest. Otherwise `q−2d < d` leaves only the lowest.

| Period | Further restriction |
|---|---|
| `q ≥ 4d` | `x ≥ 2d` |
| `3d ≤ q < 4d` | `d ≤ x < 3d−G` |
| `q < 3d` | `3d−q ≤ x < 2d−G` |

Empty or reversed bounds admit no word. Translate the fourth phase by the lower bound modulo `q`. Find the first index entering the resulting width. Consume that word through its sixth close if it fits, otherwise reconstruct only the final six signs. The ordinary opening reaches watch **3,604** with overlaps `0, 120, 2400, 120, 0, 0` seconds. At 3,841 seconds of dwell the first 120 becomes 119. There is no cue across the 14,600-date comparison.

### Constant-space inversion

For the earliest `n ≥ 0` with `0 ≤ x+nd−km < W`, keep the original index `C+Bn+Ek`, initially `(C,B,E)=(0,1,0)`. Return `C` when `x < W`. Otherwise zero step fails. If `2d > m`, mirror to `(m+W−1−x,m−d)`. A success has `k=1+n−k′`, so update to `(C+E,B+E,−E)`.

Only a wrap can first hit. At wrap `t+1` the overshoot is `(x−m−tm) mod d`. Set `a=ceil((m−x)/d)`, `J=ceil(m/d)`. The child's index `t` and carry `k′` recover `n=a+Jt−k′`, `k=t+1`. Iterate with

```
(C,B,E) ← (C+Ba+E, BJ+E, −B)
(x,d,m,W) ← (x−m+ad, Jd−m, d, min(W,d))
```

Wrap order preserves earliest arrival. Each descent at least halves the modulus. Substitution preserves `B>0`, `B+E>0` and `B(m−d)+(B+E)d=m₀`. Thus `B` and `|E|` are at most `m₀` (terminal zero step has `E≤0`), `BJ≤2m₀` and each level moves `C` by at most `4m₀`. Signed 64-bit registers suffice for 32-bit moduli over at most 31 descents. The native kernel takes `O(log q)` time and constant scratch. Check the absolute last close separately in unsigned 64-bit arithmetic.

### When occupancy is only an upper bound

The exact shortcut needs actual positive **and** negative coverage. Dropping possible positives can create a cue, as `++++++` becoming `++++--` shows. Instead, `Rule.guarded` keeps every possible fourth positive with at least two possible prior positives. It imposes no condition on the final two future signs. Sweep `[0,L)` against the three predecessor arcs `[jd,jd+L) mod q`, for `j=1,2,3`. Only arcs covering zero can end inside the swept interval. With at most two such arcs there are at most two exits from coverage ≥2. With three, the first drop still leaves two. Thus at most **three intervals** survive. The bound is tight for `q=8,d=2,L=5`, with singleton phases 0, 2 and 4.

Seek the earliest candidate across these intervals, read its six actual signs and resume one start later on failure. Check straddling words against known history and retain the exact final suffix. A six-entry cache makes reads strictly chronological. Through `C` candidates this costs `O((1+C) log q)` with at most `min(n,11+6C)` actual reads. Dense uncertainty can require every date. In a single tide query only dates 3,599–3,604 are read through the cue. Another six suffice for the remaining 10,996 dates after an unchanged restart. The integrated run pays six reads at the pre-winter boundary and all nine winter mornings. Extra splits may cost more.

## Reproduce and challenge

From the repository root with Python 3.9+ and an installed Rust compiler. The timing program is optional.

```sh
python3 -ISB designs/tools/test_m7_watch.py
python3 -ISB -c 'import sys, json; sys.path.insert(0,"designs/tools"); from valley import regulars; print(json.dumps(regulars.studio(), indent=2))'
out=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes designs/tools/watch/main.rs -o "$out/check"
"$out/check"
rustc --edition=2021 -O -C overflow-checks=yes designs/tools/watch/bench.rs -o "$out/bench"
"$out/bench"
```

The [untimed differential](main.rs) checks 10,497,600 small rotations, 1,415,505 signed interval comparisons with splits, 30,000 wide physical inputs and one million abstract horizons. The [controls](controls.rs) include a generic partition, recursive inversion, direct stepping and a constant-run scan capped at a period plus five closes. [Python tests](../test_m7_watch.py) also cover lattice counts, interrupted sightings, 1,024 consequence variants, pending holds, privacy, cold replay and duplicate settlement.

One arm64 host sample with rustc 1.99.0, in nanoseconds per query. The [benchmark](bench.rs) checks every output against physical overlap, includes span validation, rotates method order and takes the median of seven 1,024-query batches after a warm batch. Starting phases repeat within 300 seconds. Most spans request 14,600 watches.

| Case | Mean consumed | Direct | Runs | Partition | Interval |
|---|---:|---:|---:|---:|---:|
| Tide | 13,405.2 | 13,600 | 8,733 | 84 | 39 |
| Daily | 14,600 | 11,044 | 5 | 6 | 6 |
| One-second drift | 2,432.4 | 2,332 | 10 | 41 | 17 |
| Alternating | 14,600 | 13,943 | 94,086 | 39 | 11 |
| Six dates | 6 | 6 | 7 | 40 | 17 |

**Limits.** These are arithmetic measurements. No scheduling, evidence acquisition, private history, invalidation, rendering or gameplay throughput is priced here. Keep direct stepping for brief spans and compare run skipping on slow drift. A 12-bit tail and six 32-bit inputs exclude identity, authority, timestamps, evidence pins, event bursts and undo. A raw 14,600-date diary itself needs only 3,650 bytes at two bits per sign.

An owner must certify the envelope and retain the real close evidence, including any visit underway. Stop before every affecting change, resolve a straddling watch literally and rebuild under the new inputs. With missing backing, stop before publishing. Never infer a visit from an address, schedule or unobserved gap. The fixture saves private comparison bytes and replays against a trusted opening and committed frontier. Studio sees both sides for audit only. No new shipping owner, entitlement, memory grant or acceptance result follows.

[Ryan et al.](https://cdn.aaai.org/ojs/12825/12825-52-16341-1-2-20201228.pdf) describe character knowledge grounded in observations. [Berstel and Vuillon](https://arxiv.org/abs/math/0106217) discuss coding rotations on intervals. The finite six-close reductions above depend on this particular authored habit.
