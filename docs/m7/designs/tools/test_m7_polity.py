"""D29/D34 scalar control for a single authorized GP1 hook projection."""
from struct import Struct
from random import Random
from typing import NamedTuple
import unittest


RESULT = Struct("<BBBBHHQII")


class Roster(NamedTuple):
    recipient: int
    generation: int
    polity: int
    positions: tuple
    scores: tuple
    grant_interval: int = 1
    branch: int = 1
    tick: int = 1
    docket: int = 1
    amendment: int = 1
    invocation: int = 1  # Non-recycling pending_key in this recipient's namespace.

    def validate(self):
        if (type(self.positions) is not tuple or type(self.scores) is not tuple
                or len(self.positions) != len(self.scores) or len(self.scores) > 58
                or type(self.polity) is not int or not 0 <= self.polity < 65535
                or any(type(n) is not int or not 0 <= n < 2**32 for n in self.positions)
                or any(type(s) is not int for s in self.scores)
                or any(type(n) is not int or not 0 < n < 2**64 for n in
                       (self.recipient, self.generation, self.grant_interval, self.branch,
                        self.tick, self.docket, self.amendment, self.invocation))
                or self.invocation >= 2**32):
            raise ValueError("invalid roster")


def project(rows, polity, *, authoritative=False):
    """Rows arrive in public semantic order. This fixture has no reduction."""
    visible = []
    for native, score, granted in rows:
        if type(granted) is not bool or (authoritative and not granted):
            raise ValueError("incomplete franchise")
        if granted:
            if len(visible) == 58:
                raise ValueError("undeclared reduction")
            visible.append((native, score))
    roster = Roster(1, 1, polity, tuple(n for n, _ in visible), tuple(v for _, v in visible))
    roster.validate()
    return roster


class Invocations:
    """One authenticated recipient. Persist the counter even at an empty cut."""
    def __init__(self, recipient, high=0):
        if type(recipient) is not int or not 0 < recipient < 2**64:
            raise ValueError("invalid recipient")
        if type(high) is not int or not 0 <= high < 2**32:
            raise ValueError("invalid counter")
        self.recipient, self.high, self.pending = recipient, high, {}

    def issue(self, roster):
        if roster.recipient != self.recipient or self.high == 2**32 - 1:
            raise ValueError("invalid recipient or exhausted counter")
        bound = roster._replace(invocation=self.high + 1)
        bound.validate()
        self.pending[bound.invocation] = bound
        self.high = bound.invocation
        return bound


def response(roster, k):
    # First scoped polity ordinal in a fresh namespace. Neither the native
    # zero-based ordinal nor a truncated Layout B handle reaches the guest.
    roster.validate()
    if type(k) is not int or not 0 <= k <= len(roster.scores):
        raise ValueError("invalid k")
    ranks = sorted(range(len(roster.scores)), key=lambda i: (-roster.scores[i], i))
    mask = sum(1 << i for i in ranks[:k])
    return RESULT.pack(3, 1, 0, 0, 0, 1, mask, 0, roster.invocation)


def resolve(raw, pending, current):
    if type(raw) is not bytes or len(raw) != RESULT.size or type(current) is not Roster:
        raise ValueError("invalid result framing or authority")
    current.validate()
    tag, hook, flags, pad, scoped, stage, mask, aux, key = RESULT.unpack(raw)
    bound = pending.get(key)
    if type(bound) is not Roster:
        raise ValueError("missing or malformed pending roster")
    bound.validate()
    if ((tag, hook, flags, pad, scoped, stage, aux) != (3, 1, 0, 0, 0, 1, 0)
            or bound != current or key != current.invocation or mask >> len(current.positions)):
        raise ValueError("invalid projected result")
    del pending[key]
    return bound.polity, tuple(n for i, n in enumerate(bound.positions) if mask & (1 << i))


class HookProjection(unittest.TestCase):
    def test_empty_cut_same_roster_new_invocation(self):
        roster = project([(9, 10, True), (8, 10, True)], 0)
        calls = Invocations(1)
        first = calls.issue(roster)
        old = response(first, 1)
        self.assertEqual(resolve(old, calls.pending, first), (0, (9,)))
        restored = Invocations(1, calls.high)
        fresh = restored.issue(roster)
        for bad in (old, old[:-1], old + b"\x00"):
            self.assertRaises(ValueError, resolve, bad, restored.pending, fresh)
        raw = response(fresh, 2)
        for field in ("grant_interval", "branch", "tick", "docket", "amendment", "invocation"):
            for value in (7, True):
                self.assertRaises(ValueError, resolve, raw, restored.pending, fresh._replace(**{field: value}))
        self.assertEqual(resolve(raw, restored.pending, fresh), (0, (9, 8)))
        last = Invocations(1, 2**32 - 2)
        bound = last.issue(roster)
        self.assertEqual(RESULT.unpack(response(bound, 0))[-1], 2**32 - 1)
        self.assertRaises(ValueError, last.issue, roster)
        self.assertEqual(last.pending, {bound.invocation: bound})

    def test_strict_projection_boundaries(self):
        roster = project(iter([(1, 8, True)]), 65534, authoritative=True)
        for k in (-1, 2, True, 1.0):
            self.assertRaises(ValueError, response, roster, k)
        for polity in (-1, 65535, True):
            self.assertRaises(ValueError, project, (), polity)
        for grant in (1, None, "hidden"):
            self.assertRaises(ValueError, project, [(1, 2, grant)], 0)
        self.assertRaises(ValueError, project, iter([(1, 1, False)]), 0, authoritative=True)
        self.assertRaises(ValueError, resolve, response(roster, 1), {}, None)
        self.assertRaises(ValueError, Invocations, True)
        for bad in (tuple(roster), roster._replace(generation=True)):
            pending = {1: bad}
            self.assertRaises(ValueError, resolve, response(roster, 1), pending, roster)
            self.assertIs(pending[1], bad)

    def test_hidden_highest_score_and_private_ties(self):
        rows = [(100 - i, 2, True) for i in range(58)]
        shifted = [(0, 99, False)] + [(i + 1, v, allow) for i, v, allow in rows]
        first, second = project(rows, 0), project(shifted, 65534)
        self.assertEqual(first.scores, second.scores)
        for k in (0, 1, 57, 58):
            raw = response(first, k)
            self.assertEqual(len(raw), 24)
            self.assertEqual(raw, response(second, k))
            self.assertEqual(RESULT.unpack(raw)[6], (1 << k) - 1)
            for roster in (first, second):
                pending = {1: roster}
                self.assertEqual(resolve(raw, pending, roster),
                                 (roster.polity, roster.positions[:k]))
                with self.assertRaises(ValueError):
                    resolve(raw, pending, roster)
        with self.assertRaises(ValueError):
            project(shifted, 65534, authoritative=True)
        with self.assertRaises(ValueError):
            project(rows + [(0, 99, True)], 0)

    def test_exact_binding_and_unused_bits(self):
        roster = project([(5, 1, True), (3, 4, True)], 42)
        pending = {1: roster}
        raw = response(roster, 1)
        for stale in (roster._replace(generation=2), roster._replace(recipient=2),
                      roster._replace(positions=(3, 5)), roster._replace(polity=43)):
            with self.assertRaises(ValueError):
                resolve(raw, pending, stale)
        for field, value in ((4, 65535), (6, 4), (6, 1 << 58), (8, 2)):
            fields = list(RESULT.unpack(raw))
            fields[field] = value
            with self.assertRaises(ValueError):
                resolve(RESULT.pack(*fields), pending, roster)
        self.assertEqual(resolve(raw, pending, roster), (42, (3,)))


class Treaty(NamedTuple):
    """Resolved private relation key. Terms carry scope and agreement identity."""
    target: int
    kind: int
    scope: int
    agreement: int


def directory(rows):
    """Build once on activation or remap. Each row is in validated agreement order."""
    frozen = tuple(tuple(row) for row in rows)
    if len(frozen) > 32 or sum(map(len, frozen)) > 384:
        raise ValueError("PL2 page overflow")
    for row in frozen:
        if (any(type(e) is not Treaty or any(type(n) is not int or n < 0 for n in e)
                or e.target >= 65535 or e.kind >= 256 for e in row)
                or any(a >= b for a, b in zip(row, row[1:]))):
            raise ValueError("noncanonical treaty row")
    return frozen


def proof_slots(page, pending):
    """Check resolved source slots before coalescing pending pairs."""
    pairs = set()
    for row in pending:
        if (type(row) is not tuple or len(row) != 2
                or type(row[0]) is not int or not 0 <= row[0] < len(page)
                or type(row[1]) is not int or not 0 <= row[1] < 65535):
            raise ValueError("invalid cold proof slot")
        pairs.add(row)
    return frozenset(pairs)


def relations(page, targets, pending, scope, merge):
    """One frozen native request. Missing cold proofs suspend the *whole* pair.

    Ordered caller and source IDs are already resolved. Output lists stand in
    for a streaming consumer. Count one probe per examined key, plus the
    strict-order checks on the target list when the cursor is used.
    """
    comparisons = 0
    # Repeated scans and set membership must not drain a single-pass input.
    targets = tuple(targets)
    pending = proof_slots(page, pending)
    if type(scope) is not int or scope < 0:
        raise ValueError("bad disclosure scope")
    if any(type(t) is not int or not 0 <= t < 65535 for t in targets):
        raise ValueError("bad target")
    if merge:
        for a, b in zip(targets, targets[1:]):
            comparisons += 1
            if a >= b:
                raise ValueError("unsorted or repeated request")
    trace = []
    for source, row in enumerate(page):
        cursor = 0
        for target in targets:
            if (source, target) in pending:
                trace.append(None)
                continue
            if not merge:
                cursor, end = 0, len(row)
                while cursor < end:
                    middle = (cursor + end) // 2
                    comparisons += 1
                    if row[middle].target < target:
                        cursor = middle + 1
                    else:
                        end = middle
            exposed = []
            while cursor < len(row):
                edge = row[cursor]
                comparisons += 1
                if edge.target > target:
                    break
                if edge.target == target and edge.scope in (0, scope):
                    exposed.append(edge.agreement)
                cursor += 1
            trace.append(tuple(exposed))
    return trace, comparisons


class Diplomacy(unittest.TestCase):
    def test_one_shot_queries_cannot_lose_cold_proofs(self):
        secret = Treaty(4, 0, 1, 6)
        page = directory(((secret,), (secret,)))
        for merge in (False, True):
            trace, _ = relations(page, iter((3, 4)), iter(((0, 4),)), 1, merge)
            self.assertEqual(trace, [(), None, (), (6,)])
            self.assertRaises(ValueError, relations, page, (4,), (), True, merge)
        for edge in (secret._replace(scope=False), secret._replace(kind=256)):
            self.assertRaises(ValueError, directory, ((edge,),))

    def compare(self, page, targets, pending=(), scope=0):
        expected = [None if (i, t) in pending else
                    tuple(e.agreement for e in row if e.target == t and e.scope in (0, scope))
                    for i, row in enumerate(page) for t in targets]
        control, binary = relations(page, targets, pending, scope, False)
        merged, linear = relations(page, targets, pending, scope, True)
        self.assertEqual(expected, control)
        self.assertEqual(control, merged)
        return binary, linear

    def test_full_matrix_and_sparse_point(self):
        targets = tuple(range(32))
        page = directory(sorted(Treaty((source + k + 1) % 32, 0, 0, k) for k in range(12))
                         for source in targets)
        dense = self.compare(page, targets)
        sparse = self.compare(page, (31,))
        self.assertEqual(dense, (4948, 1197))
        self.assertEqual(sparse, (120, 384))
        self.assertRaises(ValueError, directory, page[:-1] + (page[-1] + (Treaty(65534, 1, 0, 99),),))

    def test_mixed_secrets_pending_after_hit_and_remap(self):
        rng = Random(29234)
        for _ in range(32):
            targets = tuple(sorted(rng.sample(range(32), 16))) + (65534,)
            page = directory(sorted(Treaty(rng.randrange(32), rng.randrange(2), rng.randrange(3), k)
                                    for k in range(rng.randrange(24))) for _ in range(12))
            pending = {(i, t) for i in range(len(page)) for t in targets if rng.randrange(4) == 0}
            for scope in (0, 1, 2):
                self.compare(page, targets, pending, scope)
                self.compare(page[::-1], targets, {(11 - i, t) for i, t in pending}, scope)
        public = Treaty(4, 0, 0, 5)
        secret = Treaty(4, 0, 1, 6)
        for row in ((public,), (public, secret)):
            page = directory([row, ()])
            self.assertEqual(relations(page, (4,), (), 0, True)[0], [(5,), ()])
            self.assertEqual(relations(page, (4,), {(0, 4)}, 1, True)[0], [None, ()])
        for bad in ((secret, public), (public, public), (public._replace(target=65535),)):
            self.assertRaises(ValueError, directory, [bad])
        for targets in ((2, 1), (4, 4), (65535,), (True,)):
            self.assertRaises(ValueError, relations, page, targets, (), 0, True)


if __name__ == "__main__":
    unittest.main()
