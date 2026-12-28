# SPDX-License-Identifier: MIT
# Copyright (c) 2026 nameless525
"""Run with blender --background --factory-startup --python-exit-code 1 --python tools/blender/test_addon.py"""

import contextlib
import json
import shutil
import struct
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock, patch

import bmesh
import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))

import fbx_fixtures
import pavilion_to_gltf as pavilion
import sapphire
import test_character
from sapphire import bake, check, export, foliage, mesh_data, pipeline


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


def accessors(path, name, scalar, width):
    """Each primitive's values of the attribute `name` in a packed GLB, primitives without it left out."""
    data = path.read_bytes()
    length = struct.unpack_from("<I", data, 12)[0]
    gltf = json.loads(data[20 : 20 + length])
    found = []
    for primitive in (primitive for mesh in gltf["meshes"] for primitive in mesh["primitives"]):
        if name in primitive["attributes"]:
            accessor = gltf["accessors"][primitive["attributes"][name]]
            offset = 28 + length + gltf["bufferViews"][accessor["bufferView"]].get("byteOffset", 0)
            values = np.frombuffer(data, scalar, accessor["count"] * width, offset + accessor.get("byteOffset", 0))
            found.append(values.reshape(-1, width))
    return found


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

    def test_data_color_reaches_faces_without_a_material(self):
        mesh_data.set_data_channel(self.obj.data, "WIDTH", 0.25)
        path = self.folder / "cube.glb"
        for materials, slots in (([], 1), ([bpy.data.materials.new("Skin"), None], 2)):
            self.obj.data.materials.clear()
            for material in materials:
                self.obj.data.materials.append(material)
            for polygon in self.obj.data.polygons:
                polygon.material_index = polygon.index % slots
            export.export_glb(str(path))
            widths = [colors[:, 1].tolist() for colors in accessors(path, "COLOR_0", "<u2", 4)]
            self.assertEqual(widths, [[16384] * (24 // slots)] * slots)

    def test_data_color_reaches_faces_without_a_material_in_both_exporter_layouts(self):
        from io_scene_gltf2.blender.exp.primitive_extract import PrimitiveCreator

        mesh_data.set_data_channel(self.obj.data, "WIDTH", 0.25)
        method = "_PrimitiveCreator__manage_color_attributes"
        # Slot 1 has no material: no entry before Blender 5.2.5, an empty list since.
        for used, want in (({0: "COLOR_0"}, "COLOR_0"), ({0: ["COLOR_0"], 1: []}, ["COLOR_0"])):
            state = SimpleNamespace(
                vc_infos=[dict(color="Data", alpha="Data", forced=False, gltf_name="COLOR_0")],
                material_idxs_using_vc=used,
                prim_indices={0: None, 1: None},
                blender_mesh=self.obj.data,
            )
            with patch.object(PrimitiveCreator, method, lambda self: None):
                with export.every_materials_data_color([self.obj], []):
                    getattr(PrimitiveCreator, method)(state)
            self.assertEqual(state.material_idxs_using_vc, {0: want, 1: want})

    def test_an_exporter_without_the_patched_method_warns_of_faces_without_a_material(self):
        from io_scene_gltf2.blender.exp import primitive_extract

        mesh_data.set_data_channel(self.obj.data, "WIDTH", 0.25)
        for materials, warned in (([], 1), ([None], 1), ([bpy.data.materials.new("Skin")], 0)):
            self.obj.data.materials.clear()
            for material in materials:
                self.obj.data.materials.append(material)
            warnings = []
            with patch.object(primitive_extract, "PrimitiveCreator", None):
                with export.every_materials_data_color([self.obj], warnings):
                    pass
            self.assertEqual(len(warnings), warned, materials)

    def test_export_keeps_the_active_objects_mode(self):
        rig = bpy.data.objects.new("Rig", bpy.data.armatures.new("Rig"))
        bpy.context.scene.collection.objects.link(rig)
        for obj, modes in ((self.obj, ("SCULPT", "WEIGHT_PAINT", "EDIT")), (rig, ("POSE", "EDIT"))):
            bpy.context.view_layer.objects.active = obj
            for mode in modes:
                bpy.ops.object.mode_set(mode=mode)
                export.export_glb(str(self.folder / "scene.glb"))
                kept = obj.mode
                bpy.ops.object.mode_set(mode="OBJECT")
                self.assertEqual(kept, mode)

    def test_applying_a_mirror_warns_of_outline_normals(self):
        mesh_data.set_outline_normals(self.obj)
        self.obj.modifiers.new("Halves", "MIRROR")
        self.obj.modifiers.new("Smooth", "SUBSURF")
        path = str(self.folder / "cube.glb")
        self.assertEqual(export.export_glb(path)[1], [])
        warnings = export.export_glb(path, apply_modifiers=True)[1]
        self.assertEqual(len(warnings), 1)
        self.assertIn("Cube: Halves turns the mesh but not its _OUTLINE_NORMAL", warnings[0])
        mesh_data.clear_outline_normals(self.obj.data)
        self.assertEqual(export.export_glb(path, apply_modifiers=True)[1], [])

    def test_a_modifier_without_its_target_turns_nothing(self):
        mesh_data.set_outline_normals(self.obj)
        for kind in ("CURVE", "HOOK", "LATTICE", "MESH_DEFORM", "SURFACE_DEFORM", "WARP"):
            self.obj.modifiers.new(kind, kind)
        path = str(self.folder / "cube.glb")
        self.assertEqual(export.export_glb(path, apply_modifiers=True)[1], [])
        lattice = bpy.data.objects.new("Lattice", bpy.data.lattices.new("Lattice"))
        self.obj.modifiers["LATTICE"].object = lattice
        warnings = export.export_glb(path, apply_modifiers=True)[1]
        self.assertEqual(len(warnings), 1)
        self.assertIn("Cube: LATTICE turns the mesh", warnings[0])

    def test_paths_beside_an_unsaved_blend_are_refused(self):
        self.assertEqual(bpy.data.filepath, "")
        with contextlib.chdir(self.folder):
            with self.assertRaisesRegex(ValueError, "isn't saved yet"):
                export.export_glb("//cube.glb")
            with self.assertRaisesRegex(ValueError, "isn't saved yet"):
                export.send_glb(str(self.folder / "cube.glb"), "//")
            with self.assertRaisesRegex(bake.BakeError, "isn't saved yet"):
                bake.run(bake.parse_arguments(["--out", "//masks", "--face", self.obj.name]))
            with patch.object(pipeline, "binary", return_value="pipeline"):
                with self.assertRaisesRegex(pipeline.PipelineError, "isn't saved yet"):
                    check.run(bpy.context, "//")
        self.assertEqual(list(self.folder.iterdir()), [])

    def test_a_send_goes_by_the_file_systems_folders(self):
        content = self.folder / "Content"
        (content / "props").mkdir(parents=True)
        self.assertTrue(export.inside(str(content / "props/new/cube.glb"), str(content)))
        self.assertFalse(export.inside(str(self.folder / "Contents/cube.glb"), str(content)))
        self.assertFalse(export.inside(str(self.folder / "cube.glb"), str(self.folder / "missing")))
        # A drive's letter or a folder typed in another case is the same folder where names ignore case.
        typed = self.folder / "content"
        self.assertEqual(export.inside(str(typed / "props/cube.glb"), str(content)), typed.is_dir())

    def test_frame_restoration(self):
        scene = bpy.data.scenes.new("Other")
        self.addCleanup(bpy.data.scenes.remove, scene)
        scene.frame_set(5, subframe=0.25)
        with self.assertRaisesRegex(RuntimeError, "failure"):
            with export.at_export_frame(False):
                self.assertEqual(scene.frame_current_final, 0)
                raise RuntimeError("failure")
        self.assertEqual(scene.frame_current_final, 5.25)


class FixtureTest(AddonTest):
    def test_pavilion_requires_assigned_materials(self):
        with self.assertRaisesRegex(SystemExit, "no meshes"):
            pavilion.validate_parts([], "input.fbx")
        with self.assertRaisesRegex(SystemExit, "Cube has no material slots"):
            pavilion.validate_parts([self.obj], "input.fbx")
        self.obj.data.materials.append(None)
        with self.assertRaisesRegex(SystemExit, "no material in slot 0"):
            pavilion.validate_parts([self.obj], "input.fbx")
        self.obj.data.materials[0] = bpy.data.materials.new("Boards")
        pavilion.validate_parts([self.obj], "input.fbx")

    def test_pavilion_recess_is_once_per_incident_plane(self):
        mesh = bpy.data.meshes.new("Corner")
        mesh.from_pydata(
            [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0), (0.5, 0.5, 0), (0, 0, 1)],
            [], [(0, 1, 4), (1, 2, 4), (2, 3, 4), (3, 0, 4), (0, 1, 5)],
        )
        mesh.update()
        name = pavilion.RECESS[0]
        part = bpy.data.objects.new(name, mesh)
        pavilion.recess({name: part}, [(name, index, "other", 0) for index in range(5)])
        for index in range(5):
            self.assertAlmostEqual(mesh.vertices[index].co.z, -0.004)
        for index in (0, 1, 5):
            self.assertAlmostEqual(mesh.vertices[index].co.y, 0.004)

    def test_color_patch_handles_both_exporter_layouts(self):
        from io_scene_gltf2.blender.exp.primitive_extract import PrimitiveCreator

        state = SimpleNamespace(
            vc_infos=[dict(color="Data", forced=False, gltf_name="COLOR_0")],
            material_idxs_using_vc={0: "Data", 1: ["Data", "other"]},
        )
        method = "_PrimitiveCreator__manage_color_attributes"
        with patch.object(PrimitiveCreator, method, lambda self: None, create=True):
            fbx_fixtures.keep_every_materials_vertex_colors()
            getattr(PrimitiveCreator, method)(state)
        self.assertEqual(state.material_idxs_using_vc, {0: "COLOR_0", 1: ["COLOR_0", "other"]})

    def test_blender_walk_leaves_the_bvh_slide_in_place(self):
        sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "motion"))
        import capture

        before = capture.bvh()
        fbx_fixtures.humanoid_walk()
        self.assertEqual(capture.bvh(), before)
        self.assertEqual(capture.SLIDE, 0.05)


class OutlineTest(AddonTest):
    def quads(self, *corners):
        """A mesh of quads that share no vertices."""
        mesh = bpy.data.meshes.new("Quads")
        points = [point for quad in corners for point in quad]
        mesh.from_pydata(points, [], [range(first, first + 4) for first in range(0, len(points), 4)])
        return mesh_data.welded_normals(mesh)

    def test_weld_reaches_over_a_rounding_edge(self):
        # Two walls that meet at a corner whose copies lie 0.2 µm apart, each side of a half cell.
        for x in (1.00005 - 1e-7, 1.00005 + 1e-7):
            normals = self.quads(
                [(1.00005 - 1e-7, 0, 0), (1.00005 - 1e-7, 0, 1), (0, 0, 1), (0, 0, 0)],
                [(x, 0, 0), (x, 1, 0), (x, 1, 1), (x, 0, 1)],
            )
            np.testing.assert_allclose(normals[0], normals[4], atol=1e-6)

    def test_the_weld_reaches_the_cooks_distance_at_any_scale(self):
        # Two walls that meet at a corner whose copies lie 50 µm apart in the scene, then 5 mm.
        for scale, gap, welds in ((0.01, 5e-3, True), (100.0, 5e-5, False)):
            mesh = bpy.data.meshes.new("Walls")
            walls = [(1, 0, 0), (1, 0, 1), (0, 0, 1), (0, 0, 0)]
            walls += [(1 + gap, 0, 0), (1 + gap, 1, 0), (1 + gap, 1, 1), (1 + gap, 0, 1)]
            mesh.from_pydata(walls, [], [range(4), range(4, 8)])
            obj = bpy.data.objects.new("Walls", mesh)
            bpy.context.collection.objects.link(obj)
            obj.scale = (scale,) * 3
            bpy.context.view_layer.update()
            mesh_data.set_outline_normals(obj)
            normals = mesh.attributes[mesh_data.OUTLINE_NORMAL].data
            apart = (normals[0].vector - normals[4].vector).length
            self.assertEqual(apart < 1e-6, welds, (scale, apart))

    def test_a_double_sided_sheet_keeps_each_sides_normal(self):
        front = [(0, 0, 0), (1, 0, 0), (1, 0, 1), (0, 0, 1)]
        normals = self.quads(front, front[::-1])
        np.testing.assert_allclose(normals, [[0, -1, 0]] * 4 + [[0, 1, 0]] * 4, atol=1e-6)

    def test_slivers_and_cancelled_faces_leave_the_shading_normal(self):
        # A strip 1 m by 0.5 mm, whose triangles are all slivers.
        strip = self.quads([(0, 0, 0), (1, 0, 0), (1, 0, 0.0005), (0, 0, 0.0005)])
        np.testing.assert_allclose(strip, [[0, -1, 0]] * 4, atol=1e-6)
        front = [(0, 0, 0), (1, 0, 0), (1, 0, 1), (0, 0, 1)]
        mesh = bpy.data.meshes.new("Card")
        mesh.from_pydata(front + front[::-1], [], [range(4), range(4, 8)])
        mesh.normals_split_custom_set([(0.6, 0, 0.8)] * 8)
        np.testing.assert_allclose(mesh_data.welded_normals(mesh), [[0.6, 0, 0.8]] * 8, atol=1e-3)


class PanelTest(AddonTest):
    def test_malformed_extras_can_be_removed(self):
        material = bpy.data.materials.new("Shading")
        self.obj.data.materials.append(material)
        for key, value in (("rim", 3), ("rim_regions", [[1, 2]]), ("character_shading", [1, 2])):
            material[key] = value
            panel = MagicMock()
            sapphire.materials.SAPPHIRE_PT_material.draw(panel, SimpleNamespace(material=material))
            self.assertEqual(panel.layout.operator.return_value.key, key)
            if key == "character_shading":
                with self.assertRaisesRegex(mesh_data.MeshDataError, "character_shading"):
                    mesh_data.show_hull(self.obj, 0.002)
            del material[key]
        sapphire.materials.set_extras(material, character_shading=[0, 0.5, 0.5, 3.5], rim={"width": 2})
        self.assertEqual(mesh_data.outline_width(material), 3.5)
        self.assertEqual(sapphire.materials.extras(material)["rim"], {"width": 2})

    def test_a_color_with_alpha_is_as_valid_as_the_importer_takes_it(self):
        material = bpy.data.materials.new("Skin")
        material["shade_color"] = [0.5, 0.25, 0.125, 1.0]
        self.assertEqual(sapphire.materials.extras(material), {"shade_color": [0.5, 0.25, 0.125, 1.0]})
        material["shade_color"] = [0.5, 0.25]
        with self.assertRaises(sapphire.materials.ExtrasError):
            sapphire.materials.extras(material)

    def test_hull_follows_world_normal_at_constant_world_width(self):
        mesh_data.set_outline_normals(self.obj)
        mesh_data.show_hull(self.obj, 0.002)
        normals = self.obj.data.attributes[mesh_data.OUTLINE_NORMAL].data
        self.obj.rotation_euler.z = 0.4
        for scale in ((1, 1, 1), (0.01, 0.01, 0.01), (0.5, 2.0, 0.8)):
            self.obj.scale = scale
            evaluated = self.obj.evaluated_get(bpy.context.evaluated_depsgraph_get())
            linear = evaluated.matrix_world.to_3x3()
            world = linear.inverted().transposed()
            vertices = evaluated.data.vertices
            for index, normal in enumerate(normals):
                direction = (world @ normal.vector).normalized()
                delta = linear @ (vertices[index + len(normals)].co - vertices[index].co)
                self.assertLess((delta - direction * 0.011).length, 1e-6, (scale, delta))
        test_character.build(sapphire)
        test_character.confirm_hull(sapphire)

    def test_hull_width_follows_a_material_on_the_object(self):
        self.obj.data.materials.append(bpy.data.materials.new("Mesh"))
        material = bpy.data.materials.new("Object")
        sapphire.materials.set_extras(material, character_shading=[0, 0.5, 0.5, 3.5])
        self.obj.material_slots[0].link = "OBJECT"
        self.obj.material_slots[0].material = material
        mesh_data.show_hull(self.obj, 0.002)
        widths = self.obj.data.attributes[mesh_data.HULL_WIDTH].data
        self.assertEqual({width.value for width in widths}, {3.5})

    def test_hiding_a_hull_keeps_another_objects_of_the_same_mesh(self):
        twin = self.obj.copy()
        bpy.context.scene.collection.objects.link(twin)
        for obj in (self.obj, twin):
            mesh_data.show_hull(obj, 0.002)
        mesh_data.hide_hull(self.obj)
        self.assertIn(mesh_data.HULL_WIDTH, twin.data.attributes)
        mesh_data.hide_hull(twin)
        self.assertNotIn(mesh_data.HULL_WIDTH, twin.data.attributes)

    def test_select_then_assign_repaints_only_the_matching_faces(self):
        mesh = self.obj.data
        mesh_data.assign_material_id(mesh, 3, [2])
        bpy.ops.object.mode_set(mode="EDIT")
        for mode in ("VERT", "EDGE", "FACE"):
            for action in ("SELECT", "DESELECT"):
                bpy.ops.mesh.select_mode(type=mode)
                bpy.ops.mesh.select_all(action=action)
                bpy.ops.sapphire.material_id_select(material_id=3)
                edit = bmesh.from_edit_mesh(mesh)
                self.assertEqual([face.index for face in edit.faces if face.select], [2], (mode, action))
        bpy.ops.sapphire.material_id_assign(material_id=4)
        bpy.ops.object.mode_set(mode="OBJECT")
        self.assertEqual(mesh_data.material_ids(mesh).tolist(), [0, 0, 4, 0, 0, 0])

    def test_wrong_domain_keeps_selection(self):
        mesh = self.obj.data
        mesh.attributes.new(mesh_data.MATERIAL_ID, "INT", "POINT")
        bpy.ops.object.mode_set(mode="EDIT")
        bpy.ops.mesh.select_all(action="SELECT")
        with self.assertRaisesRegex(RuntimeError, "INT on FACE"):
            bpy.ops.sapphire.material_id_select(material_id=3)
        self.assertTrue(all(face.select for face in bmesh.from_edit_mesh(mesh).faces))

    def test_check_failure_and_changing_folders_clear_old_results(self):
        settings = bpy.context.scene.sapphire
        report = {"meshes": [], "findings": []}
        with patch.object(pipeline, "binary", return_value="pipeline"), patch.object(pipeline, "check", return_value=report):
            settings.content_root = str(self.folder)
            check.run(bpy.context)
            self.assertIn("passes", settings.check_summary)
            settings.content_root = str(self.folder / "other")
            self.assertEqual(settings.check_summary, "")
            for target in ("binary", "check"):
                settings.findings.add()
                settings.measured.add()
                with patch.object(pipeline, target, side_effect=pipeline.PipelineError("missing file")):
                    with self.assertRaises(pipeline.PipelineError):
                        check.run(bpy.context)
                self.assertEqual(settings.check_summary, "Check could not run: missing file")
                self.assertFalse(settings.measured or settings.findings)
                check.run(bpy.context)
                self.assertIn("passes", settings.check_summary)

    def test_repeated_slots_have_one_toggle_and_stale_picks_remain_visible(self):
        material = bpy.data.materials.new("Leaf")
        for _ in range(2):
            self.obj.data.materials.append(material)
        foliage.toggle_slot(self.obj.sapphire_foliage, "Missing")
        panel = MagicMock()
        sapphire.ui.SAPPHIRE_PT_foliage.draw(panel, bpy.context)
        calls = panel.layout.column.return_value.grid_flow.return_value.operator.call_args_list
        self.assertEqual([call.kwargs["text"] for call in calls], [material.name, "Missing"])

    def test_a_slot_that_starts_with_dashes_reaches_the_binary_as_a_name(self):
        finished = SimpleNamespace(returncode=0, stdout="", stderr="set")
        with patch.object(pipeline, "_run", return_value=finished) as run:
            pipeline.set_foliage("binary", "tree.glb", "up", ("--Leaves", "Bark"), 1.0, 0.0)
        arguments = run.call_args.args[0]
        self.assertEqual([a for a in arguments if "Leaves" in a or "Bark" in a], ["--slot=--Leaves", "--slot=Bark"])

    def test_levels_stop_at_minimum_share(self):
        settings = self.obj.sapphire_foliage
        self.assertTrue(foliage.add_level(settings))
        settings.levels[0].cards = 0.01
        self.assertFalse(bpy.ops.sapphire.foliage_level_add.poll())
        self.assertFalse(foliage.add_level(settings))
        settings.levels[0].cards = 0.02
        self.assertTrue(bpy.ops.sapphire.foliage_level_add.poll())
        self.assertTrue(foliage.add_level(settings))
        self.assertEqual(foliage.levels(settings), ("0.02:0.5", "0.01:0.25"))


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

    def test_a_material_id_no_slot_takes_is_warned_of(self):
        self.obj.data.materials.append(bpy.data.materials.new("Skin"))
        words = ["--out", str(self.folder), "--body", self.obj.name, "--size", "16", "--ao-samples", "1", "--overwrite"]
        self.assertFalse(bake.run(bake.parse_arguments([*words, "--material-ids", "Skin=2"])))
        warnings = bake.run(bake.parse_arguments([*words, "--material-ids", "Skni=3,Skin=2"]))
        self.assertEqual(len(warnings), 1)
        self.assertIn("'Skni'", warnings[0])

    def test_the_panel_bakes_the_selected_mesh_not_another_of_its_name(self):
        library = self.folder / "library.blend"
        bpy.data.libraries.write(str(library), {self.obj})
        with bpy.data.libraries.load(str(library), link=True) as (_, linked):
            linked.objects = [self.obj.name]
        twin = linked.objects[0]
        bpy.context.scene.collection.objects.link(twin)
        self.addCleanup(bpy.data.libraries.remove, twin.library)
        self.assertEqual(twin.name, self.obj.name)
        for picked in (self.obj, twin):
            bpy.ops.object.select_all(action="DESELECT")
            picked.select_set(True)
            bpy.context.view_layer.objects.active = picked
            for operator in (bpy.ops.sapphire.bake_face_masks, bpy.ops.sapphire.bake_body_masks):
                with patch.object(bake, "bake", side_effect=bake.BakeError("seen")) as cycles:
                    with self.assertRaisesRegex(RuntimeError, "seen"):
                        operator(out=str(self.folder / "masks"), size=16)
                self.assertEqual(cycles.call_args.args[1], picked)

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

    def rig(self):
        """A rig of one bone, Head, and the function that turns it."""
        rig = bpy.data.objects.new("Rig", bpy.data.armatures.new("Rig"))
        bpy.context.scene.collection.objects.link(rig)
        bpy.context.view_layer.objects.active = rig
        bpy.ops.object.mode_set(mode="EDIT")
        rig.data.edit_bones.new("Head").tail = (0.0, 0.0, 1.0)
        bpy.ops.object.mode_set(mode="OBJECT")

        def turn():
            rig.pose.bones["Head"].rotation_mode = "XYZ"
            rig.pose.bones["Head"].rotation_euler.y = 1.5
            bpy.context.view_layer.update()

        return rig, turn

    def test_a_mesh_parented_to_a_bone_bakes_at_rest(self):
        rig, turn = self.rig()
        self.obj.parent, self.obj.parent_type, self.obj.parent_bone = rig, "BONE", "Head"
        self.face()
        rest = self.files()
        turn()
        self.face("--overwrite")
        self.assertEqual(self.files(), rest)
        # Blender stops updating a hidden object, so its own matrix stays the posed one.
        turn()
        self.obj.hide_viewport = True
        self.face("--overwrite")
        self.assertEqual(self.files(), rest)
        self.assertEqual(rig.data.pose_position, "POSE")

    def test_a_mesh_constrained_to_a_bone_bakes_at_rest(self):
        rig, turn = self.rig()
        follow = self.obj.constraints.new("COPY_ROTATION")
        follow.target, follow.subtarget = rig, "Head"
        self.face()
        rest = self.files()
        turn()
        self.face("--overwrite")
        self.assertEqual(self.files(), rest)
        self.assertEqual(rig.data.pose_position, "POSE")

    def test_the_scenes_look_leaves_the_masks_alone(self):
        self.face()
        plain = self.files()
        cycles, layer = bpy.context.scene.cycles, bpy.context.view_layer
        for owner, name, value in (
            (cycles, "film_exposure", 0.25), (layer, "material_override", bpy.data.materials.new("Clay"))
        ):
            self.addCleanup(setattr, owner, name, getattr(owner, name))
            setattr(owner, name, value)
            self.face("--overwrite")
            self.assertEqual(self.files(), plain, name)
            self.assertEqual(getattr(owner, name), value)

    def test_bakes_with_the_scene_set_to_selected_to_active(self):
        settings = bpy.context.scene.render.bake
        self.addCleanup(setattr, settings, "use_selected_to_active", settings.use_selected_to_active)
        settings.use_selected_to_active = True
        self.face()
        self.assertTrue(settings.use_selected_to_active)

    def test_panel_bakes_names_that_start_with_a_dash(self):
        self.obj.name = self.obj.data.uv_layers[0].name = "-Head"
        self.obj.select_set(True)
        options = {"out": str(self.folder), "size": 16, "uv_map": "-Head", "overwrite": True}
        self.assertEqual(bpy.ops.sapphire.bake_face_masks(horizontal="0,90", **options), {"FINISHED"})
        self.assertEqual(bpy.ops.sapphire.bake_body_masks(ao_samples=1, **options), {"FINISHED"})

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
