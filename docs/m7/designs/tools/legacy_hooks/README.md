# Native M6 hook controls

This opt-in companion to [D35](../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md#porting-a-fight-script) checks the live G1 host behind the [flag](../test_m7_flag_schema.py) and [clock](../test_m7_legacy_slowmo.py) fixtures. The regular Python checks remain independent of Rust.

From the research root, supply a local engine checkout at commit `185b06b484655979c4fe93ca5cab5c281037c3d1`.

```sh
python3 -ISB designs/tools/legacy_hooks/run.py --engine "$ENGINE"
```

Use Python 3.9+, Git with `--no-lazy-fetch`, rustup with Rust 1.99.0 already installed, a host C++ toolchain and a populated Cargo cache for this lockfile. The runner rejects a different HEAD. It exports committed workspace inputs with lazy fetching disabled, adds [probe.rs](probe.rs) as a temporary binary in the exported `sapphire_script` crate and builds with `--frozen --offline`. Missing objects or dependencies stop the run. The original checkout and its target directory stay untouched. Choose a temporary directory outside the checkout. The export and target are removed on exit.

Each probe cooks Luau, attaches a host with default limits and fires a beat every step with idle inputs. Rust checks results at each step and prints deterministic counters and script digests. The runner compares two fresh processes byte for byte and checks the SHA-256 of their stdout against [run.py](run.py). Inspect any drift before changing the expectation. A script digest covers script state only. Flag values, scale occupancy and world deltas have separate assertions.

| Scenario | What the probe checks |
| --- | --- |
| Ward market, 390 queue boundaries | Fight fills 0 through 64 slots with marks. Warrior fills the rest or attempts one more with a flag write, a valid slowdown or rate 3. Each family applies 6,240 commands and discards 2,080. Overflow restores the earlier board write even when the later hook had no successful pushes. |
| Arena, 17 argument controls | Two marks surround signed extremes, fractions, width errors, cancellation and wrong types. A non-number faults and supplies zero. A valid zero argument can queue a third command before rollback. Numeric overflow leaves two to discard. |
| Arena, 257 flag names | Four drains of 64 explicit zeroes fill the table. Two new-key refusals bracket a successful update. A later 65-write queue overflow adds no table refusal. The next read returns −3 and 0. |
| Ward market, two binding orders | Fight and Warrior reverse the names at places 1 and 2. Both write place 1. The second hook sees the first board change immediately and the prior flag snapshot. Both orders recover the two distinct values on the next beat and produce the same digest. |
| Arena, three clock rates | A tick 2 request at 500 changes world deltas only at ticks 4 and 5. Rate 1000 still runs a countdown. Rate 3 drains but never starts one. |
| Arena, two scale capacities | Seven neutral entries allow a 500 request and a 250 replacement. Eight cause one refusal. Freeing a slot after tick 3 allows the 250 request. Tick 4 through 6 deltas are `[500,250,1000]` and `[1000,250,1000]` subticks respectively. |

The relevant M6 implementations are `crates/sapphire_script/src/{bindings,api,host}.rs` and `crates/sapphire_gameplay/src/{script,flags,resolve/time}.rs`. The probe exercises the pinned desktop host. M7 v4 lowering, save migration, concurrent clients and target release performance still need their own verification.

## Local cost

On macOS arm64 with Rust 1.99.0, cached dependencies and an empty target directory, one two-job run spent 0.74 s exporting, 60.28 s building and 1.62 s then 1.15 s running the checks. The exported source measured 124.1 MiB and the built target 1,066.2 MiB in logical file sizes. Allow extra space for build intermediates. These timings include launching each probe process and exclude cleanup.

The default uses an unoptimized dev build to reduce setup time. Add `--engine-opt` to keep the engine's dev optimization levels. Both modes disable incremental compilation and debug information and retain Luau's `-ffp-contract=off`. A separate local build with workspace optimization produced the same probe output. Its initial two-job dependency build with the queue sweep took about 217 s. Treat these single-machine samples as setup estimates only.
