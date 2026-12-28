"""Keep M6 A5c failure evidence independent of the v1 playback pins."""
from hashlib import sha256
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

if __package__:
    from . import m7, m7_frozen_graphs as graph
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_frozen_graphs as graph


class FrozenGraphTests(unittest.TestCase):
    def setUp(self):
        self.rows = graph.records()

    def test_record_and_single_test_edit(self):
        self.assertEqual([row["name"] for row in self.rows],
                         ["crowd", "warrior", "hero", "boss", "lancer", "wren", "heroine"])
        self.assertEqual(sum(int(r["frames"]) for r in self.rows), 8224)
        self.assertEqual(sum(int(r["bytes"]) for r in self.rows), 11004)
        patch = (graph.HERE / "state-label.patch").read_bytes()
        self.assertEqual(sha256(patch).hexdigest(), graph.PATCH)
        removed = [s[1:].strip() for s in patch.splitlines() if s.startswith(b"- ")]
        self.assertEqual(removed, [b"shown.write(player.state().to_string().as_bytes());"])
        self.assertIn(b"player.label(state)", patch)
        self.assertIn(b"assert_eq!(Name::new(label), state", patch)
        self.assertNotIn(b"PLAYED", patch)
        self.assertIn(graph.TEST.split("::")[-1], m7.M6_DEVELOPMENT_HOLDS["A5"])

    def test_order_and_digest_association(self):
        script = 'pub const FROZEN: [&str; 7] = [' + ", ".join(f'"{r["name"]}"' for r in self.rows) + "];"
        pins = ",\n".join(f'(0x{r["fixed"]}, 0x{r["presentation"]})' for r in self.rows)
        source = "const PLAYED: [(u64, u64); 7] = [" + pins + "];"
        graph.check_sources(source, script, self.rows)
        for text, names in ((source, script.replace("heroine", "crowd")),
                            (source, script.replace("warrior", "other")),
                            (source.replace(self.rows[2]["fixed"], self.rows[3]["fixed"]), script),
                            (source.replace(self.rows[1]["presentation"], self.rows[1]["stock_release"]), script)):
            with self.assertRaises(ValueError):
                graph.check_sources(text, names, self.rows)

    def test_only_the_two_known_sessions_are_taken(self):
        old, new = b"use old;", b"use new;"
        with mock.patch.multiple(graph, SCRIPT=sha256(old).hexdigest(), FIXED_SCRIPT=sha256(new).hexdigest()):
            graph.check_session(old, graph.TREE, "pin")
            for script in (old, new):
                graph.check_session(script, graph.TREE, "tag", expect_fixed=True)
            for script, tree, fixed in ((new, graph.TREE, False), (b"other", graph.TREE, True),
                                        (new, "0" * 40, True)):
                with self.assertRaisesRegex(ValueError, "session or inputs changed at tag"):
                    graph.check_session(script, tree, "tag", expect_fixed=fixed)

    def test_a_different_failure_cannot_qualify_as_the_reproduction(self):
        def numbers(key):
            return [(int(r["fixed"], 16), int(r[key], 16)) for r in self.rows]
        actual = numbers("stock_release")
        expected = numbers("presentation")
        text = f"test {graph.TEST} ... FAILED\n  left: {actual}\n right: {expected}\n"
        graph.verify_failure(text, self.rows)
        for changed in (text.replace(graph.TEST, "other"), text.replace(str(actual[0][0]), "1", 1),
                        text.replace(str(actual), str(expected)), text + text, text.split("right:")[0]):
            with self.assertRaises(ValueError):
                graph.verify_failure(changed, self.rows)

    def test_all_seven_archived_sessions_required(self):
        rows = [f'M7v8 {r["name"]} {r["bytes"]} {r["frames"]} {r["fixed"]} {r["presentation"]}'
                for r in self.rows]
        graph.verify_playback("test read_v8 ... " + "\n".join(rows) + "\nok\n", self.rows)
        for changed in (rows[1:], rows + rows[-1:], rows[::-1], [s.replace("1078", "1077") for s in rows]):
            with self.assertRaises(ValueError):
                graph.verify_playback("\n".join(changed), self.rows)

    def test_archive_replacement_even_at_equal_length(self):
        data = b"one"
        row = dict(name="crowd", bytes="3", sha256=sha256(data).hexdigest())
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            path = root / "crowd.sgraph"
            with self.assertRaises(ValueError):
                graph.verify_archives(root, [row])
            path.write_bytes(data)
            graph.verify_archives(root, [row])
            path.write_bytes(b"two")
            with self.assertRaises(ValueError):
                graph.verify_archives(root, [row])

    def test_unexpected_preimage_is_never_patched(self):
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / graph.SOURCE
            path.parent.mkdir(parents=True)
            path.write_bytes(b"edited input")
            with self.assertRaisesRegex(ValueError, "original source"):
                graph.apply_patch(Path(scratch))
            self.assertEqual(path.read_bytes(), b"edited input")


if __name__ == "__main__":
    unittest.main()
