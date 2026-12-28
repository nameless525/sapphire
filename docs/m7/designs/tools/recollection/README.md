# Nell brings the wrong strap

On day five Nell has two accurate memories. Lise told her she made a cross yesterday and a loop today.

> **Nell**  “A loop, then? Could I try one?”

Interrupt them. Three days later let them meet in private.

> **Nell**  “What did you make yesterday?”
>
> **Lise**  “I made a cross yesterday.”
>
> **Nell**  “I might have it backwards. May I try a cross?”

Run the [Studio scene](studio.py) from the repository root with `python3 -ISB designs/tools/recollection/studio.py`. Try bringing the loop anyway. In this opening, if both adults choose the lesson and the bench is cleared, **either attempt spends tomorrow's freight slot**. Only the cross qualifies Nell. On day nine Lise is away. If Nell takes the shift, the qualification opens a day-ten slot. All three installation wages stand in both histories. A posting moves no grain.

This optional [LC12](../../m7-native-life.md#conversation) and [LC13](../../m7-native-life.md#occupations) study uses the existing [Valley workshop](../valley/society.py). The trial supplies seed 7, opening histories `(5, 0)`, short oil on days one and two, no paid sample, and no declared pattern for Lise. Bram chooses loop, cross, cross, cross on days four through seven and cross again on day eight. He can change his mind. Lise can adopt a loop, refuse to teach or lose clearance. Nell can decline to study or decline the shift. The [tests](../test_m7_recollection.py) exercise these choices separately.

## What can Nell infer?

Under the [ordinary rule](../valley/customs.py), each worker presents the majority of the last three straps they directly witnessed the other worker present. Only the **actual** straps enter those histories. Hearing a report never constitutes a demonstration. Nell hears about Lise's work. She sees no private history, noticeboard, match result or timetable of Bram’s choices.

In Studio let `x1…x3` be the opening observations and `x4…x7` the subsequent presentations to Lise. Cross is 1 and loop is 0. The replay checks each fitting after day four against the preceding private histories and the recorded choices, including the date with no released result. Two rehearsals can share their dates and revision yet give different day-eight defaults. Combining their records can make a false forecast look certain.

| Lise's trial | Inputs to her default | What Nell can cite after the exchange |
|---|---|---|
| Day 4 | x1 x2 x3 | Cross |
| Day 5 | x2 x3 x4 | Loop |
| Day 6 | x3 x4 x5 | No report |
| Day 7 | x4 x5 x6 | Cross |
| Day 8 | x5 x6 x7 | A conditional prediction |

The first two majorities change by replacing just one input. That forces `x1 = 1`, `x4 = 0` and `x2 + x3 = 1`. The last report now forces `x5 = x6 = 1`. Either value of `x7` gives a cross by default. All four compatible histories agree. Drop **any one** of the three reports and either default is possible. A newcomer who heard just the last line has no such guarantee.

**Control for copying.** Across all 128 private openings the day-five guess matches the day-eight default 64 times. Copying day seven matches 96 times. Just **eight** histories permit a certain forecast from the three reports, and copying matches all eight. The value of the calculation lies in identifying when evidence suffices and which earlier reports matter. The counts weight the authored alternatives equally. They estimate no player probabilities.

## What may be said?

The trial fixes one site and two roles. Treat each name as one stable actor within the run. [D23](../../subsystems/03-living-world/m7-d23-emergent-social-life-sim.md) supplies the evidence contract. The replay uses the kit's [current-audience check](../test_m7_native_life.py) for Lise and [witness projection](../test_m7_disclosure.py) per dated root for Nell. A repeated path carries the same proof. Losing a root, failing to identify the maker, expiry at the meeting, a proof revision change or a withdrawn grant invalidates a dependent draft. Changing only the withheld day-six strap leaves the lines and reading unchanged.

**Even silence can give something away.** Suppose Nell may learn neither the fifth nor sixth presentation. Suppressing only the cross answer could reveal which answer Lise had. Before seeing the signs, the [authoring check](oracle.py) partitions **all** hidden words by each possible approved transcript. For every group of input positions, project the words in each cell onto that group. A group loses information privacy under this test if even one possible assignment disappears in any cell. This property is upward closed. Retain the inclusion-minimal failing groups and reject the whole package if a protected group contains one.

* For the opening, the minimal groups are `{1}`, `{2,3}` and `{4}`. Positions 2 and 3 each remain open. Their relationship can be exposed.
* For the full exchange add `{5}` and `{6}`. In the authored visit the owners expressly permit the package, including these deductions. They require positions 2, 3 and 7 to stay open **individually**. Protecting 2 and 3 **together** blocks even the opening. Protecting either 5 or 6 blocks both possible answers.
* The check also refuses a package fixing an unspoken outcome. These checks guard logical possibilities under the stated model. They cannot rule out probability shifts, other side information or a speaker leaking facts by choosing when to volunteer. Require independent permission for the entire exchange and for Nell's interpretation.

Nell's first question is a sincere guess. Lise's answer is a verified report of her own past work. Nell's final request remains [Speculate](../../subsystems/03-living-world/m7-d33-second-life-everyday-society.md). A different opening lets Lise truthfully answer “I made a loop yesterday” while leaving both future defaults possible.

On interruption retain only a dated topic, its session and revision, and references to the two acknowledged reports. Require a new session and fresh support three days later. An uninterrupted version starts on day eight with the same prior reports. Stable [D37](../../subsystems/04-gameplay-and-scripting/m7-d37-branching-narrative-quests-voice.md) actions include silence and leave. Bind each choice to the run, branch, date, session, document revision, uninterrupted authority interval, turn and owner. The private draft never supplies a visible hint. Recheck at commitment and presentation. A customer entering the room suppresses the private line. A delivered answer still needs separate acknowledgement before the learner uses it. A later withdrawal can suppress a reaction without undoing past work.

## Exact prefixes and the smallest correction

[Portable Rust](tape.rs) accepts **0–64 complete consecutive trials** for one maker, with bit zero oldest. Start with all four hidden pairs possible and both values possible for each added input. A missing report means unknown. A missing opportunity, uncertain rule, direct side evidence or a longer dependency needs a different model. Never stitch together nonconsecutive trials or silently truncate a history.

* `R` marks currently supported, releasable reports, including expressly volunteered answers in private preparation. `C` marks crosses among them. `H` marks previously acknowledged reports still usable here. Require both masks to be subsets of `R`.
* For the learner run only on `(H, C & H, H)`. A private plan cannot update that reading. In the scene `(R,C,H) = (11,9,3)` yields `(forced,basis,needed) = (8,11,8)`. On the initial reading `(3,1,3)` all outputs are zero. After acknowledgement `(11,9,11)` yields `(8,11,0)`.
* `forced[j]` means all compatible prefixes through j agree on the next ordinary majority. Its sign equals the current report. `basis` proves only the final forecast. Minimize fresh clauses, then total premises. `needed = basis & ~H`. An open forecast gets an empty basis. Contradiction rejects the whole slate.

Let A and B mark opposite known reports one and two positions apart, at the later position. T means the newest underlying input is certain. F means the next default is certain. Missing earlier flags are zero.

```
A = R & (R << 1) & (C ^ (C << 1))
B = R & (R << 2) & (C ^ (C << 2))
F[j] = B[j] and T[j-2]
T[j] = A[j] or F[j]
contradiction = (A & (F << 1)) != 0
```

The changed majority forces the entering bit. A certain opposite input two trials earlier forces both remaining bits of the new majority. For the converse, the [induction check](check.rs) visits the entire reachable product of the proposed flags and the direct four-pair recognizer. Append loop, cross or unknown to each live state. For every compatible pair extend by each possible input and retain matching majorities. Check rejection, both certainty flags and both signs against the surviving pairs. All **21 states and 63 transitions** agree. Closure proves the recurrence at every length.

**Two additions.** At each position the digits `(A | B, A)` generate, pass or kill a carry exactly as T requires. Evaluate even and odd positions separately. Fill intervening positions with `(1, 0)` to pass the carry. Take two wrapping unsigned sums. XOR the kept sum bits with the two digit masks to recover incoming carries. AND with B to obtain every F. All other width and subset checks remain active.

**Optional early exit.** The first forced prefix needs an A followed two positions later by a B. If `B & (A << 2)` is zero, neither a forecast nor a contradiction is possible. The default solver checks this before the two additions. The iterative control starts with the same mask and repeats `F = B & ((A | F) << 2)` until stable or contradicted.

**At most two candidate proofs.** Starting at the last report, follow at least one B link backwards in steps of two. Finish with an A link one more step back. Expanding the recurrence shows every sufficient set contains such a chain. Every chain suffices. Search the same parity back to and including the first missing B. Among eligible A links test the newest, then the newest whose off-parity endpoint was already heard. An older chain adds premises on the same lane. It can win only by saving one new endpoint and adding no paid premise.

For `0011001` in chronological order with dates 1, 2, 3, 5 and 6 already heard, dates 4, 5 and 7 suffice at a cost of two new reports. Dates 2, 3, 5 and 7 need **one** new report. Withdraw 2 and only the short proof remains. Withdraw 4 instead and only the long proof remains. Withdraw both and certainty disappears.

Begin `10?1` and append pairs of an unknown and the opposite of the last known sign. At length 64 every one of the **33** reports is essential. If the answer exceeds the turn budget, decline or stage another voluntary meeting. A shorter lookback can lose the proof.

## Reproduce

```sh
python3 -ISB designs/tools/test_m7_recollection.py
rustc --edition=2021 -O -D warnings -C overflow-checks=yes designs/tools/recollection/main.rs -o /tmp/m7-recollection
/tmp/m7-recollection
python3 -ISB designs/tools/test_m7_recollection.py -v --native /tmp/m7-recollection
printf '4 11 9 3\n4 3 1 3\n4 11 9 11\n' | /tmp/m7-recollection --json
```

The native differential compares every slate, acknowledgement subset and premise subset through seven trials with literal hidden histories. At seven it checks 2,187 slates against 1,024 words, rejects 156 contradictory slates and verifies 67,085 feasible deliveries. Longer proofs win 72 times. Another 8,192 seeded tapes span widths 1–64. An independent dynamic program retains the cheapest subset per set of trailing pairs. Appending the same choices preserves the ranking within a state.

The private `--json` reader accepts up to 8,192 ASCII lines and 1 MiB total. Each line supplies unsigned decimal length, R, C and H. Results use 16-digit hex strings or `null` for contradiction. A malformed batch fails before output. The Python readback compares 693 rows, including every legal mask combination at width four.

## Measurement boundary

```sh
/tmp/m7-recollection --bench
/usr/bin/python3 -ISB designs/tools/recollection/studio.py --bench
```

The [native comparison](bench.rs) measures only checked arithmetic on already projected tapes. It includes the [direct recognizer and iterative forecast](scalar.rs), plus a four-date test specialized to this incident. The mixed corpus alternates dense feasible histories, arbitrary masks, sparse feasible histories and projections of those sparse histories after withdrawals. The chains vary the sign and which reports Nell already heard. The arithmetic needs three input words, a length and three result words. No heap allocation occurs in the solver.

**Local throughput in ns per tape.** On `aarch64-apple-darwin` with rustc 1.99.0 and the flags above, each process rotates method order over 20 rounds after a warmup. Each round uses 64 passes over 4,096 tapes, consuming every result with `black_box`. The table gives the median of five process medians. “Forced” counts final forecasts among the 4,096 inputs.

| Trials | Forced | Contradictions | Pair walk | Iterate | Carry | Carry with early exit |
|---|---:|---:|---:|---:|---:|---:|
| 1 mixed | 0 | 0 | 1.70 | 1.38 | 1.54 | 1.53 |
| 4 mixed | 103 | 0 | 3.58 | 1.59 | 1.99 | 1.59 |
| 8 mixed | 105 | 41 | 6.46 | 1.62 | 2.09 | 1.80 |
| 16 mixed | 103 | 105 | 13.05 | 1.45 | 2.20 | 1.69 |
| 32 mixed | 86 | 214 | 26.40 | 1.47 | 2.36 | 1.67 |
| 64 mixed | 104 | 392 | 55.49 | 1.53 | 2.72 | 1.72 |
| 8 chain | 4,096 | 0 | 7.77 | 4.92 | 4.63 | 4.69 |
| 16 chain | 4,096 | 0 | 13.95 | 7.97 | 4.62 | 4.70 |
| 32 chain | 4,096 | 0 | 28.21 | 14.32 | 4.62 | 4.70 |
| 64 chain | 4,096 | 0 | 62.16 | 25.72 | 4.62 | 4.69 |

At the **four-date width** used in this scene, the direct fixed-pattern test wins at **1.31 ns** on the mixed inputs. For the mixed corpus, iteration wins or ties among the general methods. The two additions help on extended chains, where even the oldest observation can matter. The 64-date chain ranged from 4.68 to 4.71 ns across the five process medians with the early exit and 25.61 to 25.96 ns with iteration. Keep the simple control for short authored cases unless longer dependencies justify the extra logic.

The separate Python 3.9.6 measurement rotates three cases across nine rounds of 1,024 calls. Median of five process medians was **8.63 µs** to project a verified answer, **8.19 µs** to suppress the answer after withdrawal of the day-seven proof and **80.65 µs** for private planning, rechecking, presenting and responding with the Python oracle. These include the rehearsal's predicates and continuity checks on prepared cuts. They exclude preparation of the private history, physical work and real owner services.

Price evidence reads, authorization, simultaneous bindings, sessions, delivery, owner receipts, staging, stack and undo separately. The replay trusts immutable owner cuts and fixture predicates. Live verification, [D31](../../subsystems/03-living-world/m7-d31-presence-discourse-cycles-morphology.md) quota and localization, [D30](../../subsystems/03-living-world/m7-d30-mastery-overrides-squads-recovery.md) mentoring, saves, controller access and hardware budgets remain open. This supplies zero human hours and leaves the S111 missing-delivery scenario and repetition audit outstanding.
