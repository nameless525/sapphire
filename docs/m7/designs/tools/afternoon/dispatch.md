# What should leave the gate?

[Play the passive desk](../../m7-afternoon.html#counter) · [Passive channels](channels.md) · [Sender and receiver](dispatch.luau) · [Lower bounds](dispatch.py) · [Full checks](../test_m7_silence.py)

Suppose the ferryman can fit a switch to each starting plate. A plate knows its own ticket, the actual launch tick and the loss budget for the morning. It can stay quiet or send **one** pulse when the traveler leaves. No plate learns what the others did. Can we keep all three crafts open and tell the player what to borrow by noon?

Yes. In this version **the choice of whether to signal depends on the launch tick**. That is a capability the [passive clerk](lost.md) lacks. A label can now carry the result of a local timing test. Nobody needs to collect four names or replay the arrival times.

| Losses e | Decision tick | Last lag for a promise by noon | Passive limit | Most pulses in one morning | Total over 450,385 inputs | Reduction from four per morning |
|---|---|---:|---:|---:|---:|---:|
| 0 | 516 + L | 1,884 | 696 | 1 | 341,959 | 81.0% |
| 1 | 792 + L | 1,608 | 228 | 3 | 765,729 | 57.5% |
| 2 | 1,380 + L | 1,020 | 84 | 3 | 429,193 | 76.2% |

These are minimum decision times and minimum total transmissions at those times for this finite model. The totals give every request and duration one vote, including the clear crossing. They count signals, excluding packet headers, clocks, acknowledgments, retries and batching. An unreliable stream can need **less** traffic when the player agrees to wait longer. The one-loss deadline comes 588 ticks before the two-loss deadline for the same L.

Noon is tick 2,400 on the [market clock](README.md). Each surviving pulse arrives independently 0…L ticks after launch. Apply the same erasure budget to all senders together. Read exactly once, after the last tick's arrivals. Keep the ordinary dispatch and the original workshop deadlines.

## The two pulse kinds

Call the two pulses **flip** and **set**. All time intervals include their endpoints. A blank means stay quiet.

| Plate | No losses | At most one loss | At most two losses |
|---|---|---|---|
| 1 | Flip at 433…516 | Flip at 768 | Set at 1,213…1,296 |
| 2 | | Flip at 180 or 625…708 | |
| 3 | | | Set at 1,297…1,380 |
| 4 | Set at 264 | Set at 264 or 709…792 | Set at 264 or 709…792 |

A set wins over any number of flips. Otherwise retain just the parity of the flips. With zero losses flip that parity once more after merging all the receipts. On set, omit the awl. On odd, omit the lap. On even, omit the shuttle. Lend the other two tools.

Think of every pulse as a function on the clerk's three possible answers. Flip exchanges the shuttle and lap and leaves the awl alone. Set maps every answer to the awl. They commute. A worker can summarize an arbitrary **disjoint** batch by a single element of this three-element commutative monoid. Combine in any order, even across a checkpoint, if the host preserves the opening, policy, clock and exact frontier of already processed events. Each sub-batch starts empty. Apply the zero-loss correction only once.

**Why can a later decision use fewer signals?** With two losses, both shuttle-shortage families send three sets. At least one survives. No awl shortage sends a set. The clerk never needs to distinguish a pure lap shortage in this mode. Before the earlier one-loss deadline some of these helpful launches have yet to happen. Use the [six families](lost.md#check-the-timetable-by-hand) to check the other cases.

* With no loss, F sends a flip. P and C send set. R, D and N stay quiet.
* With one loss, P and N send a flip and a set. C sends two flips and a set. Losing its set leaves **two** flips, correctly omitting the shuttle. D sends one flip or two. Either parity is safe. R and F are quiet.

## When a save overlaps a replay

Take (265, 528) with one loss. Drop ticket 4. The only surviving pulse is a flip. If a second worker includes it again, two flips will tell the clerk to omit the shuttle, **the very item that is missing**. Dropping one of two genuine flips is just as dangerous at (769, 528). A value-only deduplication pass cannot fix both.

When batches overlap, use `relay` and `readRelay` instead. With one loss, score ticket 1's flip as 3, every set as 2 and ticket 2's flip as 1. Take the maximum, starting at 0. At the deadline a 3 omits the shuttle, a 2 the awl, a 1 the lap and a 0 the shuttle. Repeating any subset changes nothing. In the other two modes the same maximum works with their original read rules. Reject a negative send result **before** merging. Keep the two formats distinct.

Three labels really are necessary for the repeated-message version at one loss if the receiver observes only the set of symbols received. Write x for 2 at 180, y for 4 at 264 and z for 1 at 768. The relevant launches in P, C and a particular D are xy, xyz and xz. All three must transmit as shown below. If x and y coincide, keep x in P and D and lose z in C. If x and z coincide, keep x in P and D and lose y in C. If y and z coincide, use all three unmodified observations. In each case all three sets coincide, ruling out every bag. The maximum implementation uses only two bits of accumulated information and three positive symbols. The host still owns the clock and validity of the batch.

## Check the minima

**Time.** Delay every surviving report by L. Through tick t the result is a function of named, instantaneous launch reports through t − L with the same erased tickets. An intentionally suppressed event needs no deletion. Even a reader with every name cannot beat the [zero-lag lower bounds](lost.md). The table sends every pulse by those bounds, so all survivors can be used precisely L ticks later. Each bound holds even with a larger symbol alphabet.

**Traffic.** Consider the answer given on an empty record. Any opening missing that item must send at least e+1 pulses by the source deadline. Otherwise erase them all. This argument applies even when complete silence is unreachable, since then every opening needs at least e+1. Price a required local event by counting **all** original inputs with that ticket and launch tick. This charges the fully stocked openings in which the plate cannot tell the difference.

| Lower bound on sends | Omit shuttle when quiet | Omit lap when quiet | Omit awl when quiet |
|---|---:|---:|---:|
| 0 losses | Impossible | 341,959 | 386,311 |
| 1 loss | 765,729 | Impossible | Impossible |
| 2 losses | 429,193 | 852,347 | 1,024,975 |

The [bound calculator](dispatch.py) first marks every required row with only e+1 available departures. All of those departures are mandatory. Three refinements suffice.

1. At 516, if quiet omits the lap, C needs at least one of 2 at 180 and 4 at 264. The latter costs less, 326,755 sends. Add the 15,204 required by F.
2. At 792, F can be silenced. Every P and N must send both available events. Compare (265, 528), (769, 528) and (181, 84). These are P, C and D. If z is silent, erase y where present. Only x remains in all three cases. So z is compulsory as well. This also forces a peak of three sends in C.
3. At 1,380, suppose quiet omits the shuttle. Each P needs three of four signals. Its common pair is x and y. Using both costs 697,862 already. Using only one forces every P's other two departures, costing 45,906 and 52,962. Each N shares such a pair and still needs one more sender, costing another 3,570. Add the cheaper of x and y. With two losses, a peak below three would let every history go silent.

These bounds match the measured totals. There is no claim for adaptive conversations, delayed send decisions, correlated erasures, a different distribution of openings or extra knowledge at the plates. Signaling can itself disclose a fact about a person. Approve each observation, including silence, before using it.

## Reproduce

```sh
base=designs/tools/afternoon
python3 -ISB "$base/dispatch.py"
python3 -ISB designs/tools/test_m7_silence.py -v Transmission
luau-analyze "$base/dispatch.luau" "$base/dispatch_check.luau"
python3 -ISB designs/tools/test_m7_silence.py --luau "$(command -v luau)" -v Transmission
```

The [Luau check](dispatch_check.luau) compares the full 4 × 1,801 × 3 local send table with Python. It tries every erasure pattern on each of the 2,113 launch records, **11,828 cases** for each encoding. Weighting by original inputs gives 2,690,851 cases including no deletion. The [audit](dispatch.py) continues through all three ordinary craft routes, the independent market receipts and the garden return, once per distinct continuation. The step-free closing-time conflict remains. The fixture exercises a fixed authorized decision. It cannot accept hostile messages, reconstruct a sender's motives or replace the engine's replay and save checks.


### Run all four readers on the same departures

The [stream check](stream_check.luau) reconstructs the entire schedule from the piecewise timetable in Luau. For each of 450,385 mornings it tries every allowed loss mask at budgets zero, one and two. There are 17 masks across the three budgets. Erasing a ticket whose plate stays silent is harmless. This explains why the 7,656,545 trials here outnumber the distinct morning and deletion pairs above.

The passive desk compares the two lamps with the named reader at the same cutoff. The active desk separately tries disjoint and overlapping batches at its own cutoff. Both have to agree with actual desk stock. Delays and worker partitions use a fixed seed. Every seventh trial uses maximum delay. This covers every launch and loss mask while *sampling* the timing and reordering choices. Use the interval proofs above for universal bounds.

```sh
trial=designs/tools/afternoon/stream_check.luau
luau-analyze "$trial"
luau -O2 "$trial"
luau -O2 --codegen "$trial"
```

The Luau 0.740 interpreter and native code generator on ARM64 both report 450,385 inputs, 7,656,545 trials, 16,859,837 passive arrivals by the cutoff, 6,409,226 surviving active pulses, 3,204,492 extra copies between workers and decision checksum `1049827005`. This check assumes a trusted, synchronized opening and stable ticket numbers.
