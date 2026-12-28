# Bounded reads for private slot validation

**Retain small slots. Trial a second payload pass only under measured input pressure.** On the 16 MiB synthetic file the [reader](src/main.rs) cuts the requested input buffers from 16,777,216 B to 205,229 B. It also reads 16,760,000 B more. At the median paired ratio with reused buffers it took 61.5% longer in the v4 capture and 17.0% longer in the v5 capture. Keep the [fully touched control](../../m7-capacity.md#save-audio-crossing) and qualify storage, total validation time and process memory separately.

## Same checks in both paths

The [fixture](src/fixture.rs) writes real temporary files. It closes the only writer, opens a read-only descriptor, takes a shared lock and unlinks the private file. This gives the probe a stable source without reopening a path. The descriptor, expected generation, profile, Day-1 root, cut and manifest commitment stay pinned. A shared advisory lock alone cannot exclude arbitrary writers. For real saves require [D24's verified immutable leases](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md#trial-restore) under the store lock through final readback. Refuse if that proof is unavailable.

1. Preflight the supplied length, actual extent and fallible buffer reservations. Parse the 768 B header and directory. Check the [D22](../../subsystems/03-living-world/m7-d22-character-studio-ruri-mascot.md) order, required and absent entries, versions, lengths, aggregate decoded cap, 128 B offsets, zero fill and exact end. Verify each encoded BLAKE3.
2. Follow [D40 §5.1](../../subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md#51-atomic-save-generations). The writer first computes BLAKE3 over `Sapphire/SPSL/2` and all slot bytes with both hash fields zero. It inserts that seal, then XXH3-64 over bytes before and after the eight-byte checksum. The reader streams both computations together, checks both, verifies the repeated generation, tick and length, then checks the full 16 KiB summary against independent expectations. No decoder has run yet.
3. The retained arm reads once into an exact-size buffer. The bounded arm does the same through 203,181 B. Above that it retains only the verified plan and one witness per 128 KiB payload window: 16 B of keyed Xxh3-128 when only this process can write the file, or 32 B of BLAKE3 when another process can or the file came from the network, including any alignment fill. Seek back to byte 768 on the same descriptor and verify each window again **before** exposing any of its bytes. Carry an incomplete frame or header across a boundary. Stop on a short read, changed window or extent. A later fault discards all partial work. No callback publishes a prefix. This detects changes to bytes being reread. It cannot prove continued immutability of the header, summary or already consumed windows.
4. Both paths check bounded raw and LZ4 output, exact exhaustion, one canonical TLV per present section, the confirmation cursor and a synthetic Section 10 root. Compare decoded section hashes with the independently frozen values. Raw bytes reuse the verified encoded hash. While consuming the decoded bytes, recompute a separate saved projection over `SlotReadProbe/Saved/1` followed by the length-prefixed sections in order. The expectation came from the generated rows before encoding.

Reject a zero LZ4 output length or one exceeding 65,536 B or the remaining section budget before writing that block. Give the decoder exactly the declared slice of private scratch. If the block expands beyond that slice, the decoder must fail without writing outside it. It may already have written a prefix inside the slice. On any decode error, disregard the scratch contents, abort validation and publish nothing.

The profile admits only Sections 1–5 and 10, schema 1, flags 3, no symbols, no churn hints, a full dirty mask and at most 16 MiB encoded and decoded. Numeric sections use raw or `lz4_flex::block` 0.14.0. The first decoded block must contain the first 128 B. Sections 5 and 10 use the raw escape. The rows, profile, manifest and owner schema are synthetic. The probe excludes zstd, remapping, dependencies, migration, sanitized continuation, first-use probes, full semantic validation, publication and recovery. The unkeyed hashes grant no provenance. A failure here authorizes no rotation or corruption classification.

## Storage and timing

| Fixture | Encoded B | Retained / bounded logical read B | Reused median ms | Fresh median ms |
|---|---:|---:|---:|---:|
| Compact raw | 122,688 | 122,688 / 122,688 | 0.209 / 0.209 | 0.197 / 0.193 |
| Eight LZ4 blocks and two raw sections | 416,576 | 416,576 / 815,936 | 1.017 / 1.457 | 0.899 / 1.194 |
| High entropy raw | 16,777,216 | 16,777,216 / 33,537,216 | 20.767 / 33.564 | 20.921 / 33.686 |

Each pair is retained / bounded. These times are the v4 capture, with BLAKE3 witnesses and one thread. [Capture](arm64.txt) on macOS 27.0.1 ARM64 with Rust 1.99.0 in release mode. Each file gets one warm validation per arm, then twelve pairs in alternating order for each allocation mode. Each data row gives the zero-based pair index and both elapsed times in ns. Reused includes seek, reads, extent checks, integrity, decoding and projection. Fresh also allocates, initializes and frees the buffers per validation. The file cache is warm in **both** cases. The same compact path shows timing variation between arms. These few observations quantify the local tradeoff only. There is no cold-device, parallel restore, frame budget or tail result.

- **Peak staging per independent validator.** The input allocation is 131,072 + 72,109 B, using the pinned encoder's maximum output size for one 65,536 B block as the carry cap. Reject larger stored blocks in this profile. Add 128 × 16 B of Xxh3-128 witnesses, or 128 × 32 B with BLAKE3. Each path also reserves one 65,536 B output, bringing the bounded total to 270,765 B, or 272,813 B with BLAKE3, and the stress control to 16,842,752 B. The output is already a separate charge in D24. With independent aligned allocations the bounded input spans 13 + 1 pages of 16 KiB, or up to 14 + 2 with arbitrary starts. Check the actual page union before admission. Immediately above the probe's cutoff the 2,048 B or 4,096 B witness table can erase any saving. Prefer retained input wherever it fits.
- **Pressure sensitivity.** Replacing only the 16 MiB input with 16 pages in the last ML A row gives 1,710,717,914 B, still 100,105,178 B above the internal guard. Preserve the full projection and all four output reservations. Price any parallel readers separately. The buffer counts exclude allocator overhead, stack, hashes and control objects, OS file cache, other leases and storage. The timing harness holds both arms for reused tests and builds files in memory before validation. No process RSS reduction was measured.
- **I/O.** For a streamed file of length N the reader requests N + (N − 17,216) bytes. The pressure case uses 130 exact fills then 128 more, versus one retained fill. Underlying system call counts and physical reads can differ. Two additional witness passes over the payload, Xxh3-128 or BLAKE3, protect rereads. A qualified storage snapshot could warrant a separate comparison. Preserve verified readback, dependency and redo space and the durable transaction barriers in every case.

## Reproduce offline

With the pinned toolchain and cached crates, from this directory run

```sh
export CARGO_TARGET_DIR="$(mktemp -d)"
cargo test --release --locked --offline -j2
cargo run --release --locked --offline -j2
```

The [tests](src/tests.rs) exercise both arms, including impossible offsets, over-cap lengths, nonzero fill, surplus bytes, malformed entries, bad checksums and seals, a changed cut or root, truncation, in-place changes between passes and after consuming the first window, and an edited section with regenerated outer integrity and summary. An invalid seal or a first block declaring 65,537 B leaves all output scratch untouched. For a 65,536 B block declaring 65,535 B, both arms reject the slot with an LZ4 error and preserve the canary byte just beyond the declared slice.

## Luau v5.0 Optimization (`arm64_v5.txt` — Parallel BLAKE3 + Keyed `Xxh3-128` Witnesses)

With `0` extra staging buffers (`203,181 B` input + `2,048 B` keyed `Xxh3-128` witnesses = `−50%` witness RAM and `−98.8%` vs `16,777,216 B` retained), [`src/main.rs`](src/main.rs) cuts the bounded penalty over retained reads from `+61.5%` to `+17.0%` reused and `+15.6%` fresh (median paired). `getrandom` and `rustix` are now direct dependencies. Both versions were already in `Cargo.lock` through `tempfile`.

1. **Window witnesses (`16 B` or `32 B` per window):** Keyed `Xxh3-128` replaces the two sequential 16 MiB BLAKE3 witness passes. It detects accidental and non-adaptive changes between passes, not deliberate tampering. Its 192-byte key comes from the OS random source once per process, is never logged or stored, and has no fallback: without that source the bounded arm does not start. Where another process can write the file, or it came from the network, `Writers::Others` keeps a 32 B BLAKE3 witness per window on both passes.
2. **Parallel BLAKE3 on `std::thread::scope`:** The bounded arm overlaps `seal`, `section_hash` and, when every section is raw, a private speculative `projection` (`0` writes to `stage.output`, discarded on any `verify()` failure) in exact `128 KiB` `WINDOW` chunks. It uses three threads, or two when a section is compressed. A waiting thread spins at most 4,096 times, then sleeps until it is woken or `50 µs` pass, so a slow read does not keep the other cores busy.
3. **D24 verified immutable OS lease arm (`validate_immutable_lease`):** Single-pass streaming (`203,181 B` buffer, `0` second payload pass, `6 × 128 B` TLV/cut/root checks).

The retained arm spawns nine threads beside the caller from 256 KiB up, one for each of the six sections and three for the seal, checksum and projection. The two arms therefore do not use the same number of threads. Both use one thread for the compact file.

Observed on Apple M5 (`arm64-apple-darwin27.0.0`, Rust `1.99.0`, `--release --locked --offline`, [capture](arm64_v5.txt)). The baseline is the v4 capture [`arm64.txt`](arm64.txt), whose arms used one thread:

| Stress 16 MiB Mode | Staging Buffer | v4, one thread | v5 | Threads in v5 | Elapsed change |
|---|---:|---:|---:|---:|---:|
| Bounded reused (`arm=1`) | `203,181 B + 2,048 B` | `33.56 ms` | **`9.37 ms`** | 3 | **`−72.1%`** |
| Bounded fresh (`arm=1`) | `203,181 B + 2,048 B` | `33.69 ms` | **`9.41 ms`** | 3 | **`−72.1%`** |
| Immutable OS lease (D24) | `203,181 B` | `33.56 ms` (bounded reused) | **`8.38 ms`** | 3 | **`−75.0%`** |
| Retained reused (`arm=0`) | `16,777,216 B` | `20.77 ms` | **`8.23 ms`** | 10 | **`−60.4%`** |

These are elapsed times, not CPU savings. The v5 capture predates the random key, the BLAKE3 arm and the bounded wait, and its waiting threads spun without a limit. It also prints 4,096 witness bytes for the 2,048 B table, because the fixture multiplied by 32. The program now prints the correct size, the thread count and process CPU time beside each elapsed time, with BLAKE3 witnesses as `arm=2`. A new capture is due on an idle host.
