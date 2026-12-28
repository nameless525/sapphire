# Checked accesses and the trial load

This laboratory gives the figures of [D32](../../../subsystems/03-living-world/m7-d32-dualvm-modding-worldforge-presets.md#guest-code-size): fuel and kept bytes of each form of a checked access, the bytes that the interpreter keeps, and the temporary memory of a trial load. It uses Wasmi 2.0.6 without the G2 patch. It is not the production rewriter, and its small allocator meter is not the slab.

Run it from the repository root on ARM64 macOS with Rust 1.99.0 and the cached crates of [Cargo.lock](../Cargo.lock). Nothing is downloaded.

`python3 -ISB designs/tools/wasmi/verify.py --checked-access`

- **Without a C compiler** it compares the generated guests with [engine.txt](engine.txt).
- **With one** it also builds the C guests and compares them with [guests.txt](guests.txt). Set `CLANG` to a clang that has the `wasm32` target and `WASM_LD` to its linker, or have both on `PATH`. The clang of Xcode has no such target. The size of a guest depends on the compiler, so the exact comparison needs the version in the first line of `guests.txt`. Every other version still has to give the same results in every form, and all random rosters inside the guideline have to be admitted.
- If a tool is missing, or the compiler is another version, it prints `SKIP` with the reason and ends with exit code 77. The part that did run has passed.

| File | Content |
|---|---|
| `lower.rs` | The lowering of loads and stores in five forms. `Range` is the one that D32 specifies |
| `trial.rs` | The scan with its limits, modules that it has to refuse in little memory, the trial load, and the search for the roster that takes the most temporary memory inside the limits |
| `meter.rs` | Counts requested bytes. Linear memory is counted apart |
| `main.rs` | Results, trap edges, the fold of the mark table and the size patterns |
| `guests.py`, `guests/` | Five C guests, larger ones made from them, and the rosters |

The search in `trial.rs` is no proof of a maximum. It tries generated patterns and then changes the best rosters at random, with the fixed seed in the source.
