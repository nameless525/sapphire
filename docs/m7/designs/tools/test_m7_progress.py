"""The graph against what has been built: which edges it refuses, the order it gives and the one that's written."""
from copy import deepcopy
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import m7, m7_progress as progress, m7_work
else:
    import m7
    import m7_progress as progress
    import m7_work


def row(left, takes=None, after=(), gives=None):
    return dict(days_left=left, takes=takes or {}, after=list(after), gives=gives or {}, basis="Because.")


class Graph(unittest.TestCase):
    """The plan's own graph, with one edge put back or taken out as it was."""

    @classmethod
    def setUpClass(cls):
        cls.plan = m7.parse()
        # Fixed here, so that the tests don't change with what is built next.
        cls.begun = {k: row(0) for k in "D0 I0 I1 I2 I3 I4 I5 ED12 ED13 ED14 D1".split()}
        cls.begun.update(D2=row(1), D3=row(1), D5=row(1, {"D2": "the world it steps"}))

    def graph(self, *, requires=None, begun=None, formats=None, spike=None):
        packages, gates, scenarios, *_ = self.plan
        packages, gates = dict(packages), deepcopy(gates)
        for key, change in (requires or {}).items():
            packages[key] = dict(packages[key], requires=change(packages[key]["requires"]))
        for key, more in (spike or {}).items():
            gates[key]["consumers"] = [*gates[key]["consumers"], more]
        with patch.object(m7, "load_progress", return_value=begun or self.begun), \
                patch.object(m7.m7_progress, "writers", return_value=formats or {}), \
                patch.object(m7, "CONTRACT", Path(__file__)):
            return m7.graph(packages, gates, scenarios)

    def test_begun_without_what_it_was_said_to_need(self):
        """D5 was built on D2's world, and D3 before that world was there, though the plan had both wait."""
        self.graph()
        for key, needless in (("D5", "D3"), ("D3", "D2")):
            with self.subTest(key=key), self.assertRaisesRegex(SystemExit, f"{key} has begun and {needless} isn't built"):
                self.graph(requires={key: lambda refs, needless=needless: [*refs, needless]})

    def test_a_spikes_edge_is_held_too(self):
        """The plan had D3 wait for D2 twice, in D3's row and among those who wait for D2's spike."""
        with self.assertRaisesRegex(SystemExit, "D3 has begun and D2 isn't built"):
            self.graph(spike={"D2": "D3"})

    def test_nobody_has_more_left_than_the_price(self):
        with self.assertRaisesRegex(SystemExit, "D3 has more days left than its price"):
            self.graph(begun={**self.begun, "D3": row(85)})

    def test_whoever_writes_a_format_next_needs_the_one_before(self):
        """The contract had D3 write Zone 35 and I9 write 36, and the plan let I9 go first."""
        zone = dict(Zone=[("D3", True), ("D3", False), ("I9", False)])
        self.graph(formats=zone)
        with self.assertRaisesRegex(SystemExit, "I9 writes Zone after D3"):
            self.graph(requires={"I9": lambda refs: [r for r in refs if r != "D3"]}, formats=zone)

    def test_a_brief_says_what_is_left(self):
        index = m7_work.WorkIndex()
        for key, state in index.progress.items():
            left = f"at most {state['days_left']:g} day" if state["days_left"] else "built · "
            self.assertIn("Progress · " + left, "\n".join(m7_work.assignment(index.lookup(key))))
        self.assertIsNone(index.lookup("LC9")["progress"])

    @unittest.skipUnless(m7.CONTRACT.is_file(), "The kit stands without the engine, whose contract this reads")
    def test_the_contract_is_read_whole(self):
        try:
            import tomllib
        except ImportError:
            self.skipTest("Python 3.11 reads TOML")
        versions = tomllib.loads(m7.CONTRACT.read_text(encoding="utf-8"))["versions"]
        self.assertEqual(progress.writers(m7.CONTRACT), {
            name: [(v["package"], v.get("written", False)) for v in row["next"]]
            for name, row in versions.items() if "next" in row})


class Rules(unittest.TestCase):
    deps = {"a": set(), "b": {"a"}, "c": {"b"}, "d": {"a"}}

    def check(self, begun, formats=None):
        progress.check(begun, formats or {}, self.deps, {})

    def test_what_a_row_may_say(self):
        good = dict(a=row(2), b=row(0, {"a": "its first half"}), d=row(1, {"a": "its first half"}, after=["c"]))
        self.check(good)
        for change, message in (
                (dict(b=row(0)), "b has begun and a isn't built"),
                (dict(a=row(0)), "a, which is built or no prerequisite"),
                (dict(d=row(1, {"a": "x", "c": "y"})), "c, which is built or no prerequisite"),
                (dict(d=row(1, {"a": "x"}, after=["b"])), "one of them is built"),
                (dict(d=row(0, {"a": "x"}, after=["c"])), "one of them is built"),
                (dict(a=row(2, after=["d"])), "waits for itself")):
            with self.subTest(message=message), self.assertRaisesRegex(SystemExit, message):
                self.check({**good, **change})

    def test_two_who_need_each_other(self):
        """Q5's keeper calls what I6 has, and the last pull requests of I6 call Q5's keeper."""
        half = {"b": "its first half"}
        with self.assertRaisesRegex(SystemExit, "waits for itself"):
            self.check(dict(a=row(0), b=row(2, after=["c"])))
        self.check(dict(a=row(0), b=row(2, after=["c"], gives={"c": "its first half"})))
        # It stays so once the other has begun and says what it takes.
        self.check(dict(a=row(0), b=row(2, after=["c"], gives={"c": "its first half"}), c=row(1, half)))
        for gives, after, message in (
                ({"d": "x"}, ["c"], "d takes something from b and doesn't need it"),
                ({"x": "x"}, ["c"], "x takes something from b and doesn't need it"),
                # Nothing but a real knot lets somebody begin early.
                ({"c": "x"}, [], "its rest doesn't wait for c"),
                ({"c": "x"}, ["d"], "its rest doesn't wait for c")):
            with self.subTest(message=message), self.assertRaisesRegex(SystemExit, message):
                self.check(dict(a=row(0), b=row(2, after=after, gives=gives)))
        # A package further on can be the one that the rest waits for.
        deps = {**self.deps, "e": {"c"}}
        progress.check(dict(a=row(0), b=row(2, after=["e"], gives={"c": "its first half"})), {}, deps, {})
        begun = dict(a=row(0), b=row(2, after=["c"], gives={"c": "its first half"}))
        self.assertEqual(progress.order(begun, self.deps, dict(a=1, b=1, c=5, d=2), 2),
                         [("c", 0, 5), ("d", 0, 2), ("b", 5, 7)])

    def test_who_waits_with_one_half_only(self):
        """I10 holds on to a ledge without I9, and nobody sits down without I9's seats."""
        halves = {"b": {"d": "the seats"}}

        def check(**begun):
            progress.check(dict(a=row(0), **begun), {}, self.deps, {}, halves)

        check()
        check(b=row(2, after=["d"]))
        check(b=row(2), d=row(0))
        check(b=row(0))
        with self.assertRaisesRegex(SystemExit, "b has begun, and half of it waits for d"):
            check(b=row(2))
        self.assertTrue(m7.HALF_WAITS)

    def test_versions(self):
        begun = dict(a=row(1))
        self.check(begun, dict(F=[("a", True), ("repair", True), ("a", False), ("c", False)]))
        for rows, message in (
                ([("b", False), ("d", False)], "d writes F after b"),
                ([("b", False), ("repair", False), ("d", False)], "d writes F after b"),
                ([("b", True)], "b has written F"),
                ([("x", False)], "x, which the plan doesn't know")):
            with self.subTest(message=message), self.assertRaisesRegex(SystemExit, message):
                self.check(begun, dict(F=rows))
        with self.assertRaisesRegex(SystemExit, "b can't have taken anything from a, which hasn't begun"):
            self.check(dict(b=row(1, {"a": "x"})))
        with self.assertRaisesRegex(SystemExit, "a can't be built before it has written F"):
            self.check(dict(a=row(0)), dict(F=[("a", False)]))

    def test_files_are_read_strictly(self):
        table = m7.m7_integration._table
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "progress.tsv"

            def load(*rows):
                path.write_text("\n".join(["\t".join(progress.HEADER.split()), *rows]) + "\n", encoding="utf-8")
                return progress.load(path, table, self.deps)

            self.assertEqual(load("b\t0.5\ta: its x: y; c: z\td\td: w\tWhy.")["b"],
                             dict(days_left=.5, takes={"a": "its x: y", "c": "z"}, after=["d"], gives={"d": "w"},
                                  basis="Why."))
            for bad in ("x\t1\t-\t-\t-\tWhy.", "a\t0.3\t-\t-\t-\tWhy.", "a\t-1\t-\t-\t-\tWhy.",
                        "a\t1\tb\t-\t-\tWhy.", "a\t1\t-\ta\t-\tWhy.", "a\t1\t-\tx\t-\tWhy.",
                        "a\t1\t-\t-\tb\tWhy.", "a\t1\t-\t-\tb: x|y\tWhy.", "a\t1\t-\t-\t-\t-"):
                with self.subTest(bad=bad), self.assertRaises(SystemExit):
                    load(bad)
            with self.assertRaises(SystemExit):
                load("a\t1\t-\t-\t-\tWhy.", "a\t1\t-\t-\t-\tWhy.")
            path.write_text('F = { next = [{ version = 2, package = "a", more = 1 }] }\n', encoding="utf-8")
            with self.assertRaisesRegex(SystemExit, "Can't read the next versions of F"):
                progress.writers(path)

    def test_order(self):
        days = dict(a=1, b=1, c=5, d=2)
        self.assertEqual(progress.order({}, self.deps, days, 1), [("a", 0, 1), ("b", 1, 2), ("c", 2, 7), ("d", 7, 9)])
        self.assertEqual(progress.order({}, self.deps, days, 3), [("a", 0, 1), ("b", 1, 2), ("d", 1, 3), ("c", 2, 7)])
        # What has begun doesn't wait for its prerequisites, only for what its rest needs.
        begun = dict(a=row(0), b=row(3), d=row(1, after=["c"]))
        self.assertEqual(progress.order(begun, self.deps, days, 2), [("b", 0, 3), ("c", 3, 8), ("d", 8, 9)])


class WrittenOrder(unittest.TestCase):
    """What one builder does next: the file says in what order, and the graph and the days left hold it."""
    deps = {"a": set(), "b": {"a"}, "c": {"b"}, "d": {"a"}, "z": {"c", "d"}}
    phase = dict(a="A", b="A", c="A", d="A", z="B1")
    days = dict(a=1.0, b=3.0, c=1.0, d=2.0, z=4.0)
    parts = [(1, "a", 1.0, "One."), (2, "b", 1.0, "Two."), (2, "d", 2.0, "Three."), (3, "b", 2.0, "Four."),
             (4, "c", 1.0, "Five.")]

    def check(self, parts, begun=None, days=None):
        days = {**self.days, **(days or {})}
        begun = begun or {}
        left = {key: begun[key]["days_left"] if key in begun else n for key, n in days.items()}
        progress.check_order(parts, begun, self.deps, left, self.phase)

    def test_what_is_done_comes_off_the_front(self):
        def days(**left):
            return [(step, key, n) for step, key, n, _ in progress.ordered(self.parts, {**self.days, **left})]

        self.assertEqual(days(), [(1, "a", 1), (2, "b", 1), (2, "d", 2), (3, "b", 2), (4, "c", 1)])
        self.assertEqual(days(a=0, b=2.5)[0], (2, "b", .5))
        self.assertEqual(days(a=0, b=1.5), [(2, "d", 2), (3, "b", 1.5), (4, "c", 1)])
        # What's been added goes to the last part.
        self.assertEqual(days(b=5)[1:4], [(2, "b", 1), (2, "d", 2), (3, "b", 4)])
        self.assertEqual(progress.ordered(self.parts, dict.fromkeys(self.days, 0)), [])

    def test_held_to_the_graph(self):
        self.check(self.parts)
        a, b, d, rest, c = self.parts
        for parts, begun, message in (
                ([a, b, rest, c], None, "leaves out d"),
                ([*self.parts, (5, "z", 4.0, "Six.")], None, "one phase, and it has A, B1"),
                ([b, a, d, rest, c], None, "b begin before a is built"),
                ([a, b, d, c, rest], None, "c begin before b is built"),
                ([b, rest, a, d, c], {"b": row(3, {"a": "its half"})}, "b end before a is built"),
                ([a, b, d, rest, c], {"d": row(2, {"a": "its half"}, after=["c"])}, "d end before c is built")):
            with self.subTest(message=message), self.assertRaisesRegex(SystemExit, message):
                self.check(parts, begun)
        # Whatever has begun can go on before those it takes from are built, and what's built isn't in the way.
        self.check([b, a, d, rest, c], {"b": row(3, {"a": "its half"})})
        self.check([b, a, d, rest, c], {"a": row(0)})
        # The next phase needs no order while this one's is there, and none is asked for once all of it is built.
        self.check(self.parts, {key: row(0) for key in "abcd"})

    def test_the_file_is_read_strictly(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "order.tsv"

            def load(*rows):
                path.write_text("\n".join(["\t".join(progress.ORDER.split()), *rows]) + "\n", encoding="utf-8")
                return progress.load_order(path, m7.m7_integration._table, self.deps)

            self.assertEqual(load("1\ta\t1\tOne.", "1\tb\t0.5\tTwo.", "2\tb\t1\tThree."),
                             [(1, "a", 1, "One."), (1, "b", .5, "Two."), (2, "b", 1, "Three.")])
            for bad in ("1\tx\t1\tWhy.", "2\ta\t1\tWhy.", "0\ta\t1\tWhy.", "1\ta\t0\tWhy.", "1\ta\t0.3\tWhy.",
                        "1\ta\t1\t-", "1\ta\t1\tx|y"):
                with self.subTest(bad=bad), self.assertRaises(SystemExit):
                    load(bad)
            with self.assertRaisesRegex(SystemExit, "step 1 after 2"):
                load("1\ta\t1\tOne.", "2\tb\t1\tTwo.", "1\tc\t1\tThree.")

    def test_the_schedule_shows_it(self):
        text = "\n".join(progress.render({}, self.deps, self.days, self.phase, self.parts))
        self.assertIn("| 3 | [`b`](m7-plan.md#pkg-b) | 2 | 4 | Four. |", text)
        self.assertNotIn("| One engineer |", text)
        # The days until the receipt, and who waits with one half only, as long as no row says so.
        self.assertIn("**7 days** left. Three engineers need 5.", text)
        text = "\n".join(progress.render({}, self.deps, self.days, self.phase, self.parts, receipt="b", times="x.md#y",
                                         halves={"c": {"d": "the seats"}}))
        self.assertIn("**7 days** left: 2 until [`b`](m7-plan.md#pkg-b) signs its receipt, and 5 after that for "
                      "[the times that wait for their machine](x.md#y). Three", text)
        self.assertIn("Half of [`c`](m7-plan.md#pkg-c) waits for [`d`](m7-plan.md#pkg-d): the seats.", text)
        text = "\n".join(progress.render({"c": row(1, {"b": "x"}, after=["d"])}, self.deps, self.days, self.phase,
                                         self.parts, halves={"c": {"d": "the seats"}}))
        self.assertNotIn("Half of", text)
        begun = {key: row(0) for key in "abcd"}
        text = "\n".join(progress.render(begun, self.deps, self.days, self.phase, self.parts))
        self.assertIn("| One engineer | From day | Three engineers |", text)
        self.assertNotIn("One builder", text)


if __name__ == "__main__":
    unittest.main()
