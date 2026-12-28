# M6 controller differential

Two [M6 replay players](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_gameplay/src/replay/play.rs#L147-L266) matched on all 52 recordings and 90,558 ticks on macOS arm64. The [driver](main.rs) substitutes the [sharp evaluator](../sharp/README.md) in one player only for capsule versus static box in `first_sweep` and `deepest_overlap`. Both retain M6 traversal, filters, body order, other geometry, controller and gameplay. No Jolt code runs here.

Of 751,616 first-hit walks, 26,276 admitted multiple targets and 7,311 selected a body. Only five of 5,293 eligible depth tests reported positive depth. All were in `party-three-kinds`, four on tick 502 and one on tick 871. Tick 502 also contained the sole unresolved overlap among 258,216 moves. The driver pins both one-based ticks.

## Reproduce

Run `python3 -ISB designs/tools/jolt/controller/check.py` to verify and total the [capture](reference.csv). For a native check append a trusted local engine Git repository containing [the benchmark pin `a73ae4f`](https://github.com/nameless525/sapphire/commit/a73ae4fcc6ec799488fe037bdacd6dceb476742e). Use macOS arm64, Rust 1.99.0 via rustup, Xcode Command Line Tools and cached Cargo dependencies. The [runner](check.py) instruments a temporary export, checks replay inputs, builds with `--frozen` and compares every CSV row. Keep the [attribution and licenses](../sharp/NOTICE) with the evaluator.

## Gates

The [probe](probe.rs) checks admitted target order, live sweep bounds, hit fields, strictly positive depths, winners and successful moves including push, remainder, flags and hit order. Compare float bits exactly. Fail on overflow of the preallocated 8,192-event trace. Compare full 64-bit simulation checksums every tick. Require exact trail lengths, recorded checkpoints, intermediate fingerprints and M6's fixed-step allocation gate for both players. Exclude setup and [standalone fixtures](fixtures.rs) from the CSV.

- The fixtures check reciprocal body filters, static masks, a split BVH tie, reverse insertion of tied peers, wall and peer stops, an unresolved squeeze and 80 controller ticks over a 0.20 m step.
- Two characters with 0.30 m radii and skins of 0.01 and 0.02 m start at x = 0 and 1 m. Each requests 0.25 m toward the other in one flight tick. Serial publication ends at 0.25 and 0.87 m. Restoring the first pose before stepping the second gives proposals of 0.25 and 0.75 m. Committing both would overlap by 0.10 m.

## Exact reuse

Cache only eligible sweep results in a 64-slot direct-mapped table (8 KiB here), cold after setup and retained across one replay. Compare all 24 words of poses, dimensions, direction, current bound and mover mode. Preserve live filters, IDs and selection. The fixture reuses geometry from collider 8 for collider 10 while excluding identical collider 9. Pass the walk's direction and bound [directly](leaf.rs). A corner misses at 0.73 m and hits at 0.85 m. An outward cast from overlap hits only in public mode.

| Recordings | Eligible visits | Reuses | Share |
|---|---:|---:|---:|
| All | 502,117 | 192,042 | 38.25% |
| `ward-whole-walk` | 125,113 | 92,611 | 74.02% |
| All except `ward-whole-walk` | 377,004 | 99,431 | 26.37% |
| `nav-chase` | 146,604 | 3,621 | 2.47% |
| `course-walk` and `zone-trip` combined | 1,470 | 0 | 0% |

CSV `casts` and `contacts` count eligible leaf visits. `hits` and `reused_hits` count returned sweep hits before winner selection. Of the reuses, 5,682 returned misses. Leave caching off pending paired controller timings including low reuse, worker reassignment and restore. This run establishes no speedup, geometric accuracy or cross-host parity.
