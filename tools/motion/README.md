# The player's moves, posed by target

`content/combat/player/`'s key-pose documents are this tool's output. To re-pose a move, edit it here and write again: a hand edit to one lasts only until the next `--write`.

`player.moves.ron` holds the moves' numbers, and **they're tuned in the file**, in the timeline editor (`cargo xtask editor`) or by hand. This tool wrote its first draft and rewrites it only when asked with `--write-numbers`, which refuses to replace a file changed since it last wrote it. Nothing here can throw tuning away without `--force`.

The player, cutscene, locomotion and hero reaction writers create missing key-pose sidecars. They verify the source ID and rig and preserve existing sidecars byte for byte, including extra rigs, events, contacts, reduction settings and comments. A new side variant inherits the row's `also` rigs. Keep both lists in sync when editing them.

An incomplete comment, literal or delimiter structure refuses a numbers write, including a forced one, because its movement cannot be safely recovered. Unchanged key-pose documents, metadata and the ownership stamp keep their modification times.

Its fighter's `movement` section, how the character moves, was never this tool's. `--write-numbers` carries over what the file holds, word for word, forced or not, writes today's numbers only into a file with none, and leaves the section out of the digest, so tuning it is no edit to refuse.

It's plain Python 3 with no dependencies, and it writes nothing unless told to.

```
python3 tools/motion/moves.py                  # checks every move, writes nothing
python3 tools/motion/moves.py light_3 -v       # one move's checks, tick by tick
python3 tools/motion/moves.py --write          # writes the key-pose documents, and only those
python3 tools/motion/moves.py --write-numbers  # writes player.moves.ron from frames.py, if nothing else has changed it
python3 tools/motion/moves.py --write-numbers --force  # writes it whatever's there
python3 tools/motion/sheet.py light_1 skill:0,4,8,12,16  # cooks, then draws contact sheets
```

## What's here

| File | What it does |
|---|---|
| `moves.py` | The seven moves, one function each: a key names where the feet stand, where the hand and blade go, how the body turns and where the head looks. `ultimate` (M3 Q3b) takes `light_3`'s keys for its bound, chop and recovery at later ticks, so a re-pose of the finisher reaches it. |
| `cutscene.py` | Key poses a timeline's character track plays, not a move (M3 Q3): `court_guard`, for the Lantern Ward's gate. `--write` writes them beside the timeline in `content/zones/lantern_ward/`; each needs a row in the character's graph. |
| `pose.py` | Solves a key's legs and arms by inverse kinematics, samples between keys as `sapphire_pipeline::keypose` does, checks a move (feet under the ground, slipping feet, the blade through the body, joint turns) and writes the `.keypose.ron`. |
| `joint_limits.py` | How far a person's arm and ankle go and how much further a clip may take them: a copy of what `tools/sapphire_pipeline/src/physique/limits.rs` owns. `test_elbow.py` holds the elbow's and the wrist's to it. `joint_limits.json` holds the shoulder's and the ankle's: poses, each with how far past the cook has it, which `test_figure_pose.py` and a test of the cook read. |
| `elbow.py` | Swings an elbow about the line from shoulder to wrist where a sword's hand would turn its forearm past what a clip may, and gives the move a key at every tick, so the sword, its edge, the feet and the timing stay. Moves that share a pose share its elbow. A clip in range is left as written. `locomotion.py` and `hero_reactions.py` put every clip through it. `moves.py` will when the replays are next recorded, since the simulation's weapon paths come from its clips. |
| `frames.py` | `player.moves.ron` as `--write-numbers` writes it: frame data, cancel windows, hits, combat numbers and cues. `swap_in`, a party's assist, is frames on the dash attack's clip, with no key-pose document of its own. |
| `player.moves.written` | The digest of what `--write-numbers` last wrote, which tells it whether anything has changed the file since. |
| `test_writing.py` | Holds who writes what, `movement` included: `python3 -B -m unittest discover -s tools/motion -p 'test_*.py'`. |
| `rig.py` | Reads the character's rest skeleton from its VRM, so nothing derived from it is committed. |
| `sheet.py` | Writes the key-pose documents, cooks them, and runs the sandbox's `--contact-sheet` (`--blade on`, springs off) at chosen ticks and views. |
| `figure_pose.py` | The same posing for a generated figure (M3 C2, `tools/figures/`): its rest from its `.glb`, a key's feet in the clip's world and its weapon's slot, aim and roll in the model's, how each hand turns on the shaft while its slot turns back so the weapon stays, a free or holding left hand, and `--write`. A hand lets go of the weapon as a blend starts and takes it again as one ends, at once or over its `grasp` in ticks, which must fit between the two keys, and its elbow turns with it then and not before. A round weapon whose aim swings past its roll takes a `face` across the swing, which its hands turn from instead; a key with `path=False` leads the pose and stays off the weapon's path. A key with a `share`, between two others, leaves the weapon and the feet on their way and has the body go that much of its own, with its own hands: a blow's arms then go round the chest while the weapon keeps its path. A key's `carried` lifts each foot over the straight way to it. `--grips` prints, for each key, how the hands could hold the weapon with the least strain on wrist, forearm and elbow: a person chooses. |
| `capture.py` | A synthetic motion capture for the pipeline's BVH importer (M6 A3): two strides of a walk from an A-pose hierarchy at 30 frames a second, with noise and a 5 cm slide injected on the left foot's frames 34 to 44, deterministic to the byte. `--write` writes `tools/sapphire_pipeline/fixtures/bvh/synthetic_walk.bvh`; `test_capture.py` holds the committed file to it and reads its feet back. |
| `lancer.py`, `knell_colossus.py` | Each figure's clips as keys, named as its spec: `python3 tools/motion/lancer.py` checks, `--write` writes `content/combat/lancer/`'s documents. `test_figure_pose.py` holds what's committed to them, and lists every arm that goes past what a person's does, into the body, or faster in a tick than the rest, and every shoulder and ankle past what a clip may. |

## Working on a move

1. Edit its function in `moves.py`. A move's length must equal its clip's, or the cook refuses it, so a clip that changes length takes the same change in `player.moves.ron`; `--write` says when `frames.py` no longer fits.
2. Read a sheet: `python3 tools/motion/sheet.py light_1:0,3,7,8,9,10,11,15,22 --views 205,90`. The default views are from behind and from the side, which is what a fight's camera sees and what shows a silhouette best. Sheets go to `target/motion/`. Generator warnings remain visible when the sheet tool runs. Use `--travel` to inspect world-space motion; default in-place sheets alone do not establish foot locking or centimeter-scale ground/blade clearance.
3. Run `cargo test -p sapphire_pipeline --test player_moves`, which holds each move to its shape. It says nothing about whether the move looks good.
4. Commit `moves.py` with what it wrote. On a clean checkout, `--write` and `--write-numbers` change nothing.

## Updating the warrior solver inputs

Use Python 3 with `python3 -m pip install -r tools/motion/requirements.txt` for the offline solver.
Commit `6d848f63` introduced the field and four authored tracks. The checked rig is
`content/combat/enemy/warrior.glb` at `fa8e32e1`. Only inverse bind matrix rounding changed from the
earlier GLB. The rigid sword comes from `content/third_party/kaykit_skeletons/assets/Skeleton_Blade.gltf`
and the adjacent `.bin`. The solver uses model-space metres before the fighter's 0.8 scale.

### Rebuild the guard and cuff

```
python3 -B tools/motion/guard_geometry.py
python3 -B tools/motion/guard_geometry.py --output /tmp/guard-cuff-candidate.npz
```

The first command rebuilds and checks every field. The second writes a new archive for review and refuses
an existing path. Neither command needs a previous cook. The builder reconstructs the current assets'
unorm16 packing and nine-decimal position export. The closed guard is the largest component of the
blade after welding UV seams (188 triangles). Its signed distances are positive outside, measured on
an XYZ grid starting at (-0.312, -0.296, -0.136) with 8 mm spacing and shape (79, 89, 35). The solver
uses trilinear interpolation inside that grid. Review the grid bounds and component if the blade changes.

The right lower arm supplies 134 triangles entirely on the upper and lower arm, with a majority of
lower-arm weight at every vertex. Each triangle contributes a lattice of thirds. Merging duplicates
gives 627 samples. The archive's 5 and 6 mean the right upper and lower arm slots of the solver, not
the GLB's node indices. Each stores the offset from its joint multiplied by its byte-quantized weight
before interpolation. The floor uses all blade points in grip space and hand points with over 80%
`hand.r` weight relative to the wrist. Their order is immaterial to the minimum. Array comparison
allows 1e-12 for floating-point evaluation order. The checked field itself reproduces bit for bit.

### Author the contact tracks

The four JSON files are pose inputs. The original fitting session is unavailable. They cannot all be
recovered from a finished clip because it includes elbow and grip corrections and key reduction.
To update them, sample the approved reference at each integer tick (60 Hz), before the final corrections
in `warrior.samples`. Use `pose.fk()` and the same model axes and rest transforms as `warrior.Pose`.
Store JSON number arrays, with tick numbers as string keys except for the fall list. A quaternion is
unit XYZW. Given a reference pose, the per-tick inputs are computed as follows.

```python
_, weapon = pose.blade()
direction = qrot(weapon, X)
elbow = sub(pose.pos['RightLowerArm'], pose.pos['RightUpperArm'])
arm = [pose.turns['Right' + part] for part in ('UpperArm', 'LowerArm', 'Hand')]
```

* `defeat-cuff-approach.json` stores `[direction, elbow]` for death ticks 1–68. Tick 0 has no target,
  and later ticks hold 68. Capture before `open_defeat_elbow`.
* `swipe-cuff-approach.json` stores `[strength, grip, blade, direction, elbow]` from tick 40 through
  the end (60). Use the authored `grip, blade = pose.sword_target[:2]` and clearance strength in
  [0, 1]. Capture the approach before `open_swipe_elbow` and the arm return blend.
* `swipe-return-arm.json` stores `arm` from the approved release for ticks 37–60, before blending
  into it over 37–42. `fall-carry-arm.json` stores `arm` for the knockdown as a list indexed from
  tick 0 through 78. The local rotations are applied before solving the free hand.

`hold_sword` comes last: it turns the right hand on the hilt and swings its elbow as `SWORD_HAND` says, by
clip and tick, and turns `handslot.r` back by as much, so the sword stays where the solver put it. Capture
the tracks above before it. `test_warrior.py` holds both arms to what a person's do, out of the armour, and to a speed, and lists where a blow asks more.

For an intentional geometry change, review the candidate, then replace `guard-cuff-sdf.npz` and update
the warrior GLB SHA-256 in `read_rig` after confirming the rig and tracks still match. Run
`python3 -B tools/motion/warrior.py`. It checks the geometry, track coverage and samples and compares
every generated clip with disk. Review contacts and floor heights before publishing changes with
`--write`, then repeat the comparison. No generated clip or reference is needed to rebuild the field.

## Tuning a move's numbers

1. Change them in `player.moves.ron`, in the timeline editor or by hand. The editor's banner quotes what the file says about this tool.
2. The simulation keeps a cooked copy of the set for the arena's fight, so any change that reaches a cook owes it a rewrite: `SAPPHIRE_BAKE_MOVES=1 cargo test -p sapphire_pipeline --test player_moves the_simulations_copy`, then `cargo xtask replay --update`. Forget, and that test fails saying exactly this.
3. Leave `frames.py` behind, or copy the numbers worth keeping into it. It's only needed to add a move or change the file's layout: edit it, and `--write-numbers` then shows what it would lose from the file. When the file is already what `frames.py` writes, it writes nothing and takes the file as its own again.

## Posing rules learned the hard way

- **Lean from `Spine`, `Chest` and `UpperChest`.** Keep `Hips` pitch to about 8°. Past about 12°, the shorts' seat pushes through the shirt's back as a black patch.
- **Key every tick through a strike.** Bones blend the short way, so a sweep over a few keys sags and sends the tip through the body. Those keys also let the hips lead, then the chest, then the arm.
- **Root turn:** a key names little more than a quarter turn, for the same reason.
- **A foot bearing weight stays where it is.** Let the body draw back over it, and let the other foot step.
- **`root` keeps y at 0.** A leap's height is the hips' and feet's in the clip, so every move stays a `strike`.

Directions: the character faces +Z and +X is its left. In `rh=(az, el, r)` and `blade=(az, el)`, azimuth runs from +Z toward +X and elevation up, in degrees.
