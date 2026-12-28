# Sharp box against capsule

The [candidate](compat.rs) uses Rust and `glam` only. The [driver](main.rs) uses the public M6 physics world as the oracle. This is an optional offline diagnostic for inherited geometry. No Jolt code runs here.

## Reproduce offline

On native macOS arm64, install Rust 1.99.0 with rustup and have the locked Cargo dependencies cached. Supply a trusted local engine Git repository containing [the M6 commit](https://github.com/nameless525/sapphire/commit/a73ae4fcc6ec799488fe037bdacd6dceb476742e).

```sh
python3 -ISB designs/tools/jolt/sharp/check.py /path/to/engine
```

[The runner](check.py) exports source and manifests at the pin to an empty temporary directory. It adds one diagnostic binary, leaving the M6 library unchanged. Cargo builds both paths together with `--frozen --profile tools` and the same `glam` 0.33.12. Each assertion compares the paths directly. A failure in the generated sample prints the profile and zero-based row with inputs. The final counts must match [the retained output](reference.txt). Keep the [attribution](NOTICE), [Apache 2.0](LICENSE-APACHE) and [MIT](LICENSE-MIT) terms with the adaptation.

## Two inherited limitations

Before counting trials, the driver checks two upright capsules against axis-aligned boxes at the origin. Both M6 and the candidate report overlap with no penetration result in **both** cases.

- A 10 mm radius, 10 mm half-segment capsule centred at (10, 0, 10) mm clears a box of half-extents (1, 1, 1) mm by `9√2 − 10 ≈ 2.728` mm.
- A 5 mm radius, 2 mm half-segment capsule centred at (12.5, 0, 0) m lies fully inside a box of half-extents (50, 0.02, 0.02) m. It would need a 25 mm shift along Z to clear the box.

## What the run checks

Each of ten profiles contains 10,000 deterministic trials, including repeated boundary poses. One capsule faces one eligible static box in an otherwise empty world. Profiles vary orientation, near-parallel axes, thin walls, small shapes, long segments, corners and translations up to 16 km per coordinate. Counts describe synthetic coverage only.

- **Overlap** requires the closed world bounds test, then full support shapes in capsule space. Removing the bounds test in a scratch build produced an extra hit at `axis` row 7. The capsule centre was (1.3002007, 0, 1.0004342) m against a box with unit half-extents.
- **Penetration** measures the segment against the box in box space and requires positive depth. Test normals, witness points and depth. Substituting overlap would add 9,612 hits and lose 18.
- **Casts** compare both shape queries and mover queries at zero body offset. Check presence, normal, point, distance, fraction and initial overlap. The mover applies a graze cutoff and allows separating motion. Presence differed between APIs on 31,115 rows.
- **Movement** permits up to four initial pushes and one sweep. Compare final pose, displacement, push, remainder, both overlap flags and every reported hit field. On 828 rows the mover remained in overlap. All came from the remote profile in this sample. Agreement reproduces that limitation.

Every trial matched the oracle, including signed zeros in the compared float fields. The driver checks the sole target ID and overlap counts on M6. The candidate assumes that target is eligible. Inputs are finite and prevalidated. This test covers neither multi-target traversal, filters, ties between targets, mesh and peer contacts, multiple slides nor full controller replay. It establishes no speedup, physical accuracy guarantee or cross-architecture parity.
