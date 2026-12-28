# The last chair under the willows

> **Dad**  “Which bell shall I ask for? I can get ten minutes. Bring the paper fish.”

It's 12:20 on winter day seven. You've finished your shift at the folding table. Dad can trade his break once, before you leave the square. You'd like ten minutes in the shade under the willows with him beside you on the grass. Can you tell him when to come?

You bought ochre at noon. Paint a tile, or keep the pigment and prick winter stars into dark paper. Rue and Otis set off for the east bank with two coins each. At the fork either can spend both coins paddling or keep them and mend a sail. **Each can still change their mind.** You have no say in what they do.

[Visit the garden](../../m7-bells.html) or run the [command-line scene](visit.py) from the kit root with Python 3.9+. The default crossing misses the sail workshop's setup. Try each neighbor's decision separately.

```sh
scene=designs/tools/bells/visit.py
python3 -ISB "$scene" --you stars --rue sail --otis sail
python3 -ISB "$scene" --you stars --rue boat --otis boat
python3 -ISB "$scene" --request 264 --book E
python3 -ISB "$scene" --request 265 --add M --book E --otis pass
python3 -ISB "$scene" --step-free --add M --add L --book E --withdraw Rue
```

Use the full-length crossing here. [Shorter holds](../afternoon/interrupt.md) can change the order of travel. The extended study checks an appointment decided even before the bulletin on the revised 12:59 calendar. It keeps the ordinary walks and only reads public arrival reports.

## A free chair can be impossible to promise

A bell starts a ten-minute sitting. E, M and L ring at 12:55, 13:00 and 13:05. Each place has its own chair. The sittings overlap. Dad needs no second chair. Make a promise after seeing the setup bulletin but before choosing your own outing. A fixed ticket cannot move once promised. Leave your time open and you can still sit, but Dad won't know which break to take.

At 12:02 you packed a standby awl. Rue and Otis each packed a standby shuttle. Everyone uses the workshop tools if available. Opening a standby sleeve means putting the tool through a ten-minute wash during rest at the garden. The wash closes at 13:10. An unopened sleeve can go back in the box at any time. The garden closes at 13:15.

| Outing | Arrive | If the workshop is stocked | If the tool needs a wash |
|---|---|---|---|
| Paint a tile | 12:51 | E M L | No loan |
| Prick stars | 12:52 | E M L | E M |
| Mend a sail | 12:53 | E M L | E M |
| Paddle | 12:59 | M L | No loan |

At request tick **265** the awl arrives and the shuttle misses. Your choices allow all three bells. Rue and Otis reach the fork at 12:24. Each may choose E M by sewing, M L by paddling, or pass.

* Promise E or M and two sailors need the one remaining early place. Promise L or M and two paddlers need the one remaining late place.
* Every pair of people can keep its choices. Either neighbor alone leaves you any fixed time. Without you both neighbors can always sit.
* **Every completed triple fits.** If both sew, take L. If both paddle, take E. If they split, take M. Looking at completed days alone misses the impossible promise.

Instead, accept requests at their first eligible bell. Seat those waiting in order of earliest last bell, breaking ties by You, Rue, Otis. When a sailor checks in at E they go ahead of you. If nobody else checks in at E, you can sit without knowing whether anyone will paddle. One rule covers every case without seeing the future.

Anyone can pass. A person who did take an outing can withdraw from the line before E, even with a ticket. The chair returns to the pool. Coins and pigment already spent stay spent. The free garden still offers quiet rest and any required wash without a chair. The browser lets you try an unsafe promise to find a counterexample. The command line checks the guarantee and refuses such a promise even if both neighbors later pass.

## Which change buys the meeting?

The [original afternoon](../afternoon/README.md) supplies the successful purchase, the [walks and costs](../afternoon/day.py) and 854 crossing histories. Only one ochre packet changes hands. The neighbors have their own money and make no bid. We assume space for both at the loft and the dock, sufficient on-site tools when stocked, one standby sleeve apiece, free waiting and enough wash trays. The actors, appointment rules and these capacities are local to this exercise.

| Edit from the original times | Result |
|---|---|
| Leave the calendar alone | The service rule works on all 854 histories. At 12:20, E is safe on 266. No time is safe on the other 588. Moving the request from tick 264 to 265 flips the answer. |
| Fund one more sitting at any bell | On late-shuttle mornings promise the added place. At M the extra capacity lets you choose **any** time on those mornings. |
| Give the loft 84 more setup ticks, or keep the wash open five more minutes | E always works. One tick or one minute short still fails. |
| Ring E at 12:59 | Boat now reaches E. At 12:20 promise L if the shuttle missed, E otherwise. At 12:58 the old conflict survives. |

**Take the ramp.** The fork is now at 12:27. Sail reaches the garden at 12:59 and boat at 13:05. With one ramp user the original service rule still works. With two, both might paddle, so add one L. On the 588 late-shuttle histories both might instead sew, so add one M as well. The worst shortage in any one interval is one. The cheapest calendar repair costs **two**. The same people certify both costs through mutually exclusive choices.

Move E to 12:59 and add only L. Four places now cover every choice at service. On a late-shuttle morning the two sailors can fill E M and the two paddlers can fill both L places. A fixed ticket for you still needs a fifth place. Try `--step-free --early 59 --add L`.

## Can Dad ask before you pack?

Keep the 12:59 first bell and ordinary walks. At 12:02 you have yet to choose your outing or see the workshop postings. A late shuttle forces L. A late awl forces E or M if you keep stars open. The original flag about carrier 4 at tick 264 gives the same answer on requests 180 and 181, which need opposite promises.

Suppose the town can instead confirm whether carrier 1 launched by tick t. Allow g extra setup ticks at the loft, from 0 through 83. On every late-awl history carrier 1 launched at 1212. On late-shuttle histories its earliest launch was 1213 + g. The exact safe samples are therefore **1212 through 1212 + g inclusive**. Promise E or M on yes, L on no. An earlier or later sample puts incompatible mornings together. With unknown integral sampling error of up to e ticks either way, the least setup extension is min(2e, 84). At 84 the sign itself is unnecessary.

## Check the guarantee

[The Python check](../test_m7_bells.py) enumerates assignments, passes, repairs and fixed tickets on all 576 two-person, two-bell calendars with capacities 0–2 and arbitrary subsets of the three intervals. The small oracle counts each resident once per interval if **any** choice fits wholly inside it. It finds the greatest sum of shortages on disjoint intervals, then takes differences of successive prefix optima to place extra chairs. Every tight interval after repair blocks a new fixed ticket anywhere inside it. A safe bit answers just one request. Recheck after granting it.

[The native solver](solver.md) gives the proof, larger bounds, interchange format and a separate price for moving planned repairs. The Python reference accepts 1–64 bells, up to 256 people and up to 1,024 interval entries. The cross-reader checks 771 calendars and recomputes the effects of separate edits on 690 of them.

```sh
python3 -ISB designs/tools/test_m7_bells.py
out=$(mktemp -d)
rustc --edition=2021 -O -D warnings -C overflow-checks=yes designs/tools/bells/bells.rs -o "$out/bells"
python3 -ISB designs/tools/test_m7_bells.py -v --native "$out/bells"
```

This [LC17](../../m7-native-life.md#depth) study assumes independent elections after public setup is known, interchangeable places at each bell and one contiguous window per outing. For separate private decisions on the same crossing see [Two lanterns](carts.md). These checks grant no bookings, staffing, access to private decisions, play hours or release credit.
