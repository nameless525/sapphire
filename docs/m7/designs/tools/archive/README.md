# Retaining long replay evidence

**Trial independent 64 KiB zstd frames at level 1 off-step.** Keep the [canonical v6 segment](../../m7-architecture.md#shared-records) intact, including every closing digest. Finalize its header, terminal suffix and seal before archiving. Start a new sequence of frames for each segment. Release the source only after durable readback, byte comparison and verification against the trusted run manifest. Keep raw storage as the control. The [long-run qualification](../../m7-acceptance.md#long-horizon-verification) still requires full simulation, replay and recovery.

## What compressed

The [ARM64 capture](m7_archive_arm64.txt) reports payload bytes, including frame headers and checksums. Each row has its own denominator. Historical and development results coincide except for the G1 surrogate. The [native probe](m7_archive.rs) ran on macOS ARM64 with Rust 1.99.0, zstd-safe 8.2.0 and libzstd 1.5.7.

| Input | Raw B | Level 1 B | Reduction | Level 3 B | Level 9 B | Level 15 B |
|---|---:|---:|---:|---:|---:|---:|
| Three v5 handoff vectors | 761 | 636 | 16.43% | 632 | 612 | 601 |
| Original 52 M6 files per pin | 163,192 | 40,375 | 75.26% | — | — | — |
| Historical G1 surrogate | 4,522,049 | 1,145,958 | 74.66% | 1,140,147 | 1,101,838 | 1,067,087 |
| Development G1 surrogate | 4,522,049 | 1,146,086 | 74.66% | 1,140,099 | 1,101,283 | 1,067,148 |
| Synthetic neutral, 864,000 controls | 37,152,200 | 9,423,974 | 74.63% | 10,065,575 | 9,557,370 | 9,533,622 |
| Synthetic 64 B event, 65,536 controls | 7,012,552 | 4,568,562 | 34.85% | 4,596,244 | 4,579,602 | 4,579,508 |

- **Handoff vectors.** The [v6 fixture reader](../test_m7_handoff.py) checks two linked segments and an empty terminal recording, 293, 268 and 200 B. Rust independently checks all three BLAKE3 seals. These are design vectors with a test command registry. The capture ran when M7 still reserved SREPLAY 5 and checksum layout 11, which M6 has since used. The [tool](m7_archive.py) puts those numbers and their seals back before it compares or reruns. Both numbers are fixed 32-bit words, so the raw sizes hold for v6.
- **M6 originals.** Each pin contributes its own 52 format 1/2 files. The native player reproduced the recorded ARM64 trails and passed the step allocation gate for all 90,558 ticks per pin. Each file decoded and re-encoded identically. The capture uses the historical revision first.
- **G1 surrogate.** Expand the same 41,855 actor records and 23 commands into v6-sized rows with actual actor IDs, buttons, axes and full in-memory **G1** closing digests. Model generation 1, zero slot, origin and lean, and a ten-byte test record per command. The surrogate has no segment header. The G1 state checksums cannot stand in for layout 12.
- **Synthetic segments.** Each spans the low 32-bit cursor rollover, at unit rate and without roster changes. Hash the next cursor as a toy state. The event adds a six-byte tag and length plus 58 deterministic BLAKE3 output bytes on each control. Neither sample measures M7 gameplay entropy.

The capture’s final column hashes the ordered raw files with a little-endian 64-bit length before each. Keep this experiment fingerprint separate from the segment seals. `aligned1` compresses whole rows with raw segment envelopes. `split1` also moves their digests to an uncompressed lane, reversing the transform for byte comparison. The latter saved 8.25% over plain level 1 on neutral data and just 0.38% with events, even before charging a directory. Keep both as controls. Plain framing also handles a single row spanning blocks.

## Reserve before capture

A 65,536 B incompressible control grew to **65,550 B**. Charge up to **65,824 B** per full block. For a nonempty tail of `n` bytes use the pinned zstd bound `n + floor(n/256) + floor((131072 − n)/2048)`. Never discount a reservation using a sample ratio.

For `N` controls, at most `S` segments, maximum canonical batch length `B` including all commands, and maximum terminal command bytes `T`, the raw payload bound is `R = N × (12 + B) + 188 × S + 12 + T`. Use profile limits for the complete encoded lists, including all legal boundary transitions. Only an empty run may have a zero-count segment. The empty terminal list on a full final segment adds 12 B.

- For fixed cuts, [reservation](m7_archive.py) sums the frame bounds separately for each segment. For uncertain cuts, `cut_reservation` charges at most `R + floor(R/256) + 32 × floor(R/65536) + 63 × S` framed bytes. Each full block adds a 32 B margin and each segment has at most one shorter tail. Without a tighter proved segment limit, use `S = max(1, N)`.
- At 60 Hz over forty 365-day years, 87,600 full segments and 31 B neutral solo batches give a **canonical floor** of 3,254,531,668,812 B. For that exact shape the framed reservation is 3,268,834,296,012 B. Raising every batch to 95 B gives 8,098,461,268,812 B raw and 8,134,052,097,612 B framed. These examples assume empty terminal commands.
- A real worst-case budget needs the admitted caps and cut schedule. Using the wire maximum of `2^32 − 1` B for both lengths already exceeds 64-bit run accounting at this horizon. Refuse missing limits and overflow. Budget raw and archived copies during overlap, manifests, indexes, filesystem allocation, checkpoints, validation, failed writes, restarts and retention separately.

## Integrity and remaining gates

The probe checks every frame against the exact source slice at all four levels. For level 1 it also reads concatenated frames back in order under aggregate stored and decoded limits. Require one checksummed single-segment frame per expected block, no dictionary, no reserved bits, an exact content size and bounded input and destination. Reject corrupt or truncated frames, extra bytes, missing or additional frames, one-byte cap overruns, and a changed high digest bit even after resealing. A codec checksum alone cannot authenticate history.

The probe holds fixtures in memory. Sampled level 1 encoder and decoder context sizes were 304,144 and 95,968 B, excluding buffers and allocator overhead. For a streaming implementation, charge each simultaneous worker and pinned buffer, bound queue depth and measure peak memory, throughput, backpressure, temporary disk peaks and restart behavior against raw capture. Require independent replay from a trusted starting state and compare all digests, counts, links and the terminal root before accepting evidence. No device timing, durable publication or soak pass follows from these size measurements.

## Reproduce

From the research root, the [offline tests](../test_m7_archive.py) check source and report hashes, short vectors, altered history, exact frame boundaries, all 128 partitions of eight controls, and long-run budgets.

```sh
python3 -ISB designs/tools/archive/m7_archive.py
python3 -ISB -m unittest discover -s designs/tools -p 'test_m7_archive.py'
```

For native comparison use a trusted local Git repository containing the three [M6 pins](../m7_check.py), a populated offline Cargo cache, Rust 1.99.0 and macOS ARM64 build tools. The driver exports the specified commit to private scratch storage, builds with frozen dependencies, checks the [pinned fixture bytes](../m7_replays.py) before and after playback and compares the entire report. It leaves the checkout untouched. The historical build (`bed1a153d`) uses the first report. Independent builds at the benchmark (`a73ae4fcc`) and development (`b04f89ad8`) revisions reproduced the same second report, including all 41,855 actor records in the count, 23 commands and the G1 surrogate digest. The verifier checks the same expected report against each build separately. To use a prebuilt trusted probe for the corresponding pin, replace `--build` with `--runner /path/to/probe`.

```sh
for pin in historical benchmark development
do
    python3 -ISB designs/tools/archive/m7_archive.py --build \
        --engine /path/to/sapphire --revision "$pin" || exit 1
done
```
