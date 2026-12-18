# SPDX-License-Identifier: MIT
# Copyright (c) 2026 nameless525
"""Run with blender --background --factory-startup --python-exit-code 1 --python tools/blender/test_addon.py"""

import json
import struct
import sys
import tempfile
import unittest
from pathlib import Path

import bpy

sys.path.insert(0, str(Path(__file__).resolve().parent))

import sapphire
import test_character
from sapphire import export, mesh_data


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


if __name__ == "__main__":
    sapphire.register()
    if not unittest.main(argv=[__file__], exit=False).result.wasSuccessful():
        sys.exit(1)
