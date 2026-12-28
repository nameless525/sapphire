# Can the resident keep both eyes on the cup?

During the [inn handoff](../load_transfer/README.md), hold the head track fixed. Both eyes must aim at **one unobstructed point** on a 16 mm stripe throughout the marked interval. How far must the animator move the performed gaze, how late can the decision arrive, and how much wider can the costume trim get?

**Check the original take before approving a close call.** For the 64 mm eye spacing, the Studio display copy admits a peak change of 13 units. The original wet take rules it out by less than 4 μm of depth. A plan allowing 14 survives the full depth rounding interval. Each unit is 1/1024 of horizontal tangent.

| Synthetic eye spacing | 17 positions on the display copy | 65 positions on the display copy | 65 positions with depth uncertainty |
|---|---:|---:|---:|
| 48 mm | 10 | 8 | 8 |
| 64 mm | 16 | 13 | 14 |
| 80 mm | 7 | 5 | 5 |

These are exact minimum integer peak changes in a narrow optical model. All three faces can play the same beats with different eye tracks. A shared point track across faces fails. At the dry obstruction the 48 mm face needs a negative displacement and the 64 mm face needs more than +2 mm.

## Try the controls

Run from the kit root with Python 3.9+ and a current stable Rust compiler. The first command builds in temporary storage. The remaining commands expose the private trace, Rust checks and optional paired measurements.

```sh
python3 -ISB designs/tools/test_m7_fixation.py
work=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/fixation/main.rs -o "$work/fixation"
"$work/fixation" --trace
python3 -ISB designs/tools/test_m7_fixation.py --native "$work/fixation"
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings --test designs/tools/fixation/main.rs -o "$work/check"
"$work/check" --test-threads=1
"$work/fixation" --benchmark
```

[Native readback](main.rs) separately confirms all 771 original frames through the unchanged ledger and Stage verifier. The [Python oracle](../test_m7_fixation.py) reads the [released display copy](../valley/studio/load-data.js), checks the 39 optical knots and independently expands the unrounded head motion in rational arithmetic. For a byte comparison of the whole display copy, pipe `python3 -ISB designs/tools/test_m7_load_transfer.py --trace` into `python3 -ISB designs/tools/load_transfer/studio.py`.

The JSON uses dry, wet, cancel order. Each successful path has three lines of 13 ordinals. Decode ordinal k as `q = −8 + 16k/(n−1)` mm. Depth is in tenths of a mm. `raw_nm` is a separate nearest-nanometre readback. `root` and `split` are hexadecimal masks of viable ordinals at the start and at disclosure for each alternative. Bit zero is the leftmost point. Failure gives null peak and path, with masks at the full mechanical envelope.

## What the artist can change

The [source](../load_transfer/episode.rs) uses a dry choice at tick 126 that may cancel. Wet has its own binding. This **private stress test** additionally asks for a single performance across all three until disclosure. Fix all alternatives before the choice. The solver receives no realized outcome. A release at 126 first permits different moves from 126 to 127.

Start the trim at 129. On the 65-position grid the middle face uses +2.25 mm dry and −2.25 mm wet at that tick. Choosing the nearest legal point without looking ahead leaves the dry eye track stranded at −2.25 mm on 128. On the rounded tracks disclosure at 127 still works. Waiting until 128 fails. The original head positions already differ at 127, so the depth-guarded comparison requires the normal release at 126.

Move the trim onset to 127 while keeping release at 126. On the 17-position grid the three suffixes work separately at 15, 16 and 2 units. At 126 **every** dry-feasible ordinal lies right of center and every wet-feasible ordinal lies left, even with all style limits relaxed. Selecting a take in advance can disclose a choice through the eyes alone.

At onset 129 and release 126, grow both edges of each strip by the same distance. Each face gets its own 65-position policy. The table gives the **first forbidden** growth per edge for the whole cast.

| Allowed peak | Display copy | With depth uncertainty |
|---|---:|---:|
| ≤12 | Already fails | Already fails |
| 13 | 0.125 mm | Already fails |
| 14 | 0.250 mm | 0.250 mm |
| 15 | 0.375 mm | 0.375 mm |
| 16 | 0.625 mm | 0.625 mm |
| 17 | 0.750 mm | 0.750 mm |
| 18 | 1.000 mm | 1.000 mm |
| 19 | 1.125 mm | 1.125 mm |
| ≥20 | 1.375 mm | 1.375 mm |

At exactly 1 mm the wet 64 mm face must go below −4 mm. The next position, −4.25 mm, misses by over 18 units at 132. At 1.375 mm the wet 80 mm face needs more than +2.75 mm. At 129 even +3 mm exceeds the pupil limit. Further style relaxation buys nothing. Any geometric safety margin on the trim plane spends this same allowance.

## Optical model

Use the 60 Hz samples from 120 through 132. Positive forward is world −X. The eyes lie 30 mm ahead of the resident’s head, at world Z coordinates E = ±half the spacing. The common point is on the cup top 35 mm toward the resident, at world Z coordinate q. The cup stays still here. Its yaw has cosine 312/313 and sine 25/313. Both stripe endpoints fit the top after transforming to cup space. The head moves, so the positive depth D changes. The 237 mm vertical drop is prescribed. Only horizontal channels are constrained.

Two individual hits can disagree. Aim from −32 mm at +10 mm and from +32 mm at −10 mm on a plane 400 mm away. Both rays hit the same 10 mm radius disk. They cross at depth `400 × 32 / 42 ≈ 305` mm. Reverse the hits and the crossing moves to about 582 mm.

Interpolate D, q and the authored channel U linearly between knots. The actual channel is `X/D`, where `X = 1024(q−E)`. Require magnitude ≤120 and absolute derivative ≤6 units per tick on each edge. Use the nearest central inward value at 364 mm plus the same sweep on both eyes, `−6,−3,0,3,6,3,0,−3,−6,−3,0,3,6`. The synthetic opaque vertical strip lies halfway to the target, so the crossing coordinate is `(E+q)/2`. Use [12,17] mm dry, [15,20] mm wet and no strip on cancel. It remains active through 132 inclusive. Touch fails.

At wet 132, the middle face must have q ≤ −2.25 mm. To stay within 13 of the request 96 for the −Z eye requires `D ≤ 1024 × 29.75 / 83 ≈ 367.036145` mm. The display gives 367.0. The source gives 367.039753 mm to the nearest nanometre. The cup X is exactly zero. The guarded test covers ±0.05 mm at every head knot, with identical geometry through disclosure. It fixes the point ordinals and evaluates the rays at the actual depth. Baking the display angles would lose that guarantee.

## Continuous checks

[The inverse solver](solve.rs) works in twentieths of a mm. It admits 17, 33 or 65 positions, half spacing 20–44 mm, display depth 100–1200 mm and trim growth 0–32 eighths of a mm. Depth stays positive. Endpoint tests suffice for the aperture. The maximum absolute rate is

```text
|X₁ D₀ − X₀ D₁| / min(D₀,D₁)²
```

At fixed start k this bounds the successor l by signed integer ceiling and floor. For the symmetric pair use `max(|x−a|,|x+a|) = |x|+|a|`.

**Depth uncertainty needs just two opposite corners for speed.** For one eye X has fixed sign. Put A = |X₁|, B = |X₀|, z = D₀ and d = D₁. Test `F = (Az−Bd)/min(z,d)²` at the largest z with smallest d and vice versa. Passing both implies `Az < 2Bd` and `Bd < 2Az` everywhere in the box, since `6 × 1200.05 < 1024 × 12` in mm. On z ≤ d, the z and d derivatives are `(2Bd−Az)/z³` and `−B/z²`. On d ≤ z they are `A/d²` and `(Bd−2Az)/d³`. F increases in z and decreases in d. For style each signed slack is affine in D at fixed time, so test the two parallel bounding depth tracks.

**Test at most one exceptional ordinal pair per edge and bounding track on these takes.** For threshold m and sign s use `mD + s(X−UD) ≥ 0`. Write this as `p(1−t)² + h t(1−t) + r t²`. The endpoint slacks p,r must be nonnegative and `h = p+r+sΔUΔD`. A negative h requires `4pr ≥ h²`. If `|ΔUΔD| ≤ 1024 × grid spacing`, only one sign can dip. Moving either endpoint one position away from its worst permitted corner increases its slack by at least that much. Test that corner for both eyes. In a separate legal speed fixture the coefficients 78, −114, 36 pass at both ends and exactly touch at the midpoint, then fail at 3/5.

### Turning rails and moving strips

[The general clipper](rail.rs) handles a signed quadratic on any closed rational subinterval. Use it for larger style curvature and for each strict side of a blocker. For a plane at depth b between eye and point, compare a projected coordinate against boundary c by multiplying the difference by positive depth. In vector notation with fixed plane normal n and lateral direction m, eye E and target P, the signed numerator is

```text
(m·E−c) n·(P−E) + (b−n·E) m·(P−E).
```

With affine positions and offsets and a linear rail at each end, this has the form `W₂(t) + k(1−t)a₁(t) + lt b₁(t)`, with quadratic W and affine a,b. Split at the two possible interior coefficient zeroes, keeping closed boundaries. Orient k and l so the predicate increases in each. Valid columns form a suffix whose first index can only decrease. A single cursor needs at most 2N whole-interval tests per piece, at most 6N total. Intersect the bands across pieces. For `At²+Bt+C`, check the endpoints and, only at an interior minimum, the sign of `4AC−B²`. Keep strict and closed comparisons separate.

For example, take an eye at the origin, plane depth 100 and boundary −17→21. Move the rail from `(−60+k,357+11k)` to `(81,386−10l)`. The required side for k=0, l=12 has numerator `69−1013t+3458t²`. Samples at 0, ½ and 1 pass. At 1/7 it is −36/7. Both coefficient signs change. The exact first two successor sets are 1–11 and 1–16.

The clipper validates 1–257 rows, |W coefficients| ≤2⁴⁰ in the displayed quadratic basis, |a,b endpoint values| ≤2³⁰ and positive time denominators ≤2³¹ before changing any band. Power coefficients fit within 2⁴². Rational endpoint numerators stay below 2¹⁰⁸ and the vertex expression below 2⁸⁷ in signed 128-bit arithmetic. Upstream geometry must fit before narrowing. In the inn profile guarded depth is at most 24,001, |X| below 2²¹, |U| ≤130 and the largest threshold 256 covers every legal ray. Speed products, slacks and squared style comparisons fit signed 64 bits.

## Decisions and verification

For a connected active edge require the entire ray track on one side or the entire track on the other. The start fixes the side in this profile. Retain a full mask at a terminal point where two ranges can survive. Before disclosure intersect all applicable edge constraints **before** choosing a successor. At the last common knot intersect the three suffix viability masks. Every surviving ordinal has a continuation for each released alternative. A different head track in the common prefix refuses the request.

Binary search the smallest passing integer threshold. Recover the closest nominal local style among viable choices, then the lower ordinal. For a given peak, search trim growth in the other direction. Clearances are affine along each surviving edge and attain their minima at knots. All knot clearances lie on the ⅛ mm lattice. One failed step beyond the last strict pass gives the exact open bound. The [scalar control](scalar.rs) reuses hard geometry and minimizes costs directly. Python enumerates all ordinal pairs, checks four depth corners, computes peak and maximum clearance directly and verifies every chosen ordinal, fork mask, root mask and failed trial.

## Local cost of constructing a policy

[The paired run](bench.rs) checks complete answers before timing. Both arms build the geometry afresh, solve and extract the paths or return the failure masks. The direct control tries the least expensive viable child first. It scans for another witness only if an interior error raises that lower bound. The band search stores the viable children at each edge, then resolves ties along the winning path.

These are single-thread elapsed medians and ranges in μs per solve on a shared macOS arm64 host, rustc 1.99.0 with the flags above. Each arm ran four warmups and 16 measured batches of 64, alternating order. The first four rows use the 64 mm spacing. The last cycles through all 23 trials with deterministic depth shifts and jitter. Source reconstruction, compilation, the outer trim search, Python, I/O and playback are excluded.

| Input | Solved per batch | Direct minimax | Band search |
|---|---:|---:|---:|
| 17 positions | 64 | 12.056 (11.049–13.939) | 14.297 (13.318–16.337) |
| 65 positions | 64 | 39.610 (38.812–41.342) | 24.321 (23.731–25.738) |
| 65 with depth uncertainty | 64 | 57.095 (56.413–58.064) | 34.818 (33.739–35.561) |
| 65 with trim at 127 | 0 | 25.948 (25.846–26.467) | 9.250 (8.950–9.454) |
| Mixed | 48 | 27.463 (27.147–28.562) | 18.557 (18.160–19.980) |

The direct method had the lower median at 17 positions. On this host the shared plan object occupies 3,744 B. Each threshold result uses 28 masks, 448 B, including the 24 child sets. The current probe can coexist with the winner. Direct stores 3,120 B of child costs. These figures omit stack temporaries, copies, source data and integration overhead. This offline test earns no Step 12 budget credit.

## Review before use

Use this privately under [AK9](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md#motion-lint). Relevant work includes [stylized gaze and geometry](https://graphics.cs.wisc.edu/Papers/2013/PMG13/) and [authoring directed gaze on captured motion](https://graphics.cs.wisc.edu/Papers/2016/PRMG16/). Here the director supplies the authorized mark and timing. Preserve the separate [D6 calibration, claims and grants](../../subsystems/01-character-and-physics/m7-d6-face-skin-shadows.md#performer-calibration) and [CC3 shape epoch](../../subsystems/03-living-world/m7-d22-character-studio-ruri-mascot.md). Eye spacing is an independent synthetic variable.

Recheck actual fitted eyes, lids, independent asymmetry, keyed zeros, O2/O3 mapping, O18 correctives, O12, visible patches, real obstructions and decoded rays in every view and shutter sample. Even independent nearest-integer tangent rounding at wet 132 separates the hits by 157/1024 mm. The model omits vertical limits, acceleration continuity, blinks, saccades, head turns and physical cloth. Keep the [AK4](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md) 60–110 ms central slew, AI5a sight, Q21 timing, grip and custody unchanged. Two ticks of geometric lead say nothing about human reaction time.

On stale input, changed authorization, branch, fit or decoding, withhold the proposal. Use only an independently approved broader task landmark or neutral behavior, or refuse a mandatory take. Check muted and audible [S120](../../m7-animation.md#ak15) against blinded performer references, S123 attention over time and [S125 beats 3–5](../../m7-animation.md#ak20) through interruption, refusal and camera changes. Record who appeared to hold the weight and any premature acknowledgement. No audience, rig, device or release qualification follows.
