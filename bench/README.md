# The benchmark's content

M5 measures the engine at a shipped game's scale: a district of cells, a cast, and hundreds of 2K texture
sets filling the desktop texture pool. That much content would be gigabytes in git, so this folder holds
**documents only**, and a generator makes the sources they describe at cook time:

```sh
cargo xtask bench-content --preset ci                  # small: the route end to end, in seconds
cargo xtask bench-content --preset budget --cook mobile # the shipped game's load: gigabytes, minutes
cargo xtask bench-content --preset double              # the budget at twice the texture pool: only when asked
```

Each run writes the preset's sources to `target/bench/<preset>/sources/`, with their sidecars, and the phones'
to `target/bench/<preset>/sources-mobile/` (M5 B6: the same district, its cells drawing four materials where
the desktop's draw sixteen, thirteen at `budget`, as a phone build's content would; the engine reduces no cell's
materials by itself). Each cook reads its own tree and refuses the other's. It cooks them to `target/bench/<preset>/<cook>/`
(packs) and `target/bench/<preset>/loose/<cook>/`, with a cache of its own in `target/bench/cache/`. `rm -rf target/bench` takes all of it. Generating twice writes the same bytes.

**Nothing cooked or generated from here is committed, and nothing here ships.** Apps, packages and releases
cook `content/` alone; `bench/` sits beside it, never in it.

| Folder | Whose | What |
|---|---|---|
| `district/` | M5 B2 | `district.ron`: the streets, building variants, props, lanterns, dressing and look, and each preset's scale. `district_day.ron`: its midday, dusk and night keys (the midday key since M6 B4). The generator also writes the zone a probe grid (`district.probes.ron`) and reflection probes along the avenues and over the plaza (M6 B4). `prefabs/`: the props, from parametric shapes and builtins. `surfaces/`: procedural texture specs (`.ptex.ron`), the families the texture sets are varied from. The plaza's fight is code (`sapphire_synthetic_zone::district`), and so is what a body meets (M5 B5): the ground and a box a block, the same at every preset, which the generator writes as `district.colliders.ron` |
| `cast/` | M5 B3 | `cast.ron`: each figure and what each preset makes of it. `figures/`: figure specs (the hero, an enemy, six ambient figures), built as `tools/figures/` specs are |
| `trees/` | M6 G6a | `trees.ron`: the species and each preset's leaf atlas size. `species/`: a spec each (`.tree.ron`, `sapphire_pipeline::tree`) for a broadleaf, a blossom, a conifer and a willow, each grown at three ages by space colonization, with a leaf atlas painted in brush strokes: the trees the nature zone's forest places (M6 G2b) |
| `cover/` | M6 G6b | `cover.ron`: the species and each preset's atlas size. `species/`: a spec each (`.cover.ron`, `sapphire_pipeline::tree::cover`) for a bush (grown as the trees are), a fern (fronds along their curves), two flowers (the daisy and the starflower), two grass clumps of opaque blades (meadow and tall), rocks cut from planes and outcrops, rock masses of 4 to 20 m the nature zone stands itself (M6 W22), the plants with atlases painted in the trees' brush strokes: the ground cover the nature zone's foliage places (M6 G2b) |
| `nature/` | M6 W1 | `nature.ron`: the nature zone, 2,048 × 1,280 m of terrain cells on value-noise hills, its named areas (the forest block, the coast, the cave and the pit at its mound's foot, the valley, the frozen pond; since M6 W22 the land's rim of hills at the edge, the falls' cliff, the valley's terraces and the coast's two points, its rocks and outcrops, and a far ring of ranges and islands past the edge, `ring/`, in the backdrop; the forest block's trees, cover and grass are its foliage document's since G2b, `forest.foliage.ron`, which the scatter cook places), the meadow's trees each preset scatters, the cover its grass grows by (the foliage document's `meadow` layer, M6 G11), its walks, its look and probes. `nature_day.ron` and `nature.weather.ron`: its keys (M6 W20's sunrise, morning, midday, afternoon and golden hour, Y9's 07:00 morning, and the district's dusk and night) and the weather states its plan picks from (rain from 19:00). `surfaces/`: its five grounds. Its lake, river, frozen pond and the clearing's fight are code's, `sapphire_synthetic_zone::nature`, as the district's are |
| `kinds.ron` | M5 C12b | The shipped kinds a preset makes again at spec §3.4's rows, from their specs in `tools/figures/`: see "The kinds", below |

Each folder is a part with a generator of its own in `sapphire_pipeline::bench` (`district.rs`, `cast.rs`, `trees.rs`, `cover.rs`, `nature.rs`; `course.rs` too, M6 W5, which has no folder: it writes the traversal course's code-built zone, so its pool draws its water),
which reads only its folder, so the parts grow without touching each other's files. A part
names the other's assets by ID (`bench::asset_id`), derived from their generated paths.

The presets:

| Preset | District | Cast | Trees | Cover | Nature |
|---|---|---|---|---|---|
| `ci` | 4 × 4 cells (the plaza and a ring of twelve blocks): 95 buildings of the 40 variants, 1,565 props, 133 lights, 4 texture sets at 256 texels | a small hero, an enemy and two ambient figures, maps at 256 texels | four species at three ages, atlases at 512 texels | seven species, eleven models, atlases at 256 texels | 640 terrain cells, a tree to each 24 m square of the forest, in groves, and 48 m of the meadow, grounds at 256 texels |
| `budget` | 8 × 8 cells, 256 m square: 469 buildings of 40 variants, 6,943 props, 518 lights, 160 texture sets at 2048 texels: 2.5 GiB of maps on desktop, the texture pool. A desktop cell draws 13 of them, not 16 (M5 B7), so the tour's worst frame sits at spec §3.4's 2,500 main draws | three heroes at spec §3.4's hero row, three enemies at 8,000 triangles, six ambient figures sharing a skeleton | the same twelve trees, atlases at 1024 texels (512 on the phones) | the same eleven models, atlases at 512 texels (256 on the phones) | the same cells, a tree to each 12 m and 32 m square, grounds at 1024 texels (512 on the phones) |
| `double` | the budget's district at 320 texture sets: twice the pool | the budget's | the budget's | the budget's | the budget's |

To open the district after a cook, a `dev` sandbox reads the shipped packs and the district's pack side by
side (a shipping build mounts only what its release manifest names; `cargo xtask bench-content
--with-content` makes the `ci` preset's folder for a shipping build, below): put `target/content/desktop/*` and
`target/bench/<preset>/desktop/zone_district.spack` in one folder and run, for example,
`SAPPHIRE_CONTENT_DIR=<folder>/ sapphire_sandbox --capture dusk.png --size 1280x720 --zone district
--zone-walk tour --time-of-day 19.75 --capture-ticks 300` (`--time-of-day 23` for the night key, `--bench
<frames>` in place of `--capture` to time the walk). `--time-of-day 13` stands at the midday key, the sun
up; the zone loads its probe grid and reflection probes unless `--no-probe-grid` and `--no-reflection-probes`
take them away, which every run and golden from before M6 B4 pins, so the district draws as M5 measured it.

A `--bench` of the walk (M5 B4) measures it as a fight is measured, by phases: a cold walk from the tour's
start, then a walk again for the CPU rows and another for the GPU rows, each `<frames>` long (a lap of the
tour at run speed is about 7,560 frames, half that on Mobile-Low's two steps a frame). It logs every row's
median, p95 and worst with the metres walked at the worst frame, each counter of what the frame drew against
spec §3.4's budgets (`count row`), and how the frames split between the chip's performance levels, named as the OS names them (`frames
by core`: performance and efficiency cores on an M5, Super and Performance cores on an M5 Max); `--bench-trace <csv>` writes every frame. Spec §3.8 is its first reading.

The district's fight (M5 B5) is `content/scenarios/district-encounter.scenario.ron` and its replay: a party of
three up the avenue into the plaza, whose twelve come at it. Only a `dev` build's fight and the replay runner
hand the district's builder over, so a `dev` sandbox plays it, with the hub's people about the plaza:
`SAPPHIRE_CONTENT_DIR=<folder>/ sapphire_sandbox --arena --replay tests/replays/district-encounter.sreplay --party
--mount zone_proving_hub --bench 1 --draw-every 50 --tier desktop-high --size 64x36`.

The nature zone (M6 W1) cooks beside the district, as `zone_nature.spack`, and opens the same way: `--zone nature
--zone-walk walk --time-of-day 19.75` walks its 790 m from the north meadow down the river's west bank, past the lake's
west shore into the clearing, in the rain its weather plan has from 19:00 (`--weather-state <state>` holds another of
its states); `forest`, `overlook`, `overlook_turn` (a half turn in place over it, west to east, 4 s at `:0.7854`, M6 W25), `afar` (the forest from the meadow 120 m off its edge, M6 W16), `edge`, `shore_edge`, `coast`,
`coast_dive`, `valley` (down into the valley's mist, M6 V2), `pit` (along the cave mound's foot to its cut, M6
W13c) and `all` (the every-feature walk, M6 W1b: forest, pond, cave, valley, coast and under the sea, `nature-all`)
are its other walks. Its fight is
`content/scenarios/nature-encounter.scenario.ron` and `tests/replays/nature-encounter.sreplay`, the party of three
against the clearing's six Ember Lancers, which only a `dev` build or the replay runner plays, as the district's. Its
units in `bench/scale.ron` are the `nature-` ones, and its walks join the scale lane's (`cargo xtask counts`). A package
that fills one of its areas re-pins it (`the_nature_zone_generates_the_same_bytes_on_every_machine`).

The traversal course (M6 W5) cooks beside them as `zone_course.spack`: `sapphire_synthetic_zone::course`'s document,
no meshes, its pool's water drawn. A `dev` sandbox's `--arena --zone-blocks --zone-open` on a course scenario opens it
about the course's boxes, as `swim-pool-surface`, `water-wake` and the `swim-wakes` probe do.

## The kinds (M5 C12b)

The party's kinds ship small, which is what the goldens and CI cook: Aster 6,944 triangles, Wren 7,056, maps
of 256. Exit test 5 asks for them at the hero row, so every preset past `ci` also makes the **kinds part**:
`sapphire_pipeline gen-kinds` links `content/` into `target/bench/<preset>/kinds/source/`, writes over it the
figures `kinds.ron` names, made again from their committed specs at the preset's scale (the cast's
`FigureScale`: detail, maps, exact triangles), and the tree cooks as `content/` does, through its cache, into
`target/bench/<preset>/kinds/<cook>/`. Only generated files are written over (the model, its maps, the face's
masks, the matcap), and a map's sidecar where its size takes a cook's cap: every hand-written sidecar and
document is the shipped one, so every ID stands and the same scenario, replay and documents play at the row.
Nothing in `content/` changes; a file is unlinked before it's written.

At `budget`: Aster at 80,000 triangles (the row), Wren at 83,808 (her detail 4: 4.8% over the row, since
detail is a whole step and her spec wasn't shaped to land on it as Aster's was), both with 2K maps that store
1K on mobile, and the Ember Lancer's maps at 1K (its 8,000 triangles are its row). The heroine's model is
authored, not generated, and within the row at 36,470: the party is 200,278 triangles against the row's
240,000 for three. `every_budget_kind_cooks_at_its_row` holds each cell.

`cargo xtask bench-content --preset budget [--cook mobile]` cooks the kinds part after the district, and
`--with-content` puts the two together in `target/bench/budget/with-content/<cook>/` with a manifest naming
both: **the one root a run at the preset mounts**, the district's walks, the arena's fight of the party
(`--arena --party --replay tests/replays/party-three-kinds.sreplay`) and the district's encounter.
`cargo xtask bench-scale prepare` makes its roots the same way.

## In CI (M5 X4)

The `ci` preset is what CI holds at scale, through a shipping sandbox. `cargo xtask bench-content
--with-content` cooks `content/` and the preset for desktop and puts them together in
`target/bench/ci/with-content/desktop/`: the shipped cook's files, linked, with `zone_district.spack` beside
them and a release manifest naming both (`sapphire_pipeline manifest`). The golden jobs bundle that folder, so:

- **Every pull request** draws three district goldens (`zone-district-street-dusk`, `zone-district-plaza-night`,
  `zone-district-plaza-phone` in `tests/golden/scenes.ron`), and the cooks-agree jobs hold the district's
  pack to the same bytes on Linux, Windows and macOS as they hold the shipped packs.
- **Every night** (and on a dispatch of CI), the scale lane walks the tour at each tier's settings, dusk and
  night, and the nature zone's walk at dusk (M6 W1), a job each, and holds what each walk counted to `tests/counts/district-ci.txt` (`cargo xtask
  counts`; `docs/development-iteration.md` says what to run when a count moves). The phone tiers' walks read
  the mobile pair, which `--with-content --cook mobile` puts in `target/bench/ci/with-content/mobile/` and
  those runs alone cook and bundle (M5 Z3).

The `ci` cook took 19 s on the M5 (cold cache, under a load of about 20): 158 assets into a 10.8 MB
`zone_district.spack` and a 1.2 MB `shared.spack` of the cast, which no test mounts.

**A deliberate change to the generator or to `bench/`** moves, in the same change:

1. the pipeline's pinned digests (`the_ci_preset_generates_the_same_bytes_on_every_machine`), and the
   `sources:` digest in the counts table's header, which `cargo xtask counts` checks;
2. the counts: `cargo xtask counts --update` on any machine, since every row it holds is exact and none depends on
   the GPU (two Metal runs agree; that lavapipe agrees is the first nightly's to show), then read the diff
   and say why each row moved;
3. the three district goldens on all three backends, nine images: Metal here with `cargo xtask golden --update
   --scene <name>` once for each, then lavapipe's and WARP's from the pull request's first CI run, as a new
   scene's are taken (`tests/golden/scenes.ron`'s header).

## At scale (M5 Z1)

`bench/scale.ron` lists every run of the benches at scale: B4's walks of the `budget` preset, the exit tests'
runs and each package's pairs. `cargo xtask bench-scale` prepares, runs and reports them under
`target/bench-scale/<commit>/`; `docs/development-iteration.md` ("The benches at scale") says how to run
the batch and read its report.

`bench/probes.ron` (M6 B9) holds M6's probes beside it: the runs that price docs/m6-plan.md's packages
before they are built, each naming the packages it settles. `cargo xtask bench-scale plan|run|report --probes`
plans, runs and reports them from the batch's prepared commit into `target/bench-scale/<commit>/probes/`,
and the spec's §3.9 holds what they read.

`bench/reference.ron` (M6 B10) holds what a timed line set on the MacBook is judged at on the Mac Studio:
each anchor commit's figures on both machines, by unit, tier, row and percentile, and the units that borrow
another's factor. `cargo xtask bench-scale report --reference bench/reference.ron` judges each budgeted row
at its line times its factor, and the spec's §3.11 holds the factors.

See `docs/m5-plan.md` (B1 to B4) and the spec's §5.27 for the route, and `sapphire_pipeline::procedural` for
the procedural texture documents.
