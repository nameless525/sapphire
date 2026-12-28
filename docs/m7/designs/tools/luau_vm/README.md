# Luau 0.740 stack retention and debugger probes

Both probes run offline. The [debugger controls](#debugger-controls) build independently of the stack experiment.

## Stack retention

Run from the repository root with Python 3.9+, POSIX `patch`, a C++17 compiler (`CXX` or `c++`) and the cached `luau0-src-0.22.0+luau740` crate under `CARGO_HOME` (default `~/.cargo`).

```sh
python3 -B designs/tools/luau_vm/probe.py
```

The [driver](probe.py) uses the [pilot source digest](../luau_check.py) and builds in a temporary copy. Both variants use the [D35](../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md) tag, memory category, callback storage, C stack, longjmp and 4,096-byte page settings with FP contraction off. Only the second build replaces the stock resize logic with [reservation floors](floors.patch). The compiler prepares a fixed chain before measurement. The [probe](probe.cpp) opens no libraries and runs interpreted code.

The chain occupies 64 CallInfo entries including the base frame, 62 Luau functions and one C leaf. The leaf fills to offset 255. Luau grows at equality, so this request needs 256 usable slots plus five extra. A deliberate numeric error takes the top to 256. Both threads stay rooted on the main stack. After a guarded warm call, the probe pops the result and collects the idle threads four times. It counts a success, an error and another success with reset after each, then repeats with full GC before each guarded call.

### Observed on arm64 macOS with Apple Clang 17, release mode

Each pair gives CallInfo entries and physical TValue slots.

| Point | Stock entry | Protected entry | Ordinary sibling in both |
|---|---:|---:|---:|
| Warm | 64/261 | 64/261 | 64/261 |
| First GC | 32/135 | 64/261 | 32/135 |
| Second through fourth GC | 16/72 | 64/261 | 16/72 |
| Reset | 8/45 | 64/261 | 8/45 |

Stock recorded 4, 5 and 5 successful VM growth operations, plus two resize events per reset. Denying external allocator growth returned `LUA_ERRMEM` before reaching the leaf. Stock reset was counted with denial disabled because it may allocate. The protected thread returned `LUA_OK`, `LUA_ERRRUN`, `LUA_OK` with zero VM allocation events and zero external allocator calls through each reset, including under denial. Removing one frame or one usable slot separately produced `LUA_ERRMEM`. GC also reclaimed excess above both floors.

After GC four the protected run held 37,070 logical VM bytes versus 31,742 (+5,328). Live bytes requested from the allocator rose from 64,080 to 70,176 (+6,096) due to page and size-class effects. The stock run peaked at 76,272 requested bytes and the protected run at 118,112, which includes the later eight-thread checks. Both closed to zero. The live totals include both threads and the fixture. They measure neither system memory commitment nor clean VM size.

The host keeps an inline 128 B table of eight 16-byte thread reservations in allocator context, clears borrowed thread data after execution and removes a reservation before releasing its root. The patch clamps shrink requests, clears unused CallInfo tops, and limits the `lua_resetthread` wipe to the used part of the stack. A production host must validate limits, reserve off-step under protected error handling, reject over-budget calls, and budget retained storage, stack clearing and GC work. The guard sees external growth requests. VM callbacks count successful internal allocations even within existing pages. This probe does not cover fuel exhaustion, yields, JIT, general fault cleanup, engine allocation guards or timing.

## Debugger controls

Run the [debugger driver](dap.py) separately with the same cached source and compiler. It verifies the crate digest and builds the [standalone probe](dap.cpp) in temporary storage against unmodified Luau 0.740. It needs no stack patch, engine or debugger client.

```sh
python3 -B designs/tools/luau_vm/dap.py
```

The first control compiles `local x = effect()` on line 3 after two comments, with `return x` on line 4. Both breakpoint requests target the same closure. The first callback calls `lua_break`. If paused, the host calls `lua_resume` once more and lets the next callback return normally. On arm64 macOS with Apple Clang 17 and Luau optimization level 2 the probe observed the following.

| Debug level | Local names | Requested line 3 | Requested line 1 | First resume | Callbacks | Effects |
|---|---|---:|---:|---|---:|---:|
| 0 | none | −1 | −1 | `LUA_OK` | 0 | 1 |
| 1 | none | 3 | 3 | `LUA_BREAK` | 2 | 1 |
| 2 | `x` | 3 | 3 | `LUA_BREAK` | 2 | 1 |

The paused runs had zero effects at both callbacks. A request beyond the last line returned −1 at every level. The second control compiles `local c = 17` followed by `return function() return c end`. At levels 0 and 1 the parent contains three instruction words and the child has no upvalues. At level 2 the parent contains five words and the child captures `c`. This change rules out assuming interchangeable code layouts.

The third control uses a separate level-0 state. For this fixed fixture it checks the opcode layout and accepts only line 3 at word PC 1, the `GETIMPORT` entry. It rejects line 1 and AUX word 2. The public `lua_singlestep` switch and `debugstep` callback observe dispatch without modifying any instruction. The current PC read uses the pinned private [hook convention](https://github.com/luau-lang/luau/blob/c0e346edd89066b44dca174c9f54ce84c746a540/VM/src/lvmexecute.cpp#L180-L199). The hook counts the stop synchronously and returns. Before attach, during attach and after detach, each invocation attempted one host call. With credits 1, 0 and 1, each sequence produced one effect, a protected error without an effect, then one effect. Attached calls observed one stop apiece. Detached calls observed none.

This checks one hand-mapped site and a mock host debit. [D41](../../subsystems/05-ux-studio-and-liveops/m7-d41-aaa-studio-pipeline-debugger-accessibility.md) still requires real sidecar generation and authentication, DAP pause and stepping, transaction and fuel parity, release isolation and timing.

## Luau v5.0 Upgrades (`ThreadFloorSlot[8]`, Dirty-Watermark Reset, `.smap` Parity & `v5_bench`)

1. **Multi-thread floor table (`ThreadFloorSlot[8]`) + sound dirty-watermark reset ([`floors.patch`](floors.patch), [`probe.cpp`](probe.cpp)):** Replaces the single-thread reservation with an 8-slot inline `128 B` table (`8 × 16 B`) protecting up to 8 concurrent Sim/Stage/worker coroutines per VM, and tracks per-invocation stack high-water mark including `base_ci[0].top` in `lua_resetthread` so shallow hooks clear `336 B` (`21` slots) instead of `4,176 B` (`261` slots, `−91.95%` bytes zeroed) while keeping all `261` slots verified `nil` even after `base_ci[0]` `lua_push*`/`lua_pop` sequences.
2. **External `.smap` sidecar parity ([`dap.cpp`](dap.cpp)):** Verifies shipping `O2 debugLevel = 0` bytecode paired with an external `.smap` PC map produces zero instruction-word mutations (`code_mutations=0`) between detached and `lua_singlestep` attached runs.
3. **Native benchmark suite ([`slab_alloc.hpp`](slab_alloc.hpp), [`v5_bench.cpp`](v5_bench.cpp), [`v5_bench.py`](v5_bench.py)):**
   ```sh
   python3 -ISB designs/tools/luau_vm/v5_bench.py
   ```
   It builds patched Luau 0.740 with `-O3 -DNDEBUG -ffp-contract=off` and runs 15 gates. It prints the two medians of 15 AB/BA pairs for each comparison. The table identifies synthetic workloads.

| Gate | Row | Baseline arm | Exact check |
|---:|---|---|---|
| 1 | `slab_vs_malloc`, `boot_snapshot_restore` | `malloc`; a boot in the same slab. Both open the full stock library | 0 OS allocations, 0 `onallocate` events in a hook |
| 2 | `dirty_thread_reset` | wipe of all 261 slots | 4,176 → 336 B, across 8 rooted threads |
| 3 | `aoe_querybuffer64` | one call for each actor field | 174 → 2 calls |
| 4 | `pred_vm_v2` | Luau closure over two tables | same 64-row mask |
| 5 | `raycast_batch_256` | one call for each ray | 0 `onallocate` events in a hook |
| 6 | `event_router_steady` | scan of 62 rules | 2,430 B, against the 10,560 B v5.0 table |
| 7 | `disclosure_lookup_q4096` | `std::unordered_map` | 12 probes for a hit and for a miss, 90,120 B |
| 8 | `fastcall_abi_crossing` | C function with the same grant check | 100,000 fastcall hits |
| 9 | `stage_render_batch_push` | one call for each update | 256 → 1 calls |
| 10 | `physics_batch_push_and_query` | one call for each item | 400 → 3 calls |
| 11 | `sim_jobs_value_structs_and_kernel_dispatch` | calls for each seeker and boid | 1,026 → 8 calls |
| 12 | `living_world_batch_sim_and_query` | synthetic all-table updates with different query outputs | 896 → 7 calls |
| 12 | district preview | `Social.read_citizens_batch` plus Luau count and copy | 1 → 1 call, same `LivingCmd32` bytes |
| 13 | `ui_audio_debug_coop_batch` | one call for each item | 400 → 6 calls |
| 14 | `procgen_mesh_tex_noise_wfc_batch` | one call for each item | 512 → 6 calls |
| 15 | `pillar02_nav_ai_swarm_env_stage_batch` | one call for each lane | 576 → 9 calls |

   Gates 9 to 15 also need equal state digests in both arms and refuse a set of bad calls. A wrong count, byte total, digest or refused call fails the run. A saving never does: the script prints it with the name of its baseline and marks it against a 70% target. The smallest of its CPU, call and memory cuts decides the mark. Gates 5, 6 and the all-table part of 12 have synthetic baselines, so they print "no fair baseline" instead. The constant-time lookup of gate 7 is slower than its baseline; it is there so that its time does not depend on the key.

   Only this benchmark installs `Gate12.step_all_tables`. Both arms update the same 736 rows, but the scalar arm sums values and the batch arm fills six buffers. The public `Jobs.dispatch_living_batch` fixture selects eligible citizens without changing any row. Its separate comparison checks all 65 output slots including untouched suffix bytes at 0, 64 and 32 proposals and on overflow with space for 31. It pins `district_digest` to `0x835518c5660dbfa5`. Each timing sample runs 128 calls on a 256-citizen scene with 32 matches. The reference and candidate use one VM fastcall per invocation, no hook allocations and identical opening and closing world digests. The reported medians cover this fixed predicate only.

   [`host_checks.cpp`](host_checks.cpp) checks the host kernels without a VM, under the undefined-behaviour sanitizer. [`test_m7_luau_hosts.py`](../test_m7_luau_hosts.py) builds and runs it.

   Historical v5.0 capture on Apple M5 (`Apple clang 17.0.0`). That version had other gates, workloads and baselines, so these rows do not compare with a run of the current script:

   | v5.0 row | Baseline → v5.0 |
   |---|---:|
   | Slab with a 34-entry stub library vs `malloc` with `luaL_openlibs` | 11.50 → 3.49 µs, 33,195 → 14,081 B |
   | Thread reset with the high-water mark set by the bench | 31.49 → 7.70 ns, 4,176 → 336 B |
   | 8-target `B2 rift_surge` AoE | 374.95 → 48.21 ns, 20 → 2 calls |
   | `sapphire_pred_vm v2`, called without a VM | 136.23 → 7.69 ns |

   14,081 B is not the boot size of the shipping library: [`luau_runner.cpp`](../luau_runner.cpp) prints that as `boot_total_bytes` with `--stats` (178,939 B when these gates were written).
