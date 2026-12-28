# S28 · M6 Zone handoff

## Line 78 · Zone v33

**For each of the 50 older files, both migration routes produced the same v33 bytes.** The [line-78 reader](current.rs) at `0d3897b42` upgraded both proving zones from each version v8–32 directly. It also read the same inputs after a separate [native v32 build](stage32.rs) at `8a708a35b` processed them. Both retained v33 files validated without a rewrite. In the [macOS ARM64 run](current_arm64.txt), `exact` compares the result with that zone’s latest bake.

**Check navigation before admitting the pack.** The [line-78 gameplay loader probe](navigation.rs) tried every selected zone with its original navigation. All 20 pairs from v8–17 failed at `ZoneGround::from_cooked` with the specific stale navigation error, found v1 and required v2. All 32 pairs from v18–33 loaded. With the matching current v2 navigation, all 52 loaded and returned the expected digest. For a pack with v1 navigation, recook the navmesh and check the new digest before playback.

| Retained inputs | Ground | Hub |
|---|---|---|
| v8–27 | Older cooks omit some of the latest presentation fields | Earlier day text |
| v28–31 | Exact v33 bytes | Earlier day text |
| v32 | 38,892 B → exact v33 bytes | 6,660 B → earlier day text |
| v33 | 38,912 B | 6,680 B |

The **hub** explains why comparing a simulation digest alone can miss a change. Its day source switched bloom scatter from `0.78` to `0.5` at `8eb257aa8`. The retained v32 hub still embeds `0.78` even though its own source says `0.5`. Only the retained v33 hub picks up the edit. Substituting the older day text in a copy of the v33 zone and serializing it reproduces every migrated hub byte. Keep this difference when testing migration. A fresh cook from the newer source has a different expectation.

For the **ground**, the probe starts with a copy of the native v33 zone. It clears rooms for versions before 10, sounds and effects before 21, shelter before 23 and ambience before 28. Serializing that copy reproduces every direct upgrade byte. These thresholds describe the retained assets. The schema already supported sounds at v20.

### Simulation and dependencies

Every decoded `ZoneSimulation` equals the corresponding v33 simulation. The v5 digest includes the referenced bytes too. The [nine inputs per revision](history.txt) hold identical collider files and cart yard encounter sources throughout. The two navigation files each change once. With the same v33 dependencies, every version gives the last row.

| Retained zone | Navigation input | Ground v5 digest | Hub v5 digest |
|---|---|---|---|
| v8–17 | `.snav` v1 | `34602b016e602c03` | `adcd56133553f37f` |
| v18–33 | `.snav` v2 | `a718805421f1f279` | `f86cfde088b0ae1b` |

In the report, `digest` uses each pin’s actual collider and navigation bytes and `fixed` uses the line-78 files. Both use the encounter document cooked with line 78. The probe omits each hard reference in turn and requires the digest operation to fail. Separate [v32 and v33 gameplay builds](verify_gameplay.rs) matched all six embedded files per revision to the Git inputs and returned the second row through `BakedZone::load().digest()`.

### Validation boundaries

- The 52 retained files have no floaters, froxels, far dressing or far-tree reference. Both native writers separately cook a [populated document](shared.rs). Nonconsecutive far indices `[0, 2]`, a tethered floater at instance 3 and sun share `0.375` survive v32 → v33 exactly. The v32 upgrade defaults far trees to absent.
- Four bad index lists cover repeats, descending order, a cell instance and an out-of-range instance. Five invalid shares cover both sides of the allowed range, NaN and both infinities. Both writers serialize these controls. Bytecheck accepts their structure. Reading the current files and upgrading the old ones must reject the corresponding field. Document checks also reject far dressing in a cell or with collider claims.
- Two synthetic cells hold six plants. Native far-tree selection retains exactly the four chosen plants, including order, IDs and packed attributes. Naming the resulting asset adds one presentation reference and leaves the hard references and digest unchanged. The probe separately rejects a reference without foliage and a scatter set missing an ID. A valid zone reference alone cannot prove an external asset is present or correct.
- The reader refuses **1,167,624 strict prefixes** plus eight cases per file covering an extra byte, four altered header fields, unsupported versions 7 and 34 and a consistent envelope with just 16 payload bytes. `Zone::upgrade` returns `Ok(None)` for the short current archive. Always run `Zone::read` on the selected bytes. Even a successful read cannot authenticate an arbitrary edit. The runner checks the exact input fingerprints before invoking the native probes.

### Independent pipeline checks

All four selected line-78 pipeline tests passed on macOS ARM64.

| Input | Native result |
|---|---|
| Generated nature benchmark | Exactly 12 noncolliding outcrops were flagged as far dressing, all at least 40 m from every walk. This checks the placement flags, without drawing a frame. |
| Grove with oak impostors | The cook wrote only the oaks to the far set, kept each cell’s order and added one trunk per oak. Both zone and far-set bytes matched with one and eight workers. |
| Grove without impostors | The cook emitted neither a far set nor a zone reference to one. |
| Both proving documents | The `zone_baked` integration test rebaked colliders and navigation, matched all four files byte for byte, checked selected simulation fields and returned both pinned gameplay digests. It skips the presentation half. |

### Reproduce the line-78 checks

The first command checks the retained report and pin list with only Python 3.9+. The second runs the two probes and all 248 line-78 `sapphire_zone` tests, including the eight shipped document controls. The third adds both gameplay loaders, the navigation compatibility check and four pipeline tests. The two flags also work independently.

```sh
python3 -ISB designs/tools/zone/current.py
python3 -ISB designs/tools/zone/current.py --engine /path/to/sapphire
python3 -ISB designs/tools/zone/current.py --engine /path/to/sapphire --build-gameplay --pipeline
```

Use trusted local Git objects for the [26 exact revisions](history.txt), Git with `--no-lazy-fetch`, tar, Rust 1.99.0 under rustup and a populated offline Cargo cache. The [runner](current.py) extracts Git archives into separate temporary trees and builds with `--frozen -j 2` and optimization disabled. No checkout is required. Each input SHA-256 covers the nine files in basename order, encoded as basename, NUL, little-endian 64-bit byte count and contents. The runner also checks the 32-byte zone envelopes, schema versions, byte counts, exact output rows, test names and results.

These measurements cover M6 inputs to [D15](../../subsystems/02-rendering-and-world/m7-d15-biomes-weather-procedural-worlds.md). Repeat against the release and the first M7 writer at v34. Foliage v9, scene overrides, rendering and device evidence remain outside this check.

## Earlier v31 regression

**Both older cooks upgrade directly to the exact v31 bytes for both proving zones.** The [macOS ARM64 run](zone_arm64.txt) used Rust 1.99.0 and the development reader at `b04f89ad8`. The [native test](zone_handoff.rs) pins the full `ZoneSimulation` v5 digest using each revision’s baked collider set and navigation mesh, plus the cooked cart yard encounter for the ground.

| Zone | v29 bytes · bed1a153d | v30 bytes · a73ae4fcc | v31 bytes · b04f89ad8 | v5 digest at all three |
|---|---:|---:|---:|---|
| proving_ground | 38,868 | 38,876 | 38,884 | `a718805421f1f279` |
| proving_hub | 6,636 | 6,644 | 6,652 | `f86cfde088b0ae1b` |

The [independent check](verify_gameplay.rs) matched each prebuilt gameplay library’s embedded `.szone`, `.scol` and `.snav` files to its pin, then reproduced these digests with `BakedZone::load().digest()`. The upstream `shipped_digests` test separately protects eight zone documents using asset ID stand-ins and a placeholder exit pack. Its expected numbers differ by design.

### Controls

- The six baked files have empty floaters and absent froxels after reading. Of the 235 upstream tests, the synthetic v29 and v30 upgrade cases check weather overrides and preservation of a nonempty floater list respectively.
- The two additional tests cover those six files and a v31 proving-ground variant. The variant parses the RON field, assigns it to the native zone and writes and reads the archive. Absence stays off. `Some(())` stays present with share zero. Explicit 0, 0.375 and 1 also retain the digest. Both document and archive readers reject −0.01, 1.01, NaN and both infinities.
- All 136,560 strict prefixes fail the envelope check. Six more cases retain a valid header over just 16 payload bytes. The old-version upgrades reject these. For v31, `Zone::upgrade` returns `Ok(None)` even for these short archives and the invalid shares. **Always call `Zone::read` on the selected bytes** to validate a current-version payload.

### Reproduce

Use a trusted local Sapphire Git repository containing the three [pins](../m7_check.py), Git with `--no-lazy-fetch`, tar, Python 3.9+, rustup with 1.99.0 installed and a populated Cargo cache. The [runner](check.py) reads Git objects, builds in temporary storage with `cargo test --frozen -j 3` and compares the six rows and test counts. It leaves the engine checkout untouched.

```sh
python3 -ISB designs/tools/zone/check.py --engine /path/to/sapphire
```

For the independent gameplay check, let Cargo compile the probe against each revision. This takes three additional offline builds. Each runs in its own temporary source archive and target directory. The runner discards one build before starting the next. It requires both zone names, both full digests and all six embedded asset comparisons at every revision.

```sh
python3 -ISB designs/tools/zone/check.py --engine /path/to/sapphire --build-gameplay
```

To reuse three trusted Rust 1.99.0 replay builds instead, append `--gameplay "$V29" "$V30" "$V31"` to the first command. For each pin use a separate target directory and the exact `libsapphire_gameplay-*.rlib` listed under `filenames` in the `sapphire_gameplay` compiler artifact from `cargo +1.99.0 build --frozen -p sapphire_replay --message-format=json`. Keep its sibling dependencies intact. A reused directory can hold several variants, including ones with stale dependencies. Picking by name or age can fail with Rust error E0463. Use `--build-gameplay` if provenance is uncertain.

Engine code, original tests and baked fixtures belong to [Sapphire](https://github.com/nameless525/sapphire/tree/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_zone) © 2026 nameless525. The runner uses them from the local repository.
