# One winter, many lives

[Open the Valley lab](m7-valley-lab.html) · [Developer decisions](m7-results.md) · [Campaign](m7-campaign.md) · [Verification](m7-checks.md)

Why is the last packet of ochre gone? Why would a flood help the foundry get its grain? Why does a baker working an extra shift change the route a son or daughter can take decades later?

These are questions for an engine. The interesting test is whether the answer survives a change to one fact, whether the consequences reach other people on time and whether each person can say how they know. The lab lets you change the facts and follow the consequences.

**Open `designs/m7-valley-lab.html` directly in a modern browser.** Keep its adjacent `tools` directory in place. The studies run offline. The lab contains privileged Studio material, including endings and private decisions. Its reader views illustrate what to display. They confer no authority to read a save. Each study declares a small world with its own opening and clock. Repeated names do not join those worlds.

## A five-minute visit

1. In [Two minutes](m7-valley-lab.html#kettle), take one second off Kit’s visit. Look at the two signs on day six and follow Nell to the bench. Switch to **Player receipt**. A visitor can see the purchase result and the public crew, with no invitation to explain another person’s motives.
2. In [Gangway](m7-valley-lab.html#gangway), compare requests at 264 and 265. Click the departure time of ticket 4 and follow their feet. A person already on the ramp can finish walking. A person about to step on it can still be stopped.
3. In [Alley of Ovens](m7-valley-lab.html#alley), work both nights. Change the order of calls on nights four and five. Watch Jun’s route change 21 years later. Test a hearing without Mira. The number of signatures alone cannot tell you whether the street can rely on independent witnesses.
4. In [Winter freight](m7-valley-lab.html#winter), pin 1012 and open 1014. The only input that changes is the flood. Step from day three through five, then jump to ten. Try a porter and change the packing custom. Follow a source link in the journal back to an earlier day.
5. In [Shared weight](m7-valley-lab.html#load), compare the arms from the same camera. Try starting at tick 108. It is too late to avoid the passing utensil from rest, even though there is still room at that instant. The resident can still decline the cup in the version that starts in time.

## Can you wait until after lunch to decide?

In [An afternoon of your own](m7-afternoon.html), save both coins and borrow the shuttle and the lap. Fold paper fish at the square. Compare the workshop that turns you away at tick 264 with what happens at 265 and 769. Then turn on the public flag in Studio. Try to leave every workshop open without knowing which delivery will run late. Finish with ten quiet minutes under the willows.

This companion study shares [actual crossing and market results](tools/afternoon/README.md) with the two earlier exercises. It gives their histories a common clock and new receiving desks. A bag can keep any pair of workshops available. Preserving the option to choose among all three takes extra information or time. The [checks](tools/test_m7_afternoon.py) include one-tick failures, duplicate offers and the trip home.

**Try a shorter interruption.** In [Gate](m7-afternoon.html#gate) compare a hold of 516 ticks with 517. One tick changes which shore goes first. Try the two policies that fly the flag at 792. Every delivery that arrived on time still does. Find out who has to wait. Finally, set message delay to 400 ticks. The clerk can offer [safe advice](tools/afternoon/interrupt.md) before being able to say which carrier was late.

**Take a shift at the [loan counter](m7-afternoon.html#counter).** Let two reports go missing. What would you lend if only the traveler had reported? Wait one tick. Compare new mail with silence. Open **Can two lamps remember enough?** and see how little of the shift the clerk has to remember. In the [wiring experiment](tools/afternoon/channels.md) one extra pulse can even make a visitor wait longer.

## What can you promise Dad?

In [The last chair under the willows](m7-bells.html), ask for the first bell. At request 265, tell Rue and Otis to mend sails. Try giving Dad the last bell and sending both neighbors paddling. Give up the appointment and let the keeper seat people as they arrive. All three can sit. The price is that Dad cannot pick a break in advance. Move the first bell to 12:59 and try again. Then send both neighbors via the ramp.

[The timetable](tools/bells/README.md) connects the loan, its wash deadline and the garden. The [solver](tools/bells/solver.md) identifies each interval that needs another place and gives the smallest number of places to buy. An appointment needs its own check even after the last walk-in shortage disappears.

In [Two lanterns](m7-bells.html#carts), one person stands at each counter. Their two lamps tell different parts of the story. Send the same sign to one counter and then the other. [Four mornings](tools/bells/carts.md) explain why its position matters. This is an alternate afternoon with room for both visitors, separate purses and one kit on each cart.

## The freight contract

Six sacks go to two places. Only four later service opportunities remain after the opening deliveries. Each needs its own capacity, authorization and time. Nightfall is a deadline. A future explanation cannot retroactively make a dispatch.

| Compare | What to follow |
|---|---|
| 1012 and 1014 | With no pollinators restored, the flood can prevent the oil delivery and the sailing. A shortage, a vote, staff and boards allow locals to equip a workshop. Four local opportunities can replace a missing reply. |
| 1014 and 3062 | The same workshop exists. Incompatible straps spend an opportunity on the first fitting. Inspect both the lesson and the later freight date. |
| 1012 and 2036 | A prepaid porter offers an independent route at a cost of four coins. Verify who was paid. |
| 1023 and 5119 | Rider 23 can give up a seat or keep it. Watch whether the courier boards. The courier’s ticket crosses the unsigned 32-bit limit. |
| 1023 and 511 | The last sack on day ten is late. Even perfect prior service cannot turn a missed cutoff into a delivery. |

The [ten-date model](tools/valley/fixtures.py) connects earlier habitat evidence, routes, the physical ticket, a reply, council action, a crew, a delivery and later work offers. It has 100,000 scheduled appointments. One 128-person pool is due at the ferry. No graph edge implies a successful handover. Follow [event ownership](tools/valley/event.py), [paid routes](tools/valley/routes.py), [workshop decisions](tools/valley/society.py) and [the next request](tools/valley/contracts.py).

**What the counts mean.** The first ten binary choices give 1,024 openings. Add a porter, conflicting customs and an occupied seat for 8,192. The larger set has **2,392 completions**, 1,196 of each next-season outcome. In overlapping counts, 5,120 have a sailing, 192 open a workshop and 1,280 receive an acknowledgement. Among 4,096 pairs differing only in the flood, 18 gain completion and 186 lose it. The other 3,892 retain their verdict. A change that usually hurts can help when it triggers another valid source of capacity. The enumeration puts equal weight on every authored combination. It estimates no real player probabilities.

## Why did the contract change?

For one opening, a **sufficient reason** fixes enough facts to force the same verdict through every remaining combination. Remove any fact from a minimal reason and there is a counterexample. A **reversal** changes a smallest-by-inclusion set of facts to get the other verdict. Several irreducible sets can exist, even at different sizes. The [explanation engine](tools/valley/agency.py) reports the alternatives. The [freight check](tools/valley/coverage.py) verifies relevant receipts on the actual dates.

Use `--fixed` to forbid an edit when looking for reversals. It does not grant access to a private decision. Seeing that a letter would have mattered gives the courier no reason to believe it was read. A player who can only send it again needs a fresh branch with a willing reader and enough time.

```sh
python3 -ISB designs/tools/m7_valley.py case 1014 --day 5 --as courier
python3 -ISB designs/tools/m7_valley.py why 1014 --evidence
python3 -ISB designs/tools/m7_valley.py why 2290 --goal complete --fixed flood --evidence
python3 -ISB designs/tools/m7_valley.py reply
python3 -ISB designs/tools/m7_valley.py sweep --expanded --verify
```

### How many histories need human review?

The fast projection groups equal complete arguments to four deterministic operations. Oil takes eight input tuples, mail 16, council 64 and delivery 32. Evaluate each once and join the results over the histories that supplied the inputs. This gives **120 local evaluations** for the six named goals. It does not replace intervening events, transfers, timing, authorization or images. Recheck the whole domain if the owners or the boundaries change.

| Review question | Fewest histories | Why |
|---|---:|---|
| Did every reachable local input run? | 78 | The 62 council inputs that produce no workshop and the 16 delivery inputs requiring its capacity have disjoint supports. One 78-case list meets every obligation. |
| Keep that list. Can reviewers also see each direction of a single-switch completion change and each joint ending? | 94 | Thirteen missing comparison directions force at least 14 new vertices. Two missing ending patterns require two more cases outside that graph. |
| Choose all the cases together. Can we have all three kinds of coverage? | **82** | Erasing two switches already costs two matched pairs. The remaining comparisons force at least two repeated local classes. An explicit list attains the bound. |

The [joint check](tools/test_m7_valley_coverage.py) verifies the lower bound, independently of how the list was found. Label each opening by the one disjoint class it covers. Erase the delivered-reply and occupied-seat bits in turn. Each erasure preserves that label and collapses at least one required pair. Consider a loss on pollinator restocking, a loss on reed permission and a gain from flooding. The three sets of witnesses have 6, 6 and 18 choices. For each of the **648** triples, count distinct projected openings minus distinct labels. The minimum is two, and adding more openings cannot reduce the difference. Thus at least 78 + 2 + 2 histories are needed. The result covers 120 inputs, 15 attainable signed effects and 12 joint endings for **this model**.

```sh
python3 -ISB designs/tools/m7_valley.py cover --joint --contrasts --proof --verify
```

Review the returned `joint.cases` for the short list. Keep exhaustive reference replay for machine checks. The certificate does not claim to cover every possible fault.


## What to try next

| Study | One intervention | Evidence to check |
|---|---|---|
| [Two minutes](m7-valley-lab.html#kettle) | Close the shutter for one second. Compare this to Nell declining a shift. | Yuni counts a miss only during full observation. The bench alone can confirm a missed appointment. [Routine and dialogue](tools/watch/README.md) |
| [Gangway](m7-valley-lab.html#gangway) | Compare a fixed queue order to choosing a side after a hold. Try the refusal for a 529-tick hold. | A chronological policy tolerates 528 ticks. The best fixed order promises only 168. Neither lets a walker overtake a person on their own side. [Proof and physical limits](tools/gangway/README.md) |
| [Alley of Ovens](m7-valley-lab.html#alley) | Work both nights. Change only which frontage the courier reaches first. | Of 90 schedules the decision gains Jun access on 24 and loses it on 24. The courier still needs a current notice. The district is held fixed during the 21-year jump. [Hearing and consent](tools/bylaw/README.md) |
| [Apprenticeship](m7-valley-lab.html#trade) | Leave everyone in town. Commission one lesson. Have the pupil decline cover. | A lesson can cost tomorrow’s freight slot without securing anyone’s labor. [Crew and offers](tools/test_m7_valley_society.py) |
| [Fourth hook](m7-valley-lab.html#hook) | Add storage after the rack fills. Compare basket 39 at dates 44 and 46. | A spare place can change the basket on the boat while the shipment count stays the same. [Expiry](tools/baskets/expiry.md) and [exact minimum snapshot size](tools/baskets/retention.md) |
| [Moon cloth](m7-valley-lab.html#shade) | Try to lift the wing and leave both skies available to the next maker. Change the length of cord. | A finished arrangement can exist for each ending without any first move preserving them both. [Reach and the later choice](tools/shade/README.md) |
| [Bronze Watch](m7-valley-lab.html#watch) | Close the shared channel. Compare the high stair. In the sight study, move one rail from 92 to 93 mm. | One crossing plan must work with what the carriers actually know. A guaranteed view still needs a confirmed read. [Moving shutters](tools/readable/README.md) and [the decision on two tides](tools/test_m7_valley_rescue.py) |
| [Shared weight](m7-valley-lab.html#load) | Follow one hand through a pause, then inspect the feet and the alternate arm. | The stationary elbow intersects the obstruction by 19.723 mm. A 12° turn clears it by 11.565 mm. Sixty old pressure assignments need replacement. [Transfer](tools/load_transfer/README.md) and [clearance](tools/swivel/README.md) |
| [Light & water](m7-valley-lab.html#light) | At low water compare the gauge and opening at 144 m. Close the lamp room at night. | Independently simplifying two objects can hide the cue. Follow the joint pixel selection, then check the separate room transport calculation. [View controls](tools/test_m7_valley_visibility.py) |

### From one visit to a lifetime

The kettle study checks 3,598 preceding watches using both literal attendance and an arithmetic jump to a consequential date. It then compares **32,768** histories through noon on day seven. The [catalogue](tools/valley/kettle.py) merges identical full records and equal subtrees, leaving 79 outcomes and 81 binary decisions. A lookup follows at most 15 choices. A record belongs to a particular point in time. A conversation option valid at the last cup expires even if the late opening stays on the board.

The [commute](tools/commute/README.md) is a separate scale test. Compare withdrawing a harvest, a sale, substitution and a declined exchange. A full 28-day history checks 8.4 million personal decisions. The [orchard](tools/commute/orchard/README.md) crosses the 32-bit seconds boundary. The [age reader](tools/age_transfer/README.md) restores the right birthday even after exchanging two jobs and replacing two resident slots.

Two continuations run the calendar for 40 years, holding the later schedule assumptions fixed. They agree on **3,986,648,903 rides** each and disagree on 5,648 boarding answers. The [ramp test](tools/gangway/README.md#a-bounded-forty-year-claim) checks the real people selected at the quay and admits a fixed departure replay only within its travel assumptions. It requires 13 separate ramps at the peak. This does not simulate 40 years of biological reproduction, individual animation or unscripted political change.

## Replay from source

Run from the repository root. `m7_valley.py` uses Python 3.9+ and the standard library. Capitalization in `--as` follows the individual experiment. `lab` regenerates the main catalogue in memory and compares its bytes with the checked-in file. Only use `lab --write` when intentionally refreshing it. Each other data producer has its own check.

```sh
python3 -ISB designs/tools/m7_valley.py kettle --as Player
python3 -ISB designs/tools/m7_valley.py kettle --change seconds --as Lise
python3 -ISB designs/tools/m7_valley.py kettle --change elsewhere --as Nell
python3 -ISB designs/tools/m7_valley.py stock
python3 -ISB designs/tools/m7_valley.py recall
python3 -ISB designs/tools/m7_valley.py lab
python3 -ISB designs/tools/gangway/studio.py --check
python3 -ISB designs/tools/bylaw/studio.py
python3 -ISB designs/tools/readable/studio.py
python3 -ISB designs/tools/test_m7_valley_lab.py
```

For Rust, C++ and cross-language checks see [the native runner](m7-checks.md#native-checks). The [optional browser test](tools/valley/check-lab.cjs) expects Node, Playwright and its selected browser already installed. Only the tests need Playwright. The test opens local files, rejects remote requests, inspects buttons and numeric results, and exercises resizing and navigation in the same page.

```sh
node designs/tools/valley/check-lab.cjs chromium
node designs/tools/valley/check-lab.cjs webkit
```

**Review boundary.** All of these examples are controlled studies. The [campaign qualification protocol](m7-campaign.md#qualification) still needs human play, observations from real devices and a qualified engine build. A solved authoring exercise cannot establish whether a visitor notices the difference or cares what happens next.
