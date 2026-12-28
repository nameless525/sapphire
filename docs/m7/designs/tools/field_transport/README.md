# When one more unit clears the sign

At the [Bronze Watch](../readable/README.md), Ren needs Kit to read a moving sign through two shutters. Kit can then warn Sela and Oren which ramp is weak. A vent beside the sign emits 62 units of smoke. **Turn on 2% suppression and the warning fails. Turn it up to 4% and the warning gets through again.**

Try the three openings from the repository root with Python 3.9 or later. The fourth lets Oren leave 12 kg in custody for the high stair. No smoke result can grant that permission.

```sh
play=designs/tools/field_transport/bronze.py
python3 -ISB "$play" 62
python3 -ISB "$play" 62 --suppress 2
python3 -ISB "$play" 62 --suppress 4
python3 -ISB "$play" 62 --suppress 2 --stair
```

These are fixed-wind replays. Try `--wind 0 0` or `--lean 31`. For an example where the crew has to choose **before** learning the weather, see [the two-source forecast](forecast.md). At releases of 82 and 59 a sideways gust can cost both carriers the warning. Suppressing either source by 2% guarantees the read in that fixture. Splitting the same effort between both sources fails.

## The actual sighting

This offline M7 control uses the [D26 FD1 rule](../../subsystems/03-living-world/m7-d26-ambient-fields-reaction-effects.md#ambient-service), the [W7 face equations](../world_sim_v2/worldscale_fields_econ.rs) and [the existing sight and route owners](../readable/owner.py). All inputs are synthetic. Neither the solver nor a predicted dose issues a receipt.

The opening in realm 7 has 127 at (0,0), 124 at (0,1) and s at (2,0). All other cells are zero. Each macro vector is (+64,+64). The signed, periodic 32² plane advances once per 32 gameplay ticks. In realm slot zero, channel pair zero, the folds at 0, 32, 64 and 96 become visible at 1, 33, 65 and 97.

* At the first fold the 127 sends 31 east. Its southern neighbor has room for zero. The vent sends min(⌊s/2⌋,31) east and the same amount south. Kit's three samples become **(96, 31, max(s mod 2, s−62))**. Their dose must stay below 128.
* At nominal play, command 47 gives Kit the open sight interval (2708/127, 15490/381) in ticks. A blocked opening from 1 through just before 33 leaves less than the required 12 ticks afterward. At an even release up to 62 the view stays clear across tick 33. Two touching clear runs can earn a continuous read.
* Kit surveys during ticks 0–60. Sela and Oren read a separate relay during 60–120 on the next row at held commands +40 and −40. Use that row's actual readings at 60, 65 and 97. Both hidden tides use identical actions. Replay the message, consent, duties and route under both tides.

Exactly **32 isolated releases** work in 0…127, the even values through 62. Testing endpoints, bisecting a dose threshold or reusing a later clear reading would misclassify choices. This is integer transport behavior. It makes no claim about real smoke.

## Which fields can sleep through any weather?

Fix a maximum absolute component V in 0…64. Allow every component of the 16² macro vectors to vary independently in −V…V. A closed source-free plane is unchanged under **every** such wind exactly when at least one row of this table applies.

| Condition on the entire plane | Why no face can move a unit |
|---|---|
| Largest magnitude × V < 128 | Every integer packet rounds down to zero |
| min q ≥ 124 | All positive receivers have less than four units of room |
| max q ≤ −124 | The same bound holds with the sign reversed |

Thus V = 6 allows arbitrary densities in −21…21. V = 64 allows only −1…1 in the first row. A calm snapshot, a uniform tile or a constant plane under one wind is insufficient evidence of universal sleep. A uniform +43 under steady uniform wind stays +43, so a three-cell corridor can remain blocked forever. A uniform +124 is blocked even under changing winds. Conservation prevents artificial growth. It supplies no clearing deadline.

**Two winds suffice to prove necessity.** For V below 2 the first row always holds. Otherwise give macro (x,y) level p = (x+y) mod 16. Use east velocity +V except at p = 0, where it is −V. Use south velocity +V except at p = 1, where it is −V. Test this wind and its negation.

1. The nonzero faces all have speed V. Edges between macros advance in level order 1, 2, …, 15, 0. None goes from 0 to 1. Each macro's four cells are oriented consistently along each axis. The complete directed graph has no cycle.
2. Ignoring direction, the graph is connected. Levels 2 to 15 have both types of link between successive levels. One east step and one reverse south step connects neighbors on level 2. Level 1 connects by east edges and level 0 by south edges. All interiors are connected.
3. If any flux is nonzero, take the earliest active donor in topological order. It has no incoming packet and all its outgoing packets have one sign. It changes. Therefore stationarity under both probes forces zero flow in both directions on every edge of that connected graph.
4. A donor able to send one unit requires every adjacent receiver to have its sign and magnitude at least 124. Those receivers can themselves send at speed V. Propagate across the graph. Either no cell can send or the whole plane lies in one saturated band. Each probe has at most one outgoing face per axis, so donor scaling never defeats this argument.

The [kernel](transport.rs) uses the min and max check on full visits. It takes V from the largest absolute normalized component capped at 64. Even larger macro inputs cannot produce a faster face. An identity result still processes every due producer. Renew the check after input changes. Timers, external edits, revision publication and serial portals need their own service.

## One byte per staged cell

For a face, average the two normalized signed components with floor division, then clamp to ±64. A donor of magnitude a requests ⌊a|v|/128⌋ on that face. If the sum B exceeds a, replace each request m with ⌊ma/B⌋. Only then limit by one quarter of the receiver's signed room, rounded down. Send the donor's sign.

For an opening value q, any **increase** on one face is at most (127−q)/4. Incoming positive mass obeys that room limit. Sending negative mass raises q by at most −q/2, also at most (127−q)/4 since q ≥ −127. Reverse signs for decreases. Hence **every subset of the four changes** fits in −127…127. Accumulate packets directly in a byte copy of the opening while all requests and caps continue to read the frozen source. Grouping the donor's outgoing terms is safe since their sum has one sign and magnitude at most |q|.

The request, sum and rescaling product are bounded by 63, 252 and 8,001 respectively. All fit in signed 16 bits. The fixture supports up to 64 signed 16-bit additions in cooked cell order after transport, sums each cell in signed 32 bits, then clamps once. No crossing, threshold or receipt is inferred from an intermediate sum.

**Sharp rescaling shortcut.** If every macro component is in **[−66,+67]**, neither axis can request more than ⌊a/2⌋. One face on an axis lies inside the 2×2 macro. If that face is inward, only one other face can be outward. Otherwise let c be the magnitude of the center component. An adverse exterior speed is at most max(0,⌈(66−c)/2⌉). This covers both signs since averaging floors odd negative sums.

* Through c = 62 the two speeds sum to at most 64. From c = 64 onward the exterior speed is at most one, which never moves a unit.
* At c = 63, ⌊63a/128⌋ + ⌊2a/128⌋ ≤ ⌊a/2⌋. Below 64 the second term is zero. At or above 64 the first term is at least one below ⌊a/2⌋.
* Move either endpoint outward by one. A center at (+64,+64) next to −67 on the west, or (−64,+64) next to +68 on the east, allows requests 32, 32 and 1 from 64. The correct grants are 31, 31 and 0. Ignoring rescaling sends an extra unit across the exterior face to an empty neighbor.

This proof uses one vector per 2×2 block. Arbitrary independent face velocities still need the donor check.

## Sleeping receivers and awake donors

A fixed-wind face reads both densities and only the donor's other **velocities**. Thus a final density change can affect its own cell and four axial neighbors. For a 2×2 block just two of a cell's incident faces leave the block. Wake its own block and those two neighbors in either flow direction. A full receiver that empties must restart its donor. If a macro wind changes, retain the full 3×3 wake. A neighboring donor can change what it sends across an orthogonal face.

The sparse sweep reads potential donors in the due blocks plus one ring of face neighbors. Evaluate every request of each donor before clipping, including those addressed outside the due region. Accumulate only at due destinations, counting the donor itself as a destination for its outgoing sum. An untouched block keeps its opening. Start fully due. An omitted cell returned its input at the preceding visit and has no changed operand, so it does so again. This induction needs complete source, boundary and weather invalidations. Capture late edits separately and merge after success. A retired one-shot still wakes its own block even if it exactly canceled transport.

* From (31,31) a 127 pulse in (+64,+64) keeps 65, sends 31 across each seam and reaches (0,0) only on the second visit. The next 3×3 expansion schedules 60 destination cells. The axial rule schedules 16 and inspects 48 potential donor cells.
* From uniform 40 in (+64,+64), change only macro (0,0)'s east component to −127. Cell (2,1) requests 10 west, 20 east and 20 south. It sends only 16 south, leaving (2,2) at 36. A purely axial weather wake would leave it at 40.

**A different choice for a few plumes.** In a sparse field around zero, keep one bit per block that could contain a donor of magnitude at least two. Start with every bit set. Evaluate these donors and apply every packet at both endpoints, including destinations outside the mask. Mark a block for the next visit whenever a staged endpoint reaches magnitude two or more. Include each visited donor after subtracting its full outgoing sum, even a zero sum. Include all producer blocks.

The last write sees the final value. An unchanged donor gets tested even if all its requests are zero. A temporary crossing can add harmless work for one visit. No other cell can send a packet at any admitted speed. Thus arbitrary gusts require no extra **donor** blocks, although the new wind, external edits and other service obligations remain mandatory. The corner pulse schedules just the three blocks containing 65, 31 and 31, or 12 potential donor cells. Uniform 40 schedules all 1,024.

**Reverse the search in thick smoke.** If both endpoints hold at least +124, no packet can pass between them. Mark the blocks containing a cell below +124. Read those blocks and one ring of potential donors. Every nonzero packet touches at least one marked block. Apply both ends, even outside the mask. Mark each new value below +124, including donors that never move a unit, and all producer blocks. The same last-write argument applies even on signed input. The different policies give the bits different meanings. Start fully due again after changing policy or losing a mask.

For a nonnegative source-free field the total empty space H = Σ(127−q) is conserved. At most ⌊H/4⌋ cells can be below +124. Even counting transient crossings, the sum of peak free spaces in one visit is at most H plus the total sent. Each receiver accepts at most its original free space, so the total sent is at most H. Thus at most ⌊H/2⌋ blocks can be marked for the following visit by this rule. A single zero in a field of +127 has H = 127. A single 123 in a field of +124 has H = 3,073. The latter has little protection against spreading work.

**Storage.** The same 2,048 bytes that hold one W7 signed 16-bit delta plane can hold both staged result planes. W7 reuses its delta plane for serial jobs. [The capacity control](tiles.rs) reads immutable 8×8 tiles and inline constants directly. It prices two private directories at 128 additional bytes. In the two-channel pressure case 31 pending payload slots fail without writing either channel. With 32 slots the old and pending generations both replay. Eight 64-byte payloads fit in a 512-byte ring only if directories, revisions and controls are funded elsewhere. The other 24 need 1,536 additional payload bytes. An unchanged resident or changed constant needs no new payload. This fixture has no engine allocator or real spill mapping.

Each persistent obligation bank is 32 bytes per channel. Two banks for eight channels cost 512 bytes per realm. Local masks, stack frames, the original input, wind, producer lists, pending payloads and pin lifetimes are separate costs. This control covers periodic frozen input and one successful numerical visit. It grants no in-engine pool, deadline or release credit.

## How far can a one-unit edit move the dose?

Hold the wind fixed for one source-free visit. Increase one opening cell by one. Over any set of distinct samples the positive dose can rise by at most **four** or fall by at most **three**. Thus a dose at or below 123 stays clear, and one at or above 131 stays blocked. Recheck the uncertain middle and every new weather sequence. These bounds concern forecasts. A real read still needs the current samples.

For a positive donor magnitude a, write m for one face request and b for the sum of the others. Before applying receiver room its packet is the floor of R(a,m,b) = am/max(a,m+b). Each request rises by zero or one when a increases by one. The new real value lies between R(a+1,m,b+3) and R(a+1,m+1,b). The high end gains at most one. For m+b > a the gain is exactly 1−b(m+b−a)/((m+b)(m+b+1)). With Z = max(a,m+b) the possible decrease is at most m(3a−Z)/(Z(Z+3)) ≤ a/(a+3) < 1 because m ≤ a/2. Flooring and clipping by receiver room preserve the one-unit bound, even when the receiver also changes by one. Passing through zero carries no packet.

Let U and D count neighbors gaining and losing one. An incoming donor cannot lose from an increase at its receiver. For all four neighbors to lose, all four outgoing normalized requests would have to decrease as donor magnitude increases, reversing the comparison for a negative donor. This is impossible since their real sum before flooring is min(a,m+b). Hence D ≤ 3 and U ≤ 4. Conservation gives absolute change U+D+|1−U+D| ≤ 7 across the field. The total gains and losses then give the dose bounds. For a simultaneous edit of at most one at every cell, four face bounds and the opening itself limit the largest cell change to five.

Both norm bounds are attained. Set macro (0,0) to (32,32), (1,0) to (−64,0), (0,1) to (0,−64) and leave the rest calm. At (1,1) raise 123 to 124 with all four neighbors at 64. The final center falls from 127 to 124 and the neighbors each gain one. Instead raise the center from 0 to 1, west and north from 3 to 4, east and south from 7 to 8. The final center rises from 0 to 5. Both examples start with every other cell zero.

## Reproduce

```sh
src=designs/tools/field_transport
out=$(mktemp -d)
python3 -ISB designs/tools/test_m7_field_transport.py
for checks in yes no; do
  rustc --edition=2021 -O -D warnings -C overflow-checks=$checks "$src/main.rs" -o "$out/field-$checks"
  "$out/field-$checks"
  rustc --edition=2021 -O -D warnings -C overflow-checks=$checks --test "$src/main.rs" -o "$out/test-$checks"
  "$out/test-$checks" --test-threads=1
done
python3 -ISB designs/tools/test_m7_field_transport.py -v --native "$out/field-yes"
python3 -ISB "$src/bronze.py" 62 --suppress 2 --native "$out/field-yes"
python3 -ISB "$src/test_forecast.py" --native "$out/field-yes" --exhaustive
"$out/field-yes" --benchmark
```

The no-argument [driver](main.rs) checks all 128 releases and every benchmark opening against an independent wide face sweep. The [Python suite](../test_m7_field_transport.py) includes a second numerical oracle, actual two-tide receipts, interrupted or stale views, the forecast switches and signed portal bounds. The [Rust tests](tests.rs) check the graph, all 65 speed caps, the no-rescaling box, pressure, replay, weather changes, retirement and sign reversal. Use Python 3.9+ and a local Rust 2021 compiler.

**Local readback.** `--cases` reads concatenated frames. Each has a one-byte visit count from 1 to 255, 1,024 signed opening bytes and 512 signed bytes per visit. Supply row-major cells and row-major (east,south) pairs on the macro grid. The reader normalizes −128 to −127. It checks Axial against Donors and returns 1,024 signed bytes per visit, excluding the opening. Frames are independent. Discard the whole output on failure. This is a local differential fixture with no portal or producer commands.

## Measuring the work

[The benchmark](bench.rs) pays for a complete opening copy every visit on every arm. It includes transport, source additions, mask updates, and the wind and density reductions where used. Inputs are prepared row-major planes, normalized winds, weather invalidation masks and cooked source lists. Generation of these inputs, tile gathering and publication, validation, clipping, route decisions and owner replay are outside the timed loop.

| Arm | Scheduled work |
|---|---|
| Limiter | Full donor traversal with a total and conditional rescaling at each nontrivial donor |
| Dense | Same traversal, using the no-rescaling proof when possible |
| Weather | Dense with a full-plane identity check under the captured speed bound |
| Square | D26 3×3 wake with the same numerical kernel and a potential donor ring |
| Axial | Tighter density wake, full 3×3 weather wake and the all-weather check on full visits |
| Donors | Possible senders only, no read ring, full received writes, always check the donor total |
| Holes | Cells below +124 and one donor ring, both endpoints written |
| Uniform | Extra direct control for one known vector, two outgoing directions and no mask |

Each trace starts fully due. Bronze begins with the 62-unit opening. Vent emits 63 at (31,31) every four visits. Gust changes one macro every eight visits over a uniform 40. The remaining scenes replace every vector each visit. Breeze and Storm start with the same mixed signed values and draw wind components in −66…67 and −127…127. Haze has values in −21…21 and speeds up to 6. Packed starts at 124 everywhere. Pocket starts at 127 except for a zero in the last cell. Hole lowers just the last cell of Packed to 123, so global conservation prevents the saturation check from succeeding. Packed, Pocket and Hole use identical storms.

The output gives scheduled destinations and potential donor cells over a 64-visit trace. An unmasked output counts all destinations even if particular byte writes are avoided. These are coverage counts, not memory transactions. After one warm round, each of 16 timed rounds runs 64 complete traces per arm. Rotate the first arm and alternate direction. The driver prints median nanoseconds per visit and all individual samples. Report losses alongside wins and qualify each candidate again on the actual workload.

**Host sample.** Median nanoseconds per plane visit in the first checked run on shared macOS 27.0.1 arm64, rustc 1.99.0, `-O -C overflow-checks=yes`, 2026-12-24. Each 64-visit trajectory was checked at every opening before timing.

| Trace | Limiter | Dense | Weather | Square | Axial | Donors | Holes | Uniform |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Bronze | 796.2 | 787.7 | 799.6 | 253.3 | 207.9 | **124.1** | 1172.0 | 351.0 |
| Vent | 904.1 | 891.7 | 888.0 | 618.0 | 517.7 | **315.9** | 1254.7 | 479.9 |
| Gust | 3272.2 | 3269.3 | 3280.6 | 3202.9 | 3202.6 | 3971.8 | 3804.3 | — |
| Breeze | 3412.5 | 3294.1 | 3298.6 | 3807.5 | 4284.2 | 4054.0 | 3602.4 | — |
| Storm | 3712.9 | 3589.6 | 3583.0 | 4110.2 | 4703.6 | 5223.6 | 5390.0 | — |
| Haze | 2251.5 | 1968.3 | **23.7** | 2353.8 | 23.9 | 2409.2 | 2367.5 | — |
| Packed | 3422.0 | 3388.2 | **21.8** | 3784.9 | 22.0 | 4239.6 | 69.8 | — |
| Pocket | 3323.3 | 3310.2 | 2317.8 | 3770.0 | 2659.4 | 4162.6 | **229.4** | — |
| Hole | 3373.6 | 3379.9 | 3370.7 | 4012.4 | 4170.8 | 4308.6 | 3492.1 | — |

* **Sparse smoke.** Over 64 visits Bronze inspects 16,568 potential donors with Square, 10,628 with Axial and 3,612 with Donors. The paired median Square/Donors time ratio was 2.04×. Against Axial it was 1.67×. On Vent the direct Uniform control beat Axial. Donors still beat Uniform by 1.52×.
* **A clearing in dense smoke.** On Pocket the full Weather control certifies 19 of 64 visits unchanged. Holes brings the inspected donor cells from 46,080 to 3,696 and gives a paired 10.13× over Weather. On Hole, Holes inspects 44,020 cells and loses to Dense. Even a one-unit miss at the saturation boundary can be expensive.
* **Changing weather.** The very low Haze and Packed times apply to proven identity steps. They pay the reductions and opening copy. On Gust the two wake masks were effectively tied. On Breeze and Storm the full traversals beat the sparse ones. Keep a dense path.

For Bronze against Square, Vent against Uniform, and Pocket against Weather, the winning arm won 16/16 pairs in both checked runs and one unchecked run. The checked repeat gave 2.04×, 1.53× and 10.08×. With overflow checks off the ratios were 2.14×, 1.63× and 9.24×. These are warm synthetic measurements on one host. They do not include a runtime policy selector or prove a mobile, cross-ISA or integrated slot time.
