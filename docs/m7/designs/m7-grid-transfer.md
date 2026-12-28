# Mobile-Low geometry and transfer options

Use the [original admission tests](m7-admission.md#mobile-low) for eligibility, dates and costs. Choose one signed representation and calendar before funding. A missed deadline or failed proof cannot authorize an in-flight fallback. The smaller representation below qualifies **only** for the fixed static grid. The [M6 mobile cook](tools/mesh_census/README.md) supplies a different, broader test. Neither is a projected whole-game saving.

## The 80-slot grid

Keep the original index proof, 80 draws, UV and position transforms, logical decode work, three source pairs and all old readers. Check each of 32,768 vertices per slot in the [byte oracle](tools/test_m7_grid_planes.py). Position XY must equal the raw UV word, position Z and padding must be constant with the expected values and both normal words must be constant independently. The entire surface plane must match its approved carrier. Compare the original six words, two IDs, all affine records, tail bytes and every LOD after reconstruction. Signed slot, generation, scene, epoch, layout, topology and all dependency checks still apply. Never infer equality from a shared name, bounding box or one sampled corner.

**GVP1 storage.** Each of the six slabs has one 262,144 B surface image, a 16,384 B directory and one 32,768 B private tail per slot. For a local offset `i`, write the three constant words at `c = 262144 + 256 × i`. Append the four-byte GVP1 tag, slot, slab, local index, slab count, epoch, generation, revision and vertex count using the [little-endian header](tools/test_m7_grid_planes.py). Zero the rest of each 256 B record and every unused record. Bind byte offsets `(0x80000000 | c, c + 4, 0)`. Validate the tag before masking, check extents and alignment without wrap and prove disjointness from ordinary bases on every reader. Use the per-draw affine parameters separately even when the words agree.

| Physical destination | Bytes |
|---|---:|
| 7 / 6 / 1 slots | 507,904 / 475,136 / 311,296 |
| 18 / 24 / 24 slots | 868,352 / 1,064,960 / 1,064,960 |
| Six slabs | 4,292,608 |
| Original shared narrow indices | 638,976 |
| **Total** | **4,931,584** |

The private-planes route uses 46,776,320 B including those same indices. This cuts the destination by **89.46%**. All 57 mappings together fall from 114,881,024 to 73,036,288 B, a **36.42%** reduction. No stream bytes or UI disappear. Require an already qualified G2 storage reader for *all* sites in the joint key inventory (36 keys, cap 45). The permit in [the price model](tools/m7_grid_transfer.py) is a successful synthetic input. It confers no authority on a runtime reader.

Keep the [early and fixed calendars](m7-admission.md#split-copies-at-the-same-publication-dates). Early uses surface carriers 0, 8, 13, 15, 34, 58 and fixed uses 0, 7, 13, 14, 34, 58. The owning carrier writes the entire unused directory suffix once. Even a fully copied surface stays private until the original slab activation. The packed early and fixed schedules peak at 2,130,176 and 2,277,376 mapped bytes and have 2,272 and 1,754 µs minimum writer margin with the original service rates. Keep 234,881,024 B of asset debit and separately fund 995,840 B of UI on fixed. Early counts that UI in its 235,876,864 B debit.

## Lifecycle costs

Use `python3 -ISB designs/tools/m7_grid_transfer.py` for the raw-source controls. Charge a further four conversion pages and two pages for three lots of 80 × 128 B draw metadata. Include the [thermal trial](m7-thermal-floor.md) only on rows marked hot. That trial includes its source, padded upload, device delta and the top-up for all three pending outputs. Keep 216 local denials out of the eligible 72.

| Conditional route | Peak loading | Guard margin | Settled, all old slots gone | Comfort margin |
|---|---:|---:|---:|---:|
| Early or fixed, original graphics | 1,584,654,618 | 25,958,118 | 1,419,012,378 | 40,919,986 |
| Early hot, one bank | 1,592,895,770 | 17,716,966 | 1,427,253,530 | 32,678,834 |
| Early hot, one bank and new source book | 1,592,912,154 | 17,700,582 | 1,427,269,914 | 32,662,450 |

All three rows fit the guard during loading and meet comfort **only after retirement** (`0/72` comfortable during loading). A later change from one `GVP1` grid to another loads at `1,432,185,114 B`, `27,747,250 B` inside comfort. That case is a model only. It needs the G2 reader at every site and a grid that passes the signed byte checks. On the second row, draining both spare pairs lowers settlement to 1,418,832,154 B. If all 80 old slots remain pinned at the final cut, loading peaks at 1,595,025,690 B and the assumed settlement is unavailable. With the usual releases and three small scratch banks instead, peak loading is 1,607,018,778 B. A release exactly on an allocation or settlement cut still owes the full old backing.

## Shared mapping and byte proof

The [joined replay](tools/m7_grid_admission.py) requires the [sidecar writer](tools/test_m7_grid_source.py) and the [ring proof](tools/test_m7_grid_ring.py) under the **early** calendar. Require independent source authority as described below. Use one 4 MiB mapping, 57 seals and 1,137 writer views. Write each verified W7 portion, then each approved slot in order, then D19. The packed mesh contributes 173 ranges including one coalesced index span, 80 records, 80 tails and six pairs of surface and zero-fill spans. The fresh screen on display 24 occupies **[33,024, 1,028,864)**. The old 1,114,112 B start applies to a different layout. The screen test includes generated D19 glyph masks, booked pins and synthetic SDF, uniform, instance and theme contents. Keep the other mandatory lanes reserved separately. Recheck writer closure and zero-addressable padding, failed later writes, no copy on partial seal, immutable group halves, full readback and the original final remap at 1,899,067 µs.

The guarded writer leaves **2,173 µs** minimum. At 65 µs extra per stream range it leaves 28 µs. At 66 it misses display 1 by 5 µs. Run the independent native W7 comparison too. Requiring the 64 KiB representation to reproduce the exact original digest keeps the full worker reservation, including the uncopied lanes. This option cannot spend reduced physical bytes as more decoded work.

```sh
python3 -ISB designs/tools/m7_grid_admission.py
python3 -ISB designs/tools/m7_grid_admission.py --gather-us 65
python3 -ISB designs/tools/test_m7_grid_source.py --bench
python3 -ISB designs/tools/test_m7_transfer_source.py --codec
python3 -ISB designs/tools/test_m7_gpu_traffic.py --report
```

## Traffic bounds

Treat each distinct external read or write once, on its actual service intervals. The limit is 60,000,000 B per display. For every contiguous window divide the bytes forced wholly inside by its display count and round up. The greatest such value is a necessary peak. For a conservative sensitivity, assign all charges touching one display there, then take the maximum. Never sum these individual maxima. This bounds only the listed terms. Add mandatory and render work once, including all device traffic outside those terms.

| 57 displays, excluding unrelated traffic | Total | Necessary peak | Peak with crossing bursts concentrated |
|---|---:|---:|---:|
| Private planes, raw slots, early | 916,355,520 | 22,317,070 | 22,447,854 |
| Private planes, raw slots, fixed | 916,355,520 | 22,579,214 | 22,709,998 |
| GVP1, raw slots, early | 790,821,312 | 20,744,974 | 20,875,758 |
| GVP1, raw slots, fixed | 790,821,312 | 21,055,502 | 21,186,286 |
| GVP1, sidecars and immutable W7 views, early | 561,185,728 | 14,780,078 | 14,845,614 |
| Same plus one complete sidecar read and decoded payload digest read | 633,537,472 | 18,778,926 | 18,909,710 |

These rows **include** the mandatory 786,432 B at each display in each of fill, copy read and copy write. They also count mesh input, stream cold and authenticated reread, private output where present, staging-source reads, screen input and all three directions of the complete mappings. The sidecar rows include 32 B per slot for ordinal lookup. Keep the extra 16 KiB book read before display zero. Charge each other externally visible read, metadata fetch, proof, cache writeback, alignment waste and additional copy where it occurs. The alternate views require the exact raw grammar, full decoded digest and a live immutable lease covering both stages. They remove the private output write. They still pay the staging read and cannot be treated as an already bound draw buffer.

The first two cases with 52,700,000 B of unrelated traffic per display need 3,920,255,520 B over the window. The next two need 3,794,721,312 B. Both exceed 3,420,000,000 B before any timing constraints. In the last two, even one 2 MiB stream portion with its staging read and three mapping directions forces more than the per-display allowance when the mandatory and unrelated traffic are included. Even the optimistic sidecar row misses by at least 7,480,078 B on one display. Do not infer eligibility from an average or occasional spare displays.

At 39,270,400 B of distinct other traffic, the early GVP1 raw case misses by at least 15,374 B. If the sidecar route receives independent source approval, the same sensitivity leaves 5,883,986 B even at full crossing concentration, or 1,819,890 B with the two extra reads. The [D39 traffic replay](subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md#external-windows) prices the same cold reads and full attachment spills with two optical formats. The independent R11 case reaches 60,142,080 B with a portal write. The fixed 4× thermal profile uses RGBA16F for bloom and the shared atlas, reaching 61,378,560 B before the portal store and 62,888,960 B with it. Both exceed the limit before transfers. The separate 39,270,400 B sensitivity omits both optical terms. Use external counters to demonstrate exactly which terms are independent and their physical dates. These stress inputs are separate scenarios.

### Date the authenticated reread

The [optional calendars](tools/test_m7_grid_shaping.py) keep all 57 early displays, the same GVP1 bytes, source pins, mandatory uploads, D19 at 24, writer order and terminal obligations. Require the same independent byte replay and allocation proofs. Freeze the service bounds, exact external load envelope and one schedule before admission. A changed date or incomplete proof invalidates the quote. No replay can retroactively repair a miss.

Price **176 MiB/s** for the entire cold pass under contention. Include the 1,000 µs setup. Join the first display's mesh and UI before the +23,733 µs handoff. After the cold whole and leaf checks, charge the larger of each new leaf and stored frame at the reread floor. Charge the entire decoded frame at the same simultaneous floor on the other worker. Round up separately, add **20 µs each** and preserve alternating bank ownership. Complete k rereads and k−1 decodes by +33,333 µs. Retain the last bank. Release the next reread and deferred decode only at +33,334 µs. Enforce both dates even with early completion. Count each whole burst in its assigned interval. Require the complete verified output by +48,250 µs before any staging. Add 65 µs on each of 33 source ranges per half. Keep each 1,500 µs setup, submission, fence, remap, reader, release, slab switch and publication. Require measured inclusive service including dispatch and record costs.

| Calendar | Reread and decoder, each | k | Minimum first-display margin | Minimum writer margin | Peak direct / with additional rereads, B |
|---|---:|---:|---:|---:|---:|
| Uniform | 256 MiB/s | 34 | 590 µs | 3,277 µs | 12,930,734 / 15,149,454 |
| Dated | 300 MiB/s | 1 or 38 | 898 µs | 210 µs | 15,042,222 / 19,302,062 |

Uniform verifies at +41,637 µs. Even with free choice of whole leaves the direct peak cannot fall further on this fixed roster. The two loads at 24 and 25 are 10,702,510 + 65,536k and 15,107,758 − 65,536k B. Their larger value is least at 34. At 37 µs added per worker operation the prefix has 12 µs left. At 38 it misses by 22. Separately, 164 µs per range leaves 10 µs before the third submit and 165 misses by 23.

**Dated stress and the `HI0` pacer (`FM-04`).** Charge 52,700,000 B unrelated on displays 3, 15, 18, 21, 30, 33, 36, 39 and 42. Elsewhere charge the 39,270,400 B color-spill case and add a distinct 6,041,600 B prefilter read on 1, 7, 10, 13, 25, 28 and 46. Set k to 1 for each period beginning on a 52.7 MB date and 38 for the other seven periods. Verification ends at +48,068 and +39,595 µs respectively. A zero-leaf prefix misses verification by 47 µs. With the extra sidecar and digest rereads, at least one leaf on display 3 forces 59,780,398 B. The schedule attains it. Uniform misses 9 direct dates and 16 with both extra reads. Dated misses none on this particular envelope, peaking at 59,649,326 / 59,780,398 B. Keep the uniform **52.7 MB denial** as the unoptimized baseline (where Uniform misses 48 and Dated 39). **`FM-04` and the `HI0` pacer.** Memoryless `4×` MSAA TBDR cuts render-target writes from `52.7` to `14.7–19.8 MB/fr`. That is not the upload allowance. The complete device uses `49,837,144 B` on a frame that refreshes a portal and leaves `10,162,856 B` ([D39](subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md#external-windows)). The pacer meters each display with the [allowance formula and single `6 MiB` ring](m7-admission.md#split-copies-at-the-same-publication-dates) of the admission page and reuses the ring through non-blocking `map_async`. `HI0` saturation may be avoidable without the `105`-date calendar (`5,024 B` of slack). This needs a pacer replay first.

Budget one 16 KiB page within the W7 20-page inventory. Its original 307,712 B leave 19,968 B. Fit 16 × 256 B period and 57 × 128 B display records plus schedule and metadata into the new page. Reject a competing claim. An additional external read and write of the whole page **every display** raises the dated peaks to 59,682,094 / 59,813,166 B. Charge other traffic separately. The Python objects and reference images are offline evidence only. Run `python3 -ISB designs/tools/test_m7_grid_shaping.py` and repeat with `--report`. Device service, overlap, counter attribution and authority remain open.

**No raw GPU binding credit.** The [M6 source](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_assets/src/server/source.rs#L24-L40) returns owned host bytes. [M6 renderer writes](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_render/src/buffer.rs#L125-L185) copy bytes into a mapped buffer or through a staging belt. At the pinned wgpu-core 30.0.2 revision a mapped-at-creation buffer without MAP_WRITE uses an internal staging allocation. W7's 14 B headers interrupt the payload and leave 33 of 65 source offsets two bytes off word alignment. The source releases at +99,500 µs, before publication at +100,000. A permanent GPU binding would need independent destination and lifetime proof.

## Existing lead time for an unissued transition

**No boot or launch credit.** The [lead-time test](tools/test_m7_grid_lead.py) first rejects the original raw GVP1 schedule with 52,700,000 B unrelated on every display. Its service lower bound exceeds HI0 by **13,444,974 B**. Changing an issued origin is forbidden. The separate experiment needs 48 **already available** lower-traffic displays before the same 57 live displays. No such window or authority is established. Never insert a wait.

Before any work require the signed roster through slot 79, early source and slab rights, stable dependencies, independent mandatory service, three source pairs and an already funded private 64 MiB destination. Keep the old readers. At 30 Hz the earlier clock starts at zero and live zero is 1,600,000 µs. Preserve each +80,000 submit, +90,000 fence, +95,000 remap, +99,000 last reader, +99,500 source release and +100,000 ordered commit **to the private generation**. Only expose that group's same 4 MiB range at its original live cut, 1.6 s after commit. Reject any contract requiring a live publication at private commit, a fixed physical origin or continued source use. Keep every original live slab switch. On invalidation expose no further ranges, preserve valid bindings and charge all interrupted work through actual teardown.

Read all 80 raw 2 MiB slots. Finish 62 during the lead, then nine noncarrier pairs on live 0–8. D19 stays live 24. Charge one extra 32 KiB book, a 1,598 µs check and 32,768 B read on date zero, then 196 µs and 65,536 B book traffic on **each** date including zero. Require 176 MiB/s cold, 256 MiB/s per worker with 20 µs extra per operation. Keep both complete W7 passes, output writes, staging reads, fills and copies. Finish 30 rereads and 29 output writes on each first date and resume at +33,334 µs. The first margin is only **52 µs**. Require verification at +42,697 µs and reserve subsection rounding and the non-emitting index check. Minimum writer margin is **5,226 µs**. Treat the whole-slot 5,325 µs figure only as an optimistic control.

With 39,270,400 / 52,700,000 B unrelated, peaks are **56,921,070 / 59,517,280 B**. The 105 dates charge 910,981,568 B before unrelated traffic. Include the actual D19 store/load breaks once. If both full 1280×590 RGBA8 breaks are additional, live 24 rises from 59,108,192 to **71,191,392 B** and fails.

Hold all 80 old slots through 3.5 s. One hot floor bank costs **1,595,058,458 B** at peak, three cost 1,609,181,466 B. All 72 eligible controls fit, none meets comfort. Reuse the single decoded 4 MiB output after private commit. If it must stay live through visibility, 15 more outputs take the one-bank peak to 1,657,973,018 B. An independent second destination takes it to 1,662,167,322 B. Both fail the guard. Run `python3 -ISB designs/tools/test_m7_grid_lead.py` and repeat with `--report`. These are synthetic byte, calendar and pressure controls.

### Join the screen to the approved reader

Run `python3 -ISB designs/tools/m7_grid_admission.py --transition` to price this unissued control with [D19 strip masks](tools/test_m7_ui_strips.py). A further variant must authorize its own screen bytes. The earlier ring hash remains a separate input control. This mapping starts at **0** on date **72** (live 24), instead of 33,024 on live 24 of the original early calendar. Its writer completes at 2,403,551 µs including the ledger. Keep 995,840 B of source and mapping and all four attributed directions. The 32 KiB book holds 30,080 B of records including a 512 B choice record. Store the authorized screen digest, reader revision, preconditions and validation on that lease. Pay for revalidation and any additional reads under contention.

When every packed 24 × 24 mask can be reconstructed from two complete, interned strips, keep the original 512 KiB atlas. The [M5 diagnostic](tools/metal/ui_strips.m) compared all 4,688,640 nibble taps per arm and the entire final atlas for each of two inputs. One uses 96,240 of 192,096 dictionary bytes. The other fills all of them. Forty-eight extra bytes in that control are enough for refusal. Issue three ordered draws in one pass, then restore the original final atlas before any subsequent reader. Never spend a saving on an unqualified dense screen or remove a mandatory initial load or final store. A second external source read alone raises this UI date to 60,104,032 B. A second external mesh read on live 0–8 raises the peak there to 63,711,584 B.

The trial replaces **five** programs in a fresh boot, including four early and four cold VX keys. The 16 directly selected sites share programs with other roles, so repeat all **65** affected captures and the complete 296-site joint qualification. On the pre-consolidation recipes a symbolic one-for-one replacement still counts 45, and keeping all old variants alongside would require 50. Recount on the 36-key union. No receipt transfers from the original build. Verify every new module, key, seed, binding, aperture, texture usage and launch deadline. Include any assembly, validation, metadata, transfer or camera traffic above these figures. The one-bank loading guard has 15,554,278 B left and peak live external slack is 482,720 B. This establishes conditional limits only.

### Admit dense screens without changing the strip reader

The [mixed-width cook](tools/test_m7_ui_strips.py) first tries the original plan. A distinct 2,000-mask fixture fails every single width but uses **192,000 B** when 1,000 masks split after 2 packed bytes per row and 1,000 after 10. Each row has 12 bytes for 24 four-bit pixels. The same M5 shader passed 4,688,640 taps and final atlas equality. The 1,998-left-strip refusal remains. Even with different cut positions, the 8,006 distinct packed byte columns of this input require at least 8,006 × 24 = 192,144 B in the same whole-strip format. A failed search is sufficient to decline, never a proof of mathematical impossibility by itself. The mixed cook costs 83.717 ms and 1,911,988 B of traced Python peak versus 4.674 ms and 643,780 B for fixed rejection. Run it offline and approve the new bytes before use.

On the separate 105-date calendar, preassign the 512 B choice record as a 256 B header and four 64 B actor records. Keep all records live. Four [record read and write pairs](tools/test_m7_ui_strips_receipts.py) add 4,096 B on date 72, reaching **59,112,288 B**. One more full source read fails at 60,108,128 B. Two additional breaks fail at 71,195,488 B. Each actor needs its own 20 µs slot, including transfer. A refusal after the remap cannot publish the new reader.

The [compact control](tools/test_m7_ui_compact.py) handles two authenticated reads for these three screens only. Check and omit the known 191,808 zero bytes and 192 alignment bytes of `0xfe`. Reconstruct those exact values in the private ring. Validate both the stored and reconstructed digests from the producing blocks. Authorize this different source independently. Keep the full destination, active leases and all existing receipts.

| Extra pressure on date 72 | External bytes |
|---|---:|
| Two rounded reads of 803,840 B | 1,638,400 |
| Constant source and three rounded staging legs | 3,194,880 |
| Working page read and write, actor receipts, original book traffic | 102,400 |
| Three mandatory transfers and other traffic | 55,059,296 |
| **Total** | **59,994,976** |

Only **5,024 B** remain. One more 16 KiB transfer fails. Across 105 dates charge 911,868,352 B before unrelated traffic. One and three hot banks peak at 1,595,074,842 and 1,609,197,850 B respectively. The writer completes at 2,417,547 µs with 7,393 µs left after pre-submit checks. The last receipt leaves 913 µs. Keep the separate writer appointments, reader timing and overlay budget. For example, if both copy directions of 803,008 B, 86,624 B of other fetches and 192,096 B of dictionary reads all cross memory within 60 µs, demand is 31.412 GB/s before blending. Any additional 278,720 B of reads outside the quoted background also breaks the byte cap. Measure residency, queue timing and visual equivalence together. The original schedules gain no new rights.

### Direct mapping for a separately approved screen

The [version 3 control](tools/test_m7_ui_direct.py) authenticates both source reads and maps the 803,840 B range directly. Move only the post-gap copy offsets by −192,000 B. Keep the original 995,840 B decode debit, the 4 MiB reservation, the atlas, the four checks and every shader obligation. No reader may sample missing padding. Keep all 803,008 bytes of actual GPU copies, including the final refill. The eventual atlas alone cannot represent even the first mask on any of the three screens.

This removes 737,280 B of external demand on date 72, bringing it to **59,257,696 B**. With the additional 278,720 B cold fetch, that date reaches 59,536,416 B. A further 6,041,600 B initial load and final store would still fail. With the original background the peak elsewhere is 59,517,280 B and the sum before unrelated work is 911,131,072 B. Require separate writer rights at 2,416,088 µs. Pre-submit and post-remap slack are 8,852 and 913 µs. Holding every other charged rate constant, a 119,277,811 B/s source is the lower bound for the two reads. A different appointment requires fresh approval. The 60 µs HUD window and backing limits remain unchanged.

### Pay for first use of all five buffers

Run `python3 -ISB designs/tools/test_m7_transfer_cold.py --report` for a fresh, separately approved version 3 schedule. The [cold control](tools/test_m7_transfer_cold.py) retains all 48 lead and 57 live displays, 62 early and 18 live slots, every visibility change and the copied HUD. It presumes independent service under contention. The [warm version 4 trial](m7-thermal-floor.md#reuse-the-mapped-ui-records) has a different lease and initialization requirement.

Before issuing anything move one slot of capacity from date 0 to 10. Keep raw slots in ascending order. On the first W7 input read 21 leaves again and decode 20 before stopping at +30,896 µs. Resume at +33,334 and finish verification by +45,082. Keep 30 on the other inputs. Use serial polls for the mapped asset ring and the required buffers. At a modeled 2 ms per initial map and 512 MiB/s for clearing, charge the full 4 MiB ring on date 0 plus 786,432, 655,360 and 655,360 B of distinct mandatory backing on dates 0–2. Retain all 6 MiB. Do not assume concurrent callback delivery inside one poll.

Including 65 µs per gather, the prefix, mandatory and writer margins are at least 1,650, 1,646 and 3,000 µs. The 72,844,288 mapped bytes peak at 2,408,448 on date 10. Charge the full 235,876,864 B of decoded work. Total traffic before unrelated work is 918,033,440 B. Including unrelated work, the lead peaks at **58,643,726 B** on date 1. Live peaks at **59,868,608 B** on date 72 with an entire 610,912 B cold draw read. Only **131,392 B** remain. Price 36.9488 GB/s before blending if both copy directions and all those reads reach memory in the HUD’s 60 µs.

The original cold date 0 would reach 61,901,806 B and miss by 3,938 µs. Clearing all five in one upfront poll on the shifted schedule would miss both the asset and mandatory deadlines. A further source read for every mandatory byte exceeds the live ceiling by 655,040 B. Preserve these refusals and measure actual combined service and traffic before selecting a plan.

### Pay for the mandatory source on every display

```sh
python3 -ISB designs/tools/test_m7_transfer_sources.py --report
python3 -ISB designs/tools/test_m7_ui_sealed.py
```

**New authorization before issue.** The [combined control](tools/test_m7_transfer_sources.py) keeps the 48 lead and 57 live dates, every publication, original raw slot, mandatory upload and final screen. Charge the immutable 786,432 B input on each of the 105 displays, in addition to the existing transfers. Use the following three changes together.

1. On the same 4 MiB object, map exactly the first 3 MiB for the opening work. Extend after display 2's fence and finish clearing the last MiB by 93,954 µs. Retain the full backing throughout. A whole upfront clear misses by 887,822 B. The separate poll owner and concurrent service are necessary. Serial work on display 2 finishes 699 µs too late.
2. With the [D14 range proof](subsystems/02-rendering-and-world/m7-d14-dense-worlds-crowds-life.md), authenticate six complete leaves (64 wide rows or 393,216 B) for each even slot from 62 through 78. Start four on date 0 and five on date 24. Emit no indices there. Pay for the suffix on dates 48–56 and the original decoded debit at completion. Keep nine 256 B checkpoints. A missing checkpoint, unavailable prefix or changed source requires a new proof. Retaining the original timing and paying the full raw range on a live mesh date would exceed the cap by 303,712 B.
3. Require the [same screen source](tools/test_m7_ui_sealed.py) by 2,373,478 µs, which is 26,522 µs earlier than the previous guarantee. Hold it immutable through publication. Verify all 819,200 padded bytes on dates 71 and 72 and the 803,840 B mapped range independently. Keep the full cold screen fetch. Charge one 16 KiB working page and a full read and write of that page on each date. Require all date 71 users to retire before reusing it on date 72. The 128 B screen checkpoint brings occupied ledger space to 32,512 of 32,768 B. Checkpoint reads and writes share the already charged full ledger pair. Preserve the two separate service slots.

| Quantity | Result under the stated service assumptions |
|---|---:|
| Lead peak including unrelated work | 59,839,246 B |
| Mesh peak including unrelated work | 59,910,496 B |
| Screens on 71 and 72 including unrelated work | 56,763,232 / 59,835,840 B |
| Total over 105 dates before unrelated work | 1,000,641,568 B |
| Exact mapped bytes / original decoded debit / work including early checks | 72,844,288 / 235,876,864 / 240,235,008 B |
| Loading peak, one or three hot banks | 1,595,861,274 / 1,609,984,282 B |

This is a conditional traffic fit with **89,504 B** remaining at the peak. The minimum prefix, mandatory, writer and extension margins are 1,650, 1,437, 2,364 and 1,046 µs. Charge another full ledger read and write on the 13 checkpoint dates and the sum reaches 1,001,493,536 B, with only 23,968 B left at peak. At three hot banks and one mandatory source the guard has 628,454 B remaining. Three independent backed mandatory sources exceed it by 944,410 B in the limiting placements. **Admit at most two hot `1×` banks with three mandatory sources.** That leaves 6,117,094 B. Three banks stay as the refusing control. The shipping policy holds none. Require release evidence or reprice. Keep the old refusal for insufficient lead, absent authority or a changed reader. No boot, launch, issued-work or device credit follows. Include real HI0 assembly, producer service, mapped range granularity, overheads and every other live owner in the device test.

**Why the six-leaf cut stays.** The [bounded search](tools/test_m7_transfer_sources.py) keeps 62 early slots, a serial raw checker, the full debit on each resumed slot and 64 KiB authentication units. Only dates 0 and 24 have capacity, 32 leaves each. Eight leaves per live pair need 72. Seven would reduce the mesh peak to 59,844,960 B, with a split inside a row and ten checkpoints. Even allowing free fragment reconciliation and no map waits, the earliest first writer is ready at 24,870 µs. The additional 196 µs ledger pair misses submission at 25,000 µs by 66 µs. Keep the six-leaf schedule when that serialized stress is required. These restrictions do not prove a bound for other pricing models or service orders.

The three-bank memory limit allows 38 extra 16 KiB pages beyond the first immutable input and leaves 5,862 B. At 39 pages, four of 72 previously eligible placements fail. Two more independently backed sources need 96 pages, so three banks cannot hold them. Changing their identity, presentation or lifetime to conceal that difference is invalid. Compare two versus three actual live sources and verify release with the last reader.

### Reserve the ledger inside the W7 source budget

The [separate reservation trial](tools/test_m7_transfer_reservation.py) keeps all three 786,432 B sources backed through 3.5 s. Only the original source supplies the mandatory upload on each date. Hold at most two hot banks, all 80 old slots, the 1 MiB incremental allowance and the entire 10 MiB [W7 window](m7-resilience.md#pay-for-a-bounded-transfer). Before issue reserve two of the 320 W7 source pages for a private writable host ledger. This replaces the separate allocation. It requires authority to partition that budget and evidence of disjoint physical storage for the full interval.

| Within the paid 5 MiB W7 source budget | 16 KiB page range | Pages |
|---|---:|---:|
| All descriptors, leaf proofs and receipts | [0, 20) | 20 |
| Immutable source mapping, through each terminal release | [20, 277) | 257 |
| Other retained regions, alignment, cache and readahead combined | [277, 318) | 41 |
| Writable ledger, independent of every mapping | [318, 320) | 2 |

Round each concurrent owner up independently, including any leading offset. The 256 B part header, 65 × 14 B frame headers and 4 MiB payload span 4,195,470 B. The final 15,218 B belong to the mapping. A second full mapping exceeds the source budget by 3,538,944 B. Forty pages of cache and one retained byte fit. A second separately backed byte fails. Never write into the mapped source or count freed mapping pages a second time. The 257-page reservation persists while each of the 16 mappings needs its own identity, pin and terminal release. Recheck all of them with the ledger charged as retained storage.

The ledger's final 256 B hold the WR01 authorization with epoch, generation, interval and seven owner ranges, including the three sources billed outside W7. This fills the entire 32,768 B. Compare the reservation to the live allocation inventory on all 105 dates and prove continuity between them. A competing claim, changed permission, early release or missing receipt invalidates the trial.

**D19 backing outside W7.** The quote adds one working page. The first pass closes at 2,382,153 µs and the second opens at 2,400,000 µs. Prove the last scratch access has retired before reuse or charge another page. The [compact screen](tools/test_m7_ui_compact.py) assumes an existing reservation for its 819,200 B immutable source. Prove it covers the pin from 2,373,478 through 2,432,420 µs. Both padded reads are in the traffic total. The last row below charges a separate page-aligned source for the full 3.5 s without changing either read. Its 50 pages are full. A one-byte leading offset requires a 51st page.

| With three sources and two banks | Loading peak | Guard margin | Fits out of 72 |
|---|---:|---:|---:|
| Separate ledger | 1,604,495,642 B | 6,117,094 B | 72 |
| Ledger reserved inside W7 | 1,604,462,874 B | 6,149,862 B | 72 |
| Same reservation plus one independent page | 1,604,479,258 B | 6,133,478 B | 72 |
| Same reservation plus an independent D19 source | 1,605,282,074 B | 5,330,662 B | 72 |

A third bank is the refusing control. The same four rows then peak at 1,611,557,146 / 1,611,524,378 / 1,611,540,762 / 1,612,343,578 B, exceed the guard by 944,410 / 911,642 / 928,026 / 1,730,842 B and fit 68 / 68 / 68 / 66 placements.

No eligible case meets comfort. All 216 local denials remain. With the ledger inside W7, 375 further independent pages fit and leave 5,862 B. One more leaves only 68 fits. Preserve the 1,598 µs opening, 196 µs per date, the entire ledger read and write and all earlier service checks. The six-leaf replay retains both byte digests, 1,000,641,568 B before unrelated work and the 59,910,496 B peak. A second mandatory source read on that peak date reaches 60,696,928 B and fails. Measure all authorization work, physical ownership, service and traffic together before use.

```sh
python3 -ISB designs/tools/test_m7_transfer_reservation.py
python3 -ISB designs/tools/test_m7_transfer_reservation.py --report
```

### Reuse the serial conversion slab for the screen

**WC01 is a separate pre-issue trial.** The [workspace replay](tools/test_m7_transfer_slab.py) retains the WR01 inventory, all three mandatory sources, at most two hot banks, the 819,200 B prefunded D19 input and all 80 old slots. It requires one serial raw converter, a new first writer appointment and exclusive host ownership through 3.5 s. The [original geometry charge](tools/test_m7_geometry_capacity.py) already includes a 64 KiB conversion slab and a separate 64 KiB routing allocation. Use that slab for the entire conversion. Omit the four additional GVP1 work pages only on this route. Keep both draw metadata pages.

* In the first three pages reserve 29,952 B of grid templates, 6,144 B each for a loaded and expected row, 3,072 B for narrowing and 3,840 B for state. Check every wide row and emit only slot zero directly into the unpublished mapping. In page four reserve four 4 KiB regions for the plane or tail block, samples and header, zeros and remaining workspace. Prove the native hash state, alignment, stack and spill fit alongside all existing worker charges. The Python objects and independent readbacks are offline checks.
* Keep the first 61,440 B of routing metadata for three generations of 80 × 256 B. Place a 256 B approval and five 256 B receipts in the tail, leaving 2,560 B. Require independent authority for both CPU ranges and uninterrupted ownership. Keep the full 32 KiB WR01 ledger separate. Validate the lease, epoch, generation, observed intervals, writer closure, worker and callback retirement and each prior receipt before reuse. A remap alone gives no authority to overwrite scratch.
* Require both the last mesh remap and independent retirement of all converter views by 1,899,067 µs. Clear and verify page four on date 57 and hold it exclusively for D19. Close the first screen scratch operation and seal its checkpoint outside the slab at 2,382,153 µs. Clear and verify the page again before the second use at 2,400,000 µs. Keep the immutable input and the four original reader events through 2,432,420 µs. Reject a captured view, missing receipt, tied handoff or changed source.

Freeze and validate the producer's closure record in the reserved routing tail before each scrub starts, at 1,911,007 and 2,382,154 µs respectively. Flush it with the scrub receipt in one routing page write, finishing at 1,912,899 and 2,383,801 µs. Require that flush before the next screen use. Price any separate external write or extra service if closure cannot fit these appointments. A failed or overlapping claim invalidates both the active operation and further use of that attempt.

| Date | Additional work, including one routing page read and write per row | Extra traffic | Total with unrelated traffic |
|---|---|---:|---:|
| 0 | Separate setup and two template pages after the original book open | 65,536 B | 59,904,782 B |
| 57 | Setup, full ledger pair, scrub and verification, log mesh closure and handoff | 131,072 B | 56,042,336 B |
| 71 | Read approval on the idle mesh worker before the pin, then scrub, verify and log both events after checkpoint close | 65,536 B | 56,828,768 B |
| 72 | Read before mapping and log completion after publication in the existing invocation | 32,768 B | 59,868,608 B |

Require 320 MiB/s inclusive under contention, 49 µs per routing or scratch page operation and 1,500 µs per added setup. Date 71 pays two setups and needs the first to overlap mandatory service. The first slot moves 1,696 µs later, leaving **1,304 µs** before submission, down from a minimum 2,364 µs. Handoff logging finishes at 1,912,899 µs. The screen approval finishes at 2,368,216 µs and the second scrub receipt at 2,383,801 µs. The mapped screen is ready at 2,415,692 µs with 396 µs left. Its final receipt at 2,432,469 µs leaves 864 µs. An extra setup inside either remaining screen interval fails.

Across 105 dates traffic before unrelated work increases by 294,912 B to **1,000,936,480 B**. The peak remains 59,910,496 B. Adding the earlier 13 ledger pairs gives 1,001,788,448 B and a 59,976,032 B peak. Two further page transfers there fail. Even without the extra ledger traffic, one additional external read and write of the 64 KiB slab at peak reaches 60,041,568 B. Require real counters for all scratch, template, cache, dispatch and proof traffic.

The five-page reduction brings loading to **1,604,380,954 B** with two hot banks, leaving **6,231,782 B**. All 72 eligible placements fit, none meets comfort and 216 local denials remain. An independently backed D19 input held throughout reaches 1,605,200,154 B and leaves 5,412,582 B, again with 72 fits. A third bank refuses both: 1,611,442,458 B is 829,722 B over with 68 fits, and 1,612,261,658 B is 1,648,922 B over with 66. Never use this saving for an issued calendar or a second converter.

```sh
python3 -ISB designs/tools/test_m7_transfer_slab.py
python3 -ISB designs/tools/test_m7_transfer_slab.py --report
```

### Load the screen after the final W7 release

**WD01 removes the prefunded D19 input assumption on one new, unissued calendar.** The [file replay](tools/test_m7_transfer_screen.py) requires the approved compact screen on disk, a cold read on date 60 and permission to reassign part of the W7 source budget. Reissue the allocation inventory as WR02 and the work approval as WC02 before any work. WR01 and WC01 themselves still forbid that change. Preserve every WC01 appointment, all 105 mandatory uploads, three independent mandatory sources, at most two hot banks, all 80 old slots and the full 10 MiB window.

Before issue obtain the expected path and file metadata from the trusted cook. The WD01 approval binds the padded screen digest, device, inode, exact size, nanosecond modification and status-change times and absolute path in one SHA-256 field. Check the presented path and metadata against the approval before opening the file. Recheck the identity on the open handle before and after the read and on the path after close. A replacement with identical bytes and a fresh label needs a new approval and receipt chain.

1. Require terminal evidence for **each** of the 16 source maps, including I/O, worker, last reader, cache and readahead, unmap and release. The final release is at 1,599,500 µs, before private commit at 1,600,000 µs. Wait for the mesh drain and the page handoff receipt at 1,912,899 µs. On date 58 audit the full 20-page W7 inventory. The private destination stays funded through the later visibility changes.
2. From date 59 split the former 257-page reservation into **distinct** 16 KiB page ranges. Charge [20, 70) for file cache, [70, 120) for the private host copy, [120, 121) for file metadata and [121, 122) for scratch. Hold [122, 277) unavailable. Keep the original 41 pages for all other retained regions and cache, the two ledger pages and every descriptor. Prove continuous ownership across the 105 inventory samples. No source, host or cache credit returns to the process, even after retirement.
3. Charge two 819,200 B clears on date 59. The OS clears its own cache pages and fills them on date 60. The application has no write permission there. It clears the separate host allocation and requires a single complete read into that backing on 60. Close the writer and file, including pending callbacks, before the independent SHA-256 check on 61. Hold those exact immutable bytes for the padded reads on 71 and 72, the 803,840 B private mapping and all four reader events through 2,432,420 µs. Keep the WC02 closure at 2,432,469 µs and audit the final drain on date 74. Keep all reservations through 3.5 s.

| Date | Added operation | Extra traffic | Total with unrelated traffic | Finish in µs | Margin before mandatory submit in µs |
|---|---|---:|---:|---:|---:|
| 58 | Read descriptors and check all 16 release records | 425,984 B | 56,337,248 B | 1,945,432 | 9,902 |
| 59 | Reserve and initialize cache and private backing | 1,802,240 B | 57,713,504 B | 1,982,548 | 6,119 |
| 60 | Cold cache fill, cache read and host write | 2,621,440 B | 58,532,704 B | 2,020,580 | 1,420 |
| 61 | Read and authenticate all padded host bytes | 983,040 B | 56,894,304 B | 2,046,773 | 8,561 |
| 74 | Check screen retirement and outstanding callbacks | 163,840 B | 56,075,104 B | 2,477,664 | 11,003 |

Each invocation starts after mandatory close and pays 1,500 µs setup, a separate 2,000 µs completion poll, another full ledger pair and a routing page pair. After the audit also pay a read and write of each metadata and scratch page. Require 176 MiB/s cold and 320 MiB/s for each host leg. Add 20 µs per source retirement and per 64 KiB input unit. One further setup on 60 fails by 80 µs. The file plus two 64 KiB pending units totals 950,272 B against the strict 1 MiB backlog limit. The routing tail holds a new 256 B approval and five chained 256 B receipts alongside the prior records, using 64,512 of 65,536 B. A missing or stale receipt, changed file, escaped writer or failed call stops the attempt. Allow no further issue, retry or stale publication. Preserve existing valid bindings and charge interrupted work through actual teardown.

Traffic rises by **5,996,544 B** to **1,006,933,024 B** before unrelated work. The peak stays at 59,910,496 B. With 13 more ledger pairs the total is 1,007,784,992 B and the peak remains 59,976,032 B. Loading stays at **1,604,380,954 B** with **6,231,782 B** of guard margin for two hot banks. All 72 eligible placements fit, none meets comfort and 216 local denials remain. Holding the independent screen input throughout still reaches 1,605,200,154 B and leaves 5,412,582 B with 72 fits. A third bank refuses both cases.

The test cooks and closes a read-only file offline and checks the resulting ring, split slots and final atlas. It compares a complete synthetic trace. A live implementation must issue each receipt only after the corresponding work finishes. Claim each operation atomically and recheck ownership after I/O and writer callbacks, before sealing and at publication. Recheck both claims immediately after each of the first three reader receipts. A duplicate request during a read or writer callback invalidates the attempt even if the interrupted operation later succeeds. Stop before any further receipt, draw or publication. The date 74 audit grants no earlier publication rights. The replay cannot establish a cold OS cache, immutable package authority, native page ownership or device service. Require evidence of no early cached copy, both preclears, aligned extents, real I/O and metadata costs, callback completion and all other traffic under contention. A one-byte offset costs a 51st page. Any extra physical claim or later clear needs its own quote.

```sh
python3 -ISB designs/tools/test_m7_transfer_screen.py
python3 -ISB designs/tools/test_m7_transfer_screen.py --report
```

### Share grid surfaces across immutable buffers

**WG01 is a new offer for the signed 80-slot grid.** Keep [WD01](#load-the-screen-after-the-final-w7-release) intact. Before issue approve the same 105 dates, three separately backed mandatory sources, at most two hot banks, all 80 old slots, the compact screen and one of the physical partitions below. Rebind the grants to the new addresses, extents, reader proof, closure receipts, first writer time and descriptor source. The two partitions can have identical logical calendars. The calendar cannot identify a physical allocation. Before any live use bind the full grant, physical quote, ledger pressure, descriptor source and downstream receipts to one unique issue. Reject any attempt to amend an issued plan. The [placement replay](tools/test_m7_grid_coalesced.py) is synthetic. Keep the original allocation if evidence for every reader or the entire calendar is missing.

Keep the six logical slabs A–F with 7, 6, 1, 18, 24 and 24 slots. Keep every directory page, 32,768 B tail and the 638,976 B narrow index list. Co-locate slabs with one **identical** 262,144 B surface at offset zero per G2 object. Set `c = directory + 256 × local` in that object and bind `(0x80000000 | c, c + 4, 0)`. Prove the owner, slot, original slab, transforms and generation independently. Require one compatible G2 binding and the same tagged code at all consumers. Price any extra bind, command, barrier, descriptor, residency or initialization cost before use. No new shader key is assumed.

| Partition | Object bytes | Directory offsets within the two objects | Second allocation at µs | Final remaps at µs |
|---|---|---|---:|---|
| A–C and D–F | 770,048 and 2,473,984 | 262,144 / 507,904 / 720,896 and 262,144 / 868,352 / 1,671,168 | 366,667 | 365,734 and 1,899,067 |
| A–E and F | 2,179,072 and 1,064,960 | 262,144 / 507,904 / 720,896 / 770,048 / 1,376,256 and 262,144 | 1,433,334 | 1,432,400 and 1,899,067 |

Allocate the first object and narrow list in full at time zero. The list finishes remapping at 32,400 µs. Allocate each later object in full at its stated start. Preserve all raw and staged proofs, 173 staged ranges, 72,844,288 mapped B and the 235,876,864 B decoded debit. Omit four redundant surface copies only to the destination. Verify exact disjoint coverage by the other 169 copies, including padding. Reconstruct all six images, follow all 80 relocated bases and match the original ordered slot and screen outputs. Treat readback as offline verification. Retain the original traffic charges for omitted copies. Require separately measured initialization behavior. For example a separate external clear of the first 770,048 B on the resident route would take date zero to 60,691,214 B even without clearing the narrow list.

**Use complete writer retirement.** Keep the original six switch instants, in µs, at 1,765,734 / 1,932,400 / 1,965,734 / 2,432,400 / 3,032,400 / 3,499,067. One immutable object would finish 133,333 µs after the first switch. No new writer may follow the first reader. Hold the entire allocation through its last dependent reader, including failed work and ownership transfer beyond the quoted interval.

The remaining 1,024 B of routing space pays for a 256 B approval starting at byte 64,512 followed by three chained 256 B receipts. Keep the descriptor independent of later observations. Pay for setup, completion poll, a full ledger read and write, a routing page read and write, and 20 µs of verification per closure. Each costs 98,304 B and 3,814 µs. No spare routing byte remains. Validate the actual last writer and chain before allowing each switch. A missing, late, stale or crossed record stops publication.

| Closure | Date | Start → end, µs | Spare µs | Traffic including unrelated work |
|---|---:|---:|---:|---:|
| Narrow index | 3 | 115,822 → 119,636 | 4,097 | 55,025,902 B |
| First object | 45 | 1,516,329 → 1,520,143 | 3,590 | 55,843,054 B |
| Second object | 57 | 1,912,899 → 1,916,713 | 5,287 | 56,140,640 B |

**Choose the descriptor source up front.** In the existing opening dispatch pay 49 µs for each 16 KiB routing operation. A fresh write and read shifts the first writer to 15,580–23,598 µs, ready by 23,794. A single read is eligible only with a prior immutable reservation containing the exact approved bytes throughout the interval. In that case charge its provisioning to the earlier owner and shift the first writer to 15,531–23,549 µs, ready by 23,745. Keep that range immutable even when adjacent receipts change. A separate 1,500 µs setup exceeds both windows. No other writer moves.

| Descriptor | Total B before unrelated | Peak B including unrelated | Total B with 13 extra ledger pairs before unrelated | Peak B with extra pairs including unrelated |
|---|---:|---:|---:|---:|
| Write and read | 1,007,260,704 | 59,937,550 | 1,008,112,672 | 60,003,086 |
| Already resident, read once | 1,007,244,320 | 59,921,166 | 1,008,096,288 | 59,986,702 |

In the extra ledger sensitivity only the resident offer fits traffic, leaving **13,298 B**. Another page fails by 3,086 B. With a serialized 196 µs pair on each of the 13 checkpoint dates, the remaining service margins on the resident route are 1,059 µs on date 0, 2,168 µs on 24, 8,982 µs each on 48–56, 4,670 µs on 71 and 200 µs on 72. Keep all original screen and worker checks. Require physical proof of compatible writes, all effective bandwidth and every overlapping appointment. Do not award a lower sustained power or temperature from a smaller buffer.

**Allocation result.** The new destinations total **3,883,008 B**, down 1,048,576 B from GVP1 (21.26%) or 91.70% below the private planes. With two hot banks the first cuts peak at 1,600,858,394 and 1,602,267,418 B respectively. Both reach **1,603,332,378 B** at full allocation, leaving **7,280,358 B** below the 1,610,612,736 B guard. That is only 0.065% off the WD01 process peak. Also holding an independent 819,200 B screen throughout gives **1,604,151,578 B** and **6,461,158 B** margin. Both cases admit the same 72 locally eligible placements, none meets comfort and the other 216 remain refused. With a third bank the first cuts peak at 1,607,919,898 and 1,609,328,922 B. Full allocation then reaches 1,610,393,882 B and leaves 218,854 B, and the independent screen takes it to 1,611,213,082 B, 600,346 B over with 68 fits. The independent screen is an additional allocation, with no second transfer or publication rights.

| Independent rounding of the two objects and index only | Smallest total B | A–C and D–F guard margin with extra screen, two banks | A–E and F guard margin with extra screen, two banks |
|---|---:|---:|---:|
| 16 KiB | 3,883,008 | 6,461,158 B | 6,461,158 B |
| 64 KiB | 3,932,160 | 6,412,006 B | 6,346,470 B |
| 128 KiB | 3,932,160 | 6,412,006 B | 6,280,934 B |
| 256 KiB | 4,194,304 | 6,149,862 B | 5,887,718 B |
| 512 KiB | 4,718,592 | 5,625,574 B | 5,101,286 B |

Prefer **A–C and D–F** if both plans qualify. The [partition check](tools/test_m7_grid_partition.py) enumerates all 203 ways to group six whole slabs. Only 151 avoid a write at or after first use. Of those, 16 have two objects. With two hot banks all 16 fit the guard with the extra screen at every granule in the table. At 256 KiB, rounding the screen itself adds 229,376 B and still leaves 5,920,486 B. With at least two surfaces the G2 objects require at least 3,244,032 B. Rounding their combined minimum up, then adding the independently rounded 638,976 B index, gives a lower bound attained by A–C and D–F in every table row. These bounds hold only for this immutable layout, unchanged directories, separate index allocation, a single G2 object per draw and the specified switch dates. Other assignments have no approval, closure or timing credit. A platform that rounds other allocations too needs a complete new quote.

**Where that bound stops and `FM-10` `MLgrid02` root-template deduplication.** As a separate allocation sensitivity, a 512 KiB heap granule with 16 KiB internal alignment could pack the first 770,048 B object and 638,976 B index in disjoint ranges of a three-granule heap. The second object needs five granules. With the original independent screen and two hot banks that leaves 6,149,862 B. A third bank fails the all-placement requirement. WG01 does not authorize pooling. **`FM-10` `MLgrid02`:** Replacing raw `167.77 MB` 80-slot grid transfers with root-template-deduplicated **`MLgrid02` (`2.71 MB`, `-98.4%`)** + single-pass Bao BLAKE3 + `1`-bit `RAW_BYPASS` `64 KiB` frames (`33 → 1` gather ranges, `-80..88%` auth CPU) removes the raw mesh reads from the mesh dates. It shrinks the source file and does not change the destination or its rounding. Screen date 72 carries no mesh read and stays at `59,868,608 B`, so the traffic margin becomes at most `131,392 B`, or `65,856 B` with the 13 extra ledger pairs. Require independent compatible resource types, size and alignment proofs, new grants, initialization checks, unchanged access and closure proofs and a common backing lifetime through the last reader.

```sh
python3 -ISB designs/tools/test_m7_grid_partition.py
python3 -ISB designs/tools/test_m7_grid_coalesced.py
python3 -ISB designs/tools/test_m7_grid_coalesced.py --report
```

## Source and destination independence

The next source controls use the original **private** planes. They isolate the source substitution from the later packed destination. Keep the separate apertures, costs and timings for each combination.

### Read the locked source in bounded rows

The [source replay](tools/test_m7_transfer_source.py) tests two independent source choices on the early 57-display split. Keep all old backings, three source pairs, buffers, workers and retirement cuts in the capacity control. The extra root page raises loading to **1,601,284,378 B** across the same 72 passing placements. After the old slots retire, the largest case is 842,830 B over comfort while both extra source pairs are held. Comfort holds only after both retire, with 7,578,546 B left. Qualification must test that case. The logical asset debit with fresh D19 stays 235,876,864 B. Keep all 114,881,024 mapped bytes and every final fence, remap, reader and switch. These are conditional input and materialization costs. HI0 still needs the complete interval meter.

**Mesh source at signed cook.** Verify the original roster, draw records and every byte of all 80 wide grids and vertex planes at a trusted cook. Capture the exact 32 KiB private tail per slot. Reconstruct each proposed sidecar and compare all 2 MiB against the approved source, including every seam and non-carrier surface. Require independent authority to use that exact immutable alternative as the load source, including all roster and dependency proofs **before** the first switch. If originals are still required at load, pay all 167,772,160 B of original reads and do not claim replacement. A changed roster, unverified authoring chain or ineligible mesh needs separate approval and pricing before admission.

| Item | Stored bytes per slot |
|---|---:|
| Header with ordinal, epoch, generation, layout, draw, decoded extent and full decoded and stored labels | 256 |
| First, additive stride and separate wrap row at 256, 128 and 32 columns | 29,952 |
| First surface rows at widths 32, 96 and 128 and 128 three-byte vertical adjustments | 2,432 |
| Four high position bytes and eight normal bytes shared within the slot | 12 |
| Uncompressed private auxiliary data | 32,768 |
| Checked padding | 116 |
| **Total** | **65,536** |

Charge an additional 16,384 B ordered manifest page before display 0 and retain it through the last use. Fund its own authenticated setup and read before the schedule, at least 1,549 µs under the example floors before any other work. Each aligned sidecar has a 256 B header and one 65,280 B leaf. The first physical pass totals **5,259,264 B** including the page, 96.87% below the raw source. At each date charge 65,536 B per slot, with further passes, proof fetches, directory reads and readahead wherever external. Require the header label at the exact ordinal and validate the whole stored leaf before reconstruction. Derive and compare the full grid templates independently. Verify the complete original-order digest over every reconstructed row, including uncopied lanes. Keep checked output in unpublished ranges. Abandon the candidate after any failure even if the destination was partly filled. The fixture uses SHA-256 labels as immutable reference data. Supply actual authenticated manifests, roots and leases for production.

Use the existing worker slab for 29,952 B of grid templates, at most a 6,144 B wide row and 3,072 B narrowed row, plus temporary arithmetic, hashing state and offsets within its remaining space. Verify that split on the actual implementation. Keep the original reservations. In the direct variant no separate decoded 2 MiB slot image is required by the algorithm. Copy the first grid once, both private planes and the tail on each date, and exactly the six approved surface carriers. The independent destination comparison still checks all 46,776,320 B. A variant that stages from a private decoded output instead must fund the output, its writes and reads separately.

**Stream from immutable raw frames.** Only for the exact signed W7 single-raw-block grammar, check all 1,040 frame headers including dictionary, content size, type and window. Keep the cold whole and leaf checks and reauthenticate all leaves on the authenticated reread, **67,123,424 B per pass**. Hash every raw payload in decoded order directly from verified views. Require the complete group hash before the first staged byte. Then read each half from 33 source ranges on the original lease. The split crosses one frame per group. The 1,056 range references produce exactly 32 staged spans and 67,108,864 B. Keep the source through the last reader, I/O, cache, unmap and release proofs. Require separate authorization to use these immutable views as private verified output. The trial retains the private 4 MiB allocation, scratch banks, dictionaries and decoder. Other frame forms require the original checked decoder and their own quote.

This path avoids writing a full private output (67,108,864 B across the 16 groups). It still reads that much payload for staging. If the payload digest rereads bytes externally after the leaf checks, count those extra reads too. No assumption about physical cache residency, traffic overlap or driver copies follows. The independent native check uses the prior gathered implementation and Zstd 1.5.7 on every frame.

**Writer timing.** Keep the same 1,500 µs setup, 320 MiB/s authenticated mesh floor and 512 MiB/s stage floor. Prove the rate separately per subsection. A non-emitting index check takes 3,809 µs, then wait for the stream writer to release the mapping before the remaining 819,200 B at 2,442 µs. Debit the full mesh stage time again. Keep W7 verification at +48,250 µs or earlier and both original submission deadlines. Each stream half needs 5,407 µs including setup. The guarded schedule leaves **1,197 µs** minimum. At 36 µs extra per source range it leaves 9 µs. At 37 µs it fails by 24 µs. No reader may expose a partial slot, slab or group.

Run `python3 -ISB designs/tools/test_m7_transfer_source.py`, then `--codec` and `--bench`. On ARM64 CPython 3.9.6, five mesh batches after warm-up took 287.038 ms median process CPU with warm pinned bytes and a preallocated destination. The first slot including template construction took 4,893/5,331 µs median/max and the other 395 took 3,288/5,925 µs. W7 packet zero including both proofs and staging took 5.831 → 5.559 ms median over 11 alternating pairs after warm-up. The timing excludes cook, storage, independent readback, GPU execution and concurrent service. It cannot establish the required floors or the HI0 cap.

## Host and GPU comparisons

**GVP1 CPU readback.** The [native control](tools/grid_destination.rs) checks the original signed vertices and all 80 affine records for either layout. Compare all six u32 words per vertex as integers without expanding a destination plane. In the combined check, form unpublished slabs, certify each complete carrier surface independently, then compare every original and destination word against the signed surface and slot constants, plus every private tail and binding. Reject even a consistent change to a constant. Keep the original source, index and activation gates. Finish every check before submission, publication, release or slab activation. If private retention through the join is unavailable, keep the separate validation schedule.

| 80-slot CPU time, ms | Fixed, reused | Early, reused | Fixed, fresh | Early, fresh |
|---|---:|---:|---:|---:|
| Separate signed check, private → GVP1 | 3.479 → 2.117 | 3.507 → 2.120 | 3.840 → 2.120 | 3.898 → 2.154 |
| Combined check, private → GVP1 | 2.515 → 1.200 | 2.505 → 1.198 | 2.858 → 1.209 | 2.888 → 1.240 |

Five ARM64 Rust 1.99.0 processes, each with four warmups and 21 rotating comparisons. Combined-check formation alone took 0.881 → 0.090 ms fixed and 0.881 → 0.095 ms early with reused storage. Fresh includes allocation and initial writes. The timings exclude building the 262,144 B signed surface, which is cached before the first run. The figures above come from an earlier version that included it and have not been rerun. The [Python differential](tools/test_m7_grid_destination_native.py) verified all 4,292,608 slab bytes and 80 base triples in each schedule. Exclude input generation, transport, the unchanged index proof, destruction, Python checks and GPU work. Measure service and residency separately.

```sh
work=$(mktemp -d) &&
rustc --edition=2021 -O -D warnings designs/tools/grid_destination.rs -o "$work/grid-destination" &&
python3 -ISB designs/tools/test_m7_grid_destination_native.py --native "$work/grid-destination" --benchmark
```

The [native wgpu probe](tools/transfer/src/bin/grid.rs) compared the ordinary and tagged [vertex pulls](tools/transfer/src/bin/grid.wgsl) with the same 80 records, six slabs and 638,976 B of narrow indices on Apple M5. The fixed and early oracles produced exactly the same 7,553,024 B input including 80 separate synthetic tail controls. Both arms use one read-only G2 geometry binding at 2 and three byte offsets in a diagnostic 64 B draw row at G2 binding 0. This example pairs the original 48 B draw with the offsets and 4 B of padding. Prove equivalent live space or charge it. The tagged branch reads two varying words and three draw constants versus six words per vertex before caches. Pay for masking, the draw-uniform branch and conversion instructions on every affected reader.

The diagnostic issues non-indexed points, using separate viewports for each LOD. Per arm, 4,259,840 points covered every slot/level/corner tuple once. All 25,559,040 raw words and both IDs matched. The index lists are checked on the CPU. **Built-in UNORM unpacking was insufficient on M5.** Position and UV each differed from hardware-normalized fixed inputs at 204,800 corners and color at all 4,259,840. An independent correctly rounded rational conversion reproduced these counts. Extracting integer lanes, converting to f32 and multiplying by the rounded f32 reciprocals of 65535 and 255, with `unpack2x16snorm` for both oct pairs, matched all five attribute vectors bit for bit on both arms.

Use identical conversions in every participating draw and verify backend/compiler lowering per device. The extra three fixed streams, two RGBA32Uint targets, point topology, paired draws, readbacks and tail controls are isolated diagnostics. This trial does not certify shipping triangle pipelines, transforms, materials, output images, old allocations retiring, physical traffic or timing.

See the [M5 observation](tools/transfer/grid_m5.txt) and the reproduction command at the start of the [probe](tools/transfer/src/bin/grid.rs). Ten damaged or wrong-length inputs were rejected before device access.

### Additional precision controls

**Keep GVP1 restricted to the tested grid.** Check the M5 log against `tools/transfer/src/bin/grid.rs`, `grid.wgsl`, `grid_destination.rs` and M6 at `185b06b48`. The CPU writer verifies words, offsets and slab bytes. The Metal trial checks point coverage and attributes. Its two reader modes share a diagnostic shader, three fixed input streams and an artificial 64 B draw record. The [M6 input](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_render/shaders/frame.wgsl#L550-L617) uses an instance-stepped record. Exercise its actual instance mapping, transforms, triangle depth ties, derivatives, velocity, shadow and hull paths before replacing it.

- The M5 mismatch counts follow directly from binary32 rounding. For grid columns x = 1, 2, 4, 8, 16, 32, 64 or 128 encoded as UNORM16 code `257 × x`, division and reciprocal multiplication differ. These account for 204,800 position and UV vectors over all LODs. The constant flags byte 3 suffices for all 4,259,840 color vectors to differ. All 256 flag codes still recover after multiply and round. Keep M5’s unsigned recipe device-qualified. All three trial modes use the same signed unpack. Extending the reciprocal rewrite to SNORM16 would change X relative to rounded division in seven slots.
- **Outline branch (`FM-04` exact integer axis choice).** [WGSL accuracy](https://www.w3.org/TR/WGSL/#floating-point-accuracy) allows 3 ULP for `unpack2x16snorm`. The [M6 cooker](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_assets/src/mesh/encoding.rs#L158-L201) and [frame shader](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_render/shaders/frame.wgsl#L621-L659) select an axis at squared cross length 0.0001. A separate CPU check used Rust 1.99.0. Input `(-22199,-24886)` re-encodes unchanged with tangent-local outline `(32767,-1)`. Moving decoded X one binary32 step more negative crosses from 0.00009999963 to 0.00010000249 and rotates the outline by 153.17°. M7 eliminates this SNORM16 axis flip by choosing the outline axis from the stored normal codes with the [D12 integer rule](subsystems/02-rendering-and-world/m7-d12-anime-polish.md) (`i32` cross products and a `u32` dot on SNORM16, a two-comparison test on ML SNORM8; WGSL has no `i64`), used identically in cooking, deformed repacking and every shader reader. Recheck [skinning](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_render/shaders/skinning.wgsl#L284-L291) after deformation.
- **D17 VX-1 (front-to-back `RGBA16F` under-blending + `VX-TBOC` fix).** Even one exact soft depth can change a GreaterEqual decision after R16F rounding in either direction. Require agreement over the whole quantization interval per covered sample. With unit soft color followed by 32 additive inputs of 3/256, a nearest-rounded store after every blend yields (1.5, 1.5, 1) on R11G11B10F versus 1.375 per channel on RGBA16F. T remains one. M7 resolves both 512-layer `R8Unorm` underflow and `R11` blend drift via **canonical front-to-back `RGBA16F (RGB, T)` under-blending + `VX-TBOC`** (retiring `R16Float` log-`τ` additive OIT). Test actual blend precision, including tile retention, before admitting the narrow path.
- **D39 GI1 (range limit for SNORM8 dipoles).** A unit diagonal dipole rounds to (90,90,0)/127 with length 1.00220. Under the retired cubic `ZH3` gain, aligned lighting at canonical RGB9E5 L0 = 21,824 and full visibility rises from 65,472 to 65,664.24, beyond finite binary16. The shipping `GI1 v4` uses quadratic `ZH2` with inward-rounded dipoles and `L0_eff ≤ 8,192`, so its largest value is `8,192 × 3.41 = 27,935`. Staging uses Z-slab `256 B`-pitch strips ([D39](subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md)). The Morton brick layout is a retired comparator. Preserve the magnitude of valid in-range dipoles. Validate HDR saturation, interpolation and blend behavior separately.

Reproduce with `python3 -ISB designs/tools/test_m7_gpu_precision.py`. The CPU precision tests include explicit rounding models. The new failure cases are precision controls, with device outcomes still open.

## Application to the M6 development build

The [mobile index census](tools/mesh_census/README.md) at `185b06b48` replays 381 cooked meshes, 401 LODs and one proxy. Of 949 draws, only 17 need new bases to narrow the final outlier. A simpler first trial keeps the merged 135,792-vertex town cell wide. Checking only individual source primitives would miss it. With per-mesh padding and ordered widening checks, mixed widths reduce index writes from 7,407,492 to 4,072,956 B. Total writes into the nine modeled buffers fall from 28,933,624 to 25,599,088 B. Retained capacity for the full catalogue falls from 41,156,608 to 36,962,304 B. Rebasing the remaining draws saved no further capacity in this control. A fallback queue copy can cost 275,496 B of temporary storage and erase the direct CPU win. Measure the actual working set before granting credit. Rerun it on the M6 release build before using any of these counts.

**Cold pool growth.** The [pack replay](tools/mesh_census/README.md) uses actual M6 asset callbacks and a separate simulation of capacity and copying. With unchanged u32 indices and an 8 MiB limit on additional cold capacity at every prefix, the elastic reservation reduced median growth-copy bytes by 81.6% in Town, 94.4% in Lantern Ward and 29.4% across the full catalogue. Tighter page sizing on the complete mixed catalogue reached 25,821,184 B of final capacity. It raised Town-to-Ward traffic under the 4 MiB cap in an adverse arrival order. Require a closed or independently priced set for the tighter policy. Budget each prediction, cancellation, missed hint and old allocation before issuing writes.

Keep GVP1 restricted to the signed test grid. Never extend its percentage to a general scene. In particular, the [M6 pool](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_render/src/mesh_pool.rs#L10-L44) grows shared buffers and keeps freed ranges until `MeshPool::ask_compaction` (a zone arrival) moves each part to new buffers at its power-of-two floor, a few parts a frame. A moved part's old buffers stay live until the frame fence, so charge both. [Static vertices](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_render/src/mesh_pool.rs#L411-L415) have a vertex use, insufficient for a storage reader. [Deformable and index buffers](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_render/src/mesh_pool.rs#L524-L541) have other requirements. Keep the whole old allocation charged until readers, submissions, fences, callbacks and actual reclamation finish. If the implementation cannot retire independent slabs, rebuild the quote using its real capacities, including the compaction overlap. Price every new binding, reader, compilation, power, latency and recovery cost. Reject the option if this requires an unqualified extra program in the joint boot.
