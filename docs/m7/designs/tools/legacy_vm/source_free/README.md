# Knell setup without embedded enemy source

The [parent proof](../README.md) identified an 825 B source leak. This separate ED12 control tests the proposed fix on a private M6 copy. Keep the original proof as a positive control.

Run from the research root with the [parent prerequisites](../README.md#repeat), a trusted checkout and the system `patch` tool.

```sh
python3 -ISB designs/tools/legacy_vm/source_free/run.py --engine /path/to/sapphire
```

The driver copies the needed workspace and content directories, builds separate compiler and gameplay variants in a temporary Cargo target and removes the copy on exit. Builds use Rust 1.99.0 with `--frozen --offline -j2`. No shipped code changes.

## Why the lookup matters

In [M6 scenario selection](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_script/src/scenarios.rs#L75-L96), `document.scripts().unwrap_or_default()` discards the error. The [plain document branch](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_gameplay/src/replay/scenario.rs#L295-L308) sets up the cast without another script check. The negative control removes the script and sidecar rows from the embedded documents while retaining the enemy reference.

The [scratch patch](fixture.patch) emits a separate ID and path index and returns the ID in place of source. The [probe](probe.rs) checks every document before setup, refuses lookup errors and requires exact identity and bytecode before loading. Only a successful empty list denotes no scripts. Production must apply that rule at every entry point including restore and reload.

## Observations on macOS arm64

Of 27 scenario documents, six named Knell. Removing the embedded rows alone let all six start without scripts. We then generated the index and removed the source file from the reader build. All six matched M6 on move set 3, table hash and initial checksum. The M6 cook produced 297 B of raw bytecode with a [pinned SHA-256](run.py#L17). The reader contained no complete copy of the 825 B source. The symbol checks found `luau_load` and no compiler, parser, `mlua` or `sapphire_script` matches.

All 18 refusals occurred before scenario setup. Each of the six cases refused a missing index row, a missing payload and a one-bit change to the payload.

## Scope

The [VM check](load.cpp) runs the returned-table initializer and verifies `on_phase` plus the two ordered names. It closes the VM and registers the verified kind and chunk hash with gameplay for comparison. The [setup rows](setup.txt) give scenario name, move set, table hash and initial checksum. No phase dispatch, step trace, full game link, pack authentication, shipping size claim or other platform coverage. The pinned digest is for this one trusted local cook. The harness reports refusals per scenario and checks the complete output.
