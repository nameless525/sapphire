# G13 indoor speech

A watchman in room 1 can hear a flood warning from room 0 through the middle opening. Closing it changes what the watchman knows. This example keeps both people fixed, with 0.5 m from each person to each door. Normal speech is clear through 7 m at up to 6 dB of loss. [D18](../../subsystems/02-rendering-and-world/m7-d18-dynamic-navmesh-tactical-ai.md) defines the full redaction matrix.

| Route | Between rooms | Including endpoints | Loss | Receipt |
|---|---:|---:|---:|---|
| Least loss | 8 m | 9 m | 1 dB | Inaudible |
| Middle | 5 m | 6 m | 5 dB | Clear, subject to permission |
| Shortest | 3 m | 4 m | 13 dB | Inaudible |
| Shortest in the alternate closing | 3 m | 4 m | 8 dB | Muffled, presence only |

The two cached extrema miss the clear warning. The opposite error occurs when one opening borrows another’s shorter endpoint distance. The [tests](tests.rs) exercise both, plus a low-loss closed pane, a dominated direct whisper route, a returning walk that matters, 255 sentinels, stale leases, a full listener buffer and refusal at one unit below the admission bound.

## Replay

From the kit root run the standard [native wrapper](../test_m7_world_render_core_v2.py) or use the dedicated switches. On x86-64 add `-C target-feature=-fma` to both compiler commands.

```sh
out=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/world_render_core_v2.rs -o "$out/world"
"$out/world" --hearing-witness
"$out/world" --hearing
"$out/world" --kernel G13 --json
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings --test designs/tools/world_render_core_v2.rs -o "$out/tests"
"$out/tests" hearing:: --test-threads=1
```

`--hearing-witness` emits private test evidence for the opening and two possible closings. Its `band` field names the received level. Numeric fields are null when inaudible. Route and emitter data remain private to the owner. Run guest projection and grants separately before exposing any event or count. Never infer a permitted fact from a cue or from the existence of a path.

## Why the answer is exact

1. [Snapshot::cook](mod.rs) validates 16 rooms of up to 16 directed doors each. L4 must validate room existence, reverse pairing, both actor generations and all endpoint bindings. Parallel doors must have the same stable relative order on both sides. Each directed crossing has a nonnegative distance rounded up in quarter metres, a loss in half dB, actual open state, a blocker, a presence-only restriction and a continuation stop. Inputs are immutable for a committed cell revision and rollback epoch. Keep the submission’s S0 witnesses across S1 edits. Evaluate new S2 senses and S3 replies against their own committed cuts. L4 supplies the eligible bit after the exterior sound check and frozen-actor exclusion, plus separate permission to disclose.
2. Walk up to three edges once per speaker. Include that route’s actual first-door distance before comparing any prefixes. Reject a whisper beyond one open direct hop. Its direct flag requires at most 6 half-dB steps across the aperture. The overall whisper ceiling is 6 dB. Same-room distance is an independent input.
3. For each destination aperture keep two minima, one for paths eligible for Clear and one for any audible path. Rank each by distance, loss, hops and local edge sequence. The listener’s last leg adds the same amount to every route in **one aperture**. Therefore if the shortest eligible path there exceeds the distance ceiling, every other eligible path there also fails. Compare all exits, rank Clear before Muffled, and apply disclosure independently. Stronger cues cannot displace clear speech.
4. Record each arrival before considering any pruning. Suppress only extensions when a previously extended prefix reached the same room with the same transmission eligibility, at least as many hops left, no greater loss, and a no-worse distance and tie key. All legal suffixes then remain legal with no worse result. A return to the source can skip a final door only if starting at that door costs no more than the round trip. These proofs require the stated per-crossing model. If a continuation depends on the incoming angle, door pair, or a different acoustic profile, use the owner’s full traversal with that state.
5. The [independent reference](controls.rs) enumerates raw walks with nested loops. It recomputes distances, reverse ordinals, eligibility, thresholds, endpoint costs and tie order. It never reads the cooked graph or signal cache. The seeded comparison covers 64 graphs × 3 bands × 16 sources × 16 destinations and reversed listener order. The historical G13 scorecard still times the homogeneous open grid. The constant-time shortcut is signal-only and checks both endpoint arrays and the lease. Its two extrema also have to match exhaustive sums.

## Admission and measurement

The prototype preflights the entire event. A full source has at most `16 + 256 + 4,096 = 4,368` directed crossings, plus 16 exit comparisons per listener. At 256 listeners the limit is 8,464 such units. A rejected request clears all supplied outputs and returns an error. Larger cells need the separately admitted general traversal. No elapsed-time or tier guarantee follows from these units.

The shared `PortalAcousticCacheV2` remains 2,256 B. The general path needs a 1,084 B immutable snapshot per installed revision, 2,212 B of transient field data per simultaneous speaker and, in this build, 48 B per event, 20 B per listener input and 8 B per private result. Count caller leases, raw geometry, actor bindings, stack frames, masks, old revisions during swaps and any staging separately. There are no dynamic containers in the search. Validate the real worker stack and allocation guard before admitting this path. The module does not reserve new Pool 5 pages.

The paired control traverses the same graph once per source, with identical range and blocker checks, aperture summaries, 64 listeners, tie order, redaction and output writes. It disables only the extra extension proofs. Both arms include preflight. The rebuilt variant also validates and cooks the graph for each event. Every output is checked against the independent reference before timing. An alternating AB/BA run takes 21 rounds of 128 calls, checks the digest outside each round and reports median wall time in µs. This is a synthetic native experiment separate from the uncached G13 scorecard.

| Fixture | Directed crossings, control → candidate | Median paired cut, installed | Rebuilt every call |
|---|---:|---:|---:|
| 4 × 4 market, two extra doors | 136 → 73 | 14.4% | 10.0% |
| Dense 16-room graph, 16 doors each | 4,368 → 1,376 | 53.2% | 40.8% |
| 16 identical parallel doors | 4,368 → 32 | 82.7% | 82.4% |
| 16 opposing distance/loss choices | 4,368 → 288 | 80.1% | 75.0% |
| Same choices, one 21.5 m source leg | 4,128 → 3,920 | 42.9% | 37.8% |

These are medians of 11 per-process paired percentage changes on a shared Apple ARM64 host with Rust 1.99.0. The installed market case lost one comparison. Crossing counts include an inspected door even when its leg test avoids the remaining work. Times vary with host load and do not establish a shipping budget.

## Audio and speech have different objectives

[O8](../ops_studio_v2/audio_dsp.rs) minimizes loss within range for presentation. A private certificate in the upper 16 bits of its local cache flags identifies rows where no third incomparable cost was discarded. Low bits retain the dirty mask. On import clear every certificate and rebuild untrusted rows before use. Even the two extrema have to come from all feasible prefixes. A change invalidates sources up to two hops from either end, since the door itself consumes one of three hops. With common endpoint costs, an uncertified pair still proves a fit of the least-loss route, a miss below the minimum distance or a hit at exactly that minimum. Other queries use the full bounded walk before publication, including endpoints that vary by aperture. The four-door O8 fixture visits at most 84 crossings per fallback. S95’s third route costs 7.5 dB less than the raw two-slot choice. The published error is zero across the reference sweep. Callback, filtering, physical aperture positions, device cost and WAV parity remain separate checks.
