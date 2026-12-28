"""An export may differ from the committed file in a float's last bits, and in nothing else."""

import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

import same_glb


def glb(
    path,
    *,
    position=(0.0, 0.5, 100.0),
    indices=(0, 1),
    material=1.0,
    sparse=((1, 0.25),),
    rotation=(0.0, 0.6, 0.8, 0.0),
    node=(),
    **extra,
):
    """A file with a position, two indices, a material ID and a sparse accessor."""
    parts = [
        struct.pack("<3f", *position),
        struct.pack("<2I", *indices),
        struct.pack("<f", material),
        struct.pack(f"<{len(sparse)}I", *(index for index, _ in sparse)),
        struct.pack(f"<{len(sparse)}f", *(value for _, value in sparse)),
    ]
    views, at = [], 0
    for part in parts:
        views.append({"buffer": 0, "byteOffset": at, "byteLength": len(part)})
        at += len(part)
    document = {
        "nodes": [{"name": "Body", "rotation": list(rotation), **dict(node)}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "_MATERIAL_ID": 2}, "indices": 1}]}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 1, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5125, "count": 2, "type": "SCALAR"},
            {"bufferView": 2, "componentType": 5126, "count": 1, "type": "SCALAR"},
            {
                "componentType": 5126,
                "count": 3,
                "type": "SCALAR",
                "sparse": {
                    "count": len(sparse),
                    "indices": {"bufferView": 3, "componentType": 5125},
                    "values": {"bufferView": 4},
                },
            },
        ],
        "bufferViews": views,
        "buffers": [{"byteLength": at}],
        **extra,
    }
    text = json.dumps(document).encode()
    text += b" " * (-len(text) % 4)
    data = struct.pack("<II", len(text), 0x4E4F534A) + text + struct.pack("<II", at, 0x004E4942) + b"".join(parts)
    path.write_bytes(struct.pack("<4sII", b"glTF", 2, 12 + len(data)) + data)
    return path


class SameGlbTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.committed = glb(self.folder / "committed.glb")

    def found(self, **changes):
        return same_glb.compare(self.committed, glb(self.folder / "export.glb", **changes))

    def test_a_rounding_apart_is_the_same(self):
        self.assertEqual(self.found(), [])
        # Beside a 100, a near-zero value may be 2.4e-5 off, as a bind matrix's was.
        self.assertEqual(self.found(position=(2.4e-5, 0.5000119, 99.99999)), [])
        # A rotation's negative, and a sparse accessor that also names a value of nearly nothing.
        self.assertEqual(self.found(rotation=(1e-8, -0.6, -0.8, 0.0)), [])
        self.assertEqual(self.found(sparse=((1, 0.25), (2, -7e-9))), [])

    def test_a_real_change_is_found(self):
        for changes in (
            {"position": (0.0, 0.5002, 100.0)},
            {"position": (float("nan"), 0.5, 100.0)},
            {"indices": (0, 2)},
            {"indices": (0, 3_000_000)},
            {"material": 1.0000005},
            {"sparse": ((2, 0.25),)},
            {"sparse": ((1, 0.250003),)},
            {"rotation": (0.0, 0.6, -0.8, 0.0)},
            {"node": {"name": "Head"}},
            {"node": {"mesh": 0}},
            {"skins": []},
            {"nodes": []},
            {"meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}]},
        ):
            with self.subTest(changes):
                self.assertTrue(self.found(**changes))

    def test_what_it_cannot_compare_stops_it(self):
        with self.assertRaises(SystemExit):
            self.found(images=[{"bufferView": 0}])

    def test_the_command_fails_on_a_difference(self):
        for changes, status in (({}, 0), ({"material": 2.0}, 1)):
            export = glb(self.folder / "export.glb", **changes)
            run = subprocess.run([sys.executable, same_glb.__file__, self.committed, export], capture_output=True)
            self.assertEqual(run.returncode, status, run)


if __name__ == "__main__":
    unittest.main()
