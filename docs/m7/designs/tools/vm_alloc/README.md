# Luau hook allocation study

On the ARM64 M6 replays, **borrowing the function handle removed eight requests totaling 128 B inside hooks**. It also exposed two failing allocation tests. The borrowed API is an experiment in a temporary copy of mlua. The pinned engine and the installed dependency stay unchanged.

| Build | Requests in 239 hooks | Added setup clones | Host requests inside fixed steps |
|---|---:|---:|---:|
| [M6 baseline](hook_counts.txt) | 8 / 128 B | 0 | 0 |
| [Clone and drop at bind](warm.txt) | 0 | 13 / 208 B | 0 |
| [Borrowed reset](borrowed.txt) | 0 | 0 | 0 |

Each pass played 52 recordings across 32 scenario IDs for 90,558 steps. Nine runs attached a script host. Five Knell Colossus handles never fired, so preparing all handles spent 80 B more across these runs. The single busiest hook requested one allocation. None of these figures measure latency, resident memory, all setup costs or Luau allocations inside an existing page.

## Repeat

Run from the research root. The first two commands work offline with Python 3.9+ alone. The third builds each variant separately from a trusted local Git repository containing [the pinned commit](https://github.com/nameless525/sapphire/tree/185b06b484655979c4fe93ca5cab5c281037c3d1).

```sh
python3 -ISB designs/tools/vm_alloc/check.py
python3 -ISB designs/tools/test_m7_vm_alloc.py
python3 -ISB designs/tools/vm_alloc/check.py --engine /path/to/sapphire
```

Native comparison requires arm64 macOS, Git, tar, rustup with Rust 1.99.0, a C++ compiler and cached Cargo dependencies, including the mlua 0.12.2 crate archive. The [driver](check.py) exports only the requested commit, validates the 52 recordings and both archived trails, and builds with Cargo `--frozen` in a fresh temporary target for each export. No prebuilt runner or existing target is accepted. The driver checks each variant twice. A mismatch of pin, architecture, mode, script path, counts or trail fails the run.

The [observer](hook_counts.rs) verifies that the per-thread counting allocator is installed. It checks the replay gate, exact lengths, all recorded checkpoints and intermediate low-16 fingerprints. Each run also writes a temporary 725,815-byte stream in replay name order. Each ASCII name ends in NUL, followed by the little-endian u32 step count and every little-endian u64 state checksum starting at tick zero. All six streams matched across 90,610 states per pass with SHA-256 `f3d2e9b5e1ab51f3405bdd16623bc778149760220614c45cc828cb7db15c9f35`.

## Attribution

The fixed-step host gate excludes VM-scoped work, other threads and between-step collection. The observer samples the engine's `ScriptStats` outside each step. It checks the attached source against the scenario binding, verifies zero failed, skipped or interrupt-limited hooks and zero discarded commands, and counts 29,918 collection steps separately. Each allocation line names a tick and the number of hooks on that tick. Multi-hook ticks alone cannot identify which hook allocated.

* `arena-scripted` had 216 hooks and requested 16 B each at ticks 1, 26, 60, 92 and 472.
* `dialogue-flag` had 20 hooks and requested 16 B at tick 30.
* `ward-terrace` and `ward-whole-walk` ran three Knell hooks between them. Their first requests occurred at ticks 1,675 and 13,227. The latter recording plays scenario `ward-run`.

The [M6 reset path](https://github.com/nameless525/sapphire/blob/185b06b484655979c4fe93ca5cab5c281037c3d1/crates/sapphire_script/src/vm.rs#L509-L518) clones a function under VM attribution. In mlua 0.12.2, `src/function.rs` lines 100–102 and `src/types/value_ref.rs` lines 39–46 and 88–108 show how the first clone promotes a unique handle to a shared counter. A VM-scoped request can therefore come from Rust bookkeeping. The [warm fragment](warm.inc.rs) measures only that clone and drop per bound handler. The [borrowed experiment](borrow.py) checks the cached crate against the original lock checksum and adds `Thread::reset_ref(&Function)` in a private copy. Existing owned reset forwards to the same body. The hook resets (`vm.rs` lines 510 and 518) and the condition resets (lines 541 and 550) call it. Both the initial reset and yielded cleanup borrow the existing handle, preserving ownership, VM identity and reentry checks. The captures count hooks only, so they do not show what the condition resets save. Only the temporary manifest and lock select the local crate. This requires dependency review before adoption.

## Allocation controls

The [test comparison](controls.txt) records all 106 library and integration cases for the borrowed build. With the original fixtures, two tests fail at `crates/sapphire_script/tests/boundaries.rs` lines 190 and 462. The [control runner](controls.py) requires those exact failures. A separate run reserves 128 slots with `table.create(128)` at lines 178, 447 and 451, retaining the 32 writes and every assertion. All 106 pass with that setup. The original engine passes both sets. These counts exclude doctests.

The [independent probe](positive.rs) explains the failures. In its [results](positive.txt), each pair is requests/bytes. With an empty initial table, the first baseline call requests only 16 B. Preparing the handle or borrowing it reduces that first call to zero. The next call still requests a 16,360 B page. Reserving 128 slots makes the borrowed first call request 2,048 B while the computed board value stays 42. General scripts can still allocate. Keep the original failures visible until the attribution tests and any new API have been reviewed.

## Luau v5.0 `onallocate` Probe (`BUG-02` Resolution)

External allocator counters (`CountingAllocator` / `lua_Alloc`) cannot see Luau allocations carved inside an already-allocated GC page. The additive [onallocate probe](onallocate_probe.cpp) pairs Luau 0.740's `lua_callbacks(L)->onallocate` callback with [`SapphireVmSlab`](../luau_vm/slab_alloc.hpp) across three controls (executed by [`test_m7_luau_v5_native.py`](../test_m7_luau_v5_native.py)):

1. **Page-internal visibility:** Allocates a `LuaTable` inside a warmed Luau page where `ext_allocs == 0`, proving `onallocate` catches the internal allocation (`onallocate_events >= 1`).
2. **Closure-clone detection:** Clones a bound closure (`lua_clonefunction`), proving `onallocate` immediately attributes the per-hook allocation.
3. **v5.0 zero-alloc steady hooks:** Invokes 1,000 hooks using borrowed references, tagged 64-bit `Handle64` lightuserdata, and `QueryBuffer64` SoA on `SapphireVmSlab` with growth denial armed, verifying `os_allocs == 0`, `ext_allocs == 0`, and `onallocate_events == 0`.
