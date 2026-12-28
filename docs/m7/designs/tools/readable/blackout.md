# One tick in the dark

A slat passes the lantern and the Bronze Watch marker goes dark for one tick. Kit holds still. If the winch is running a little ahead, he can read the marker before the light goes out. If it is running late, he can read it afterwards. Can he trust that view without knowing the exact play?

Run this offline [authoring check](blackout.py) from the kit root.

```sh
python3 -ISB designs/tools/readable/blackout.py
python3 -ISB designs/tools/readable/blackout.py --half-width 155 --lean 47
python3 -ISB designs/tools/readable/blackout.py --half-width 150 --play 0 --dark 22 23 --dark 38 39
python3 -ISB designs/tools/readable/test_blackout.py
```

The first command compares two openings. The second tries the smallest reliable lean to the right in the narrow one. The third removes winch play and adds a second outage. Try `--lean 50` on that last command, then repeat with `--steady` in place of both `--dark` intervals.

The marker is 120 mm across and moves at 1.2 m/s. In this variant one opening halfway along the 8 m sight line has a half-width of 155 mm. Kit needs a closed spell of 12 ticks in a 60-tick pass. The lamp goes out at tick 30 and is back at 31. The winch offset is a constant 150g mm with −1 ≤ g ≤ 1. A positive offset puts the marker farther along the track.

* Standing upright, Kit can start a read strictly between `17.5 − 7.5g` and `30.5 − 7.5g`. The marker must clear both jambs throughout.
* Light permits starts in `[0,18)` or `[31,48]`. At **g = −1/15**, the geometric start interval is **(18,31)**. There is no lit read. Every one of the 2,001 settings at increments of 0.001 succeeds. Neither the two ends of the track nor that whole sample grid finds the miss.
* With the 180 mm head radius and side rails of the [reference fixture](reference.py), the reliable raw lean codes are **−127…−54** and **47…127**. Move each jamb out 1 mm and every pose works. Standing upright at that wider opening, g = +1 requires reading before the dark, while g = −1 requires reading after it. Demanding one fixed reading time would reject this repair.

The author can change the opening, winch play, light or rails, then call `guaranteed(scene, blackouts)` for all safe bands and `counterexample(scene, q, blackouts)` for an exact defeating gear setting. The [tests](test_blackout.py) also show three safe bands after two outages. In the [original two-shutter room](../test_m7_readable.py), a blackout from 31 to 32 leaves no guaranteed pose. At q = 47 all eight gear corners allow a read and zero play fails.

## What is proved

Choose one clipped pose **before** learning the gear positions. For **every** admissible position, require **some** continuous, illuminated spell long enough to read the entire marker. The light schedule is fixed independently of gear play. No part of the interrupted view counts toward a later spell.

Each blackout is `[off,on)` in integral gameplay ticks. Keep the remaining possible start slots. Before an outage, a lit interval of length exactly D cannot support a closed read of duration D. At the end of the pass the final instant counts. Keep the closures of the **nonempty** start slots. This preserves intersections with the open geometric start interval. A single permitted terminal start remains a singleton.

Project the marker onto each parallel opening on both axes. If d is the fraction of the distance to the marker, the projected centre is `(1−d)eye + d·marker` and its half-size is `d·marker_half`. Strict containment gives two affine margins. An axis with no relative motion must pass for every gear setting. A moving axis gives an open interval on start time after subtracting D from its upper end.

At fixed pose and play let L be the latest lower bound and U the earliest upper bound. Require L < U and intersection with the hull from first to last allowed start. Each failure has a single affine witness, since some pair of bounds crosses or a bound passes the hull. For a gap between start slots ending at a and beginning at b, a further miss occurs exactly when

```text
L ≥ a   and   U ≤ b
```

Some lower row i and upper row j must cause this together. For each ordered pair define F as the lower bound minus a and G as b minus the upper bound. Clear their positive denominators. They are affine in actual eye displacement u and gear vector g. We need to know whether one physically possible g makes **both** nonnegative.

## Testing all play at once

For any nonnegative weights x and y, maximize `xF + yG` over the gear box. Add the absolute values of the **combined** coefficients of the independent gears to the constant and lean terms. This keeps the two axes of a single shutter and all views of the same moving board correlated.

The image of the gear box in (F,G) is compact and convex. It meets the nonnegative quadrant exactly when the maximum is nonnegative in every such direction. For the reverse implication, suppose the sets are disjoint. Choose a point p in the image minimizing the sum of squared negative components. Let w be the magnitudes of its negative components, with zeros elsewhere. The derivative toward any other image point z gives `w·(z−p) ≤ 0`. Thus the maximum in direction w is at most `w·p < 0`.

Normalize weights to x+y=1. The support is linear between successive coefficient sign changes. Check the two coordinate directions and, for each gear k with opposite coefficients, direction `(|Gₖ|, |Fₖ|)`. Only the board and possibly one common shutter can contribute interior directions. Each test gives a weak affine inequality in u. Their intersection is exactly the interval of **failing** poses for this pair and gap. Take its full preimage under the clipped PX1 control, including repeated stops, and remove those codes. Keep equality. The isolated failure at −1/15 depends on it.

For a physical witness maximize G over the gear box clipped by F ≥ 0. A maximizing vertex is either an original corner or the intersection of F = 0 with a box edge. At most three gears participate in one pair. Reconstruct that rational position exactly. The separate test oracle checks raw projected marker corners along gear edges at possible contact times without using the support calculation.

With R moving axis rows and K surviving slots, the gap pass visits at most `(K−1)R²` pairs, with at most four directions per pair. The initial projection also charges each aperture, all ordinary bound comparisons and the entire input schedule. The Python reference retains the slots and a 255-bit pose mask. The [Rust control](blackout.rs) streams slots and uses four mask words. These are offline work counts.

This proof uses fixed axis-aligned depths, affine translations, a held pose and play constant through the entire pass. Changing speed, reselecting the pose after seeing the signal, moving a light with an unknown shutter or losing coverage needs its own evidence. The [actual replay](owner.py) uses confirmed pose, light, field and attention histories and supplies gear positions in thousandths for its two rooms. The single-opening variant and its −1/15 setting belong to the continuous authoring study. Rounding that witness to thousandths erases the failure. A predicted view gives no receipt, forward, permission or crossing order.
