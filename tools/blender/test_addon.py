# SPDX-License-Identifier: MIT
# Copyright (c) 2026 nameless525
"""Run with blender --background --factory-startup --python-exit-code 1 --python tools/blender/test_addon.py"""

import json
import shutil
import struct
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))

import sapphire
import test_character
from sapphire import bake, export, mesh_data


class AddonTest(unittest.TestCase):
    def setUp(self):
        self.folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        test_character.empty_scene()
        bpy.ops.mesh.primitive_cube_add()
        self.obj = bpy.context.object

    def tearDown(self):
        if bpy.context.mode == "EDIT_MESH":
            bpy.ops.object.mode_set(mode="OBJECT")


def normals(path):
    """The fixture's packed GLB normal streams. Entering edit mode can reorder the attributes."""
    data = path.read_bytes()
    length = struct.unpack_from("<I", data, 12)[0]
    gltf = json.loads(data[20 : 20 + length])
    streams = []
    for mesh in gltf["meshes"]:
        for primitive in mesh["primitives"]:
            for name in ("NORMAL", mesh_data.OUTLINE_NORMAL):
                if name in primitive["attributes"]:
                    accessor = gltf["accessors"][primitive["attributes"][name]]
                    view = gltf["bufferViews"][accessor["bufferView"]]
                    offset = 28 + length + view.get("byteOffset", 0) + accessor.get("byteOffset", 0)
                    streams.append((name, data[offset : offset + 12 * accessor["count"]]))
    return streams


class ExportTest(AddonTest):
    def test_mirrored_skin_without_outlines(self):
        test_character.build(sapphire)
        body = bpy.data.objects["Body"]
        path = self.folder / "skin.glb"
        export.export_glb(str(path))
        before = normals(path)
        self.assertIn(mesh_data.OUTLINE_NORMAL, dict(before))
        bpy.context.view_layer.objects.active = body
        body.select_set(True)
        bpy.ops.object.mode_set(mode="EDIT")
        export.export_glb(str(path))
        self.assertEqual(bpy.context.mode, "EDIT_MESH")
        self.assertEqual(before, normals(path))
        bpy.ops.object.mode_set(mode="OBJECT")
        mesh_data.clear_outline_normals(body.data)
        export.export_glb(str(path))
        before = path.read_bytes()
        body.scale.x *= -1
        with self.assertRaisesRegex(mesh_data.MeshDataError, "Body is skinned and mirrored"):
            export.export_glb(str(path))
        self.assertEqual(before, path.read_bytes())

    def test_edit_mode_send_matches_export_and_restores_edits_on_failure(self):
        mesh_data.set_outline_normals(self.obj)
        bpy.ops.mesh.primitive_cube_add(location=(3, 0, 0))
        other = bpy.context.object
        self.obj.select_set(True)
        before = [tuple(v.vector) for v in self.obj.data.attributes[mesh_data.OUTLINE_NORMAL].data]
        path = self.folder / "cube.glb"
        bpy.ops.object.mode_set(mode="EDIT")
        bpy.ops.transform.translate(value=(0.0, 0.1, 0.0))
        export.send_glb(str(path), str(self.folder))
        self.assertEqual(set(bpy.context.objects_in_mode), {self.obj, other})
        # A failure during publication must leave the mesh ready for further edits too.
        blocked = self.folder / "blocked.glb"
        blocked.mkdir()
        with self.assertRaises(OSError):
            export.export_glb(str(blocked))
        self.assertEqual(set(bpy.context.objects_in_mode), {self.obj, other})
        self.assertEqual(bpy.context.active_object, other)
        bpy.ops.object.mode_set(mode="OBJECT")
        self.assertEqual(before, [tuple(v.vector) for v in self.obj.data.attributes[mesh_data.OUTLINE_NORMAL].data])
        control = self.folder / "control.glb"
        export.export_glb(str(control))
        self.assertEqual(path.read_bytes(), control.read_bytes())
        self.assertEqual(list(self.folder.glob("*.writing.glb")), [])

    def test_frame_restoration(self):
        scene = bpy.data.scenes.new("Other")
        self.addCleanup(bpy.data.scenes.remove, scene)
        scene.frame_set(5, subframe=0.25)
        with self.assertRaisesRegex(RuntimeError, "failure"):
            with export.at_export_frame(False):
                self.assertEqual(scene.frame_current_final, 0)
                raise RuntimeError("failure")
        self.assertEqual(scene.frame_current_final, 5.25)


class BakeTest(AddonTest):
    def face(self, *options):
        args = ["--out", str(self.folder), "--face", self.obj.name, "--size", "16", "--horizontal", "0,90"]
        bake.run(bake.parse_arguments([*args, *options]))

    def files(self):
        return {p.relative_to(self.folder): p.read_bytes() for p in self.folder.rglob("*") if p.is_file()}

    def test_only_a_successful_overwrite_retires_the_previous_documents_masks(self):
        masks = self.folder / "masks"
        masks.mkdir()
        for name in ("h_030.00.png", "h_reference.png"):
            (masks / name).write_bytes(b"paint")
        painted = self.files()
        with self.assertRaisesRegex(bake.BakeError, "parallel"):
            self.face("--up", "0,-1,0")
        self.assertEqual(self.files(), painted)
        self.face("--horizontal", "0,60,90")
        before = self.files()
        self.assertTrue(painted.items() <= before.items())
        with self.assertRaisesRegex(bake.BakeError, "overwrite"):
            self.face()
        for invalid in (["--up", "0,-1,0"], ["--body", self.obj.name, "--material-ids", "Coat=8"]):
            with self.assertRaises(bake.BakeError):
                self.face("--overwrite", *invalid)
        with patch.object(bake, "bake_body", side_effect=bake.BakeError("late body failure")):
            with self.assertRaisesRegex(bake.BakeError, "late body failure"):
                self.face("--overwrite", "--body", self.obj.name)
        self.assertEqual(self.files(), before)
        mesh_data.show_hull(self.obj, 0.1)
        modifier = mesh_data.hull_modifier(self.obj)
        modifier.show_render = True
        bpy.ops.object.mode_set(mode="EDIT")
        self.face("--overwrite")
        self.assertTrue(modifier.show_render)
        self.assertEqual(bpy.context.mode, "EDIT_MESH")
        after = self.files()
        self.assertEqual(before.keys() - after.keys(), {Path("masks/h_060.00.png")})
        for path in after:
            if path.name != "face.facesdf.ron":
                self.assertEqual(before[path], after[path], path)

    def test_replacement_failure_restores_earlier_files(self):
        stage = self.folder / ".stage"
        stage.mkdir()
        (self.folder / "old").write_bytes(b"paint")
        (stage / "old").write_bytes(b"new")
        (stage / "created").write_bytes(b"new")
        with self.assertRaises(OSError):
            bake.publish(stage, self.folder, [Path("old"), Path("created"), Path("missing")], set(), True)
        self.assertEqual((self.folder / "old").read_bytes(), b"paint")
        self.assertFalse((self.folder / "created").exists())

    def test_invalid_options_stop_before_cycles(self):
        with patch.object(bake, "bake") as cycles:
            for flag, value in [
                ("--horizontal", "0:90:0"), ("--forward", "bad,1,0"), ("--forward", "0,-inf,0"),
                ("--horizontal", "0,0.001"), ("--horizontal", "0,nan,90"), ("--out", ""),
            ]:
                with self.assertRaises(bake.BakeError, msg=value):
                    self.face(flag, value)
            for flag in ([], ["--overwrite"]):
                with self.assertRaisesRegex(bake.BakeError, "Left Sleeve and Left_Sleeve"):
                    self.face(*flag, "--body", "Left Sleeve", "--body", "Left_Sleeve")
            cycles.assert_not_called()
        self.assertEqual(self.files(), {})

    def test_sheet_is_per_document(self):
        self.face()
        outputs = []

        def draw(_binary, _document, output, _angles):
            shutil.copyfile(self.folder / "masks/h_000.00.png", output)
            outputs.append(output)

        with (
            patch.object(tempfile, "gettempdir", return_value=str(self.folder)),
            patch.object(bake.pipeline, "binary", return_value="pipeline"),
            patch.object(bake.pipeline, "face_sheet", draw),
        ):
            for folder in ("one", "two", "one"):
                bpy.ops.sapphire.face_sheet(document=str(self.folder / folder / "face.facesdf.ron"))
        self.assertNotEqual(outputs[0], outputs[1])
        self.assertEqual(outputs[0], outputs[2])

    def test_negative_axes_and_worldless_body(self):
        for axis in ("up", "forward"):
            result = bpy.ops.sapphire.bake_face_masks(
                out=str(self.folder), size=16, horizontal="0,90", overwrite=True, **{axis: "-1,0,0"}
            )
            self.assertEqual(result, {"FINISHED"})
        scene = bpy.context.scene
        self.addCleanup(setattr, scene, "world", scene.world)
        scene.world = None
        actual = bake.bake
        distances = []

        def record(*args, **kwargs):
            if args[5] == "AO":
                distances.append(scene.world.light_settings.distance)
            return actual(*args, **kwargs)

        with patch.object(bake, "bake", record):
            self.face("--overwrite", "--body", self.obj.name, "--ao-distance", "0.5", "--ao-samples", "1")
        self.assertIsNone(scene.world)
        self.assertEqual(distances, [0.5])


if __name__ == "__main__":
    sapphire.register()
    if not unittest.main(argv=[__file__], exit=False).result.wasSuccessful():
        sys.exit(1)
