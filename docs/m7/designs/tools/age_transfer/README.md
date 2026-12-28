# Preserve a citizen’s age across a residency change

**M7 offline trial for MobileHigh100k.** Swapping just one resident can change all 75,000 nonresident age bytes. The [Rust kernel](main.rs) moves each displaced survivor once and can undo that change with a **20-byte age record**. Ten swaps need at most 128 bytes. The owner logs, proofs, scratch and save work are additional costs. This is a candidate private implementation of [D31’s age slots](../../subsystems/03-living-world/m7-d31-presence-discourse-cycles-morphology.md#age-slot). Existing admission, formats and fallback rules stay in force.

## Two consequences in the world

* **Kit’s pupil.** At 22 years into the current epoch, a pupil born 30 years earlier needs high byte 1. A neighboring younger person can have 0. When a promotion moves the pupil from rank 2 to 1, reading the old lane gives the wrong birth time. The [Python oracle](../test_m7_age_transfer.py) reconstructs the pupil’s birth using independent minute and phase evidence and checks the retained threshold at ticks 58 and 59, following [D44](../../subsystems/03-living-world/m7-d44-living-campaigns.md) and the [campaign control](../test_m7_campaign_continuity.py). At the meeting the game still checks identity, maturity, availability and willingness.
* **Day seven.** After 18 settled visits per person the next ticket is 1,800,001. The [commute caller](../commute/booking.rs) checks the W15 occupations before calling [career](career.rs). Citizens `0x80000cc5` and `0x80000cc6` exchange jobs 7 and 30. Their old occupation ordinals are 58 and 51. Their unsigned age ranks are **3,269 and 3,270**. They enter Micro slots 1 and 2. The old owners `0x80018000` and `0x80018001` reenter the extension at ranks 74,998 and 74,999. The trial uses this exact roster with synthetic ages because W15 supplies no birth times. It tests a hold, one install, reversal and replay. It issues no tickets or grants.

The separate [Valley](../valley/courier.py) case starts a **fresh issue** with the last ten Micro slots already held by Meso IDs. The original low IDs cannot become nonresident Meso citizens. The ferry template, individual riders and courier’s ticket 2³² stay intact. The [WS5 producer](../test_m7_promotions.py) seals reversed requests, holds them across a pause, then installs in slot order. Each change splits the affected issued intervals without reticketing. A private seat projection never boards a second passenger. The million-address check follows exactly 100,000 scheduled owners and rejects any spill into the other 900,000 positions.

## What must be true before writing

1. Apply the [opening WS5 install](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md#ws5-reservations) on a positive gameplay carry. Keep its target, pins, slot order and generation checks. A hold or a deferred-only queue changes no ages. Exclude the closing S3 plan. This path accepts 1–10 paired background swaps of distinct Meso IDs conserving the scheduled set. Keep births, deaths, rebase, confirmed Tier-1 physics and other changes on their existing paths.
2. Independently certify raw intervals, living status, residency, exact original IDs, evidence, leases, birth and lineage records, generations and current service. Preflight all schedule splits, map work, undo, save readers and callbacks. The [allocating audit](fixture.rs) checks every slot, effective member, vacancy byte and padding lane in the two integration cases. The timed kernel assumes these pinned projections. Ticket order and admission remain separate. In the issued-ticket control, 99 runs become 101. Runs plus one seat pool in each phase rise from 26/26/26/25 to 27/26/27/25 before other charges.
3. Compare old and new effective nonresident membership with [bind](roster.rs). Exclude resident rows even when their IDs have the high bit set. Check sorted, disjoint raw ranges before masks, including partition, cohort, length, hole count and mask padding. Skip exact common coverage or compare aligned ID windows of up to 64 bits. Every signed difference must be named once by the opening install. Both counts must match the independent dense population.
4. D31’s run lookup needs an explicit rule for the individual nonresidents allowed by [D32](../../subsystems/03-living-world/m7-d32-dualvm-modding-worldforge-presets.md). The trial includes each separately paid individual as a virtual singleton in a gap, within 1,024 merged rows. Refuse an ambiguous class, a nested singleton in a masked interval or an unfunded owner. The host uses decoded views. A device must price the packed reads and avoid retaining two decoded books.

## Why the permutation is reversible

Let `d[i]` be sorted old deletion ranks and `e[j]` sorted final insertion ranks, both zero based. In the common survivor sequence a deletion creates a break at `d[i] − i` and an insertion at `e[j] − j`. For survivor rank `x`, add the number of old breaks at or below `x` to get its old address. Use the new breaks for its destination. Consume all tied breaks together. Both maps strictly increase. The intervals outside the first and last breaks have zero displacement, so at most **2k − 1** nonidentity intervals remain and displacement is at most **k**.

[Plan](age.rs) copies left movers in ascending order, then right movers in descending order. Within each interval use memmove semantics. A left destination cannot erase a later source. An earlier right mover’s source lies even before its own destination, which precedes this left destination. The symmetric argument protects the right pass. One global direction fails for deletions `[0,5]` and insertions `[2,3]`. Fill the vacated ranks and Micro slots last. The surviving overflow records remain sorted. Sort only the at most 20 crossing records and merge backwards into the 768-byte stage. Preserve every flag and exact fallback obligation for a saturated byte.

Each private little-endian entry holds a one-based u16 slot, both old u8 ages, old u32 drop rank and new u32 gain rank. The eight-byte trailer holds u32 population, u16 payload word count and illustrative bytes `41 7f` in hex. Zero swaps emit nothing. Compare the entire record against its independently trusted edge. A shape check alone can accept a changed old byte. For a completed edge exchange the ranks and bytes. On an interruption reverse the completed copies in reverse order, restore the old dropped and base bytes and reverse the completed sparse swaps. This covers boundaries between completed operations while fenced. Torn machine writes, concurrent readers and crash recovery require separate guarantees.

**Never commute a rebase with this edit.** With one free ancient record and two people at 254, ascending-row allocation gives the final entry to different people depending on order. The dense bytes match while the last winner moves between rows 0 and 25,600.

The precedents are [reverse simulation by Carothers, Perumalla and Fujimoto](https://www.cs.rpi.edu/~chrisc/publications/carothers-tomacs-1999.pdf) and [Myers’s matching traces](https://neil.fraser.name/writing/diff/myers.pdf#page=4). Here WS5 already names every break, eliminating the difference search.

## Bounded storage and independent save reads

* The [mask-only writer](masked.rs) exclusively borrows the exact masks, immutable rows and caller-supplied prefix storage. One 64-byte header, 16 u32 group bases and 1,024 u16 local counts cost **2,176 B**. The local maximum is `63 × 1,024 = 64,512`. Inspired by [Jacobson’s two-level rank counts](https://gwern.net/doc/cs/algorithm/information/compression/1988-jacobson.pdf#page=96), this index computes a gain from its old lower bound plus smaller gains minus smaller drops. Check every bit’s old class. Keep at least four holes and one member per masked row. Apply one net prefix adjustment per changed row, touching at most 63 local and 15 group entries. Balanced rows only flip bits. The patch costs 128 B. Rebuild after restore, structural change or invalidation. A substituted book with the same token and count silently changes rank 1,016 to 1,015 in the stale-index control.
* If granted, that index leaves **3,328 B** after WK0 in the D24 slab, `1,966,080 − 1,953,856 − 6,720 − 2,176`. The seven Core-only age and causal pages would leave **8,832 B**. These are alternatives before competing claims.
* [Resident edits](resident.rs) use 30,208 packed u16 buckets, `R = C = 25,000`, and a private list of at most 64 writes per direction. Stage all outgoing erases then incoming inserts, with full ID checks and wrapped Robin Hood tie order. Reverse in exact reverse install order. The restore liability changes by the insertion probes minus the erase probes excluding their terminal stops. Check the projected cap and every inverse bucket before exposing the edit. The 64-bit host edit and meter are 608 B and 128 B. The logical meter counts probes, owner reads, moves and writes. Price private scans separately, up to 128 writes searched per lookup and 10 operations per owner lookup. Compare against an independently sorted two-pass rebuild and the [existing Python map](../test_m7_resident_delta.py). The day-seven restore count goes 28,284 → 28,288 → 28,284. The two directions cost 12/11/5/9 and 12/12/5/9. Neither full-map copies nor the host rebuild belong in a live tick.
* [Reservation checks](reservation.rs) model **3,072 B peak** for age work within [D40’s 10,240 B gameplay limit](../../subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md#restore-budgets). Named buffers sum to 2,665 B including plans, staging, patch and script copies. The frame header, map, other logs and coexisting reservations must fit the remaining 7,168 B. Verify actual allocation, lifetimes, alignment, stack and generated copies on target. Keep every dirty mark, including writes of equal bytes. Sparse marks here assume stripe alignment. A production owner translates to real stripes. On pressure use the existing wait or confirmed route. Prefer an independently cheaper, funded direct route when available.
* Alternating bytes make the first-to-last exchange change 147 extension stripes. Its isolated [D25 XOR frame](../../subsystems/03-living-world/m7-d25-worldsim-governor-platform.md#szv-escapes) needs `16 + 146 × (6 + 512) + 6 + 16 + 248 = 75,914 B` in Modes 0–4. Mode 5 requires a uniform rebase. Adoption would require a **private typed record** in the [undo owner](../undo/README.md), explicit reservation and coverage checks. The trial assigns no SZV escape or disk field and changes no canonical age layout.

[Cut](snapshot.rs) keeps its own eight scripts, opening overflow table and controls in **2,048 B**. With 1,536 B of proposed reader scratch the total is seven 512-byte payload slots. That leaves eight of 15, just enough for LC5 alone. A twelve-shadow market case exceeds the limit. Keep a confirmed save fence independent of prediction and replay. Drain before the ninth change, incompatible write or shared capture. Verify the sequence and generation, record every crossing, and retract only the matching newest edge. Preserve ordinary shadows until the typed reader is qualified.

* For one arbitrary stripe copy a live window of `512 + 2Σk ≤ 672` bytes. Walk edges backwards, reducing the radius by that edge’s k. The displacement bound keeps all required survivor sources inside the previous window. Supply removed bytes from the edge.
* For a full pass hold the fence throughout. `Stream::visit` maps opening ranks forward through chronological cursors. Each deletion can isolate one literal, adding at most two boundaries to an increasing survivor projection. Each insertion adds at most one. Thus **1 + 3Σk ≤ 241** pieces cover the live extension. The base uses at most 161 pieces by merging slot lists with oldest edit winning ties. Padding and opening overflow are separate. Fund the sink independently and discard its unpublished prefix on error.

## Reproduce from the repository root

Only the standard libraries are used. The default Python run needs Python 3.9+ and no compiler. For the byte comparisons, pass the trusted executable explicitly. The two binary readbacks are test fixtures, 826,368 bytes for eight Valley steps and 224,112 bytes for the day-seven exchange.

```sh
work=$(mktemp -d)
src=designs/tools/age_transfer/main.rs
oracle=designs/tools/test_m7_age_transfer.py
python3 -ISB "$oracle"
rustfmt --edition 2021 --check "$src"
for opt in 0 3
do
  for checks in yes no
  do
    rustc --edition=2021 -D warnings -C opt-level="$opt" -C overflow-checks="$checks" \
      -C llvm-args=-fp-contract=off --test "$src" -o "$work/tests"
    "$work/tests" --test-threads=1 --nocapture
    rustc --edition=2021 -D warnings -C opt-level="$opt" -C overflow-checks="$checks" \
      -C llvm-args=-fp-contract=off "$src" -o "$work/age-$opt-$checks"
    "$work/age-$opt-$checks"
    python3 -ISB "$oracle" --native "$work/age-$opt-$checks"
  done
done
rustc --edition=2021 -D warnings -O -C overflow-checks=yes \
  --crate-name age_transfer --crate-type lib "$src" -o "$work/libage_transfer.rlib"
for run in 1 2 3 4 5
do
  "$work/age-3-yes" --bench > "$work/run-$run.txt"
done
```

All 30 Rust tests passed in each build. [Controls](tests.rs) cover 66,197 equal-cardinality rank-set pairs through population nine, 19,794 mixed directions, 505,312 interruption points, another 4,577 at full overflow, all 1,024 one-bit record mutations against a trusted edge, the 19-move bound, 19,200 stripe reads and 1,152 full images attaining 241 pieces. The Python comparisons passed on 3.9.6 and 3.15.3.

## Checked host timings

ARM64 macOS, rustc 1.99.0, LLVM 23.1.1, optimized with overflow checks. [Benchmark](bench.rs) values are **ns per round trip**. Each cell gives the median of five process medians and the median of their p95s. Each process interleaves 45 warm batch means after four warmups. Batch sizes appear in the output. These are warm, repeated inputs. Single-operation tails, cold cache, sustained device performance and frame budgets remain unqualified.

| Case | Remote writes | Exact preimage | Inverse | Both books + marks + inverse |
|---|---:|---:|---:|---:|
| First to last | 75,000 | 2,816 / 2,990 | 1,455 / 1,483 | 2,237 / 2,334 |
| Ten dispersed | 75,000 | 2,919 / 3,077 | 1,465 / 1,504 | 2,644 / 2,743 |
| All 128 overflow rows | 75,000 | 3,510 / 3,729 | 2,351 / 2,415 | 3,551 / 3,691 |
| Valley | 75,000 | 2,872 / 3,029 | 1,508 / 1,543 | 2,610 / 2,710 |
| Near masks | 2,801 | **140 / 150** | 200 / 208 | 7,055 / 7,595 |
| Far masks | 74,990 | 2,946 / 3,104 | 1,601 / 1,629 | 9,317 / 9,855 |
| Day seven | 71,731 | 2,536 / 2,658 | 1,411 / 1,442 | 2,208 / 2,321 |

The favorable preimage control copies exact destinations and active sparse records into preallocated space, applies and restores, omitting framing. Inverse includes encode, apply, check against a trusted plan and reverse. Both start from the same prepared plan. The first-to-last inverse reached about **687,000 round trips/s**. The short direct copy wins despite the smaller inverse record.

* Far masks with the exclusive index take **2,930 / 3,016 ns** including prepare, install, marks, age round trip and retraction. Building the index separately costs 2,366 / 2,595 ns. Near masks take 733 / 763 ns with the prepared index.
* Day-seven map alone takes 198 / 209 ns. The map plus both-book comparison, pressure check, marks, age record, independent save advance and both reversals takes **2,442 / 2,499 ns**, about **410,000 round trips/s**. Excluded are full owner and pin audits, W15, service, general ring integration, network and persistence.
* Recovering 102,400 dense bytes after eight ten-swap edits takes 165,109 / 168,088 ns for 200 arbitrary reads or **4,763 / 4,962 ns** ordered. Copying an already held opening takes 861 / 1,001 ns. This compares dense output into allocated memory. It excludes sparse output, sink admission, compression and save verification.
