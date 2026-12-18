# SPDX-License-Identifier: MIT
# Copyright (c) 2026 nameless525
"""Grows one of the benchmark's trees with the pipeline, imports it into Blender, sets the add-on's Foliage
panel to its species' settings and exports it through the add-on (M6 G9).

Run it headless, with the pipeline binary (`cargo build -p sapphire_pipeline --profile tools`); it starts from
an empty scene, saves no .blend, and writes only the export and its sidecar, so this regenerates both
committed files byte for byte with Blender 5.2.5 LTS and glTF Blender I/O v5.2.42:

    blender -b --factory-startup --python-exit-code 1 --python tools/blender/test_tree.py -- \\
        --out tools/sapphire_pipeline/fixtures/tree --pipeline target/tools/sapphire_pipeline

The tree is the broadleaf at its young age (`bench/trees/species/broadleaf.tree.ron`, 3,781 triangles in a
`Bark` and a `Leaves` slot), grown by `sapphire_pipeline gen-bench --preset ci` into a temporary folder, so it is
the project's own, made from numbers. It is imported with Blender's glTF importer at its defaults, the panel is
set on the tree to what the species' own sidecar bakes (`TreeSpecies::foliage`: clumps over the leaves at
the age's count, blend 0.8, the three levels of `tree::TREE_LEVELS` and a canopy proxy, M6 G2c). The
script writes the export's sidecar without foliage first (`BASE_SIDECAR`: a tree's budget role, the cook's
defaults and a fixed ID, so each run's is the same), then Export for Sapphire writes `broadleaf_young.glb`
into `--out` and the pipeline's `set-foliage` splices the foliage into that sidecar, every other byte of it
kept.

It then says what Blender's import and export moved: each slot's triangles, positions, normals and UVs
against the generator's file. On Blender 5.2.5 the positions and triangles arrive bit for bit and in order;
the normals come back within 0.04° (the importer keeps them as custom normals, stored per corner at a lower
precision); the leaves keep their 1,616 vertices, numbered alike, since a cut card's normals lean out from its
middle and the importer reads every triangle of its fan as smooth (M6 G2c; a fan with some triangles flat came
back with its shared corners split); and 1,044 of the bark's UV corners move by at most 3e-8 (its V is flipped
on the way in and out). The pipeline's test (`tools/sapphire_pipeline/tests/blender_tree.rs`) cooks the
committed export and the generator's tree at the same settings: the sidecar's foliage is the generator's text
byte for byte, its levels and proxy included, and the two cooks' triangles are the same multiset, each
triangle its corners' quantized positions with the foliage bytes baked at each, in its winding, so every
triangle bakes and faces alike wherever the export renumbered its vertices.

It enables the add-on installed in Blender if there is one (`--installed` requires it), else imports it from
this checkout. With `--refusals`, it then confirms, writing only into a temporary folder: that the export
refuses a slot the tree doesn't have, a count over the bake's, a canopy proxy over one sphere and levels
whose cards rise (M6 G2c), the bake's words first in what it says, and leaves the sidecar alone; that a
pipeline binary built before `set-foliage` is refused with its own first line ("unknown command"), not its
usage's last; that the tree's panel off leaves the sidecar as it is; that a rock exported
from the same scene keeps its own sidecar, though the tree beside it sets a foliage bake; and that a tree
and a rock set to different bakes are refused in one file, by name, before it is written."""

import argparse
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile

import bpy
import numpy as np

SCRIPTS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, SCRIPTS)

from test_character import empty_scene, enable_addon  # noqa: E402 (the scripts' folder is on the path now)

SPECIES = "broadleaf"
AGE = "young"
NAME = f"{SPECIES}_{AGE}.glb"
# The species' foliage at that age, as its sidecar bakes it (`TreeSpecies::foliage`).
NORMALS = "CLUMPS"
CLUMPS = 6
SLOTS = ("Leaves",)
BLEND = 0.8
CANOPY_FROM = 0.0
# Its levels after LOD0, (cards, wood) each (`tree::TREE_LEVELS`), and its canopy proxy (M6 G3, set by the
# panel since M6 G2c).
LEVELS = ((0.5, 0.5), (0.25, 0.3), (0.125, 0.15))
PROXY = True
# The export's sidecar before `set-foliage` adds its foliage: the pipeline's own text for a tree's glTF, with
# a fixed ID, so the committed sidecar is the same on every run.
TREE_ID = "567fd4e7-e765-4e83-b0ac-476d1efa626c"
BASE_SIDECAR = f"""(
    type: "sapphire::assets::AssetMeta",
    version: 1,
    data: (
        id: "{TREE_ID}",
        importer: Gltf((
            outline: (
                weld_tolerance: 0.0001,
            ),
            lods: (
                levels: [],
                mobile_skip: 0,
            ),
            position_format: Unorm16,
            materials: {{}},
        )),
        budget: Some((
            role: Some(Tree),
        )),
    ),
)
"""


def parse_arguments():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    parser = argparse.ArgumentParser(prog="test_tree.py", description=__doc__.splitlines()[0])
    parser.add_argument("--out", required=True, help=f"folder for {NAME} (its sidecar keeps all but its foliage)")
    parser.add_argument("--pipeline", default="", help="the sapphire_pipeline binary (default: $SAPPHIRE_PIPELINE)")
    parser.add_argument("--installed", action="store_true", help="use the add-on installed in Blender, never the checkout's")
    parser.add_argument(
        "--bench",
        default=os.path.join(SCRIPTS, "..", "..", "bench"),
        help="the benchmark's documents (default: this checkout's bench/)",
    )
    parser.add_argument(
        "--refusals",
        action="store_true",
        help="after the export, confirm what the foliage settings refuse (writing only a temporary folder)",
    )
    return parser.parse_args(argv)


def grow(pipeline, bench, folder):
    """The generated tree's path, grown with the benchmark's trees into `folder`."""
    out = os.path.join(folder, "bench")
    finished = subprocess.run(
        [pipeline, "gen-bench", "--bench", os.path.abspath(bench), "--preset", "ci", "--out", out],
        capture_output=True,
        text=True,
        check=False,
    )
    if finished.returncode != 0:
        raise SystemExit(f"gen-bench failed: {finished.stderr.strip()}")
    return os.path.join(out, "trees", SPECIES, NAME)


def set_panel(obj):
    """`obj`'s Foliage panel at the species' settings, its slots picked as an artist picks them."""
    bpy.context.view_layer.objects.active = obj
    settings = obj.sapphire_foliage
    settings.enabled = True
    settings.normals = NORMALS
    settings.count = CLUMPS
    settings.slots.clear()
    for slot in SLOTS:
        if bpy.ops.sapphire.foliage_slot(slot=slot) != {"FINISHED"}:
            raise SystemExit(f"picking {slot} didn't finish")
    settings.blend = BLEND
    settings.canopy_from = CANOPY_FROM
    settings.levels.clear()
    for cards, wood in LEVELS:
        if bpy.ops.sapphire.foliage_level_add() != {"FINISHED"}:
            raise SystemExit("adding a level didn't finish")
        settings.levels[-1].cards = cards
        settings.levels[-1].wood = wood
    if bpy.ops.sapphire.foliage_level_add.poll():
        raise SystemExit("the panel offers a fourth level, past the bake's three")
    settings.proxy = PROXY


def read(path):
    with open(path, "rb") as file:
        return file.read()


def refused(words, export):
    """Runs `export`, which must fail with `words` right after the export's own prefix (the bake's reason is
    the status bar's line, its chain the console's); returns what it said."""
    try:
        export()
    except RuntimeError as error:
        said = str(error)
        if words not in said:
            raise SystemExit(f"the refusal doesn't say {words!r}: {said}") from None
        print(f"refused: {said.strip()}")
        return said
    raise SystemExit(f"the export wasn't refused ({words!r})")


def glb_primitives(path):
    """Each primitive of a binary glTF by its material's name: positions, normals, UVs and triangles."""
    with open(path, "rb") as file:
        data = file.read()
    length = struct.unpack_from("<I", data, 12)[0]
    document = json.loads(data[20 : 20 + length])
    binary = data[20 + length + 8 :]
    components = {5126: np.float32, 5125: np.uint32, 5123: np.uint16, 5121: np.uint8}
    widths = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}

    def accessor(index):
        accessor = document["accessors"][index]
        view = document["bufferViews"][accessor["bufferView"]]
        dtype = np.dtype(components[accessor["componentType"]])
        width = widths[accessor["type"]]
        start = view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
        stride = view.get("byteStride", dtype.itemsize * width)
        rows = [
            np.frombuffer(binary, dtype, width, start + row * stride) for row in range(accessor["count"])
        ]
        return np.array(rows).reshape(accessor["count"], width)

    found = {}
    for mesh in document["meshes"]:
        for primitive in mesh["primitives"]:
            name = document["materials"][primitive["material"]]["name"]
            attributes = primitive["attributes"]
            found[name] = {
                "positions": accessor(attributes["POSITION"]),
                "normals": accessor(attributes["NORMAL"]),
                "uvs": accessor(attributes["TEXCOORD_0"]),
                "triangles": accessor(primitive["indices"]).reshape(-1, 3).astype(np.int64),
            }
    return found


def what_moved(generated, exported):
    """Lines saying what Blender's import and export moved, slot by slot."""
    before, after = glb_primitives(generated), glb_primitives(exported)
    lines = []
    if sorted(before) != sorted(after):
        return [f"slots differ: {sorted(before)} became {sorted(after)}"]
    for slot in sorted(before):
        a, b = before[slot], after[slot]
        line = f"{slot}: {len(a['triangles'])} triangles and {len(a['positions'])} vertices became "
        line += f"{len(b['triangles'])} and {len(b['positions'])}"
        if len(a["triangles"]) != len(b["triangles"]):
            lines.append(line)
            continue
        corners = lambda prim, key: prim[key][prim["triangles"]].reshape(-1, prim[key].shape[1])  # noqa: E731
        same_order = np.array_equal(corners(a, "positions"), corners(b, "positions"))
        line += f"; corner positions in the same order {'bit for bit' if same_order else 'differ'}"
        if same_order:
            normals = np.clip(np.sum(corners(a, "normals") * corners(b, "normals"), axis=1), -1.0, 1.0)
            angle = np.degrees(np.arccos(normals.min()))
            uv = np.abs(corners(a, "uvs") - corners(b, "uvs")).max()
            moved = np.count_nonzero(np.any(corners(a, "uvs") != corners(b, "uvs"), axis=1))
            line += f"; normals within {angle:.4f}°; UVs within {uv:.3g}, on {moved} corners"
            line += f"; vertices numbered {'alike' if np.array_equal(a['triangles'], b['triangles']) else 'otherwise'}"
        lines.append(line)
    return lines


def confirm_refusals(sapphire, tree):
    """Confirms, in a temporary folder, what the foliage settings refuse and what they leave alone (the
    module's docs list it)."""
    settings = tree.sapphire_foliage
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, NAME)
        if bpy.ops.sapphire.export(filepath=path) != {"FINISHED"}:
            raise SystemExit("the export into the temporary folder didn't finish")
        sidecar = path + ".meta"
        kept = read(sidecar)

        # A slot the tree lacks: the status line says the bake's reason, not only that the cook failed.
        bpy.ops.sapphire.foliage_slot(slot="Petals")
        try:
            refused(
                'but not its foliage settings: the foliage settings name material slot "Petals"',
                lambda: bpy.ops.sapphire.export(filepath=path),
            )
        finally:
            bpy.ops.sapphire.foliage_slot(slot="Petals")

        # A proxy over one sphere, and levels whose cards rise: refused in the bake's words (M6 G2c).
        settings.normals = "SPHERE"
        try:
            refused(
                "but not its foliage settings: a foliage proxy needs clumps: normals Clumps or Hull",
                lambda: bpy.ops.sapphire.export(filepath=path),
            )
        finally:
            settings.normals = NORMALS
        settings.levels[1].cards = 0.75
        try:
            refused(
                "but not its foliage settings: foliage levels' cards must fall",
                lambda: bpy.ops.sapphire.export(filepath=path),
            )
        finally:
            settings.levels[1].cards = LEVELS[1][0]

        # The panel can't hold a count over the bake's (it is clamped there); the pipeline refuses one too.
        settings.count = 65
        if settings.count != 64:
            raise SystemExit(f"the panel held a count of {settings.count} clumps")
        settings.count = CLUMPS
        pipeline = sapphire.pipeline
        try:
            pipeline.set_foliage(pipeline.binary(bpy.context), path, "clumps:65", list(SLOTS), BLEND, CANOPY_FROM)
        except pipeline.PipelineError as error:
            if error.reason != "foliage clump counts must be within 1..=64":
                raise SystemExit(f"the refusal of 65 clumps isn't the bake's reason: {error.account}") from None
            print(f"refused: {error.reason}")
        else:
            raise SystemExit("set-foliage took 65 clumps")
        # A pipeline binary built before set-foliage: a usage error, whose first line is the reason, not the
        # usage that follows it.
        old = os.path.join(folder, "old_sapphire_pipeline")
        with open(old, "w", encoding="utf-8") as file:
            file.write(
                "#!/bin/sh\nprintf 'error: unknown command `set-foliage`\\n\\nusage: sapphire_pipeline <command>\\n"
                "  --next-keys <HEX,...> release: the public keys that may sign the next release.\\n' >&2\nexit 2\n"
            )
        os.chmod(old, 0o755)
        chosen = os.environ.get("SAPPHIRE_PIPELINE")
        os.environ["SAPPHIRE_PIPELINE"] = old
        try:
            refused(
                "but not its foliage settings: unknown command `set-foliage`",
                lambda: bpy.ops.sapphire.export(filepath=path),
            )
        finally:
            if chosen is None:
                os.environ.pop("SAPPHIRE_PIPELINE")
            else:
                os.environ["SAPPHIRE_PIPELINE"] = chosen
        if read(sidecar) != kept:
            raise SystemExit("a refused setting changed the sidecar")

        # Off, the export leaves the sidecar as it is, though the panel's settings differ from it.
        settings.enabled = False
        settings.blend = 0.5
        try:
            if bpy.ops.sapphire.export(filepath=path) != {"FINISHED"}:
                raise SystemExit("the export with the panel off didn't finish")
        finally:
            settings.enabled, settings.blend = True, BLEND
        if read(sidecar) != kept:
            raise SystemExit("the export with the panel off changed the sidecar")

        # A rock beside the tree, exported alone, keeps its own sidecar: the tree's settings are the tree's.
        bpy.ops.mesh.primitive_cube_add(location=(4.0, 0.0, 0.5))
        rock = bpy.context.active_object
        rock.name = "Rock"
        rock_path = os.path.join(folder, "rock.glb")
        with open(rock_path + ".meta", "w", encoding="utf-8") as file:
            file.write(BASE_SIDECAR)
        scene = bpy.context.scene.sapphire
        scene.selected_only = True
        try:
            for obj in bpy.context.selected_objects:
                obj.select_set(False)
            rock.select_set(True)
            if bpy.ops.sapphire.export(filepath=rock_path) != {"FINISHED"}:
                raise SystemExit("the rock's export didn't finish")
        finally:
            scene.selected_only = False
        if read(rock_path + ".meta") != BASE_SIDECAR.encode():
            raise SystemExit("the rock's export changed its sidecar")

        # The tree and the rock set to different bakes, in one file: refused by name, nothing written.
        rock.sapphire_foliage.enabled = True
        rock.sapphire_foliage.normals = "UP"
        both = os.path.join(folder, "both.glb")
        said = refused("set different foliage bakes", lambda: bpy.ops.sapphire.export(filepath=both))
        if tree.name not in said or "Rock" not in said or os.path.exists(both):
            raise SystemExit(f"the refusal doesn't name both, or the file was written: {said}")
        bpy.data.objects.remove(rock)
        bpy.context.view_layer.objects.active = tree
        print(
            "refusals confirmed: a missing slot, 65 clumps, a proxy over a sphere and rising cards refused with "
            "the bake's reason; an old binary with "
            "its own first line; off leaves the sidecar; a rock keeps its own; two bakes in one file refused by name"
        )


def main():
    args = parse_arguments()
    if args.pipeline:
        os.environ["SAPPHIRE_PIPELINE"] = os.path.abspath(args.pipeline)
    pipeline = os.environ.get("SAPPHIRE_PIPELINE") or shutil.which("sapphire_pipeline")
    if not pipeline:
        raise SystemExit("give the pipeline binary: --pipeline or $SAPPHIRE_PIPELINE")
    empty_scene()
    sapphire = enable_addon(args.installed)
    out = os.path.abspath(args.out)
    with tempfile.TemporaryDirectory() as folder:
        generated = grow(pipeline, args.bench, folder)
        if bpy.ops.import_scene.gltf(filepath=generated) != {"FINISHED"}:
            raise SystemExit(f"importing {generated} didn't finish")
        meshes = [obj for obj in bpy.context.scene.objects if obj.type == "MESH"]
        if len(meshes) != 1:
            raise SystemExit(f"the tree imported as {len(meshes)} meshes, not one")
        set_panel(meshes[0])
        exported = os.path.join(out, NAME)
        os.makedirs(out, exist_ok=True)
        with open(exported + ".meta", "w", encoding="utf-8", newline="\n") as file:
            file.write(BASE_SIDECAR)
        if bpy.ops.sapphire.export(filepath=exported) != {"FINISHED"}:
            raise SystemExit("the export didn't finish")
        with open(exported, "rb") as file:
            digest = hashlib.sha256(file.read()).hexdigest()
        print(f"exported {exported}: {os.path.getsize(exported)} bytes, sha256 {digest}")
        for line in what_moved(generated, exported):
            print(f"moved: {line}")
        if args.refusals:
            confirm_refusals(sapphire, meshes[0])


if __name__ == "__main__":
    main()
