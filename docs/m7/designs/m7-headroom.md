# Extreme workload and Mobile-Low capacity

[Workload and recovery](m7-locked.md) · [Physical budgets](m7-capacity.md#bounded-campaign-streaming) · [Acceptance](m7-acceptance.md) · [Executable comparison](tools/m7_headroom.py) · [Counterexamples](tools/test_m7_headroom.py)

[Continue to the combined capacity trials](m7-resilience.md) for verified topology sharing, complete mesh transitions, recurring bookings and thermal profiles. The original results below retain their own inputs and failure cases.

**Decision.** Test the shared scratch plan before promoting any new kernel. The four-attachment route alone fits 70 of the 72 eligible placements. With the narrow index lists or the extended lifetime proof it closes the process guard gap for every eligible placement in the specified matrix, without changing indices, dropping assets or assuming a cheaper work unit. It requires ordered, compatible use from allocation onward. Keep separate textures on unsupported routes. Keep the original 79-unit incident blocked at its current prices. A placement result cannot authorize a missed appointment, and a cheaper kernel cannot authorize a memory overrun.

From the repository root run the following. The second command adds two separate retiring thermal sets and two copies of the unnamed renderer balance. The third exercises the native kernel.

```sh
python3 -ISB designs/tools/m7_headroom.py
python3 -ISB designs/tools/m7_headroom.py --extra 57174272 --pressure 1610612736
python3 -ISB designs/tools/locked_census/wide.py --sanitize
```

The JSON contains independent dimensions. `--extra` is an independently billed simultaneous byte count. `--pressure` supplies an earlier OS refusal in bytes. A larger argument cannot lift the 1,536 MiB guard or the 1,638 MiB contractual ceiling. All trial inputs are synthetic. The resource sizes come from the pinned [M5 descriptor survey](tools/metal/apple_m5.csv), which cannot establish physical phone residency.

## Mobile-Low placements

Keep [the 288 original controls](tools/test_m7_campaign_peak.py) and the original assumptions about streaming, other assets, active and retiring generations, clips, thermal readiness, D39, voice, save validation and simultaneous owners. Only **72** use both 400 MiB textures and 45 MiB physical geometry for 44 MiB live. Reject the 600 MiB texture controls and the 54 MiB geometry controls independently, even when the process has space. Of the 216 excluded combinations, 72 fail both local tests.

| Alternative on identical input flags | Fit out of 72 | Also meet comfort | Worst eligible bytes | Guard margin in bytes |
|---|---:|---:|---:|---:|
| Original controls | 55 | 4 | 1,693,624,602 | −83,011,866 |
| Four ordered temporary attachments | 70 | 4 | 1,610,836,250 | −223,514 |
| 80 narrow legacy index lists only | 66 | 13 | 1,646,831,898 | −36,219,162 |
| Ordered attachments and narrow lists | 72 | 17 | 1,564,043,546 | +46,569,190 |
| Both with one delayed wide buffer and one delayed pair of source pins | 72 | 17 | 1,569,515,802 | +41,096,934 |
| Both with all wide buffers and one delayed pair of source pins | 46 | 0 | 1,670,474,010 | −59,861,274 |
| Extended lifetime proof and narrow lists | 72 | 21 | 1,549,494,554 | +61,118,182 |
| Extended with one delayed wide buffer and source pair | 72 | 21 | 1,554,966,810 | +55,645,926 |

The original 55 successes remain successes with ordered scratch under the original overhead assumption. The all-wide retention row is a distinct lifetime stress test. Replacing a buffer while retaining its predecessor can raise the peak. Never turn on that route unconditionally. Count extra physical allocations, every conversion cut and earlier OS refusal. The 85% comfort target is **1,459,932,364 B** (`1,392.30 MiB`). No row above guarantees comfort across the matrix (`0/72..21/72` comfortable). Retiring the old grid ten slots at a time does not change this, because all 80 old slots are still resident when the first replacement slab is allocated. The [hot `GVP1` migration](m7-grid-transfer.md) peaks at `1,592,895,770 B` while loading: `72/72` fit the guard and `0/72` are comfortable. After all 80 old slots retire it holds `1,427,253,530 B` and `72/72` are comfortable.

### Reuse one physical object only after its last read

At cook or creation, assign scratch slots for up to three compatible generations. Keep each-generation resolves, packed P03 output, portal color, temporal histories, display pictures, caches and persistent resources independently charged. The first trial shares only **identical descriptors** in the following four separate classes.

| Private render target | Survey bytes per backed slot |
|---|---:|
| Main 4× RGBA16F | 24,510,464 |
| Main 4× D32 | 12,713,984 |
| P03 producer 1× D32 | 3,342,336 |
| Portal 1× D32 | 835,584 |
| Sum | 41,402,368 |

1. Build an interval from the first write through the last possible read, including all draws, resolves, subresources, views, copies, retries and cancellation. Use the inclusive hull if commands interleave. A possible future read of old contents without a new clear keeps that allocation private. A missed consumer invalidates the entire proof.
2. For each exact descriptor, device epoch and ordered GPU queue, process intervals in start order. Reuse a slot only if its previous last use is **strictly before** the next whole-target initialization. An equal command index conflicts. A load, partial clear, different extent, format, sample count, usage, history or external reader gets a separate slot. An unknown submission order, cross-queue use or a device loss cannot serve as a fence. Use the backend's required transitions. No CPU wait or delayed submission may be inserted for credit.
3. Keep the shared texture object alive through all users. Record assignment by generation and validate it before commands are committed. Bind handles in the correct device epoch. Invalidate stale cached references. A fresh A → B → A must have a new generation. Allocate a separate object for any third use that could overlap two others. Prove this from the command graph before creating the overlapping resources. A trace observed after a lucky run does not suffice.
4. Pay one additional 16 KiB page for the slot table, up to 30 records at 256 B and handoff state whenever the optimization is used. Reprice actual metadata, render graph changes, outstanding command storage and graphics synchronization. Reuse does not release independent textures already allocated. A live upgrade must fit the union of old and new until real reclamation.

In the worst eligible case both queues, two retiring sets and a second clip bank are live. The current pair is fully backed and meshes are independent. Avoid two redundant sets of four objects, saving 82,804,736 B gross and 82,788,352 B net. When the current pair is memoryless, only two old backed pairs can share one backing with each other. Never subtract the new pair twice. The [interval oracle](tools/test_m7_headroom.py) checks all 1,000 ordered triples of inclusive intervals on a four-position timeline against maximum simultaneous occupancy and private read tokens.

**Sensitivity.** Losing just one reuse of the producer depth puts the four-attachment worst case 3,565,850 B above the guard. Losing both portal-depth reuses puts it 1,894,682 B above. Two extra warm R11 sets cost 26,017,792 B. Repeating the 15,578,240 B unnamed balance twice as well adds a total of 57,174,272 B. Even the four-target steady candidate with narrow lists then misses the guard by 10,605,082 B. Charge changed extents at their actual size. Verify the [pipeline inventory](m7-capacity.md#render-pipeline-and-pso-budget) independently: the historical 46-key dual thermal control exceeded the 45-key cap, whereas the **consolidated pipeline set (`45 (51 ext) / 41 / 35 / 30`)** holds the complete ML `4× ∪ 1×` union at **`36 ≤ 45` (`+9` spare keys)** with one ML/MH compute PSO (`L6_SKINNING`). It keeps the permanent memoryless `4×` MSAA `RGBA16F` targets, so there is no `+10.63 MiB` R11 transition.

### Extended lifetime proof

If the four-target route cannot cover the additional 57,174,272 B, test a distinct assignment with six more **frame-local** allocations per generation. These are already in each named auxiliary subtotal. Require a complete dependency trace through the last sample, mip, view, copy and export of each. P03 packed color must survive its final visibility test. Include every soft-color use of bloom M0, the entire four-level chain as one allocation, every read of the bloom return targets, all transmittance and nearest-depth reads, and every use of soft depth. An outside reader or a later draw requiring a retained value keeps the allocation private. Preserve independent RGBA16F resolved color, previous pictures, R11 transition backing and any persistent histories. A tile-local main pair never removes these six charges.

| Optional additional temporary allocation | Bytes per backed slot |
|---|---:|
| P03 R32Uint | 3,342,336 |
| Four-level RGBA16F bloom | 2,342,912 |
| RGBA16F bloom return targets | 475,136 |
| Nearest depth R16F | 425,984 |
| Transmittance R8 | 262,144 |
| Soft depth D16 | 425,984 |
| Sum | 7,274,496 |

When all six proofs hold over both older sets, the additional saving is 14,548,992 B. With the two extra warm sets, unnamed balances, all 80 narrower lists and one delayed source pair and wide buffer, the peak reaches **1,612,141,082 B**, **1,528,346 B** over the guard, and must be refused. It fits when the delayed source pair retires first, at 1,607,946,778 B with 2,665,958 B left. The [late-reader controls](tools/test_m7_headroom.py) independently break each of these six proofs at the exact next clear. With the source pair retired, losing the P03 R32Uint reuse still fails. With the delayed wide buffer retired as well, 3,943,910 B remain and any single lost reuse fits, with at least 601,574 B left. Without device proof take zero credit. This test assumes previously converted buffers and cannot justify an overlapping conversion by itself.

### Reduce the independent index buffers

The [geometry fixture](tools/test_m7_geometry_capacity.py) keeps the 192 MiB logical mesh allowance. The 32 MiB WL4a sharing experiment is disjoint from the 80 × 2 MiB legacy slots. Each test slot has 32,768 vertices at 24 B, triangle-list LODs with 196,608, 98,304 and 24,576 indices, and 32 KiB of other data. Replace 1,277,952 B of mesh-local Uint32 indices with 638,976 B of Uint16 when every fetched index is in range and below 65,535. Exclude strips, unproved base vertices, restart semantics and all incompatible indirect readers. Keep triangle order, material parts, offsets, clipping, shadows, collision and LOD switches identical. A retained unsplit buffer frees zero bytes.

Prefer checked, cooked final buffers before gameplay. Reprice every reader, alignment tail, upload, page, indirect batch, rebind and extra draw. The modeled serialized conversion pays for two separate 2 MiB source extents, a 64 KiB conversion slab and 64 KiB of routing and retirement metadata. Every further retained source pair adds 4 MiB. Require a verified source and completed independent destination before retiring any wide allocation. In the 400/603 bounded case with backed targets and independent meshes, 36 eligible lists miss comfort. **37** suffice once predecessors drain. All 80 save 51,118,080 B gross. After all four charges the peak is 1,432,398,106 B without any shared mesh credit.

**Check the transition.** In the maximum ordered case, conversion cannot fund its first allocation after both queues become live. An alternative requires a genuine earlier, bounded-only loading window before the full backlog is needed. Keep two retiring render sets, two extra source pairs and all 80 old index buffers through this first window. The [transition calculation](tools/m7_headroom.py) checks every prefix from zero to 80 conversions. Its peak is 1,607,559,450 B. With both queues live, at most **29** wide buffers may remain, leaving 1,119,974 B. The 30th exceeds the guard by 157,978 B. Require actual terminal receipts for at least 51 old lists, with generation, allocation, device, copy, I/O, reader and GPU identities. No deadline or promised read may move. Missing time, a blocked drain or earlier OS pressure can rule out the schedule. Keep the original admissible route if it wins. Otherwise refuse before the transition.

### Other independent options

- [Raw streaming](tools/test_m7_stream_leases.py) reserves 39 pages instead of 63 only for a verified immutable, GPU-ready input without conversion, gathering, codec history or a surviving prepared dictionary. Price the source map separately. Keep the full slab and four segment-zero pages. Do not subtract those pages again if a full queue also overlaps. Preserve the 64 MiB logical cap. A stale remap, repeated loss or failed copy must never free a live lease.
- [Mixer commands](tools/test_m7_audio_capacity.py) can use 96 B slots and four Uint16 index arrays with five immutable sorted dictionaries of at most 128 full-width entries each. Include a 128 B dictionary header, the five 1,024 B tables and normal controls. At 4,136 commands the queue takes 442,368 B after rounding, saving 163,840 B against the original 37 pages. At 2,600 commands it takes 278,528 B. Require exact ordering, lifetime-frozen ordinals, validated slot bounds and callback timing. Reject unrepresentable books before writes. A second queue, required 128 B alignment or rebuilding the tables during playback defeats the saving.
- No row above discounts the mixer or raw stream. No group-reference count from [AN4](tools/test_m7_binding_runs.py) proves that texture bytes can be freed.

## Work already due

Use the [fixed appointment](m7-locked.md). Keep both 128-row native halves, freeze, withdrawal, publication, fish, yield, all 26 independent visits, the original recipient order and every separately charged operation. The scalar unbound case remains 79 WU against 48 MC and 56 DA. A bound reader alone leaves 59. The 46-unit case still needs active definitions, a paid guard, qualified packet prices and two uninterrupted 4/4/2 passes.

### Make decisions at the correct time

Before any unresolved choice, take the minimum available native width per half and union the mandatory native boundaries of all reachable paths. At width 32, two paths split after rows 1 and 2 or after 3 and 4. Each can cost 48 alone. The common plan needs 50 and must fail MC. [The planner](tools/m7_locked.py) now does this by default. Use `native_known=True` only when the native schedule is known before that dispatch. Keep the common detailed packet choices across unresolved continuations. Every interruption is a required boundary, even when two candidate prices tie.

[Eight-row experiment](tools/locked_census/README.md#separate-eight-row-experiment). One entry per phase can process two consecutive four-row blocks when no dependency or observation intervenes. A single mandatory interior cut rules it out. Require independent tables for preparation and fold on every target. Missing or unsupported prices disable those choices. Neither the existing recovery seal nor a paid prefix is portable to a different dispatch shape.

| Active definitions and one guard | Prepare | Fold | WU | With two care dispatches | MC remaining after care |
|---|---|---|---:|---:|---:|
| Four-wide trial | 4/4/2 | 4/4/2 | 46 | 48 | 0 |
| Only preparation can use an eight at price one | 8/2 | 4/4/2 | 45 | 47 | 1 |
| Both eights at price one | 8/2 | 8/2 | 44 | 46 | 2 |
| Both eights at price two | 8/2 | 8/2 | 46 | 48 | 0 |

The [native capture](tools/locked_census/wide.txt) checked 406 × 406 independent partitions and 10,001 ten-row inputs. Ten-row medians for 4/4/2 → 8/2 were 5.224 → 5.052 ns for preparation and 7.226 → 7.169 ns for fold. An eight-row fold at offset one was slower than two four-row entries. **Keep the original prices until qualified.** These small host differences cannot justify a one-unit tariff or authorize a change to an existing settlement. Compare real cold and warm tails, offsets, paid work, full step, conversions, canonical interruption bytes and every independent service limit.

### Preserve owners and bookings

- [Clinic](tools/test_m7_owner_runs.py). A withdrawn bidder receives no fallback offer. A valid losing bidder can accept fresh ordinary terms only on the correct opening with independent approval, payment and treatment capacity. Keep the first sale intact. Separate the two bids in this sensitivity and fund SL3 and SL5 independently. Only seven potential nonclinic joins remain. Price actual treatment, downstream service and hooks. A further outstanding hook already exceeds the 14-credit control.
- [Existing queue](tools/test_m7_life_limits.py). The two fixed booking waves with the joint group cost 67–68 and 70–72 WS1 operators. The rank calculation for twelve pairs of runs preserves every decision, exception and split over 801 seat cutoffs per wave. A proposed one-operator price per pair and one additional guard would lower totals to 56–57 and 59–61. This needs new D24 qualification. A price of two fails MH. Neither option clears ML.
- [New openings](tools/m7_headroom.py). For eligible new worlds, create the first descriptor with 352 citizens in the ordinary case or 384 in the offset-four case. Keep its first rider independent. The next 10 or 11 former run starts have exactly the same reservation predicates, schedule, full state, residuals and rights as ordinary members at founding. The remaining tail keeps all exceptions. The unchanged tariff now charges 47–48 including the 16 joint operators at every seat cutoff, versus 49–50 with one fewer eligible run. This assumes no already issued separate rights or extra notifications. Do not remap an existing queue. Verify all 800 decisions and ticket identities in both layouts.
- [Successors](tools/test_m7_seat_followup.py). A prior split can make the next opening fail at 769 of 801 cutoffs. Start the alternate layout with one more eligible run in each case to fund two carried splits. A third can again fail. Require fresh next-visit tickets, retained splits, paid issuance, independent deadlines for the 39 other masks and proof of hook and causal retirement. One synchronized 39-run pool costs at least 79 operators. Three separately authored 13-run venues cost 27 or 28 each on distinct steps. Never redistribute an already committed wave to pass.

### Bound rollback before mutation

The [private D40 writer](tools/test_m7_locked_undo.py) uses the existing 10,240 B split reservation. For declared, fenced byte ranges coalesce their word-rounded interval per physical 512 B stripe, including holes. Pay 16 B framing and 64 B control scratch once. For each interval of `n` words reserve `6 + min(512, 16 + 4n)` bytes. The private six bytes hold the stripe ID and two word endpoints until encoding. At 124 words the literal form can win a tie. Retain preimages at natural offsets in full slots. Keep exact owner permissions separate from these rounded envelopes. Capture all preimages before writing, reject undeclared writes, and preserve canonical SZV bytes and independent save consumers.

- The seven aligned write extents total 9,416 B and need **9,680 B** including metadata. Across arbitrary alignments with separate stripes the upper bound is **9,910 B**. One more full aligned stripe and a separate 20 B interval exactly fill the aligned reservation. One more byte fails.
- Shared stripes with gaps can cost more. The 128 B gap control needs **10,478 B** and must be refused under the legacy raw-interval writer. Twenty truly full stripes still require 10,376 B sealed and 10,440 B with controls. No extra save shadow is created. Retain the 15-shadow gate, the 19-full-stripe control, wrap and recovery checks, plus other dirty owners. Under **`FM-02` split-clear hybrid `DirtyStripeTrackerV3` (superseding `DirtyStripeTrackerV2`; `1,024 B` ML [`8 MiB`] / `4,096 B` DA [`32 MiB`], `0` overflow across all 4 profiles) + `DeltaRingV4` (`81,920 B` of its byte pool inside `84,992 / 12,288 / 1,024 B` `NetRollbackRingV3` after reclaiming `4,608 B` dead FEC + `2,560 B` host slack, `SZV-512 v2.1` sparse word-mask diffing, + awake-complete `DeltaSnapshotV2` & union-contact taint-certified causal rollback)**, typical 19-stripe rollback payloads drop from `9,842 → 874 B` (`-91.1%`; heavy combat `2,698 B`, `-72.6%`), raising typical sparse capacity from **`19` to `222` stripes/tick (`11.7×`; `72` at the heavy-combat average)**. Twenty incompressible stripes still exceed the reservation and take the confirmed path. On failure use a funded confirmed path before mutation or hold the certified opening. The [exact-word variant](m7-resilience.md#rollback-and-release) admits this gap pattern under a separate guard and the same ring limit.

### Combined test and release gate

The `joint_opening` report crosses the worst eligible memory control, the ordered scratch allocation with the [extended lifetime proof](#extended-lifetime-proof), three more 16 KiB pages for simultaneous reader generations and kernel staging, the existing private writer reservation, two paid WU, two extra care WU, 32 command records, 15 other causal events and 16 joint operators. It models 49 campaign events, 14 deferred credits and separate owner staging. No extra unpriced effects are assumed. The memory margin is **14,276,326 B**. The four-attachment route without that proof misses the guard by 272,666 B in the same case, so it passes no joint trial. Extra required work, pages or callbacks must be added before use.

Of the four combinations tested, only a qualifying new opening with the proposed eight-row price and extended ordered backing passes all 1,602 initial seat cases. A recurring offer must also fund [future splits and final settlement](m7-admission.md#booking-fragmentation) before issue. With private targets, the old opening, or only the four-row price, each corresponding stress control fails. This is a sizing comparison for a new opening. No live service, device, campaign, full rollback sequence or existing recovery switch has been certified by it. The [confirmed recovery control](m7-resilience.md#reuse-a-paid-result-exactly-once) separately tests stronger permissions with the four-row tariff.

For S39, S102, S105 and S108, repeat the respective controls with real asset manifests, verified attachment assignments and deadlines, signed owner and price tables, every live peer, all legal continuations and genuine OS pressure. Require image and event parity, no extra stalls or late work, valid lifetime proofs and failure before mutation. Repeat S39 at final and S102 and S105 with live owners at S. Preserve S107.Q, repeat S107.S with the live pack and retain the independent life studies and [human campaign requirements](m7-campaign.md#qualification). Keep the affected exit open on missing evidence.
