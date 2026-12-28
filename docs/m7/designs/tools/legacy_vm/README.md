# ED12 offline Luau proof

The VM-only host matched M6 on one eight-actor fight and two visits to the Ward Guide. **Shipping remains blocked.** The linked host still contains all 825 bytes of Knell Colossus source. Its asset ID is `a1ff800a-047f-4375-ac6c-aec395df870d`. See the exact SHA-256 in the [capture](capture.json).

## Repeat

From the research root, the first command verifies the retained fixture and trace with Python 3.9+. It also prints `historical receipt: driver changed since capture`, because `check.py` or `luau_check.py` was edited after the capture. The six fixture files still match their digests. The second rebuilds and compares both processes offline.

```sh
python3 -ISB designs/tools/legacy_vm/check.py
python3 -ISB designs/tools/legacy_vm/check.py --engine /path/to/sapphire
```

Use a trusted [M6 checkout](https://github.com/nameless525/sapphire/tree/a73ae4fcc6ec799488fe037bdacd6dceb476742e), arm64 macOS, rustup with Rust 1.99.0, Apple Clang 17 and cached Cargo dependencies. The [driver](check.py) checks selected input digests and the pinned Luau 0.740 trees. It builds `sapphire_script` then `sapphire_gameplay` separately in a temporary Cargo target with `--locked --offline`. Add `--target-dir /path/to/target` to reuse a trusted, matching debug target read-only. The driver expects both feature variants and uses Cargo 1.99 fingerprints to select their dependencies. It never writes to the checkout.

## Boundary

The [oracle](cook.rs) runs the original M6 host. It also exports the following fixed [inputs](index.txt).

| Input | Bytes | Admission |
|---|---:|---|
| Engine prelude | 3,251 | Exact engine digest only, once before freezing globals |
| `dialogue-flag` | 433 | M6 ordinary cook, fight scope, beat every 30 ticks |
| Ward Guide conditions | 345 | M6 ordinary cook, one chunk for both functions |
| Original dialogue archive | 1,200 | Unchanged, including 218 bytes of generated source |

Ordinary cook and final scan both reject the prelude. It contains three global writes and two concatenations. Only the fixed engine file uses M6's unchecked level-1 compiler. No author or dev option selects this role. The [reader](reader.rs) pins the index independently, checks every payload digest before VM creation, rescans ordinary code and rechecks the graph and condition companion at each bind. This closed fixture uses an embedded allowlist. Production needs authenticated provenance under [D35](../../subsystems/04-gameplay-and-scripting/m7-d35-luau-scripting-unified-host-abi.md).

The [adapter](native.cpp) links Luau Common and VM alone with FP contraction off. It uses four unmodified M6 Rust binding bodies, actual gameplay gathering and command drain, and the M6 dialogue walk. The driver checks compiler feature separation, `nm` controls, dynamic libraries and the complete text of four source fixtures. M6 [generates embedded documents](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_gameplay/build.rs#L140-L209). Move script IDs and paths into a separate cooked index and change [document lookup](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_gameplay/src/replay/document.rs#L445-L460) together. Preserve sidecar IDs and kind order. Reject missing bindings.

## Observations

The [input driver](trace.rs) checks 61 neutral steps, eight questions, two effects, two queued commands and reentry. Each [trace](trace.txt) step records tick, simulation checksum, script digest, board slots 0 and 1, cumulative command count and interrupts. Each ask records condition, result and interrupts. The table hash stayed `1f5e3981e9436313`. The last checksum was `795d93db06aea076`. Sixteen incorrect deliveries failed before VM startup. A crossed replacement failed before the second bind. Direct read-only frame checks refused a board write, flag, move and draw.

Both Rust step counters stayed at zero. The adapter recorded zero external VM allocator requests in those ten calls, 562,792 peak live requested bytes and zero after close. The three code payloads total 4,029 B plus a 1,117 B fixture index. Exclude the unchanged graph from added bytes. These figures omit packaging overhead, page-internal allocations and OS commitment. The adapter uses stock pages and protected calls. Full sandbox, coroutine, budget, GC, rollback, MSVC, other targets and linked game acceptance remain [ED12 work](../../m7-plan.md#pkg-ed12).
