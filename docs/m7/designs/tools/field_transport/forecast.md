# Can the warning survive any wind?

Two smoke sources flank the [Bronze Watch](../readable/README.md). One releases 82 units at the survey station and the other releases 59 at the relay. The wind can change before each field visit. Kit has to choose a lean without knowing the shutter play. Can both carriers still receive the warning?

**A straight gust leaves a reading of 127. A sideways gust takes it to 128.** In the first case the carriers can read. In the second they cannot. Applying 2% suppression to either source guarantees a read in both rooms under every admitted wind. Spending 1% on each leaves both releases unchanged after rounding.

Run the [offline solver](forecast.py) from the repository root. It reports the number of componentwise minimal controls and the cheapest pair when a percentage point costs the same at either emitter. Ties favor less suppression of the first.

```sh
python3 -ISB designs/tools/field_transport/forecast.py 82 59
python3 -ISB designs/tools/field_transport/forecast.py 127 127
python3 -ISB designs/tools/field_transport/test_forecast.py
```

The second example has 74 minimal pairs. One optimum spends 30% and 60%, leaving 89 and 51 units. The solver needs at most 96 threshold checks.

## What can be guaranteed

Take the [FD1](../../subsystems/03-living-world/m7-d26-ambient-fields-reaction-effects.md#ambient-service) periodic plane of realm 7. Its opening has density g at (0,0) and s at (2,1), each an integer from 0 to 127. Everything else is zero. There are no further sources, portals or missing visits in this case. The weather can choose arbitrary normalized 16² macro vectors afresh at every visit. The four visits become visible at ticks 1, 33, 65 and 97.

Use the normal room, light, duties and permissions, two hidden tides and no stair. Kit holds command 47 in ticks 0–60. Sela and Oren hold +40 and −40 in ticks 60–120. The survey samples cells x = 0…2 on row 0. The relay uses the same columns on row 1. A dose of 128 or more blocks a view.

**A common strategy for both tides succeeds under every weather sequence and every allowed gear setting exactly when both inequalities hold.**

```text
4g + 3s < 512
3g + min(⌊g/2⌋, 31) + 4s < 512
```

When either fails, a physical wind sequence and a single gear setting defeat every permitted held lean. There are 9,099 reliable openings among 16,384. These two inequalities are specific to this placement and clock. Individual fixed-wind outcomes need not be monotone.

To find controls for raw emissions a and b, enumerate first suppression p in 0…95. Set g = ⌈a(100−p)/100⌉. Solve the two strict inequalities for the largest integer s allowed. If that limit is t and b is positive, the least second suppression is max(0, 100−⌊100t/b⌋). Use zero when b is zero. Discard values above 95. Keep each strict decrease as p rises. This gives every minimal pair. The same controls work for uncertain raw emissions independently ranging from zero to a and b.

## Bounding the smoke without predicting the wind

On a source-free connected set closed to transport, the positive mass P = Σ max(q,0) and the negative magnitude N = Σ max(−q,0) each cannot increase. Split each donor into its retained and sent units. The donor limit makes this possible without copying any unit. Opposite signs can cancel on arrival. Thus P−N is conserved and P ≤ 127 guarantees every distinct-cell corridor stays clear. Conservation alone supplies no clearing deadline. A periodic plane of +43 under steady uniform wind remains +43 and blocks all three-cell corridors forever.

For a stronger bound, put weight 1 on the cells of the desired final corridor and 0 elsewhere. Work backward. If a donor now has weight h and the two largest neighboring weights are A and B, its preceding weight is

```text
max(h, (h+A)/2, (A+B)/2).
```

Each positive donor keeps any unsent mass. It can send at most half to any one face and at most all its mass in total. Giving the two best destinations half each, allowing retention in place of either, maximizes this relaxed weighted return. Therefore the sum of weights times positive masses before a visit bounds the corresponding sum after it, even if actual wind choices are correlated or depend on all earlier fields. Unknown negative packets cannot break the bound. Iterate the argument once per visit.

At a known opening, improve the first visit. For each positive donor q and neighbor r use the actual limit min(⌊q/2⌋, ⌊(127−r)/4⌋). Allocate integer units in descending order of positive weight gain, stopping when q runs out. Exchanging one unit from a lower gain to a higher available gain proves optimality for this relaxed allocation.

**Survey.** At visits 1 and 2 the source at (2,1) has weights 1/2 and 3/4 toward row 0. The first source contributes at most g. With the first inequality, every survey dose stays below 128. The [continuous geometry proof](../readable/README.md) then gives a full read for every play.

**Relay.** At visit 3, go back two visits from row 1. The first source has weight 3/4. Only its south neighbor is better, with weight 1. That face can receive at most m = min(⌊g/2⌋, 31) on the first visit. Thus the dose is at most s + ⌊(3g+m)/4⌋. The second inequality guarantees the entire 32-tick spell from 65 to 97. Both receivers need only 12 ticks.

## Winds attaining the failure boundary

The two cuts switch at g = 87. For g ≤ 86 a failed survey inequality implies a failed relay inequality, since 7g−3m ≤ 512. For g ≥ 87 a failed relay inequality implies a failed survey inequality, since m = 31 and 7g−93 ≥ 512. Coordinates below are **macro** coordinates. Unspecified vectors are zero.

* **g ≥ 87.** For the first two visits give (1,0) northward speed 64 and (1,15) southward speed 64. The latter cancels the outward face across the wrap. Leave all later wind calm. The second source feeds (2,0), adding ⌊3s/4⌋ for s ≤ 62. Larger s sends 31 then at least 16. A failed survey cut blocks the sign from tick 33. With board play −1 and both shutters neutral, the far opening admits the whole sign only after tick 187/6 − u/60, where u ≤ 230 mm. Even the earliest entry is later than tick 27. No 12-tick read fits.
* **g ≤ 86.** For three visits give (0,0) southward speed 64 and (0,1) northward speed 64. Leave visit 4 calm. For g ≤ 62 successive halving sends m + ⌊3(g−m)/4⌋ south without hitting a receiver limit. For 63 ≤ g ≤ 86 add eastward speed ⌈28·128/g⌉ at (0,0) only on visit 1. This sends exactly 28 east and 31 south, leaving g−59. The two remaining visits send 21 of the eastern 28, plus ⌊3(g−59)/4⌋ of the remainder, into separate relay cells. All follow-up transfers fit. In both ranges the relay receives exactly ⌊(3g+m)/4⌋ above s. When the second cut fails, it stays blocked from 65 through the end. The first five ticks cannot suffice.

At (82,59) the sideways speed is 44. Without that push the first source sends 31, 24 and 13. With it the source and its eastern neighbor send 31, 25 and 13. The relay changes by one.

## Other corridors, moving releases and portals

`upper_dose(initial, events, corridor)` implements the general upper bound. Use a complete sparse opening keyed by (persistent realm, row-major cell). An absent entry means known zero. Supply every operation in chronological order on one channel with fixed realm bindings. Each visit uses the periodic 32² plane.

* A bounded positive addition contributes its cap times the cell weight at its date. Keep repeated additions and both positions of a moving source.
* A mapped seam is one serial transfer with the supplied bound v on absolute Q7 speed, 0…127. For endpoint weights x ≤ y raise the smaller to x + v(y−x)/128. This covers either flow direction and a closed seam. Reverse the actual order of folds, including shared endpoints. Recompute for a change of mapping, time, generation or order outside the covered histories.
* The [tests](test_forecast.py) put 64 units in realm 8 and 112 beside the target in realm 7. Two speed-64 seams meet at one cell of realm 9, served last. Forwarding through that cell reaches 128. Reversing the order can reach only 112. A later injection cannot travel through an earlier seam.

**A shared reservoir.** If total positive additions have a proved cap, pass it as `release_budget`. Put every allowed release on its actual date. Convert their weights to the same denominator and spend the budget in descending weight order, up to the individual caps. The exchange argument above applies. This covers all possible splits of one reservoir.

Take 111 units on corridor cell 0 in realm 7. Two possible releases have caps of 64 at A in realm 8 and 32 at B in realm 9. Two seams connect A to B and B to corridor cell C at column 2. For uncertainty about their order, the test supplies AB, BC, AB. Each actual order is a subsequence because an unused transfer may be zero. This is a proof over possible histories. The field service still performs each real fold once.

The release weights are 1/4 and 1/2. With at most 35 units available, every split gives at most 111 + 32/2 + 3/4, hence at most 127. At 36 units release 4 at A and 32 at B. Transfer 2 then 17 through the two seams at speed 64. The sign blocks exactly at 128.

Weights use arbitrary-precision integers and a common denominator. Each noninitial visit adds one denominator bit and each effective seam at most seven. A reverse visit examines the current nonzero support and one ring of face neighbors. The Python control also copies unaffected weights when changing the denominator and sorts release prices once when a shared budget is supplied. It is an offline bound. A high bound alone need not imply an attainable obstruction. Unsupported histories, unknown external additions or stale mappings require fresh evidence. Only actual prepared samples enter [owner replay](../readable/owner.py).

To check the two-source switches and all 16,384 physical wind challenges against the [Rust control](main.rs), run

```sh
out=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes designs/tools/field_transport/main.rs -o "$out/field"
python3 -ISB designs/tools/field_transport/test_forecast.py --native "$out/field" --exhaustive
```

Both native test modes replay the 254 last-safe and first-unsafe cases that lie inside the input range through the two-tide owners. The exhaustive mode adds the other field histories without replaying the route for each. No runtime admission, memory credit, new observer, guaranteed lighting or crossing authority follows.
