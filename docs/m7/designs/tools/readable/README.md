# Can Kit read the whole sign?

The [Bronze Watch](../../subsystems/04-gameplay-and-scripting/m7-d42-immsim-stealth-contraptions-arcane.md#bronze-sight) is an offline M7 experiment. Ren can post the weak ramp on a moving sign. Kit has one second to see it through two shutters, then a separate second to warn Sela and Oren. Both carriers choose at beat 1. A bad read can cost the team its only agreed crossing.

**Try command 47.** Hold the lean and the camera fixed. A single dark tick at 31 splits Kit’s nominal view into two glimpses. Neither lasts the required 12 ticks. Move the same outage ten ticks earlier and Kit has enough time after the light returns. A permitted high stair also works through the outage if Oren leaves 12 kg in custody. No one has to cross.

The [Studio data](../valley/studio/bronze-data.js) has three distinct kinds of evidence.

* **Options before the winch moves.** All 255 signed controls are possible inputs. Only 31 through 62 guarantee a continuous view of the entire sign for 12 ticks across the declared gear tolerances. A 92 mm head stop eliminates all of them. A 93 mm stop lets every command from 31 through 127 work.
* **An actual view.** At neutral play, the marker fits from 2,708/127 to 15,490/381 ticks at command 47, excluding both endpoints. A dark spell, a turn away or a freeze can still interrupt that view.
* **Shared knowledge.** [Owner replay](owner.py) has separate evidence for Kit, Sela and Oren. Only a timely, authorized relay can reveal the weak ramp. The [existing crossing check](../valley/rescue.py) still owns staffing, load limits, permissions, the deadline and the common choice on both tides.

## Reproduce

From the repository root, using Python 3.9+ and a local Rust compiler. The last command is optional.

```sh
python3 -ISB designs/tools/test_m7_readable.py
python3 -ISB designs/tools/readable/blackout.py
out=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes designs/tools/readable/main.rs -o "$out/read"
"$out/read"
rustc --edition=2021 -O -C overflow-checks=yes --test designs/tools/readable/main.rs -o "$out/tests"
"$out/tests" --test-threads=1
python3 -ISB designs/tools/test_m7_readable.py --native "$out/read"
"$out/read" --benchmark
```

[Studio](studio.py) prints JSON with no arguments. Pass `--write` to regenerate the lab’s JavaScript data. [Tests](../test_m7_readable.py) compare those bytes, all 1,020 slider positions, both limiting edges when visible, and the eight route examples with fresh owner replays. Supplied poses, disclosures and costs are synthetic.

## Why the window moves

Use millimetres, 60 Hz gameplay ticks, +X forward, +Y up and +Z right. A post-sweep eye is at (2000, 1650, 2000 + u). The [PX1](../../subsystems/04-gameplay-and-scripting/m7-d43-firstperson-foley-variety-photo-ops.md) control q ranges from −127 to 127. Its requested displacement is 380q/127. A 180 mm head sphere clips this to [−L,R]. Both stops are 230 mm in the opening. Head-height side guides occupy X from 1820 to 2180. A ray crossing the last 180 mm moves at most 26.775 mm laterally even at a 1190 mm offset over 8 m. The guide is at least 180 mm from the clipped eye. The standing pose and body clearance need separate owner support.

| Surface | X | Center Z | Half-width | Center Y | Half-height |
|---|---:|---:|---:|---:|---:|
| Marker | 10000 | 1400 + 20t + 150g₀ | 60 | 1650 | 60 |
| Near opening | 4000 | 2110 + 30g₁ | 95 | 1650 | 100 |
| Far opening | 8000 | 2050 + 20g₂ | 190 | 1650 | 100 |

Each g is an independent real number in [−1,1], held throughout the pass. A closed read of duration D must fit strictly inside both projected openings at every instant. Contact fails. Choose one held pose before learning the play. For **each** play there must be **some** start between 0 and T−D. Kit attends throughout the certified spell. The start may vary without any foreknowledge or automatic change of pose.

At these depths the near opening gives an open time interval centered at `52 − 3u/20 − 7.5g₀ + 6g₁` with half-length 16. The far interval has center `100/3 − u/60 − 7.5g₀ + 4g₂/3` and half-length 29/3. The board gear cancels when comparing the openings. The two opposing end-minus-start minima are

```text
far exit minus near entry   −1/3 + 2u/15     at g₁ = +1, g₂ = −1
near exit minus far entry     37 − 2u/15     at g₁ = −1, g₂ = +1
```

For D = 12 both must exceed 12. That gives **92.5 < u < 187.5 mm**. The individual widths and timeline constraints also pass across this interval. Three consequences are easy to miss.

* At q = 20 a center ray offers up to 1,733/127 ticks at the limiting play. The 120 mm square gets only 971/127.
* At q = 31 with (0,+1,−1) the open view is (3,567/127, 15,286/381). A closed 12-tick read fits, but **no integer start** works. Requiring a common start across all plays also fails. Board travel shifts the far interval by up to 15 ticks between extremes.
* The best discrete command is 47. Its worst duration has strict supremum 6,953/381 ticks. Eighteen ticks work only at 46 and 47. No pose guarantees 19. Raising near play from ±30 to ±61 mm leaves just 47 for 12 ticks. At ±62 mm even that guarantee disappears.

For a neutral alternative, [solve for the two opening sizes](repair.md). For a scheduled lamp outage, [test the gaps](blackout.md). A one-tick interruption can leave two disjoint sets of good commands, even when every sampled gear setting passes at rest.

## Eliminating time before uncertainty

[The native solver](solve.rs) admits up to eight thin, parallel, axis-aligned apertures at fixed, distinct X positions. Centers translate affinely on Y and Z. Both axes of each aperture share one play variable, with independent signed gains. So do the two axes of the marker. For an axis at distance d from the eye and marker depth B = 8000, projection requires

```text
| (B−d) eye + d marker(t,g) − B opening(t,g) | < m
m = B opening_half − d marker_half
```

This checks both extremes of a finite marker. With zero relative speed the affine expression’s worst magnitude is its nominal magnitude plus the sum of absolute gear coefficients. For a moving axis, flip the center sign if needed to obtain an open time interval

```text
(nᵢ−mᵢ)/sᵢ < t < (nᵢ+mᵢ)/sᵢ
nᵢ = aᵢ + bᵢ u + Gᵢ·g       sᵢ > 0
```

Include the closed timeline [A,H] using n = A+H, m = H−A and s = 2. Check H−A ≥ D separately. The latest lower bound and earliest upper bound must be at least D apart, strictly so when either is open. Thus check every moving row against itself and both orders of every distinct pair. Combine both orders and maximize over the gear box **after subtraction**.

```text
|sⱼ(aᵢ+bᵢu) − sᵢ(aⱼ+bⱼu)| + ||sⱼGᵢ − sᵢGⱼ||₁ + D sᵢsⱼ
    < sⱼmᵢ + sᵢmⱼ
```

Each comparison involves only the board gear and at most two aperture gears. Taking the sign of each combined coefficient, oriented by the center difference, constructs a physical worst setting. Intersect the resulting strict intervals directly on the clipped integer control lattice. An endpoint beyond a stop can include a whole plateau of raw inputs. Empty, singleton and saturated answers are distinct. For R moving and S stationary axes this uses at most `R(R+3)/2 + S` comparisons, including seven for the opening scene and 152 for 16 moving axes.

**Other ways to check.** [Direct projection](direct.rs) clips all four signed edge margins per aperture. [Python](reference.py) does it with rational numbers. At fixed q, a start for each gear-box vertex suffices in one continuous spell. Interpolate the starts using the same convex weights as any interior play. At each elapsed time all strict margins interpolate with them. The reverse follows by testing the vertices. The argument breaks if allowed start times have gaps.

[The streaming control](stream.rs) probes one q in linear work. For each board sign keep the latest lower and earliest upper start from prior apertures. Check both gear signs of a new aperture separately against those extrema and against their own other axis. Only then merge. Comparing the two merged extrema to each other would combine incompatible plays of a single aperture. A failed comparison gives an affine slope. Discard the half of the controls where its margin cannot improve, including the current probe. After finding a witness bisect each side. At most 15 probes suffice on 255 codes.

## Evidence through the fork

[The replay](owner.py) uses [mapped native input](../test_m7_lean_focus.py), the existing [TickActions v2 decoder](../test_m7_handoff.py) and actual gear offsets in thousandths. It holds one room, simulation gaze and actor binding per signal. No controller can branch on the hidden tide. The two carriers stand 400 mm to either side of center at the second viewing station. Its opening is at X = 8000, half-width 120 mm. Each must lean inward by **more than 100 mm** to see the whole stationary marker. Their commands are +40 and −40.

For this upright scene, check the eight vertices of the moving board against the convex 20 m range ball and [G13](../world_render_v2/nav_tactical_ai.rs) focal cone with fixed local +X gaze and Q14 cosine 11585. This is a rational geometric check. It does not replay the G13 broad phase.

The second station has its own fixed board, with local coordinates mapped to the same realm by `(X,Z) → (12000−X,8000−Z)`. Raising it is a separate, owner-confirmed signal. The experiment does not animate the mechanism. All rays at a station stay inside one [FD1](../../subsystems/03-living-world/m7-d26-ambient-fields-reaction-effects.md#ambient-service) lateral row and cross X cells 0, 1 and 2. Require all three current signed samples in realm 7, row 0 for the survey and row 1 for the relay. Count each positive density once using [the existing corridor rule](../test_m7_wcs.py). 64 + 63 passes, 64 + 64 blocks.

The night fixture attaches a lamp 100 mm in front of and 200 mm above the board center, beyond both shutters, with no intervening solid. The farthest corner has squared distance 81,200 mm² inside a 300 mm radius. The authored Q16 floor is 3277, the read threshold 8192. Linear falloff in squared distance gives a minimum lamp power of 50,268. These thresholds model one synthetic sign. The real [D18](../../subsystems/02-rendering-and-world/m7-d18-dynamic-navmesh-tactical-ai.md) sight, lighting, ray and authority budgets remain separate.

Require continuous coverage, the same clipped pose and a valid signal occurrence. At touching runs, unequal commands can merge only where the eye stays fixed. A known interruption breaks a read. Missing history, no committed carry, a generation change or an unbound corridor requires a retry. Before relaying, check the keeper’s support. Route using only the readers evidenced in **both** synthetic worlds. Recheck current meaning, willingness, disclosure, shift coverage and time through `Notice` and `watch`. The existing stair alternative remains independent. The Studio log includes private evidence for offline inspection. No route is reserved and no observer receives hidden input from the diagnostic.

## Native row format

Each mode reads one whitespace-separated integer record per line.

```text
T D L R marker count [X opening]...
panel fields = Y Z halfY halfZ velocityY velocityZ gainY gainZ
```

Here `marker` and each `opening` are panels. T and D are unsigned 16-bit ticks with 1 ≤ D ≤ T. Stops are unsigned 16-bit millimetres. Panel fields are signed 16-bit with positive half-extents. Supply zero to eight openings in strictly increasing X between 2000 and 10000. Malformed rows return `INVALID`. A valid empty set returns `NONE`.

| Mode | Append to the record | Output |
|---|---|---|
| `--batch` | Nothing | Inclusive raw q endpoints |
| `--actual` | q and one gear value per panel in −1000…1000 | Entry numerator, denominator, closed bit, then the same for exit |
| `--limit` | q | Duration numerator and denominator, strict bit, two row IDs and one play per panel in −1, 0, 1 |
| `--blackout` | Count and ordered disjoint off/on pairs | All surviving inclusive q bands |
| `--repair` | q endpoints and two triples of row ID, extra half-size cap and cost | Two widening amounts and minimum cost |

ID 0 is the timeline. Each aperture then gets Y followed by Z. Use the original projected intervals to interpret zero durations. The authoring modes have no authority to issue a sighting.

```sh
room="60 12 230 230 1650 1400 60 60 0 20 0 150 2 4000 1650 2110 100 95 0 0 0 30 8000 1650 2050 100 190 0 0 0 20"
echo "$room" | "$out/read" --batch
echo "$room 31 0 1000 -1000" | "$out/read" --actual
echo "$room 47" | "$out/read" --limit
echo "$room 1 31 32" | "$out/read" --blackout
echo "$room 0 0 2 20 1 4 200 1" | "$out/read" --repair
```

## Limits and checks

For the accepted integer ranges, each row has |a| and speed below 2²⁹, half-extent and individual play coefficient magnitudes below 2²⁸, and |b| below 2¹³. Pair constants fit in 60 magnitude bits and slope in 43. Use i128 for duration, weighted interruption and shifted support calculations. Narrow only after bracketing a control at the physical stops. When comparing duration fractions cancel the common factor 127. A positive numerator stays below 2⁶⁵ and the speed product below 2⁵⁸. The independent per-mille projection keeps endpoint numerators below 2⁴⁸ and denominators below 2⁴⁶ before i128 comparisons.

[Native checks](main.rs) cover 4,096 scenes × 255 controls against the direct corner oracle, the streaming search, the worst-duration bound and a replay of its limiting play. Another 1,024 rigid scenes exercise all 255 controls across two outages. The [cross-language check](native.py) compares 30 pose bands, 395 exact exposures and limiting witnesses, 95 interruption profiles and eight two-tide replays. The [irregular-window tests](test_blackout.py) include independent rational box-edge checks.

These results require fixed depths, straight motion, fixed play, known obstruction schedules and stable owner-backed coverage. They say nothing about arbitrary rotation, legibility of rendered words, attention inferred from a camera, live authority, real hardware admission or device latency.

## Local arithmetic measurements

[Benchmark](bench.rs), shared macOS arm64, rustc 1.99.0, edition 2021, `-O -C overflow-checks=yes`. Three launches, each with three warm batches and eleven measured batches rotating method order. Take each launch’s median elapsed time per query, then the median of the three. Inputs are prebuilt and warm. Check the full returned bands or optimum before timing. The command prints batch sizes and minimum, median and maximum nanoseconds for each launch.

| One complete control range, ns | Explicit corners | Streaming probes | Paired bounds |
|---|---:|---:|---:|
| Watch | 8,346 | 734 | 59.43 |
| Near play ±72 mm, no solution | 5,652 | 241 | 56.00 |
| First lintel touches | 1,371 | 6.77 | 15.45 |
| Eight openings, all 255 poses work | 7,923,500 | 5,631 | 889.81 |

Watch batches cycle the sixteen odd near-center offsets −15…+15 mm. The no-solution and contact rows use the same offsets. The eight-opening stress test cycles four offsets and moves both axes at every opening. Explicit projection checks raw controls against successive corners until the first failure per control. In the stress test no early failure is possible. Streaming wins on immediate static contact. On the watch, the three launch medians for paired bounds range from 59.41 to 66.73 ns. With the same inputs, a separate [blackout](blackout.rs) query for [31,32) takes 111.48 ns for all poses. A single neutral-play observation at q = 47 takes 15.84 ns.

| Minimum weighted repair at q = 0, ns | Feasible axis scan | End period scan | Euclidean reduction |
|---|---:|---:|---:|
| Watch, period 1 | 217.15 | 98.12 | 89.24 |
| Long track, period 5 | 69,204 | 122.05 | 126.56 |
| Long track, period 4,181 | 68,615 | 29,094 | 126.44 |

The [repair comparisons](repair.md) include the same geometric reduction in every arm. Use near and far prices 5 and 3, caps of 16,000 mm and the same sixteen offsets. Two deliberately large synthetic challenges run for 3,600 ticks from Z = −14,000 mm with opening depths of 2,000 and 3,200 mm from the eye or 4,181 and 6,765 mm. The small period can make the simple scan cheaper. These oversized designs test the algorithm’s arithmetic range.

On this host the native scene occupies 176 B, the largest pair scratch array 952 B and the interrupted pose mask 32 B. These object sizes exclude other temporaries, the input schedule, caller buffers and any embedding. Timings exclude parsing, exposure acquisition, field and light proofs, authority, rescue planning, serialization, presentation and compilation. No runtime budget credit follows.
