# The Blender add-on

Sapphire's add-on for Blender 5.2 LTS lets you author a character's anime data in Blender, set how a tree or a plant bakes as foliage, export it as the glTF file the engine's importer reads, and check it against the engine's budgets without leaving Blender. It lives in [`tools/blender/sapphire/`](../tools/blender/sapphire/) (MIT). Every rule it shows comes from the pipeline binary, so the add-on, the content tests and CI judge a character the same way.

The whole way from Blender to the screen, with the steps after the export (`new-character`, the masks and their sheet, ramps, `check`, the cook and a look-dev capture), is [m6-handoff.md](m6-handoff.md)'s recipe "An authored character, from Blender to a look-dev capture".

## Install

1. Build the pipeline once: `cargo build -p sapphire_pipeline --profile tools` writes `target/tools/sapphire_pipeline`.
2. Build the extension: `blender --factory-startup --command extension build --source-dir tools/blender/sapphire --output-dir <folder>` writes `sapphire-0.5.0.zip` there. In Blender: Edit > Preferences > Get Extensions > Install from Disk, and pick the zip.
3. In the add-on's preferences, set **Pipeline** to the binary (or set `$SAPPHIRE_PIPELINE`, or put `sapphire_pipeline` on the PATH).

The panels are in the 3D view's sidebar (N) under **Sapphire**, in the order you work: Export, Foliage, Material IDs, Data Color and Hull, Outline Normals, Masks, Check. The material settings are in the material properties, in a **Sapphire** panel.

## What the engine reads, and where you set it

| Data | In Blender | Panel | In the glTF file |
|---|---|---|---|
| Material ID (0 to 7): which of its material's regions a face shades with, when the material has no control map | An integer attribute on faces, `_MATERIAL_ID` | Material IDs: select faces in Edit Mode and press an ID; Select picks the faces of one | `_MATERIAL_ID`, the same on all three corners of a triangle |
| The data color: R ambient occlusion, G outline width scale, B outline Z offset scale | A float color attribute, `sapphire_data` (missing: 1 for each) | Data Color and Hull: set a channel on the selected vertices; paint more in Vertex Paint | `COLOR_0` |
| Outline normals: the direction the inverted hull grows along, so hard edges don't split the line | A vector attribute on points, `_OUTLINE_NORMAL` (missing: the cook welds the shading normals) | Outline Normals: transfer from a smooth source mesh, or weld the mesh's own | `_OUTLINE_NORMAL`, in the space of `NORMAL` (a skinned mesh's armature's world), Y-up |
| The material's look: shade and outline colors, the light split, the rim, each region's rim | Custom properties on the material | Material properties > Sapphire | The material's extras |
| One-sided or two-sided | The material's Back-face Culling (off: two-sided) | Material properties > Sapphire | `doubleSided` |

Use a **float** color attribute for the data color: Blender converts byte colors from sRGB on export, which bends the values. A material that a material document is bound to in the mesh's sidecar takes the document's look instead of its extras.

### Material extras

| Extra | What it sets | Engine default |
|---|---|---|
| Shade color | Region 0's shadow-side color, linear RGB | 0.55, 0.5, 0.65 |
| Outline color | Region 0's line color, linear RGB | 0.08, 0.06, 0.1 |
| Character shading | Light split, its softness, rim strength, outline width (pixels at 1080 rows, at 3 m) | 0, 0.02, 0.35, 5.5 |
| Rim | The depth-offset rim's width, strength, threshold, Fresnel, light gate and back light | 4, 0.35, 0.1, 0.5, 0.75, 0 |
| Rim regions | Each region's rim strength, width and overlap scales, from region 0; the material gets one region a row, which `_MATERIAL_ID` picks | 1, 1, 1 |

Add an extra to set it; remove it to keep the engine's default.

### The same data in an FBX (Maya)

An `.fbx` imports to the same mesh as a glTF does, and carries the anime data under these names (M6 C13). A set is found by its exact name, wherever it stands in the mesh's list of sets; any other set is read as before (the first UV set and the first colour set) or not at all. These are Maya's terms. **3ds Max is unverified:** its FBX exporter may write a single vertex-colour channel, so the two named colour sets may be out of its reach, and its material custom attributes may not arrive as FBX user properties. Try one export through `check` before relying on it.

| Data | In the FBX | Beside the glTF name |
|---|---|---|
| Material ID (0 to 7) | A colour set named `_MATERIAL_ID`, the ID in sevenths in its red channel, **exported linear**: ID *k* is *k*/7, as bytes 0, 36, 73, 109, 146, 182, 219, 255. Paint it per face (on face corners), so a triangle's three corners share one ID. Missing: ID 0 | `_MATERIAL_ID` |
| The data color | A colour set named `sapphire_data`, RGB, linear, alpha ignored. Missing: the first colour set that isn't `_MATERIAL_ID`, else 1 for each | `COLOR_0` |
| Outline normals | A UV set named `_OUTLINE_NORMAL`: each corner's outline normal, in the space of the mesh's normals, octahedrally encoded in −1 to 1 (U, V as stored, not flipped; the encoding is below). Missing: the cook welds the shading normals | `_OUTLINE_NORMAL` |
| Texture coordinates | The first UV set that isn't `_OUTLINE_NORMAL` (Maya's `map1`). Any further set (a lightmap's `map2`) is ignored, as glTF's `TEXCOORD_1` is: cooked meshes carry one UV set | `TEXCOORD_0` |
| The material's look | User properties on the material (Maya's extra attributes) named as the extras above, and only those: a colour or a vector of three as an array of three, a number as a number, a string holding a JSON array (`[0.05, 0.03, 0.4, 5.0]`) as that array. FBX properties don't nest, so the rim's settings are `rim_width`, `rim_strength`, `rim_threshold`, `rim_fresnel`, `rim_light_gate` and `rim_back_light`. Any other user property is left unread | The material's extras |
| In-between shapes | A blend shape channel's in-between targets (Maya's, at a weight below 100) each become a morph target of their own, named after their shape (`<channel>@<percent>` if it has no name, the percentage to two decimals), beside the channel's full shape. At rest and in an FBX clip, each takes the weight FBX gives its shape at the channel's weight, so the channel plays there as it does in the tool. Elsewhere it doesn't: see below | glTF has none |

**Export the colour sets linear.** Exporters convert colours to sRGB unless told otherwise, and the data bends. Most converted IDs land off the sevenths and fail the import, but **IDs 2 and 5 become 4 and 6 with no error**: 2/7 converts to 0.571, which is 3.997 sevenths, and 5/7 to 0.862, 6.034 sevenths, nearer the wrong ID than 8-bit rounding is to the right one. Check warns (`fbx-srgb-ids`) of a mesh whose IDs are all among 0, 4, 6 and 7 with a 4 or a 6; if you painted 2 or 5 there, export again linear. Look at the IDs in look-dev either way.

An ID that isn't within 0.05 of an ID (*k*/7 ± 0.007 in the colour), a triangle whose corners hold two IDs, and an `_OUTLINE_NORMAL` value outside −1 to 1 are import errors that name the mesh and the fix. Check warns (`fbx-set-name`) of a set whose name is near one of these but not it (`Sapphire_Data`, `material_id`), or one of these names on the wrong kind of set (a colour set named `_OUTLINE_NORMAL`).

**The outline normals' encoding,** for a script that writes the set: take each corner's outline direction `(x, y, z)` as a unit vector in the mesh's normal space (+Z is the pole), with `L = |x| + |y| + |z|`. Then `u = x / L` and `v = y / L`; where `z < 0`, fold it: `(u, v) = ((1 − |v|) · sgn u, (1 − |u|) · sgn v)`, using the old `u` and `v` on both sides and `sgn 0 = +1`. Straight down −Z is (1, 1).

**A user property that can't be read** keeps its setting's default and doesn't fail the import; check names it (`fbx-material-property`), with the material and the fix. Blender's own FBX export is the usual cause: it writes a property group (`rim`) and an array of arrays (`rim_regions`) as Python's text, not JSON. Export glTF for those settings, or write each as JSON (`rim_width` and so on for the rim, and `rim_regions` as a string such as `[[1, 1, 1], [1.5, 0.8, 0.5]]`).

**In-betweens drive as one channel only at rest and in FBX clips.** An expression preset, a key pose, or code setting a morph weight by name treats each target on its own, so `smile` at 0.5 there is half the full shape and none of the in-between. To show the channel at a weight *w* there, set each target to its share: for an in-between at 50%, up to *w* = 0.5 the in-between alone at 2*w*; above it the in-between at 2(1 − *w*) and the full shape at 2*w* − 1 (`channel_split` in the importer gives the share for any keys).

`tools/sapphire_pipeline/fixtures/fbx/test_character.fbx` is the test character written this way, and imports to the same mesh as its glTF.

### Levels you model yourself

By default the cook makes a mesh's levels of detail itself, simplifying LOD0. To ship levels you modelled instead (M6 C14), in a glTF or an FBX:

- **Name each level's objects `<mesh>_LOD<n>`**: `Body_LOD1`, `Body_LOD2`, … (`n` in digits, from 1, none left out). `_LOD` in capitals: `Body_lod1` is read as LOD0, and check warns of it. An object under one is at its level too; every other mesh is LOD0, and `_LOD0` may name it, and there must be one. The `<mesh>` part is never matched to a mesh: every `_LOD1` object in the file is level 1, so two meshes in one file share one chain of levels. In an FBX, a **level group** (Maya's and 3ds Max's LOD group) does the same: its children are LOD0, LOD1, LOD2, … in order, and a child named `_LOD<n>` for another place is an import error, as is a level group inside a level group.
- **Ask for them in the sidecar:** `lods: (authored: true)`. The simplifier then makes no level: each of yours cooks as you modelled it, its vertices, triangles and shape keys as they are, merged by material and reordered for the GPU, never simplified or dropped. The phone cook drops the first level (LOD0) as it does the simplifier's; `lods: (authored: true, mobile_skip: 0)` keeps it.
- **Every level is held to LOD0:** bound to LOD0's armature in the same pose (each of its bones one of LOD0's, under the same parent; the same inverse bind), using only LOD0's materials (a level may leave one out, to drop a small part far away, but a material a level leaves out stays out of every later level), with the same shape keys, by name, at the same rest weight, and, material by material, the same anime data sets: if LOD0's faces carry data colours or `_OUTLINE_NORMAL`, export them on every level. A level that differs is an import error naming the level, what differs and the fix. Paint `_MATERIAL_ID` and lay out the UVs on every level as on LOD0: the cook holds a level's region IDs to a folded material's map (as it does LOD0's), but nothing compares UVs.
- **When each level shows** is decided as for the simplifier's: the cook measures how far each level's surface lies from the level before's (the farthest any vertex of either is from the other's surface), adds the steps up, and the renderer switches to a level once that distance is under its pixel threshold on screen. A level close to the one before shows sooner; there is no distance to set. The measure is the shape alone: normals, UVs, colours and material IDs don't count, so a level with the one before's shape exactly (only its shading simpler) is an import error, since it would show at every distance. An FBX level group's own distances are ignored.
- **What they cost:** a simplified level reuses LOD0's vertices; yours are vertices of their own, and LOD0's draw stores and skins every level's, since the coarser levels' come first. Three levels, each half the one before, are about 75% more vertices than LOD0 alone, in memory and in skinning.

Not with `authored`: VRM files, foliage, zones, and a source whose sidecar has `clips` (its own animations, or a `humanoid` map). A levelled character keeps its animations in a file of their own: export the armature with its actions as `<name>_clips.glb` (LOD0 or every level may come along: the file cooks no mesh), make that file's sidecar an animation source, `GltfClips` (`FbxClips` for an FBX), holding the `clips` settings (and `humanoid`, if any) the character's had, and give the levelled mesh's sidecar `skeleton: "<the clips file's ID>"` and no `clips`, as a model on another's skeleton does (`content/ambient/lady/lady.glb.meta`). Check warns (`lod-names`) of a glTF or FBX with LOD0 and `_LOD<n>` objects, or a level group, whose sidecar doesn't ask: every level then imports into LOD0, drawn on top of one another. A lone `Rock_LOD1` is fine: it draws alone. `tools/sapphire_pipeline/fixtures/levels/` holds a limb modelled at three levels, as a glTF by name and as an FBX in a level group.

### The hull preview

**Show hull** draws the inverted hull the engine draws around the mesh: a copy pushed out along the outline normals by the material's outline width times the data color's G, faces flipped, in a dark one-sided material. The engine's width is in pixels; the preview turns it into meters at the outline curve's middle distance, 3 m from the camera, where a 1080-row frame spans about 2.5 m (**Pixel**, 2.3 mm). Press it again after changing a material's width (**Refresh**). The preview is a modifier the export never writes.

### Outline normals

Pick a **Source** and press **Transfer Outline Normals** to give each vertex the smooth normal of the nearest point on the source's surface: a sphere or an ellipsoid around a head or a hair cap gives the rounded outline anime characters have. With no source it welds the mesh's own normals, as the cook would, so you can see them in the hull preview and edit them. **Clear** removes them and the cook welds its own again. Both repeat bit for bit, so exporting the same scene twice writes the same file.

## Export

Choose the **File** (a `.glb` inside your content tree, beside its `.meta` sidecar) and press **Export for Sapphire**. It runs Blender's glTF exporter with the engine's settings: a binary file, Y-up, normals and UVs, the data color as `COLOR_0`, the `_` attributes, material extras, skins and shape keys, no cameras or lights, no images (the engine binds maps through material documents; **Images** embeds them anyway). **Animations** writes the scene's actions as glTF animations, the mesh's clips; **Apply modifiers** applies everything but the armature, and Blender's exporter then drops shape keys.

It also works around what Blender 5.2's exporter gets wrong for this data: it writes custom vectors as they are, where it writes a skinned mesh's normals in its armature's world and turns every normal Y-up, so the export gives `_OUTLINE_NORMAL` the same transform; and it writes a mesh's vertex colors into its first material only, every other material's white. The second is a patch of the exporter's own private code, which is why the add-on installs on Blender 5.2 only: run from a script on another Blender whose exporter lacks it, the export warns, naming each mesh whose data color it may write white. Blender 5.2.5 LTS's exporter (and 5.3's) keeps a list of color attributes for each material where 5.2.0's kept one name; the patch maps either shape (M6 G2c, after Z1's walk on 5.2.5 raised `unhashable type: 'list'`).

A rig may be turned and scaled any way, as an FBX's arrives (turned 90° about X, scaled by 0.01), and a mesh object may sit at any transform under it but a mirror: a skinned object with a negative scale is refused, naming it, since the exporter would write it inside out (apply its scale). The transforms are read at frame 0, where Blender's exporter gathers, so a rig keyed elsewhere exports as it stands at frame 0. A mesh shared by two objects at different transforms is refused, naming both: its outline normals can't follow both. Give each object its own mesh (Object > Relations > Make Single User > Object & Data). A mesh reached through a collection instance is exported like any other; one linked from another file is refused, naming it, since its outline normals can't be written: make it local, or export it from its own file. The hull preview keeps its width in world meters as the rig scales. For an existing preview, press **Refresh** to use the updated modifier.

Every export writes the add-on's version into the glTF scene's extras (`sapphire_addon`). **Re-export any character exported with the add-on before 0.3.1:** on a rig that isn't at the identity its outline normals were written in another space than its normals, so its outline grows the wrong way. Such a file carries no mark, and Check warns of it (`unmarked-export`); a file marked with a version known to export wrong is refused by the cook.

The file is written under a hidden name beside it and renamed into place, so whatever watches the folder sees it whole.

## Foliage

A tree, a bush or grass draws as foliage when its sidecar bakes it (`foliage` in the mesh's import settings): the cook lights its leaves as soft volumes rather than single cards and gives every vertex the weights the wind sways it by. The **Foliage** panel sets that bake on the active mesh: each object keeps its own. Tick its header, and every export that writes the mesh then writes its settings into the exported file's sidecar, through the pipeline binary (`sapphire_pipeline set-foliage`, so set **Pipeline** as for Check):

| Setting | What the bake does with it | In the sidecar |
|---|---|---|
| **Normals** | Where the leaves' normals come from: **Sphere**, one ellipsoid around them; **Clumps**, a sphere per clump of cards, a painted cloud of blobs; **Hull**, one soft volume over the clumps; **Up**, straight up, for grass and ground cover | `normals: Clumps(count: 6)` |
| **Clumps** (Clumps and Hull) | How many clumps the cards are gathered into, 1 to 64 | the count |
| **Slots** | The materials whose normals transfer: press each leaf material of the active object (pressed: picked). None picked: every slot | `slots: ["Leaves"]` |
| **Blend** | How much of the volume's normal replaces each card's own, 0 to 1 (0.8 keeps a little of each card's facing) | `blend: 0.8` |
| **Canopy from** | Pieces of the slots that start below this share of the height are wood (a trunk modelled in the leaves' material): they keep their normals and never flutter. 0: every piece is foliage | `canopy_from` |
| **Levels** (0.5.0) | A tree's levels after LOD0, finest first, up to three (**Add Level** halves the last; the cross removes one): **Cards**, the share of LOD0's leaf cards the level keeps, clump by clump, each kept card grown so the crown keeps its coverage, below the level before's; **Wood**, the share of the trunk's and branches' triangles the simplifier aims for, at most the level before's. The bake works out each level's error, which the game's distances choose by. None: the sidecar's levels stay as they are | `levels: [(cards: 0.5, wood: 0.5), …]` |
| **Canopy proxy** (0.5.0) | A closed hull a clump of cards, cast into the shadow cascades in the leaves' place, so a crown's shadow is a few soft shapes rather than every card's cut-out (needs **Clumps** or **Hull**). Off: the sidecar's proxy stays as it is | `proxy: true` |

Levels and the proxy are only ever set or replaced from the panel: none and off leave what the sidecar holds, so a sidecar given levels by hand keeps them; to take them out, edit the sidecar. A tree's levels are its bake's, so a sidecar whose `lods` is the default chain a cook writes (a new one, one a cook made, one an export before 0.5.0 wrote) gets `lods: (levels: [])` with the panel's levels; a `lods` set otherwise by hand is kept, and the export is refused in the bake's words until you set it so. The generated trees take cards ½, ¼ and ⅛ with wood ½, 0.3 and 0.15, and a proxy.

A file's sidecar holds one bake, so an export takes it from the meshes it writes: if none has the panel on, it leaves the sidecar alone (a rock exported from the same scene as a tree keeps its own); if those that do all set the same, that one goes in; if they set different ones, the export is refused before it writes anything, naming them, and you set them alike or export them to separate files. Only meshes have the panel and count: curves, surfaces and text, which the exporter also writes as meshes, give no foliage, so convert one to a mesh to bake it. The slots are kept sorted by name, so the order you pick them in changes nothing. The meshes that count are the ones the export writes, as Blender's exporter picks them, with two differences: with **Selected only**, the selection is the active view layer's in every scene, where the exporter asks each scene's own; and a mesh in a collection excluded from the view layer counts, though the exporter (which walks the view layer's evaluated scene) leaves it out, so untick its panel or move it. The pipeline cooks the exported file with the settings before it writes them, and again on every export even when the sidecar already holds them, so it refuses, in the bake's own words, what the cook would: a slot the file doesn't have, say, or one renamed since. Then the file is written and its sidecar isn't; the status bar gives the bake's reason, and the console the pipeline's whole account. It changes only the sidecar's `foliage`, keeping every other line as it was: comments (a `//` comment at the end of the last field's line stays there; a `/* … */` one there ends up after the new field), the commas as written and the file's line endings, CRLF included (in a file whose lines are mixed, a CRLF last field gives the new field CRLF lines too). Only a comment alone inside empty import settings (`Gltf(( /* … */ ))`) moves, to after the new field. A file with no sidecar yet gets a new one, as the cook would make it, with a new ID, to commit with it; if a running cook writes one first, the setting goes into that one. The panel has no preview: the clumps are worked out by the cook from the exported cards, so cook the export (or Send it to a running loop) to see them.

Model a plant with its origin at its root and its cards as pieces of their own hanging off the wood: the bake sways it about its origin, and a card welded into its branch tears where the two move differently. The bake's own docs, in [`bake/foliage.rs`](../tools/sapphire_pipeline/src/bake/foliage.rs) (M1 W6), say the rest.

## Send: from Blender to the running game

**Send to Sapphire** is the export into your content tree: set **Content** to the tree (the repository's `content/`), choose a **File** inside it, and press Send. It refuses a file outside the tree, since nothing would cook it there. With the loop running, the saved character is on screen in the running game a few seconds later, with no restart:

```bash
cargo xtask content --watch                  # cooks content/, then again on every save
cargo xtask run --platform desktop --features dev -- --look-dev enemy --model <the mesh's ID>
                                             # or any dev app reading the cook
```

The watch cooks only what the save changed (the mesh, and anything that reads it) and rewrites only the packs it lands in; the running app's hot reload remounts those and swaps the new mesh in. For a phone or a simulator, watch the mobile cook and let live link carry the packs:

```bash
cargo xtask content --watch --cook mobile
cargo xtask link watch                       # pushes each rewritten pack to the device's app
```

A cook that fails (a file the importer refuses, say) prints why, and the watch waits for the next save. A new file gets its `.meta` sidecar from the first cook, to commit with it. An app loads a character by its mesh's ID, which is in that sidecar, so start the app on a new character after its first cook: from then on, each Send shows in it.

## Masks

**Bake Face Masks** bakes the active face mesh's threshold masks and its face SDF document; **Bake Body Masks** bakes each selected mesh's AO and material IDs and its ILM document; each document with the sidecar a cook would make, so a check takes it at once (M6 Z3); **Face Sheet** draws a face SDF document's map lit at the angles you give beside its masks, through the pipeline, and opens it as an image. [blender-mask-bake.md](blender-mask-bake.md) is the whole recipe: preparing the face, every option, painting the masks.

## Check

**Check** runs `sapphire_pipeline check` on the **Content** folder (by default, the exported file's folder) and lists, for each mesh whose sidecar names a role, its triangles, joints, material slots and largest map against that role's row on both cooks, then every finding: errors fail, warnings don't, and a waived finding shows its reason. A source needs its sidecar before it can be checked (a cook of the tree writes one); give a character its role in the sidecar's `budget`, beside `id` and `importer`:

```ron
budget: (role: Hero),
```

The roles are `Hero`, `Enemy`, `Boss`, `Ambient`, `Tree` and `Cover`; spec §3.4 has their rows, and [`check.rs`](../tools/sapphire_pipeline/src/check.rs) every rule.

## Headless tests

For byte-for-byte comparison use Blender 5.2.5 LTS with Khronos glTF Blender I/O v5.2.42. Other exporter revisions can change the GLB’s `asset.generator` even when the geometry is identical. The character's bytes match only on a Mac, where the committed file was exported: Linux rounds some floats' last bits differently, so CI compares its values (`.github/scripts/same_glb.py`). The tree's match on both.

Run the add-on regressions in a fresh Blender process. They use temporary folders for exports and bakes.

```bash
blender --background --factory-startup --python-exit-code 1 --python tools/blender/test_addon.py
```

## The test character

[`tools/blender/test_character.py`](../tools/blender/test_character.py) builds the project's own test character with the add-on, headless, and exports it through **Export for Sapphire**: a 1.6 m figure on 17 bones of a rig turned and scaled as an FBX's, in four materials, with every piece of data above. The pipeline's tests read the committed file back (`tools/sapphire_pipeline/tests/blender_character.rs`) and check it at the hero role.

```bash
blender -b --factory-startup --python-exit-code 1 --python tools/blender/test_character.py -- \
    --out tools/sapphire_pipeline/fixtures/character \
    --check --pipeline target/tools/sapphire_pipeline
```

`--hull` also confirms the hull preview, `--refusals` what the export refuses and warns of (into a temporary file), and `--bake <folder>` bakes the face's masks there and draws their sheet. `--send <content tree>` exports with Send into a tree that holds `--out`, and two options give a re-export into a running loop something to show: `--taller <metres>` stretches the hair's cap up, and `--skin-shade r,g,b` changes the skin's shade color (which shows only until `new-character` binds the character's own material documents). It uses the add-on installed in Blender if there is one (`--installed` requires it), else the checkout's.

## The test tree

[`tools/blender/test_tree.py`](../tools/blender/test_tree.py) grows the benchmark's young broadleaf with the pipeline (`gen-bench --preset ci`, 3,781 triangles), imports it with Blender's glTF importer, sets the Foliage panel to the species' own settings (Clumps, 6, `Leaves`, blend 0.8, the three levels of `tree::TREE_LEVELS` and a canopy proxy, M6 G2c) and exports it through **Export for Sapphire**. Before the export it writes the file's sidecar without foliage, with a fixed ID, so the command below regenerates both committed files, into an empty folder or over them. The pipeline's tests read the committed file back (`tools/sapphire_pipeline/tests/blender_tree.rs`): its sidecar's foliage is the generator's byte for byte, levels and proxy included, and the cooked triangles are the generator's as a multiset, count for count, each triangle its three corners in its winding, turned so its least corner comes first (so a flipped triangle doesn't match), each corner its quantized position and the foliage bytes baked there. Blender moves no position or triangle. It stores the imported normals per corner at a lower precision (within 0.04°), but since the cut cards lean a degree off their plane (M6 G2c) no leaf corner comes back as a vertex of its own (3,154 cooked vertices on both sides), and 1,044 of the bark's UV corners move by at most 3e-8 (its V is flipped on the way in and out). Neither the normals nor the UVs are part of what the test holds.

```bash
blender -b --factory-startup --python-exit-code 1 --python tools/blender/test_tree.py -- \
    --out tools/sapphire_pipeline/fixtures/tree --pipeline target/tools/sapphire_pipeline
```

It prints what Blender's import and export moved against the generator's file, and `--refusals` confirms, into a temporary folder, what the panel refuses and leaves alone: a slot the tree lacks and 65 clumps refused with the bake's reason, the panel off leaving the sidecar, a rock exported beside the tree keeping its own sidecar, and a tree and a rock with different bakes refused in one file by name.
