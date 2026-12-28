# D25 private SZV-512 writer

This offline C++17 control checks the [Python oracle](../test_m7_dirty_writer.py) against three layouts and a plain compact control in a 74,752 B split-capable ring, the legacy control size. A fifth path, `FieldDeltaLogProbe`, is a one-tier LIFO field log. It does not deduplicate fields and does not qualify `DeltaRingV4`. Every attempt reserves the full **10,240 B**. Capacity counts distinct stripes touched even if their bytes revert. The disjoint layout uses future frame slots for IDs and keeps raw preimages separately.

| Layout | Private ring bound | Stripes | Peak B | Next stripe B |
|---|---|---:|---:|---:|
| Disjoint | 16 + (518 + 512)n | 9 | 9,286 | 10,316 |
| Complete payload | 16 + 518n + 512 | 18 | 9,852 | 10,370 |
| Prefix only | 16 + 518n + 64 | 19 | 9,922 | 10,440 |

The [writer](writer.hpp) captures all destinations before a bulk store. After sorting by ID, each conversion consumes one complete slot. Its output ends at or before that slot’s end. Compact values use at most the source bytes consumed. When previous savings cover the prefix, pack directly at the final value offset. Otherwise shift the values right once after reading the whole stripe. A byte map needs 64 B and a word map plus controls at most 48 B. A denied seal restores the completed XOR prefix then copies untouched preimages, ignoring the gap. Only the sealed prefix stays pinned.

A full contiguous stripe with at most four unchanged bytes has at least 508 nonzero bytes and 124 nonzero words. Literal mode wins even a tie. Otherwise an unchanged first 16 B enables exact skipping of equal 16 B groups. Modes 2 and 3 enumerate set bits only. All paths choose canonical bytes, including mode 3 for tiny values. The plain 64 B control disables the literal shortcut, group skipping and direct placement of packed values.

## Two-tier probe

[TwoTierUndoProbe](two_tier.hpp) builds the form of `DeltaRingV4` as one first-in, first-out byte pool in two parts: 81,920 B inside `NetRollbackRingV3` and an extension of 262,144 B (mobile) or 1,490,944 B (desktop). The cursors are 64-bit and never wrap. At most eight ticks are open. A tick has no fixed share: it starts only with 10,240 B free, uses what it writes, and one physics delta of any length may follow its log. A delta must leave 10,240 B free for the next log and is refused before a byte is written if it does not. Records may cross the seam between the parts and the end of the pool. The first 16 B of a log stay free for the frame header. Tier 1 logs the old bytes, padded with zeros to 4 B, and then the header. When the next record would no longer leave room for a stripe, tier 2 saves the 512 B stripe once and later writes to it cost 0 B.

| Header | Layout, little-endian | Bytes |
|---|---|---:|
| `UndoSpanHdr8` | `row` u32, `len_words` u16 (1 to 128), `field_id` u8, `domain` u8 | 8 |
| `UndoRangeHdr12` | `start_idx` u32, `byte_len` u32, `flags` u16 (zero), `array_id` u8, `domain` u8 | 12 |

The last byte of a record is `domain`. Bit 7 is 0 for a span and 1 for a range, so reverse replay knows the header size first. A field is registered as base, stride, rows and words, an array as base, stride and count. Domain 127 is reserved here for the saved stripes, which use a range header with the stripe number in `start_idx`. Rollback checks every record of the tick before it writes a byte. An unknown domain, field, row or length, or a nonzero flag, leaves the image and the tick unchanged.

In one tick, 1,400 four-byte writes to one field roll back exactly. The field log accepts 1,278 of them. The probe saves its stripe after 808 records of 12 B. (10,240 − 16) / 12 = 852 such records would fit if no room were kept for a stripe. That leaves no room for a second stripe, so two hot fields in different stripes still exhaust the tick and return to lockstep. Row 99,999 of a field with 100,000 rows restores, and a span after a range after a span unwinds in order. In 1,500 randomized rounds, up to eight ticks are open. The rounds put a delta of random length after most logs and compare every rollback with a full image copy and every delta with its source. A second test starts a log at each of 141 places before the seam and before the end, for no extension and for both tiers. A third starts the cursors just below 2^32, so a log and its delta cross that value.

The stripes are raw, not `SZV-512`. The deltas are opaque bytes; [`P16`](../physics_core_v2.rs) models their format. There is no tick entry with a checksum, frame header content, taint block or timing. NW2 acceptance still needs those.

## Reproduce

From this directory with little-endian Clang and Python 3.9+, offline. The harness takes trusted binary cases on stdin. Each timing run repeats verification first.

```sh
out=$(mktemp -d)
clang++ -std=c++17 -O1 -fsanitize=undefined,bounds -fno-sanitize-recover=all -Wall -Wextra -Werror control.cpp -o "$out/check"
python3 -B control.py "$out/check"
clang++ -std=c++17 -O3 -DNDEBUG -Wall -Wextra -Werror control.cpp -o "$out/undo"
python3 -B control.py "$out/undo" --samples "$out/raw.csv" > "$out/summary.csv"
```

[Fixtures](control.py) check all six shortest-mode pair ties, exact capacity and one past, denied credit, invalid range, repeated writes, omitted stripes, split headers, data and scratch, short final stripes and randomized densities. The [harness](control.cpp) compares every frame byte and owner image. It restores before sorting, after each swap, between conversions, after publication denial and after overwriting released space. A sentinel checks the rest of the ring. Release and bounds/undefined-behavior builds passed all 322 traces on all five paths. The current input SHA-256 is `63ba3eb5cfbb05a2f0a4fa56765b2d135e6be9dd01b1cd6b337f590a6302a2e8`.

## Host sample

Historical: these runs used the earlier writer, four paths and an earlier input set. The current control has input SHA-256 `63ba3eb5cfbb05a2f0a4fa56765b2d135e6be9dd01b1cd6b337f590a6302a2e8`. It uses ten warmups and five paths. In a rerun of it, compact was much faster than plain compact on small words and interleaved writes, so the conclusions below no longer hold there. A new capture is due on an idle host.

Apple Clang 17 on Darwin 27 arm64, Python 3.9. Each of two runs used eight warmups and 40 measured batches per group. Rotate and reverse the four paths to balance order. A batch reuses 48 deterministic cases with distinct 64 KiB owner images and random stripe IDs. Measure reservation checks, stores, sorting and seal together. Measure restore separately after checking the bytes. Check the restored image after each batch. Exclude fixture generation, allocation, validation, logging and publication. No outlier removal, affinity or thermal controls.

Sparse writes one random word per stripe. Dense replaces every byte. Interleaved shuffles eight 1/4/8/16 B stores per stripe. Wrapped replays those exact stores with 1–4,095 B before ring end, stressing split in-place preimages while disjoint preimages stay contiguous. Mixed cycles 512/128/8 B stores. Byte map and small words change only the high or low byte of every word. Reverted changes then restores eight bytes per stripe.

Median **ns per attempt** from the [first run](summary.csv), followed by the median of within-round compact/disjoint time ratios from that run and the [repeat](repeat.csv). Lower is faster. Each ratio pairs batch totals before taking the median.

| Stores and stripes | Disjoint | Complete | Compact | Plain 64 B | Compact/disjoint, runs 1 and 2 |
|---|---:|---:|---:|---:|---:|
| Sparse 4 | 268 | 277 | 277 | 319 | 1.039 / 1.026 |
| Sparse 8 | 572 | 576 | 575 | 661 | 1.011 / 1.014 |
| Dense 8 | 742 | 788 | 725 | 1,102 | 0.977 / 0.978 |
| Interleaved 8 | 2,468 | 2,322 | 2,356 | 2,105 | 0.973 / 0.909 |
| Wrapped 8 | 2,460 | 2,802 | 2,636 | 2,559 | 1.071 / 1.072 |
| Mixed 9 | 1,100 | 1,114 | 1,099 | 1,270 | 0.992 / 0.994 |
| Byte map 8 | 2,288 | 2,233 | 2,290 | 2,271 | 1.003 / 1.001 |
| Small words 8 | 3,623 | 3,520 | 3,639 | 3,612 | 0.999 / 1.027 |
| Reverted 8 | 468 | 451 | 446 | 530 | 0.960 / 0.966 |

In these runs the consistent reason to prefer compact was capacity. Its shortcuts cut dense write time by 34.4% and sparse eight-stripe time by about 12% against plain compact. They also **added 3.6–9.8%** on interleaved writes. Wrapping cost compact about 7% against disjoint. Timing covers common admitted counts only.

CSV layout values 0, 512, 64 and −64 mean disjoint, complete, compact and plain compact. CSV p95 is the 38th of 40 batch averages. Wins count strictly faster batches. Both runs used the earlier input SHA-256 `3a4a65544cb3ceed3c3ff0e62d0a9d8676913b69028e519f2bfe09bf71e461ce`. Only summaries are retained.

The owner object was **48 B** separately on this host. Account separately for stack, registered image, dirty tracking, other readers, guest undo, headers outside this frame and receipt credits. The writer requires a fenced, stable image and disjoint store sources. Swaps and conversions must finish without interruption. Restore trusts the private bytes and predecessor. This control does not cover malformed frames, torn stores, engine allocation guards, concurrent writers, replay or target qualification.
