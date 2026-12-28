"""D37 serial reuse of ordered exact identities after positive Bloom decisions."""
from dataclasses import dataclass, replace
from pathlib import Path
from struct import Struct
import sys
import unittest

if __package__:
    from .test_m7_quest_join import Exact, FILL, Opening, SPLIT, SUB, build, dense, expected
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from test_m7_quest_join import Exact, FILL, Opening, SPLIT, SUB, build, dense, expected


# Logical aligned slab only. Ordinary pins, sort workspace, transaction storage
# and specialized 64 B event records need separate funding. In this fixture the
# fixed manifest maps each u32 ordinal to the same durable quest number, so
# Exact's order is durable order. Never truncate an external quest ID.
IDENTITY = Struct("<QIBB2x")  # activation, manifest ordinal, objective, subscription


def validate(opening, n):
    # Opening is frozen only at the top level. Check the entire backing on
    # acquisition, including unused owners and blocks with zero matches.
    if (type(opening) is not Opening or type(opening.blocks) is not tuple
            or len(opening.blocks) != n or type(opening.owners) is not tuple
            or len(opening.owners) != 64*n):
        raise ValueError("opening extent")
    for block in opening.blocks:
        if type(block) is not bytes or len(block) % SUB.size or len(block) > 256*SUB.size:
            raise ValueError("subscription block")
    # Model the publisher's independent owner checks. Revision zero can
    # occur for many distinct single-life definitions.
    quests, revisions = set(), set()
    for pair in opening.owners:
        if (type(pair) is not tuple or len(pair) != 2
                or type(pair[0]) is not int or not 0 <= pair[0] < 2**32
                or type(pair[1]) is not int or not 0 <= pair[1] < 2**64):
            raise ValueError("owner")
        quest, revision = pair
        if quest in quests or (revision and revision in revisions):
            raise ValueError("duplicate live owner or revision")
        quests.add(quest)
        revisions.add(revision)


@dataclass
class Counts:
    decoded: int = 0
    sorts: int = 0
    identities: int = 0
    hits: int = 0
    checks: int = 0
    effects: int = 0
    peak_bytes: int = 0


class Snapshot:
    """One exclusive serial lease scoped to a single pinned run and manifest."""
    def __init__(self, n, *, scratch_bytes=0):
        if (type(n) is not int or n not in (1, 8)
                or type(scratch_bytes) is not int or scratch_bytes < 0):
            raise ValueError("profile or scratch")
        self._n = n
        size = 256*n*IDENTITY.size
        self._slab = size if scratch_bytes >= size else 0
        self._busy = self._dirty = self._cancelled = False
        self.counts = Counts()
        self._drop()

    def _drop(self):
        self._owner = self._key = self._entries = None

    def invalidate(self, reason):
        if reason not in ("dirty", "restore", "abort", "fence"):
            raise ValueError("boundary")
        self._drop()
        if reason == "dirty":
            # The caller's current local entry snapshot survives through
            # its final binding check. Only a publication fence ends bypass.
            self._dirty = True
        else:
            if reason == "fence":
                self._dirty = False
            self._cancelled = self._busy

    def _select(self, opening, key, repeat):
        if type(key) is not int or not 0 <= key < 2**32:
            raise ValueError("event ordinal")
        retain = repeat is True and self._slab and not self._dirty
        if retain and self._owner is opening and self._key == key:
            self.counts.hits += 1
            return self._entries
        self._drop()
        validate(opening, self._n)
        direct = Exact()
        entries = direct.match(opening, key, repeats=False)
        self.counts.decoded += direct.keys
        self.counts.sorts += 1  # calls to sorted(), including empty inputs
        self.counts.identities += len(entries)
        if retain:
            self._owner, self._key, self._entries = opening, key, entries
            self.counts.peak_bytes = self._slab
        return entries

    def dispatch(self, opening, key, payload, eligible, apply, *, repeat=True):
        """Consume synchronously. The caller stages effects in its own transaction."""
        if self._busy:
            raise RuntimeError("serial lease in use")
        self._busy = True
        self._cancelled = False
        try:
            for binding in self._select(opening, key, repeat):
                self.counts.checks += 1
                allowed = eligible(binding, payload)
                if self._cancelled:
                    raise InterruptedError("invalidated during binding check")
                if allowed is True:
                    apply(binding, payload)
                    self.counts.effects += 1
                    if self._cancelled:
                        raise InterruptedError("invalidated during effect")
        except BaseException:
            self._drop()
            raise
        finally:
            self._busy = False


def run(n, case="all", *, repeat=True, events=14):
    """Check each effect against the source rows, retaining only counters."""
    trial = Snapshot(n, scratch_bytes=n*256*IDENTITY.size)
    if case not in ("all", "one", "none") or type(events) is not int or events < 1:
        raise ValueError("fixture")
    rows = dense(n)
    if case == "all":
        rows = tuple((FILL, *r[1:]) for r in rows)
    key = SPLIT if case == "none" else FILL
    opening = build(n, rows)
    wanted = expected(opening, rows, key)
    live = set(wanted)

    def apply(binding, payload):
        nonlocal position
        if payload != event or binding != wanted[position]:
            raise AssertionError("event or binding order")
        position += 1

    for event in range(events):
        position = 0
        trial.dispatch(opening, key, event, lambda b, p: b in live, apply, repeat=repeat)
        if position != len(wanted):
            raise AssertionError("incomplete occurrence")
    trial.invalidate("fence")
    return trial.counts


class QuestSnapshot(unittest.TestCase):
    def test_full_blocks_all_one_and_none(self):
        for n in (1, 8):
            rows = n*256
            for case, count in (("all", rows), ("one", 1), ("none", 0)):
                self.assertEqual(run(n, case, repeat=False),
                                 Counts(14*rows, 14, 14*count, 0, 14*count, 14*count, 0))
                self.assertEqual(run(n, case),
                                 Counts(rows, 1, count, 13, 14*count, 14*count, 16*rows))

    def setUp(self):
        self.trial = Snapshot(1, scratch_bytes=4096)
        self.rows = ((FILL, 0, 0, 0), (FILL, 1, 31, 31))
        self.opening = build(1, self.rows)
        self.wanted = expected(self.opening, self.rows, FILL)

    def take(self, opening, key=FILL, *, repeat=True):
        result = []
        self.trial.dispatch(opening, key, None, lambda b, p: True,
                            lambda b, p: result.append(b), repeat=repeat)
        return tuple(result)

    def test_reload_and_changed_owner_or_generation(self):
        old = self.opening
        for current in (old, replace(old), build(1, self.rows[::-1]),
                        replace(old, owners=((10000, 2**53+64),) + old.owners[1:]),
                        replace(old, owners=((2**32-1, 2**64-1),) + old.owners[1:]),
                        replace(old, owners=((71, 0),) + old.owners[1:])):
            for _ in range(2):
                self.assertEqual(self.take(current), expected(current, self.rows, FILL))
        self.assertEqual((self.trial.counts.sorts, self.trial.counts.hits), (6, 6))

    def test_da_high_route_distinguishes_adjacent_revisions(self):
        self.trial = Snapshot(8, scratch_bytes=32768)
        opening = build(8, dense(8))
        self.assertEqual(opening.blocks[7][-6:], b"\xff"*6)
        quest = opening.owners[-1][0]
        base = 2**53+512
        self.assertEqual(float(base), float(base+1))
        for revision in (base, base+1):
            active = replace(opening, owners=opening.owners[:-1] + ((quest, revision),))
            for _ in range(2):
                self.assertEqual(self.take(active), ((quest, revision, 31, 31),))
        self.assertEqual(self.trial.counts, Counts(4096, 2, 2, 2, 4, 4, 32768))

    def test_only_adjacent_qualified_lookups(self):
        for key, repeat in ((FILL, True), (SPLIT, True), (FILL, True),
                            (FILL, False), (FILL, True)):
            self.assertEqual(self.take(self.opening, key, repeat=repeat),
                             expected(self.opening, self.rows, key))
        self.assertEqual(self.trial.counts.hits, 0)
        for reason in ("restore", "abort", "fence", "dirty"):
            self.trial.invalidate(reason)
            self.assertIsNone(self.trial._owner)
            self.assertEqual(self.take(self.opening), self.wanted)
        self.take(self.opening)  # still dirty
        self.assertEqual(self.trial.counts.hits, 0)
        self.trial.invalidate("fence")
        self.take(self.opening)
        pinned = self.trial._entries
        self.assertIs(self.trial._owner, self.opening)
        self.assertIs(type(pinned), tuple)
        self.assertEqual(pinned, self.wanted)
        self.take(self.opening)
        self.assertIs(self.trial._entries, pinned)
        self.assertEqual(self.trial.counts.hits, 1)
        self.trial.invalidate("fence")
        self.assertIsNone(self.trial._entries)
        self.assertIsNone(self.trial._owner)

    def test_recheck_after_effect_and_defer_new_listener(self):
        first, second = self.wanted
        self.take(self.opening)
        live, checks, effects = {first, second}, [], []

        def eligible(binding, payload):
            checks.append((binding, payload))
            return binding in live and payload != "denied"

        def apply(binding, payload):
            effects.append((binding, payload))
            if payload == "change":
                self.trial.invalidate("dirty")
                live.remove(second)
                live.add(new)
                with self.assertRaises(RuntimeError):
                    self.take(self.opening)

        changed = build(1, (self.rows[1], (FILL, 2, 0, 0)))
        new = (*changed.owners[2], 0, 0)
        for payload in ("denied", "change"):
            self.trial.dispatch(self.opening, FILL, payload, eligible, apply)
        self.assertEqual(self.trial.counts.hits, 2)
        self.trial.dispatch(changed, FILL, "next", eligible, apply)
        self.assertEqual(checks, [(b, p) for p in ("denied", "change") for b in self.wanted]
                         + [(new, "next"), (first, "next")])
        self.assertEqual(effects, [(first, "change"), (new, "next"), (first, "next")])

    def test_interruption_and_callback_failure_release_lease(self):
        for reason in ("abort", "restore", "fence"):
            for during_check in (True, False):
                self.take(self.opening)
                effects = []

                def eligible(binding, payload):
                    if during_check:
                        self.trial.invalidate(reason)
                    return True

                def apply(binding, payload):
                    effects.append(binding)
                    self.trial.invalidate(reason)

                with self.assertRaises(InterruptedError):
                    self.trial.dispatch(self.opening, FILL, 0, eligible, apply)
                self.assertEqual(effects, [] if during_check else [self.wanted[0]])
                self.assertIsNone(self.trial._owner)
        with self.assertRaises(ZeroDivisionError):
            self.trial.dispatch(self.opening, FILL, 0, lambda b, p: True, lambda b, p: 1/0)
        self.assertIsNone(self.trial._owner)
        self.assertEqual(self.take(self.opening), self.wanted)

    def test_extent_mutability_and_width(self):
        old = self.opening
        for blocks in (list(old.blocks), (bytearray(old.blocks[0]),), (b"x",),
                       (bytes(257*SUB.size),), old.blocks*2):
            self.assertRaises(ValueError, self.take, replace(old, blocks=blocks))
        for pair in ([1, 2], (True, 1), (2**32, 0), (1, -1), (0, 2**64), (1, False),
                     (10000, 1), (1, 2**53)):
            self.assertRaises(ValueError, self.take, replace(old, owners=old.owners[:-1] + (pair,)))
        once = replace(old, owners=((71, 0), (72, 0)) + old.owners[2:])
        self.assertEqual(self.take(once), ((71, 0, 0, 0), (72, 0, 31, 31)))
        for owners in (list(old.owners), old.owners[:-1]):
            self.assertRaises(ValueError, self.take, replace(old, owners=owners))
        for key in (True, -1, 2**32, float(FILL)):
            self.take(old)
            self.assertRaises(ValueError, self.take, old, key)
            self.assertIsNone(self.trial._owner)

    def test_require_independent_full_profile_reservation(self):
        for bad in (-1, 4096.0, True):
            self.assertRaises(ValueError, Snapshot, 1, scratch_bytes=bad)
        for bad in (True, 0, 9):
            self.assertRaises(ValueError, Snapshot, bad)
        for n in (1, 8):
            rows = dense(n)
            opening = build(n, rows)
            for budget in (0, n*4096-1):
                self.trial = Snapshot(n, scratch_bytes=budget)
                for _ in range(2):
                    self.assertEqual(self.take(opening), expected(opening, rows, FILL))
                self.assertEqual(self.trial.counts, Counts(n*512, 2, 2, 0, 2, 2, 0))
                self.assertIsNone(self.trial._owner)


if __name__ == "__main__":
    if sys.argv[1:] == ["--counts"]:
        for n, label in ((1, "MC"), (8, "DA")):
            for case in ("all", "one", "none"):
                print(label, case, run(n, case, repeat=False), run(n, case))
    else:
        unittest.main()
