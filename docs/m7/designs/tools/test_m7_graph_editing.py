"""D20 graph editing reference cases. These do not exercise the Rust editor."""
from array import array
from itertools import compress, permutations
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from . import m7
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7


# The twin labels distinguish the edit history. Their document bytes are identical.
TRANSITIONS = {
    "first": ("idle", "run", "ready"),
    "second": ("idle", "run", "ready"),
    "third": ("idle", "run", "fast"),
    "loop": ("idle", "idle", "reset"),
}


def lane_address(order, key):
    ends = TRANSITIONS[order[key]][:2]
    lane = sum(TRANSITIONS[name][:2] == ends for name in order[:key])
    return ends, lane


def wire_view(states, transitions, *, work=None):
    """Build a single T17b revision using dense flat u16 StateId arrays (0 map updates)."""
    nodes = {"*": 0}
    for index, name in enumerate(states, 1):
        nodes.setdefault(name, index)  # First match, even in an invalid draft.
    # Dense flat u16 stack/arena arrays indexed directly by StateId (0..stride-1)
    # replace dynamic hash maps for ranks and (start, end) lanes.
    stride = max(nodes.values()) + 1
    ranks = array("H", [0]) * stride
    lanes = array("H", [0]) * (stride * stride)
    wires = []
    for key, (source, target, _) in enumerate(transitions):
        if work is not None:
            work[0] += 1
        start = nodes.get(source)
        if start is None:
            continue
        # The note counts prior *authored* exits, even those with a bad
        # destination. Only visible wires contribute to the lane number.
        rank = ranks[start] + 1
        ranks[start] = rank
        end = nodes.get(target)
        if end:
            idx = start * stride + end
            lane = lanes[idx]
            lanes[idx] = lane + 1
            wires.append((key, start, end, lane, rank))
    return tuple(wires)


def _deletions(size, revision, expected, keys):
    """Return one reverse-order command log for the pinned base document."""
    if (type(revision) is not int or type(expected) is not int or revision != expected
            or not 0 <= revision < 2**64 - 1):
        return []
    removed = set()
    try:
        for key in keys:
            if type(key) is not int or not 0 <= key < size:
                return []
            removed.add(key)
    except TypeError:
        return []
    return sorted(removed, reverse=True)


def _reverse_delete(order, removed):
    result = list(order)
    for key in removed:
        del result[key]
    return tuple(result)


def _survivors(order, removed):
    n, m = len(order), len(removed)
    if m <= 32:
        return _reverse_delete(order, removed)
    if type(order) is tuple and removed[0] - removed[-1] + 1 == m:
        return order[:removed[-1]] + order[removed[0]+1:]
    # Reverse deletion shifts only surviving references past each removed
    # index. On small graphs the mask costs more. Beyond that host crossover
    # cap the reverse shifts at 32 times the document length.
    if n < 512 or m*(n - 1) - sum(removed) - m*(m - 1)//2 <= 32*n:
        return _reverse_delete(order, removed)
    keep = bytearray(b"\x01") * n
    for key in removed:
        keep[key] = 0
    return tuple(compress(order, keep))


def delete(order, revision, expected, keys):
    """Resolve the entire command at one revision before removing any wires."""
    removed = _deletions(len(order), revision, expected, keys)
    if not removed:
        return order, revision
    return _survivors(order, removed), revision + 1


def disconnect(states, order, revision, expected, keys):
    """A canvas gesture cannot identify a hidden transition by a compacted place."""
    removed = _deletions(len(order), revision, expected, keys)
    if not removed:
        return order, revision
    # Visibility depends on endpoint existence only, never on rank or lane.
    # The wildcard resolves to node zero even in a draft with a state named '*'.
    known = set(states)
    known.add("*")
    for key in removed:
        source, target, _ = order[key]
        if source not in known or target == "*" or target not in known:
            return order, revision
    return _survivors(order, removed), revision + 1


def reference_view(states, transitions, *, work=None):
    """M6 machine_nodes scans states, prior visible pairs and prior authored exits."""
    names = ("*", *states)
    ends, wires = [], []
    for key, (source, target, _) in enumerate(transitions):
        if work is not None:
            work[0] += 1
        try:
            start, end = names.index(source), names.index(target)
        except ValueError:
            continue
        if end:
            if work is not None:
                work[0] += len(ends) + key
            lane = ends.count((start, end))
            rank = 1 + sum(previous[0] == source for previous in transitions[:key])
            wires.append((key, start, end, lane, rank))
            ends.append((start, end))
    return tuple(wires)


class GraphEditing(unittest.TestCase):
    def test_selected_endpoints_match_every_subset_of_a_draft(self):
        order = (TRANSITIONS["first"], TRANSITIONS["second"], TRANSITIONS["loop"],
                 ("*", "run", "go"), ("idle", "*", "bad"), ("missing", "run", "bad"),
                 ("run", "missing", "bad"), ("*", "*", "bad"))
        for states in ((), ("idle",), ("idle", "run"), ("*", "run", "idle", "run"),
                       ("missing", "run", "idle")):
            visible = {w[0] for w in reference_view(states, order)}
            for mask in range(1 << len(order)):
                keys = [k for k in range(len(order)) if mask >> k & 1]
                changed, revision = disconnect(iter(states), order, 8, 8, iter(keys + keys))
                if keys and visible.issuperset(keys):
                    expected = tuple(row for i, row in enumerate(order) if i not in keys)
                    self.assertEqual(tuple(map(id, changed)), tuple(map(id, expected)))
                    self.assertEqual(revision, 9)
                else:
                    self.assertIs(changed, order)
                    self.assertEqual(revision, 8)

    def test_disconnect_checks_only_selected_document_keys(self):
        inspected = []

        class Document(tuple):
            def __getitem__(self, key):
                inspected.append(key)
                return super().__getitem__(key)

        order = Document([TRANSITIONS["first"]] * 64)
        self.assertEqual(disconnect(("idle", "run"), order, 8, 8, [7, 7, 44]),
                         (tuple(order)[:62], 9))
        self.assertEqual(inspected, [44, 7])

    def test_hidden_drafts_do_not_shift_document_keys(self):
        states = ("idle", "run")
        order = (("idle", "missing", "bad"), TRANSITIONS["first"], ("idle", "*", "bad"),
                 TRANSITIONS["second"], ("unknown", "idle", "bad"), TRANSITIONS["loop"],
                 ("*", "run", "go"))
        self.assertEqual(wire_view(states, order),
                         ((1, 1, 2, 0, 2), (3, 1, 2, 1, 4), (5, 1, 1, 0, 5), (6, 0, 2, 0, 1)))
        for hidden in (0, 2, 4):
            self.assertEqual(disconnect(states, order, 8, 8, [1, hidden]), (order, 8))
        changed, revision = disconnect(states, order, 8, 8, iter((3, 3, 5)))
        self.assertEqual((changed, revision), (order[:3]+order[4:5]+order[6:], 9))
        self.assertIs(changed[1], order[1])
        self.assertEqual(disconnect(states, changed, revision, 8, [1]), (changed, 9))
        self.assertEqual(disconnect(states, order, 10, 8, [1]), (order, 10))

    def test_lane_and_rank_match_rebuilt_machines_across_edits(self):
        rng = Random(41)
        states = tuple(map(str, range(16)))
        names = (*states, "*", "unknown")
        order = [(rng.choice(names), rng.choice(names), i) for i in range(64)]
        for _ in range(40):
            rng.shuffle(order)
            for visible in (states, states[:8], states[::-1], ("*", *states[:10], "0")):
                self.assertEqual(wire_view(visible, order), reference_view(visible, order))

    def test_canvas_and_animation_pane_have_distinct_consumers(self):
        packages, *_ = m7.parse()
        inherited = m7.m6_consumers(packages)
        self.assertEqual(inherited["T17a"], ["AI3", "ST2", "ST3", "ST4", "UX5", "VX5"])
        self.assertEqual(inherited["T17b"], ["ST4"])
        for pane in ("AI3", "UX2", "UX5", "VX5"):
            self.assertIn("ED3.schema", packages[pane]["requires"])

    def test_twin_history_cannot_be_reconstructed_from_the_view(self):
        original = tuple(TRANSITIONS)
        # Remove either twin. The two views agree in *every* observable field.
        left, _ = delete(original, 7, 7, [0])
        right, _ = delete(original, 7, 7, [1])

        def view(order):
            return [(k, lane_address(order, k), TRANSITIONS[name]) for k, name in enumerate(order)]

        self.assertEqual(view(left), view(right))
        self.assertEqual(view(left)[0], view(original)[0])
        self.assertNotIn("first", left)
        self.assertEqual(right[0], "first")
        # The old key must be refused even after undo restores the original bytes.
        for order, rev in ((left, 8), (right, 8), (original, 9), (left, 10)):
            self.assertEqual(delete(order, rev, 7, [0]), (order, rev))

    def test_verified_remap_and_atomic_batch_delete(self):
        original = tuple(TRANSITIONS)
        selected = ("second", "loop", "second")
        for order in permutations(original):
            # A command with a verified permutation can remap surviving identities.
            keys = [order.index(name) for name in selected]
            expected = tuple(name for name in order if name not in selected)
            self.assertEqual(delete(order, 4, 4, keys), (expected, 5))
            for invalid in (-1, len(order)):
                self.assertEqual(delete(order, 4, 4, keys + [invalid]), (order, 4))
            self.assertEqual(delete(order, 4, 4, []), (order, 4))

    def test_single_pass_exact_keys_and_revisions(self):
        order = tuple(TRANSITIONS)
        self.assertEqual(delete(order, 4, 4, iter((1, 3, 1))), (("first", "third"), 5))
        self.assertEqual(delete(order, 4, 4, iter(())), (order, 4))
        for bad in (True, False, 1.0, -1, 4, "0", [], None):
            self.assertEqual(delete(order, 4, 4, iter((1, 1, 3, bad))), (order, 4))
        for rev, expected in ((4, 4.0), (4.0, 4), (1, True), (False, 0), (-1, -1), (5, 4),
                              (2**64-1, 2**64-1), (2**64, 2**64)):
            keys = iter((1,))
            self.assertEqual(delete(order, rev, expected, keys), (order, rev))
            self.assertEqual(next(keys), 1)

    def test_compaction_preserves_identity_and_undo_order(self):
        # Identical payloads on different wires must survive by identity.
        order = tuple(["idle", "run"] for _ in range(4096))
        rng = Random(20)
        for keys in (list(range(0, len(order), 2)), list(range(2048, len(order))),
                     [0, 3, 7], list(range(len(order))), rng.sample(range(len(order)), 913)):
            keys.extend(keys[:9])
            rng.shuffle(keys)
            removed = sorted(set(keys), reverse=True)
            self.assertEqual(_deletions(len(order), 2, 2, iter(keys)), removed)
            saved, revision = delete(order, 2, 2, iter(keys))
            expected = _reverse_delete(order, removed)
            self.assertEqual(tuple(map(id, saved)), tuple(map(id, expected)))
            self.assertEqual(revision, 3)
            self.assertIs(delete(saved, revision, 2, iter(keys))[0], saved)
            self.assertIs(delete(order, 2, 2, iter(keys + [False]))[0], order)
            undo = list(saved)
            for key in reversed(removed):
                undo.insert(key, order[key])
            self.assertEqual(list(map(id, undo)), list(map(id, order)))


def comparison_rows():
    states = tuple(map(str, range(16)))
    rng = Random(41)
    wires = tuple((rng.choice(states), rng.choice(states), i) for i in range(64))
    for name, order in (("full machine", wires), ("one transition", wires[:1]),
                        ("draft gaps", tuple((a, b if i % 2 else "missing", i) for a, b, i in wires))):
        before, after = [0, 0], [0, 0]
        prior = reference_view(states, order, work=before)
        if wire_view(states, order, work=after) != prior:
            raise AssertionError("transition keys, ends, lanes or ranks differ")
        yield ("D20 " + name, "transition and endpoint visits", before[0], after[0],
               f"Prefix scans vs one pass with {len(prior)}/{len(order)} wires visible. "
               "Includes traversal and prior rank and lane entries. Excludes name and map work.")
        if order is wires:
            yield ("D20 graph counters", "map updates", before[1], after[1],
                   "Dynamic hash-map rank and lane updates eliminated via dense flat u16 StateId stack/arena arrays.")


if __name__ == "__main__":
    unittest.main()
