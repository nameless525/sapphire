# Two lanterns

Two visitors want to leave lunch with the same choice. At the tower they could prick a constellation into a paper lantern. Or they could take their two coins down to the reeds and paddle for a while. Can they wait until **12:20** to decide, even if they both pick the tower?

Each lantern needs a blank shade and a guarded awl. The loan carts carry **one kit apiece**. The tower's communal awl can punch practice cards, but it can't supply a shade.

## Try it on paper or in [Carts](../../m7-bells.html#carts)

At the market rack, A waits at the west counter and B at the east. Each can seal **first call**, **second call** or **pass**. Count calls from when that counter opens. Both can agree on rules beforehand. Once the lamps start recording, neither can see the other visitor's reading or request.

| Call after noon | Cart | A | B if the communal awl made setup | B if it missed |
|---|---|---|---|---|
| 20 seconds | Amber (0) | First | First | Closed |
| 60 seconds | Blue (1) | Second | Second | First |
| 100 seconds | Amber again | — | — | Second |

If the communal awl missed setup, B's clerk spends the first 40 seconds hanging a bring-your-own notice at the market. Each cart calls at A then B. The first claim takes the kit. Empty carts still call. A visitor whose slip finds an empty cart gets no second try.

**Try first at A and second at B.** With both counters open you pick different carts. With B delayed you both pick Amber. Try changing just one slip. Can each visitor write a rule using only their own lamp?

## What each visitor can see

This is an alternate [afternoon](../afternoon/README.md) on winter day seven. Both save their coins before the supply crossing. Tick 0 is 11:59:20 at 60 ticks per second. Each lamp records one inclusive comparison and holds the answer.

* A sees whether the shuttle carrier stopped by tick 1,752.
* B sees whether the awl carrier stopped by tick 1,212. Setup accepts stops through **1,296**.
* Optionally, the existing flag records whether the awl carrier **launched** by tick 264.

Both slips seal at 11:59:59, tick 2,340. The lamps are the only crossing information available then. At noon the original market orders settle and staff learn the setup result. Nobody can revise a slip. The crossing request, actual stop times, receipt and the other buyer's choice are absent from the rules.

The [replay](carts.py) uses every interruption from the [crossing](../afternoon/day.py) plus the uninterrupted run. A lit lamp is 1. The last column is what two successful slips must do.

| Request tick | A | B | Flag | B opens | Ranks |
|---|---|---|---|---|---|
| 0–96 | 1 | 1 | 0 | Normally | Different |
| 97–180 | 0 | 0 | 0 | Normally | Different |
| 181–264 | 1 | 0 | 0 | Late | Same |
| 265–768 | 0 | 1 | 1 | Normally | Different |
| 769–852 or none | 1 | 1 | 1 | Normally | Different |

### Everybody can solve three rows

Without the flag, requests 96, 180, 181 and 265 form a square. Start with A's slip for a lit lamp. Follow the edges for **96 → 265 → 180 → 181**. Each edge shares one visitor's reading with the next. Flip the slip three times and keep it once. You return to the same reading with the opposite slip.

Any three corners give a path you can follow consistently. Even handing both readings to a dispatcher solves all 854 histories. Yet the best separate rules miss at least one whole corner. Always asking for different ranks loses just the 84 late openings, so the maximum is **770 of 854**. These counts give no odds for play.

The compiler makes a vertex for each visitor and permitted view. Each history joins two vertices. First is 0, second is 1. The edge requires their XOR to equal `1 XOR late`. Start each component at 1 and propagate across the edges. Swapping all slips in a component preserves each constraint, so either starting value works for a solvable component. On disagreement, follow the two paths back to their common ancestor. The compiler returns the cycle with a source request for every edge, including contradictory parallel edges.

## Turn the flag toward A

* **A** asks for the second call if either their lamp or the flag is lit. Otherwise ask for the first.
* **B** asks for the first call if their lamp is lit. Otherwise ask for the second.

Try each row. A still can't distinguish 96 from 181 and B can't distinguish 180 from 181, even if both see the flag. Sending the flag only to B fails. Requests 265 and 769 force A's two slips to agree, while 180 and 181 force them to differ. Sampling at 263 fails even for both visitors.

A different edit lets B see the awl stop at 1,296. Now B knows whether the counter opens late. One tick earlier the best two rules cover **853 of 854**. Request 180 alone still occupies the dark–dark corner.

### A bell they both need

Try sampling two private events on one stroke at tick 1,253. A sees **shuttle launch**, B sees **awl stop**. Strike again 589 ticks later and tell both whether the **lap stopped**. A asks for the second call if both their answers are yes. B asks for the first call if both theirs are yes. Otherwise each reverses that choice.

The same cards work if both strokes shift together by up to **41 ticks**. For each possible first stroke from 1,212 through 1,294, hiding the second answer from either visitor breaks the guarantee. At either adjacent tick even both answers fail. If just B reads a tick early at the nominal setting, requests 137 and 181 look identical. The [checks](../test_m7_carts.py) exercise every shift.

### Separate clocks

Now allow each lamp its own unknown sampling error. Keep each actual reading before sealing and share a posted answer verbatim. With **±503 ticks**, sample the awl stop at 1,800 instead of showing the launch flag. Every possible reading lies in 1,297–2,303. Normal arrivals stop by 1,296, late ones at 2,304. This edit reveals the opening outright. The private lamps can be ignored.

**±504 is impossible** for any collection of independently timed yes/no questions about these four launches and stops. Compare requests 180 and 181. In ticket order the event times differ by 84, 528, 84 and 1,008 ticks, the same for launches and stops. For one threshold to force opposite answers, the earlier event must have occurred by the earliest sample while the later event is still ahead of the latest sample. That needs a gap strictly greater than 1,008. Every question therefore admits a common answer. Independent errors allow all those answers together, yet the two runs require opposite rank relations.

## After the carts

Leave at 12:02, fold fish at the square, then choose separately at 12:20. With a kit, either visitor can finish the lantern and ten minutes of garden rest by 13:02. Paddling costs two coins and finishes with rest at 13:09. A visitor can pass, paddle without a kit or leave a kit unused. The study assumes two places for either outing, separate purses and room under the willows. It reuses one market settlement and the original walks. It adds no live inventory or garden admission guarantee.

Run from the kit root with Python 3.9 or later. The source rows and example conflicts are for offline Studio inspection.

```sh
python3 -ISB designs/tools/bells/carts.py
python3 -ISB designs/tools/test_m7_carts.py
```
