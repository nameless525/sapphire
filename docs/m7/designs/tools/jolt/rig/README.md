# I2 mass conversion and Jolt stabilization

## Exact rest-pose vectors

Run `python3 -ISB designs/tools/test_m7_rig_masses.py -v` from the workspace root with Python 3.9 or newer. The [standard-library tests](../../test_m7_rig_masses.py) use rational arithmetic and asymmetric synthetic rest pivots in mm. They follow the centers and masses in [A13 at the M6 benchmark pin `a73ae4f`](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_anim/src/ragdoll/profile.rs#L191-L360). The left leg spans 800 mm, giving size 1. Each row below has the same mass and first moment before and after conversion.

| Optional bones and mass override | Bodies | kg | First moment in kg·mm (x, y, z) |
|---|---:|---:|---|
| None | 13 → 19 | 63.2 | −67.5, 59114, 645 |
| Chest | 14 → 19 | 63.2 | −85, 59099, 635 |
| Chest set to 20 kg | 14 → 19 | 71.2 | −65, 69619, 795 |
| Chest, UpperChest, Neck, both Shoulders and both Toes | 14 → 19 | 63.2 | −106.64, 59414, 641.8 |

The tests sweep all 128 subsets of these seven optional bones with default and overridden masses, giving 256 cases. They leave the G1 source records and order intact. Each live tree has 18 edges. Negative controls include a missing required bone, overrides on inactive bones, a wrong parent, misplaced or collapsed pivots, an extra body and an excessive adjacent mass ratio.

- **Arms.** A13 extends the elbow-to-wrist vector to 1.25 times its length. Split each forearm donor 4:1 between the forearm and hand at 0.5 and 1.125 along that vector. The weighted center stays at 0.625.
- **Torso.** UpperChest takes precedence over Chest. Split the selected post-override donor 9:1:1:1 across chest, neck and both clavicles. With neither chest bone, use the spine donor and shares 7:9:1:1:1 including abdomen first. Place the virtual chest pivot halfway from Spine to Neck or, absent Neck, Head. Use the mapped neck or a pivot three quarters from chest to Head. Use each Shoulder or the midpoint of both upper-arm pivots. Center the neck, clavicles and split abdomen on their respective spans. Set chest center to the remaining donor first moment divided by chest mass.

## Optional native check

Use macOS arm64 and Xcode. Choose one local input. The archive route also needs CMake 3.22+ and Ninja.

```sh
python3 -ISB designs/tools/jolt/rig/check.py --build /path/to/ordered
python3 -ISB designs/tools/jolt/rig/check.py --archive /path/to/jolt.tar.gz
```

Use a trusted ordered D7 Release build containing `Jolt/libJolt.a`, `compile_commands.json` and accessible original source paths. The [runner](check.py) checks compile flags for Ragdoll and MassProperties. For a fresh build, use the [unmodified Jolt 5.7.0 archive](https://codeload.github.com/jrouwe/JoltPhysics/tar.gz/cf16769bb0ede9c45d57d06068ff0689e9702f5c). The runner reuses [D7's archive digest and ordered build](../probe.py) in a temporary directory. Both routes scan the linked executable for fused instructions.

The [two-link control](split.cpp) supplies dynamic parts with box inertias from 400 × 100 × 100 and 100 × 100 × 100 mm boxes at 1,000 kg/m³. It holds centers fixed at 200 and 450 mm along a 400 mm elbow-to-wrist vector. Each line gives forearm and hand mass in kg, total mass M in kg, first moment P in kg·mm and center C in mm. Both routes produced these lines on macOS 27.0.1 arm64 with Apple Clang 17.0.0.

```text
input 1.27999997 0.319999993 M=1.599999964 P=399.9999911 C=250
stock 0.888888836 0.711111069 M=1.599999905 P=497.7777481 C=311.1111111
final 1.27999997 0.319999993 M=1.599999964 P=399.9999911 C=250
```

[`Stabilize()`](https://github.com/jrouwe/JoltPhysics/blob/v5.7.0/Jolt/Physics/Ragdoll/Ragdoll.cpp#L51-L183) raises the child-to-parent mass ratio from 0.25 to 0.8. This shifts the center by 61.111 mm despite nearly unchanged total mass (witnessed on an isolated `stock_copy` in `split.cpp`). Never invoke `Stabilize()` on authored rigs; instead condition each part's principal inertia moments directly from authored Physique masses/inertias with an isotropic floor `I_min >= 0.500001f * I_max` (satisfying the physical inertia triangle inequality `I1 + I2 >= I3` with a `2e-6` Jacobi ULP guard band above `0.5f * I_max`), rejecting NaN/Inf masses and requiring exact preservation of both authored float masses. The total and center tolerances are 0.000001 kg and 0.001 mm.

These controls test arithmetic and isolated Jolt mass properties. They exercise no cooked character, G1 replay, joint limits, collision response or recovery. Full rig binding and dynamic stability still require engine tests.
