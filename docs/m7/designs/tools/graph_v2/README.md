# A5c · Frozen animation playback

[Handoff](../../m7-plan.md#m6-handoff) · [Acceptance](../../m7-acceptance.md#m6-evidence) · [Test-only patch](state-label.patch) · [Per-graph records](v8_arm64.csv) · [Reproduction](check.py)

**Closed at the tag.** `v0.3.0` passes, unmodified, in both profiles ([the run](#at-the-tag)). What follows is how it failed before.

On M6 development commit `b04f89a` the [v1 compatibility test](https://github.com/nameless525/sapphire/blob/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_body_pose/src/graph/v2_tests.rs#L175-L201) passes in the dev test profile and fails in release. All seven fixed digests match. All seven presentation digests differ. The failure reproduces in isolation and in the wider suite. The [local patch](state-label.patch) restores every original pair in both profiles. M6 fixed the test in `4e9b7f709`, before `v0.3.0`.

**Line 47.** On [`4aee1aae`](https://github.com/nameless525/sapphire/blob/4aee1aaee375e10e34b6fc1e17b08b90ef66b5fb/crates/sapphire_body_pose/src/graph/v2_tests.rs#L132-L200) the unmodified release test again produced the exact seven `stock_release` values in the table. Retain the original labels, inputs and expected digests. The patch only changes the test’s state spelling lookup. The upstream test was fixed later, in `4e9b7f709`.

**Line 77.** On `08a724504` the unmodified test again fails in release with the same seven `stock_release` values and passes in dev. The patch still applies cleanly. With it the test passes in release and dev. `4e9b7f709` fixed it after this line. Rerun with `python3 -ISB designs/tools/graph_v2/check.py --engine ../.. --rev 08a724504`.

**Line 78.** The 2026-12-24 ARM64 run on `0d3897b4` reproduced the same seven unmodified release mismatches. The bound-label patch in the disposable test tree restored every fixed and presentation pair on fresh compiles and historical v8 input in both profiles. The exhaustive reader rejected all 11,004 strict prefixes. The upstream fix followed in `4e9b7f709`. The [tag's run](#at-the-tag) closed it.

<a id="at-the-tag"></a>**`v0.3.0`.** On 2026-12-28 the tag's commit, `d9cc22781`, passed on macOS ARM64 with nothing patched:

- `cargo test -p sapphire_body_pose --locked every_frozen_graph_plays_what_version_1_played`, in dev and again with `--release`: one test each, passed.
- `check.py --engine ../.. --expect-fixed --rev v0.3.0 --exhaustive`: all seven graphs in dev and in release, compiled again and read from their archives, whose hashes match. It rejected every strict prefix.

Since line 78 the session those graphs play (`crates/sapphire_body_pose/tests/support/humanoid.rs`) changed only in its `use` lines, when the pose types moved to their own crate. [The check](../m7_frozen_graphs.py) knows both files by hash and refuses a third.

## What went wrong

The [test](https://github.com/nameless525/sapphire/blob/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_body_pose/src/graph/v2_tests.rs#L132-L148) hashes the text printed by `player.state()`. [Name formatting](https://github.com/nameless525/sapphire/blob/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_core/src/name.rs#L70-L79) yields an interned spelling when known under debug assertions and a hexadecimal ID in release. The bytes differ even when both players reach the same state.

Use the existing [GraphPlayer label lookup](https://github.com/nameless525/sapphire/blob/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_body_pose/src/graph/debug.rs#L372-L383). Binding [retains the text](https://github.com/nameless525/sapphire/blob/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_body_pose/src/graph/program.rs#L68-L73) for every state. Fail on a missing label or if hashing it gives a different ID. Feed its UTF-8 bytes into the existing digest. The search runs in the test harness. This changes one test helper and leaves the simulation, presentation runtime, test inputs, hash algorithm and all fourteen expected digest values intact. Reading the state name independently from the compiled program at the selected state index also passed.

## What ran

Apple silicon, macOS ARM64, Rust 1.99.0, frozen Cargo dependencies, default package features, one test thread. Each row covers the same seven selected packages and 33 test binaries, including integration tests and test-enabled examples. Release explicitly includes the four cases ignored in dev, three timing printers and the terrain landing sweep. No timing credit is taken.

| Development tree | Profile | Passed | Failed | Ignored |
|---|---|---:|---:|---:|
| Original | Dev | 1,387 | 0 | 4 |
| Original | Release | 1,390 | 1 | 0 |
| Label patch only | Dev | 1,387 | 0 | 4 |
| Label patch only | Release | 1,391 | 0 | 0 |

**Archived inputs.** The [existing fixture loader](https://github.com/nameless525/sapphire/blob/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_body_pose/src/graph/v2_tests.rs#L150-L173) recompiles source. To check archives independently, [export](v8_handoff.rs) the seven [frozen graphs](https://github.com/nameless525/sapphire/blob/bed1a153d8de9b81fabaffc868fb7fb60684687b/crates/sapphire_body_pose/tests/support/humanoid.rs#L213-L230) through the historical `bed1a153d` compiler as simulation programs. Pin each output’s SHA-256, then read the bytes with [the development reader](https://github.com/nameless525/sapphire/blob/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_assets/src/graph/v2/program.rs#L568-L580) and bind the restored program. Both the development recook and the read/write round trip matched all historical bytes. These fixtures were produced during this review from pinned sources. They do not represent every previously shipped asset.

| Graph | v8 bytes | Scripted frames | Fixed digest | Presentation digest | Original release presentation |
|---|---:|---:|---|---|---|
| crowd | 724 | 1078 | `667279b64c9218b5` | `c6212f18d6c2afc6` | `243eedc1a6fd919c` |
| warrior | 1308 | 1136 | `5ef1844f2257309e` | `128750ea9c42cfeb` | `d4afb88743182dcb` |
| hero | 1412 | 1192 | `677da6696679be33` | `60b07dde19995b2e` | `d1f12589cb91ac0a` |
| boss | 1196 | 1154 | `41d3096e1ec10102` | `635af86ce5f11c7f` | `1550f45a7857629d` |
| lancer | 1364 | 1145 | `e154eb742d99313d` | `8a25ea98e032317a` | `67d0d2f9a71ab0af` |
| wren | 1468 | 1201 | `4493f9c45842eab6` | `92412dae1049254a` | `cf4adaca3c80971f` |
| heroine | 3532 | 1318 | `b401d98fb0c16085` | `e2ae71cc0f1a1f9f` | `8b6c7ae892afb9c4` |
| **Total** | **11,004** | **8,224** | 7/7 match | 7/7 after patch | 0/7 before patch |

Each profile replayed all 8,224 archived frames, checked reachability, rejected every structural cut point (all 11,004 prefixes with `--exhaustive`), all seven extra-byte cases and fourteen v7/v9 header substitutions. Those refusals describe the M6 reader. M7 must explicitly admit its own v9 bytes. The [v1 pins](https://github.com/nameless525/sapphire/blob/b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d/crates/sapphire_body_pose/src/graph/v2_tests.rs#L13-L19) cover fixed history and selected presentation observations using synthetic clips. They leave presentation poses, weights and targets to separate goldens. The current foot-contact field is still formatted with Rust `Debug`. Retain its old spelling for the v1 comparison and use a versioned, typed field in any new durable trace.

## Reproduce

Use a trusted local Sapphire repository with the [first three M6 revisions](../../m7-optimization.md#m6-playback) for the default run or the first five for `--line47`, Rust 1.99.0, Git, tar and the locked Cargo dependencies already cached. From the kit root run

```sh
python3 -ISB designs/tools/graph_v2/check.py --engine ../..
python3 -ISB designs/tools/graph_v2/check.py --engine ../.. --line47
python3 -ISB designs/tools/graph_v2/check.py --engine ../.. --rev 0d3897b4 --exhaustive
```

The first command tests `b04f89ad8`. The second tests `4aee1aae` with the same historical v8 inputs. The third adds the line 78 target to the default historical inputs and checks every truncation. `--expect-fixed --rev v0.3.0 --exhaustive` is for the unmodified tag alone. The runner builds the focused tests in temporary Git archives. It requires the original dev success, the precise release failure, and both repaired results for fresh and archived programs. A different failure, missing case, changed graph, or release run filtered to zero tests fails the check. Cargo reports its expected original failure during the run. Read the final process status. The normal [M7 check](../m7_check.py) with `--engine` verifies source identities, fixture order, patch application and unchanged digests without running this native build.

For the wider comparison use a disposable archive of `b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d` without the archive probe. Run the commands below from that archive before and after applying only [state-label.patch](state-label.patch) there with `git apply --whitespace=error-all`. The original second command should report the single A5c failure.

```sh
set -- -p sapphire_look -p sapphire_physics -p sapphire_body_pose -p sapphire_colliders \
       -p sapphire_assets -p sapphire_anim -p sapphire_vfx
cargo +1.99.0 test --frozen -j 3 "$@" --tests --no-fail-fast -- --test-threads=1
cargo +1.99.0 test --frozen -j 3 --release "$@" --tests --no-fail-fast -- --test-threads=1 --include-ignored
```

## M7 follow-through

The tag has the fix. Repeat A5c at Q3 and AK0. At S30 and S88, replay the old programs after migration and compare them to fresh v9 exports with new operations off. Compare behavior across versions, then measure the enabled features separately. A profile difference must never authorize a new baseline. Preserve old fixture hashes, test outputs, the first divergence and the build identities with the receipt.
