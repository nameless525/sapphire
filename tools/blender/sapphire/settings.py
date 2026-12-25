# SPDX-License-Identifier: MIT
# Copyright (c) 2026 nameless525
"""The add-on's settings: the pipeline binary (a preference), and each scene's export path, content
tree, outline normal source, hull preview and last check (`Scene.sapphire`), and each object's foliage
bake (`Object.sapphire_foliage`).

Both are registered properties, which Blender 5.2's glTF exporter would write into the scene's and the
objects' extras with the rest of their custom properties, local paths included: `register` adds their
names to the exporter's list of properties it never writes."""

import bpy
from bpy.props import (
    BoolProperty,
    CollectionProperty,
    EnumProperty,
    FloatProperty,
    IntProperty,
    PointerProperty,
    StringProperty,
)

# The names of the scene's settings and of each object's foliage settings, which the glTF exporter must
# not write.
SCENE_SETTINGS = "sapphire"
OBJECT_FOLIAGE = "sapphire_foliage"
# The most clumps the foliage bake fits: the pipeline's `bake::foliage::MAX_CLUMPS`, which its test
# `tests/blender_tree.rs` holds this equal to.
MAX_CLUMPS = 64
# The foliage bake's volumes (`NormalTransfer`), as the pipeline's `set-foliage --normals` names them.
FOLIAGE_NORMALS = (
    ("SPHERE", "Sphere", "Radial normals from one ellipsoid around the slots' vertices"),
    ("CLUMPS", "Clumps", "Radial normals from a sphere per clump of cards: a painted cloud of blobs"),
    ("HULL", "Hull", "The gradient of a smooth field over the clumps: one soft volume"),
    ("UP", "Up", "Straight up: grass and ground cover light like the ground they stand on"),
)


class SapphirePreferences(bpy.types.AddonPreferences):
    bl_idname = __package__

    pipeline: StringProperty(
        name="Pipeline",
        description=(
            "The sapphire_pipeline binary Check and the face sheet run (cargo build -p sapphire_pipeline "
            "--profile tools writes it to target/tools/). Empty: $SAPPHIRE_PIPELINE, then the PATH"
        ),
        subtype="FILE_PATH",
        default="",
    )

    def draw(self, _context):
        self.layout.prop(self, "pipeline")


class SapphireFinding(bpy.types.PropertyGroup):
    """One finding of the last check, as `sapphire_pipeline check --json` reports it."""

    source: StringProperty()
    rule: StringProperty()
    severity: StringProperty()
    cook: StringProperty()
    message: StringProperty()
    waived: StringProperty(description="The waiver's reason, if the source's sidecar waives the rule")


class SapphireMeasured(bpy.types.PropertyGroup):
    """One role mesh on one cook, with its row, as the last check measured it."""

    source: StringProperty()
    role: StringProperty()
    cook: StringProperty()
    triangles: IntProperty()
    joints: IntProperty()
    slots: IntProperty()
    map: IntProperty()
    triangles_limit: IntProperty()
    joints_limit: IntProperty()
    slots_limit: IntProperty()
    map_limit: IntProperty()


class SapphireFoliageSlot(bpy.types.PropertyGroup):
    """A material slot whose normals the foliage bake transfers (its `name`)."""


# The most levels the foliage bake builds after LOD0: the pipeline's `bake::foliage::MAX_LEVELS`, which its
# test `tests/blender_tree.rs` holds this equal to.
MAX_LEVELS = 3


class SapphireFoliageLevel(bpy.types.PropertyGroup):
    """A tree's level after LOD0 (M6 G3): the shares of LOD0's cards it keeps and of its wood it aims for."""

    cards: FloatProperty(
        name="Cards",
        description=(
            "The share of LOD0's leaf cards the level keeps, clump by clump, each kept card grown so the crown "
            "keeps its coverage: below the level before's"
        ),
        min=0.01,
        max=0.99,
        default=0.5,
    )
    wood: FloatProperty(
        name="Wood",
        description=(
            "The share of LOD0's trunk and branch triangles the simplifier aims for: at most the level before's"
        ),
        min=0.01,
        max=1.0,
        default=0.5,
    )


class SapphireFoliage(bpy.types.PropertyGroup):
    """An object's foliage bake (`foliage.py`), which each export writes into its file's sidecar."""

    enabled: BoolProperty(
        name="Foliage",
        description=(
            "Set this mesh's foliage bake in its exported file's sidecar on every export (sapphire_pipeline "
            "set-foliage). Off: this mesh adds none, and a file with none leaves its sidecar as it is"
        ),
    )
    normals: EnumProperty(
        name="Normals", description="The volume the slots' normals come from", items=FOLIAGE_NORMALS, default="SPHERE"
    )
    count: IntProperty(
        name="Clumps", description="How many clumps the cards are gathered into", min=1, max=MAX_CLUMPS, default=6
    )
    slots: CollectionProperty(
        type=SapphireFoliageSlot,
        name="Slots",
        description="The material slots whose normals transfer: leaf cards, canopies, blades. None: every slot",
    )
    blend: FloatProperty(
        name="Blend",
        description="How much of the volume's normal replaces each card's own: 0.8 keeps a little of each card's facing",
        min=0.0,
        max=1.0,
        default=0.8,
    )
    canopy_from: FloatProperty(
        name="Canopy from",
        description=(
            "Pieces of the slots whose lowest point is below this share of the height are wood (a trunk in the "
            "leaves' material): they keep their normals and never flutter. 0: every piece is foliage"
        ),
        min=0.0,
        max=1.0,
        default=0.0,
    )
    levels: CollectionProperty(
        type=SapphireFoliageLevel,
        name="Levels",
        description=(
            "A tree's levels after LOD0, finest first (M6 G3): its cards thinned and grown, its wood simplified. "
            "None: the sidecar's levels stay as they are"
        ),
    )
    proxy: BoolProperty(
        name="Canopy proxy",
        description=(
            "Bake a closed hull a clump that casts the crown's shadow in the leaves' place (M6 G3): needs Clumps "
            "or Hull. Off: the sidecar's proxy stays as it is"
        ),
    )


def absolute(path):
    """`path` with Blender's `//` read as the .blend's folder. An unsaved file has none, and Blender would
    read it as whatever folder the program was started in, so it is refused."""
    if path.startswith("//") and not bpy.data.filepath:
        raise ValueError(f"{path} is relative to the .blend, which isn't saved yet: save it, or choose a full path")
    return bpy.path.abspath(path)


def clear_check(settings, _context):
    """A report belongs to the tree that was checked."""
    settings.measured.clear()
    settings.findings.clear()
    settings.check_summary = ""


class SapphireSettings(bpy.types.PropertyGroup):
    export_path: StringProperty(
        name="File",
        description="The .glb the export writes, inside the content tree with its .meta sidecar",
        subtype="FILE_PATH",
        default="",
        update=clear_check,
    )
    selected_only: BoolProperty(name="Selected only", description="Export the selected objects alone")
    animations: BoolProperty(
        name="Animations",
        description="Export the scene's actions as glTF animations (the mesh's clips); off, the rest pose alone",
    )
    images: BoolProperty(
        name="Images",
        description=(
            "Embed the materials' images. Off by default: the engine binds a character's maps through "
            "material documents, so embedded images only grow the file"
        ),
    )
    apply_modifiers: BoolProperty(
        name="Apply modifiers",
        description=(
            "Apply modifiers other than the armature (Blender's exporter then drops shape keys); the hull "
            "preview is never exported"
        ),
    )
    content_root: StringProperty(
        name="Content",
        description=(
            "The content tree: where Send exports to, and what Check reads (default for Check: the exported "
            "file's folder)"
        ),
        subtype="DIR_PATH",
        default="",
        update=clear_check,
    )
    material_id: IntProperty(name="ID", description="The material ID to paint", min=0, max=7, default=0)
    ambient_occlusion: FloatProperty(
        name="AO", description="Ambient occlusion (R): 1 unoccluded", min=0.0, max=1.0, default=1.0
    )
    outline_width: FloatProperty(
        name="Width", description="Outline width scale (G): 0 hides the line", min=0.0, max=1.0, default=1.0
    )
    outline_z_offset: FloatProperty(
        name="Z offset", description="Outline Z offset scale (B)", min=0.0, max=1.0, default=0.0
    )
    outline_source: PointerProperty(
        name="Source",
        description="Transfer outline normals from this mesh's smooth normals (empty: the mesh's own, welded)",
        type=bpy.types.Object,
        poll=lambda _self, obj: obj.type == "MESH",
    )
    hull_pixel: FloatProperty(
        name="Pixel",
        description=(
            "Meters a pixel of outline width spans in the preview: at the outline curve's mid distance (3 m), "
            "a 1080-row frame spans about 2.5 m, 2.3 mm a row"
        ),
        min=0.0,
        default=0.0023,
        precision=5,
        unit="LENGTH",
    )
    findings: CollectionProperty(type=SapphireFinding)
    measured: CollectionProperty(type=SapphireMeasured)
    check_summary: StringProperty(name="Last check")


CLASSES = (
    SapphirePreferences,
    SapphireFinding,
    SapphireMeasured,
    SapphireFoliageSlot,
    SapphireFoliageLevel,
    SapphireFoliage,
    SapphireSettings,
)


def preferences(context):
    """The add-on's preferences, or None when it was imported rather than enabled (a headless script)."""
    addon = context.preferences.addons.get(__package__)
    return addon.preferences if addon is not None else None


def _extras_black_list():
    from io_scene_gltf2.blender.com import extras

    return extras.BLACK_LIST


def register():
    for cls in CLASSES:
        bpy.utils.register_class(cls)
    bpy.types.Scene.sapphire = PointerProperty(type=SapphireSettings)
    bpy.types.Object.sapphire_foliage = PointerProperty(type=SapphireFoliage)
    black_list = _extras_black_list()
    for name in (SCENE_SETTINGS, OBJECT_FOLIAGE):
        if name not in black_list:
            black_list.append(name)


def unregister():
    black_list = _extras_black_list()
    for name in (SCENE_SETTINGS, OBJECT_FOLIAGE):
        if name in black_list:
            black_list.remove(name)
    del bpy.types.Object.sapphire_foliage
    del bpy.types.Scene.sapphire
    for cls in reversed(CLASSES):
        bpy.utils.unregister_class(cls)
