"""Side variants (M6 A8): every clip a combat row plays from a side is as long as the row's own clip and moves
its root the same, since the simulation's move times and moves the body whichever plays.

`python3 -B -m unittest discover -s tools/motion -p 'test_*.py'`. Reads the shipped graphs and key poses.
"""
import pathlib
import re
import unittest

CONTENT = pathlib.Path(__file__).resolve().parents[2] / 'content'
CLIP = re.compile(r'\(\s*name: "([^"]+)",\s*source: "([0-9a-f-]+)"')
ROW = re.compile(r'move: "([^"]+)",\s*clip: "([^"]+)",(?:[^()]|\([^()]*\))*?variants: \[([^\]]*)\]')
VARIANT = re.compile(r'from: (\w+), clip: "([^"]+)"')
ID = re.compile(r'id: "([0-9a-f-]+)"')
TICKS = re.compile(r'ticks: (\d+)')
ROOT = re.compile(r'root: \(([^)]*)\)')


def key_poses():
    """Each key-pose document's path, by its sidecar's ID."""
    found = {}
    for meta in CONTENT.rglob('*.keypose.ron.meta'):
        found[ID.search(meta.read_text())[1]] = meta.with_suffix('')
    return found


def timing(path):
    """A key-pose document's length in ticks and every root key it sets."""
    text = path.read_text()
    return int(TICKS.search(text)[1]), ROOT.findall(text)


class SideVariants(unittest.TestCase):
    def test_every_variant_matches_its_rows_clip(self):
        poses = key_poses()
        checked = 0
        for graph in CONTENT.rglob('*.animgraph.ron'):
            text = graph.read_text()
            sources = dict(CLIP.findall(text))
            for move, clip, variants in ROW.findall(text):
                for side, variant in VARIANT.findall(variants):
                    with self.subTest(graph=graph.name, move=move, side=side):
                        row, other = poses.get(sources[clip]), poses.get(sources[variant])
                        self.assertIsNotNone(row, f'{clip} is a key pose')
                        self.assertIsNotNone(other, f'{variant} is a key pose')
                        self.assertEqual(timing(other), timing(row), f'{variant} plays {clip}\'s time and root')
                        checked += 1
        self.assertGreaterEqual(checked, 6, 'the heroine\'s four rows and the warrior\'s two')


if __name__ == '__main__':
    unittest.main()
