# Leave me the moon

In the courtyard above the ovens a dark shade hangs from a rail. Reach under the loose flap and turn the edge over. Tiny stitches run all the way around the hole. Through it you can see the river.

[Try the cloth in Studio](../../m7-valley-lab.html#shade). Before looking at the last fold, try to lift the white wing and leave both skies possible. Try again after changing just the cord. Then compare two visits three weeks apart. Who saw the first knot go in? What did the next maker spend?

This is an optional M7 experiment for [neighbors](../../m7-native-life.md#neighbors), [conversation](../../m7-native-life.md#conversation), [everyday work](../../m7-native-life.md#occupations) and [Studio](../../m7-native-life.md#depth). The [model](../valley/shade.py) and [controls](../test_m7_shade.py) use directed appointments. They supply zero human play hours.

## One cord and four loops

The rail carries the weight. The bracer secures a frayed edge with one length straight across or two around the back. Each maker folds a separate, partly attached panel. Each tab takes one loop. The other maker can see a knot before committing. All three can work at different times.

| Plain cut | Reach | First knots after a short tie at 4 | First knots after a long tie at 2 |
|---|---|---|---|
| Lift the wing | 1 or 2 | Neither | 1 |
| Fold the wing down | 2 or 3 | 3 | 3 |
| Draw back the flap for a moon | 1 or 4 | 1 | 4 |
| Draw the dark disc across for a sun | 2 or 4 | 2 | 4 |

A first knot in this table preserves **both** choices for the later arrival. With a short tie, lifting the wing at 1 blocks the moon. Lifting it at 2 blocks the sun. The wing maker can wait, fold the bird down or accept a narrower outcome where the job allows. With a long tie, lifting the wing at 1 leaves loop 4 for either sky. Both braces permit exactly 1, 1, 2 and 1 placements of the four finished pairs in row order. A finished bird and moon alone cannot explain what the bracer did.

**Why the test works.** Remove the brace and unavailable loops from all four masks. If a later option has no place left, no first knot can save it. A singleton loses its only place precisely when that loop is used. A set with two or more places survives any one knot. Remove the union of the opposing singletons from each initial mask, then reverse roles. Every remaining loop has a response for each later choice. This is a physical opportunity. It promises neither attendance nor agreement.

If all four pairs are possible yet one option cannot go first, its mask must contain two places covered by distinct opposing singletons. A mask with one place would already have lost a pair. Either singleton can therefore go first. In the directed visits the lower maker comes tomorrow and the upper maker takes another appointment the day after. The fallback needs two choices per side, independent supplies, visible knots and one loop per choice. A shared last roll, spreading plants shading neighboring hooks or an unknown body fit can invalidate it. Suspend the guarantee when joint dry fits differ from the single-loop rule.

## Whose turn was it?

The controlled cast uses four river residents in district 7 from the existing 12,288-person census at seed 7. All four fall outside the sealed S110 draw. In these appointments they are ordinary adults. [ColdBioChain](../test_m7_chronicle_soak.py) supplies lifetime and home checks. Assignment, access, skill fit, observation, consent and shift time are separate fixture inputs. A schedule supplies no visual witness.

* **Day 1.** Iva has only the longer method available. Milo sees her tie it, lifts the bird before work and leaves both skies open. Rin folds the lower panel tomorrow. Arrive just after Iva leaves and the cloth works exactly the same.
* **Day 22.** Milo now has the cord. The new cut swaps loops 2 and 4. If he saw the preparation and used the turn, he can spend both lengths at 4 so Iva can work first. If he missed it, he takes the shorter route at 2 and mends a cuff with the remaining length. Iva can rebook. No one acquires a debt.
* **Day 43.** A wider tab also reaches loop 3. Even the short tie can leave both skies available. A maker can give back the same opportunity and still mend the sleeve.

After the job has won against other goals, consider the bracer's last two **own completed folds** in occurrence order. A second turn, an unseen preparation or a withdrawn account still uses one of those places. For each turn, require the same helper in the corresponding new role, direct recognition of their preparation, current support for both acts and permission to use them outwardly. Check the actual first knot against both later options at that earlier date. Count each qualifying shape once. Within the worker's allowance above the cheapest feasible method, preserve as many of these turns as possible, then spend less. A worker may spare zero. A player can choose directly. A remembered dive says nothing about what the partner will make today.

The upper and lower panels stay under separate authority. Private words, silence and an interrupted question change no dry fit. A voluntary public sample narrows the question about the sky while pinned. It reserves nothing. Removing it invalidates the old request. A closed question can be revisited privately three days later with fresh support and willingness. A new listener receives no old exchange. Turning the hem needs no conversation.

## One repair with a real cost

A separate history starts with both methods available. Iva keeps the extra cord loose. The two knots below block the moon. Moving either knot alone could have saved it. Moving both to 2 would have caused a collision. Knowing that afterward gives Milo no way to have guaranteed both skies on the short tie.

| Date | Accepted work | Cord left | Coin left | Minutes spent so far |
|---|---|---|---|---|
| 1 | Iva uses loop 4 | 1 | 1 | 3 |
| 1 | Milo lifts the wing at 1 | 1 | 1 | 7 |
| 2 | Rin tries the flap and leaves it loose | 1 | 1 | 7 |
| 4 | Iva buys the last length at the counter | 2 | 0 | 9 |
| 4 | Iva cuts the short tie and braces at 2 | 0 | 0 | 17 |
| 4 | Rin turns back the flap at 4 | 0 | 0 | 21 |

The purchase uses the [one-lot trade ledger](../test_m7_market_settlement.py) with the bracer and stall mapped to accounts 4 and 8 in this booking. The cut piece remains scrap in the bracer's custody. The wing stays in place. Spending the spare on the sleeve first leaves too little for this repair even after the purchase. The sky maker can still make a sun or leave. A dry fit changes no stock, work minutes or receipt. Each date has 16 work minutes and the lease lasts four dates.

## Reproduce and challenge

From the repository root, run the Python suite. The standalone Rust comparison is optional and needs only a Rust 2021 compiler.

```sh
python3 -ISB designs/tools/test_m7_shade.py
rustc --edition=2021 -D warnings -C overflow-checks=yes -C opt-level=3 designs/tools/shade/check.rs -o /tmp/m7-shade-check
/tmp/m7-shade-check
```

Both Python and [Rust](check.rs) compare singleton elimination with explicit placement scans across all 15⁴ × 4 labeled cases. Of these, 80,516 lose at least one design pair, 115,072 allow either order and 3,456 each require a particular side to go first to preserve every pair. Of 13,368 unordered brace comparisons on the same cut with identical positive counts per design pair, **288** differ on whether either side can go first.

The independent [Studio decision table](../valley/agency.py) indexes each choice by loop minus one, plus four times the first design and eight times the later design. Each design is zero or one. On the plain short tie the upper maker needs both design bits to guarantee success. The lower maker needs only their own. On the long tie the upper maker needs just their own and the lower maker can always use 4.

The twelve-visit controls alternate the bracer and upper maker, cycle all three cuts, use a fresh garment and two lengths per booking and assume eventual attendance. Each cell reports independent first turns for the upper maker and lengths tied into the shades. A spare length in these runs goes onto a sleeve.

| Rule | Always rise | Always dive |
|---|---|---|
| Cheapest feasible | 5 / 13 | 12 / 13 |
| Repeat loop 2 | 8 / 20 | 12 / 20 |
| Always long | 12 / 24 | 12 / 24 |
| Keep both orders | 12 / 20 | 12 / 20 |
| Return a turn | 12 / 20 | 12 / 13 |

The rising trace with credit ties loops `244244244244`. Miss the first preparation, retract its use, substitute Sol on visit two or make a diving bird on visit one. Each variation produces `224244244244` and 11 first turns for 19 lengths. The suite compares 165 cold cuts across omissions, withdrawals and all eleven gaps.

**Negative control.** Across all 4,096 upper histories, returning a turn delivers 43,148 first turns for 69,912 lengths. Cheapest delivers 34,816 for 53,248. Each discretionary extra length on a tight date helps exactly half the equally weighted continuations. A blind policy spending as often on those dates does as well on average. A higher success count cannot establish foresight. To test memory, change only the witness or identity and watch for a costly change before anyone picks a bird.

## Boundaries for integration

* The developer projection `valley.shade.studio()` includes alternative histories and private evidence dates. Its arrays use rise, dive, moon, sun order and loop numbers 1–4. Zero denotes an unset loop. Each `first` entry lists replies in the opposing role's design order. Repair revisions count accepted workshop entries, including the purchase. Characters see only released observations such as `Frame.inspect`. Keep the developer data outside player builds.
* The immutable journal trusts confirmed owner occurrences. A request binds the full frame, item, actor, session and proposed act. A separate live check must match it. A changed prefix requires a fresh decision. Exact retries cannot spend twice. New work rechecks the live owner and reservations. The diagnostic archive compares a separately trusted digest, replays all accepted acts and matches derived balances, wear, time and four cloth bytes. It carries closed topics and historical evidence, never an active approval.
* A live implementation still needs [D23](../../subsystems/03-living-world/m7-d23-emergent-social-life-sim.md) source proofs, current [D33](../../subsystems/03-living-world/m7-d33-second-life-everyday-society.md) decisions, [D27](../../subsystems/03-living-world/m7-d27-physicalized-objects-synthesis-trade.md) custody and a priced [D24](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md) schedule. Three active people using two 16-byte heads apiece would already use 96 bytes of shared owner storage. Price backing records, simultaneous versions, activity, payments, undo and reader leases separately. The tests do not qualify a save format, device budget or release gate.
* Before expanding the craft, hide names, exchange sides and compare a finished hem to a genuine tear. Offer text inspection and one-switch selection with the same turns and debits. Ask who tied the cord, what they spent and which options remain before the second fold. Accept “I can't tell” for an unwitnessed act. Keep this directed exercise separate from the existing life studies.
