# SPDX-License-Identifier: MIT
# Copyright (c) 2026 nameless525
"""The foliage bake's settings (M6 G9): what the cook does to a tree, a bush or grass (M1 W6), set per object
in the Foliage panel and written into the exported file's sidecar on every export, through the pipeline's
`set-foliage`, which checks them as the bake does and keeps every other byte of the sidecar. The add-on
writes no RON itself.

- The normals' volume: Sphere, Clumps or Hull with a count of clumps (1 to 64), or Up.
- The slots: the material slots whose normals transfer, picked from the object's materials. None picked:
  every slot.
- Blend (0 to 1) and Canopy from (0 to 1), as the sidecar's `blend` and `canopy_from`.
- A tree's levels (M6 G2c, for G3's bake): up to three after LOD0, finest first, each the share of LOD0's
  cards it keeps and of its wood's triangles it aims for (`--level <cards>:<wood>`); and its canopy proxy
  (`--proxy`), which needs Clumps or Hull. The bake works out each level's error. None, and off: the sidecar's
  levels and proxy stay as they are (`set-foliage` reads them as unset), so a sidecar edited by hand keeps its
  own.

A file's sidecar holds one foliage bake, so an export takes it from the meshes it writes: none with the
panel on, and the sidecar is left as it is (a rock exported beside a tree keeps its own); one setting among
them, and that one is written; meshes in one file with different settings, and the export is refused before
it writes anything, naming them. There is no preview of the bake: its clumps are a k-means over the exported
cards, welded as the cook welds them, which only the cook computes; cook the export to see them."""

import struct

import bpy
from bpy.props import IntProperty, StringProperty

from . import pipeline
from .settings import MAX_LEVELS

# The panel's volumes as `set-foliage --normals` takes them; Clumps and Hull add their count.
NORMALS = {"SPHERE": "sphere", "CLUMPS": "clumps", "HULL": "hull", "UP": "up"}


class FoliageMismatch(ValueError):
    """Meshes exported to one file set different foliage bakes."""


def counted(normals):
    """Whether the volume `normals` (a panel value) takes a count of clumps."""
    return normals in ("CLUMPS", "HULL")


def normals_argument(settings):
    """An object's volume as `set-foliage --normals` takes it: `sphere`, `up`, `clumps:<N>` or `hull:<N>`."""
    volume = NORMALS[settings.normals]
    return f"{volume}:{settings.count}" if counted(settings.normals) else volume


def slots(settings):
    """The picked slots' names, sorted: the order they were picked in isn't part of the bake."""
    return sorted(slot.name for slot in settings.slots)


def toggle_slot(settings, name):
    """Picks the slot `name`, or unpicks it if it was picked."""
    for index, slot in enumerate(settings.slots):
        if slot.name == name:
            settings.slots.remove(index)
            return
    settings.slots.add().name = name


def _share(value):
    """A panel's share (a 32-bit float) in the fewest digits that read back as it: 0.3, not
    0.30000001192092896."""
    exact = struct.pack("<f", value)
    texts = (f"{value:.{places}g}" for places in range(1, 10))
    return next(text for text in texts if struct.pack("<f", float(text)) == exact)


def levels(settings):
    """An object's levels as `set-foliage --level` takes them, finest first: `<cards>:<wood>` each."""
    return tuple(f"{_share(level.cards)}:{_share(level.wood)}" for level in settings.levels)


def can_add_level(settings):
    """A new level must keep strictly fewer cards even after Blender clamps its share."""
    return len(settings.levels) < MAX_LEVELS and (not settings.levels or settings.levels[-1].cards > 0.01)


def add_level(settings):
    """Adds a level after the last, half its cards and wood (half LOD0's for the first); False past
    MAX_LEVELS or at the minimum share."""
    if not can_add_level(settings):
        return False
    last = settings.levels[-1] if len(settings.levels) else None
    level = settings.levels.add()
    level.cards = last.cards / 2 if last else 0.5
    level.wood = last.wood / 2 if last else 0.5
    return True


def bake(settings):
    """An object's foliage settings as `set-foliage` takes them, a tuple that compares equal for equal
    settings: (normals, slots, blend, canopy_from, levels, proxy); None with its panel off."""
    if not settings.enabled:
        return None
    return (
        normals_argument(settings),
        tuple(slots(settings)),
        settings.blend,
        settings.canopy_from,
        levels(settings),
        settings.proxy,
    )


def counts(obj):
    """Whether `obj`'s panel counts towards its file's bake: a mesh's does. Curves, surfaces and text, which
    the exporter also writes as meshes, have no panel and give no foliage."""
    return obj.type == "MESH"


def for_export(objects):
    """The foliage bake a file holding `objects` gets: None if no mesh among them has its panel on, else the
    one setting they share (as `bake` gives it). Raises `FoliageMismatch`, naming them, if they set different ones."""
    found = {}
    for obj in objects:
        if counts(obj):
            setting = bake(obj.sapphire_foliage)
            if setting is not None:
                found.setdefault(setting, []).append(obj.name)
    if len(found) > 1:
        named = "; ".join(f"{', '.join(names)}: {_said(setting)}" for setting, names in found.items())
        raise FoliageMismatch(
            f"the meshes in one file set different foliage bakes ({named}); set them alike or export them apart"
        )
    return next(iter(found), None)


def _said(setting):
    normals, picked, blend, canopy_from, kept, proxy = setting
    said = f"{normals}, slots {', '.join(picked) or 'all'}, blend {blend:g}, canopy from {canopy_from:g}"
    if kept:
        said += f", levels {' '.join(kept)}"
    return said + (", a proxy" if proxy else "")


def write(context, source, setting):
    """Writes `setting` (as `for_export` gives it) into the sidecar of the exported `source`; returns what the
    pipeline said it did. Raises `pipeline.PipelineError` with the bake's words if it refuses them."""
    normals, picked, blend, canopy_from, kept, proxy = setting
    return pipeline.set_foliage(
        pipeline.binary(context), source, normals, picked, blend, canopy_from, levels=kept, proxy=proxy
    )


class SAPPHIRE_OT_foliage_slot(bpy.types.Operator):
    """Pick this material slot for the active object's foliage bake, or unpick it"""

    bl_idname = "sapphire.foliage_slot"
    bl_label = "Foliage Slot"
    bl_options = {"REGISTER", "UNDO"}

    slot: StringProperty(name="Slot", description="The material slot's name")

    @classmethod
    def poll(cls, context):
        return context.active_object is not None

    def execute(self, context):
        toggle_slot(context.active_object.sapphire_foliage, self.slot)
        return {"FINISHED"}


class SAPPHIRE_OT_foliage_level_add(bpy.types.Operator):
    """Add a level after the active object's last: half its cards and wood"""

    bl_idname = "sapphire.foliage_level_add"
    bl_label = "Add Level"
    bl_options = {"REGISTER", "UNDO"}

    @classmethod
    def poll(cls, context):
        obj = context.active_object
        if obj is None or not can_add_level(obj.sapphire_foliage):
            cls.poll_message_set(f"At most {MAX_LEVELS} levels, each with fewer cards, down to 0.01")
            return False
        return True

    def execute(self, context):
        return {"FINISHED"} if add_level(context.active_object.sapphire_foliage) else {"CANCELLED"}


class SAPPHIRE_OT_foliage_level_remove(bpy.types.Operator):
    """Remove this level from the active object's foliage bake"""

    bl_idname = "sapphire.foliage_level_remove"
    bl_label = "Remove Level"
    bl_options = {"REGISTER", "UNDO"}

    index: IntProperty(name="Level", description="The level's place, 0 the finest after LOD0")

    @classmethod
    def poll(cls, context):
        return context.active_object is not None

    def execute(self, context):
        settings = context.active_object.sapphire_foliage
        if not 0 <= self.index < len(settings.levels):
            return {"CANCELLED"}
        settings.levels.remove(self.index)
        return {"FINISHED"}


CLASSES = (SAPPHIRE_OT_foliage_slot, SAPPHIRE_OT_foliage_level_add, SAPPHIRE_OT_foliage_level_remove)

register, unregister = bpy.utils.register_classes_factory(CLASSES)
