"""D23/24/32/35 scalar disclosure oracle. Owners supply verified, uninterrupted
grant intervals by exact native ID. Save authentication and CPU costs are external.
"""
import itertools
import struct
import unittest
from pathlib import Path
from typing import NamedTuple


HEADER = struct.Struct("<32sQIIII8s")
ROW = struct.Struct("<QQQ")
FACT = struct.Struct("<II6H")
PROOF_HEADER = struct.Struct("<QIHH")
MEMBERSHIP = struct.Struct("<Q")
AUDIENCE = 1 << 10
EMPTY = (0, 0, 0)
BASE = (0x433 << 52) | (203 << 44)
MAX_GEN = (1 << 31) - 1
FIRST = 0x433CB00000002000
OWNER = b"A" * 32  # Fixture profile/namespace binding digests
OTHER = b"B" * 32
A, B, C = (524288 << 13), 8209, 8210


class Invocation(NamedTuple):
    owner: bytes = OWNER
    branch: int = 1
    tick: int = 1
    control: int = 1
    revision: int = 1
    epoch: int = 1
    nonce: int = 1


def ordinal(payload, capacity):
    generation, slot = divmod(payload, 8192)
    if not 1 <= generation <= MAX_GEN or slot >= capacity:
        raise ValueError("malformed identity")
    return (generation - 1) * capacity + slot


class Projection:
    def __init__(self, owner=OWNER, capacity=4096, quota=2):
        self.owner, self.capacity = owner, capacity
        self.rows = [EMPTY] * quota
        self.frontier = self.work = 0

    def forecast(self, additional):
        if not 0 <= additional <= self.capacity * MAX_GEN - self.frontier:
            raise OverflowError("issuance horizon")

    def sweep(self, grants):
        return [r if r != EMPTY and grants.get(r[1]) == r[2] else EMPTY for r in self.rows]

    def save(self, grants):
        # Canonicalize only the image. Charge the save walk outside guest fuel.
        rows = self.sweep(grants)
        count = len(rows) - rows.count(EMPTY)
        return HEADER.pack(self.owner, self.frontier, self.capacity, len(rows),
                           count, 1, bytes(8)) + b"".join(ROW.pack(*row) for row in rows)

    def restore(self, raw, grants):
        if len(raw) != HEADER.size + ROW.size * len(self.rows):
            raise ValueError("extent")
        owner, j, c, q, count, version, pad = HEADER.unpack_from(raw)
        if ((owner, c, q, version, pad) != (self.owner, self.capacity, len(self.rows), 1, bytes(8))
                or j > c * MAX_GEN):
            raise ValueError("incompatible binding, schema or frontier")
        rows = list(ROW.iter_unpack(raw[HEADER.size:]))
        tokens, natives = set(), set()
        for token, native, interval in rows:
            if (token, native, interval) == EMPTY:
                continue
            ordinal(native, c)
            if (ordinal(token, c) >= j or token in tokens or native in natives
                    or not interval or grants.get(native) != interval):
                raise ValueError("unissued, ambiguous or unbound")
            tokens.add(token)
            natives.add(native)
        if len(tokens) != count:
            raise ValueError("count")
        self.frontier, self.rows = j, rows

    def scan(self, rows, column, value):
        # Logical tariff in comparisons plus one owner check, including misses.
        self.work += len(rows) + 1
        match = free = None
        for index, row in enumerate(rows):
            if row == EMPTY:
                if free is None:
                    free = index
            elif row[column] == value:
                match = row
        return match, free

    def resolve(self, wire, grants):
        token = wire ^ BASE  # Do not mask malformed sign, exponent or kind.
        ordinal(token, self.capacity)
        row, _ = self.scan(self.rows, 0, token)
        if row and grants.get(row[1]) == row[2]:
            return row[1]
        return None

    def deliver(self, fields, grants, *, publish=True, current=None):
        """One group, optional fields in accepted API order. Failed groups keep the debit."""
        fields = tuple(fields)
        self.work += len(self.rows)
        draft = self.sweep(grants)
        j, results = self.frontier, []
        for native in fields:
            if native:
                ordinal(native, self.capacity)
            row, free = self.scan(draft, 1, native)
            interval = grants.get(native) if native else None
            if not interval:
                results.append(0)
                continue
            if not row:
                if free is None:
                    raise OverflowError("reserved live set")
                self.forecast(j - self.frontier + 1)
                generation, slot = divmod(j, self.capacity)
                row = draft[free] = (((generation + 1) << 13) | slot, native, interval)
                j += 1
            results.append(BASE | row[0])
        if not publish or current is not None and any(
                current.get(n) != grants.get(n) for n in fields):
            return None
        self.rows, self.frontier = draft, j
        return results


def project(view, source, grants, invocation=Invocation(), limit=2, suppressed=()):
    """Subscribed events in semantic occurrence order, then a stable top-k query."""
    if len(source) > view.capacity:
        raise OverflowError("candidate bound")
    view.work += view.capacity
    visible = [(rank, n) for rank, n in source if grants.get(n)]
    events = [n for _, n in visible if n not in suppressed]
    if not events:
        return None  # No timer or other independent wake in this fixture
    selected = sorted(visible, key=lambda item: item[0])[:limit]
    wires = view.deliver(events + [n for _, n in selected], grants)
    hint = invocation.tick & 0xffffffff
    hot = struct.pack("<QQqII4Q", invocation.tick, invocation.control, 0, 0, hint, 0, 0, 0, 0)
    trace = b"".join(struct.pack("<IQ", i, wire) for i, wire in enumerate(wires[:len(events)]))
    return hot, (len(events), hint), trace, wires[len(events):], view.work


def accepts(binding, invocation, grants):
    original, native, interval = binding
    return original == invocation and grants.get(native) == interval


class Proof(NamedTuple):
    key: bytes
    support: int
    revision: int = 1
    expiry: int = 100


def confidence(supports, cap=16383):
    belief = 0
    for support in supports:
        belief = min(cap, belief + support - ((belief * support) >> 15))
    return belief


def witness_view(proofs, now=0, retired=None, *, cap=16383, bucket=lambda key: 3):
    # One root and recipient. Default to a forced collision in Bloom bucket 3.
    # The trusted owner supplies validity, authorizations and revision fences.
    current = {}
    retired = retired or {}
    for p in proofs:
        if not p.key or not 0 <= p.support <= 32767 or p.revision <= 0:
            raise ValueError("invalid proof")
        if retired.get(p.key, 0) >= p.revision:
            continue
        previous = current.get(p.key)
        if previous and previous.revision == p.revision and previous != p:
            raise ValueError("conflicting proof")
        if previous is None or previous.revision < p.revision:
            current[p.key] = p
    # Test expiry after choosing the latest revision so it cannot revive a prior one.
    rows = sorted(p for p in current.values() if now < p.expiry)
    mask = 0
    for p in rows:
        mask |= 1 << bucket(p.key)
    return rows, confidence((p.support for p in rows), cap), mask


def restore_witnesses(raw, binding, memberships, headers, **options):
    """One verified root and cut. The owner supplies the independently bound audience."""
    if len(raw) != FACT.size:
        raise ValueError("fact extent")
    _, target, _, _, root, bloom, _, flags = FACT.unpack(raw)
    is_group = bool(root & AUDIENCE)
    group, identifier, recipients = binding
    if (is_group, target) != (group, identifier) or set(memberships) != set(recipients):
        raise ValueError("wrong recipient binding")
    inline = ((root & (1 << 11)) << 3) | (flags & 0x3fff), bloom
    views = {}
    for recipient in recipients:
        proofs = []
        column = memberships[recipient]
        # Keys are strictly ascending, so one recipient names each proof at most once.
        if len(column) % MEMBERSHIP.size or len(column) // MEMBERSHIP.size > len(headers):
            raise ValueError("membership extent")
        for ref, in MEMBERSHIP.iter_unpack(column):
            try:
                data = headers[ref]
            except LookupError:
                raise ValueError("unknown proof reference") from None
            if len(data) < PROOF_HEADER.size:
                raise ValueError("truncated proof")
            revision, length, support, pad = PROOF_HEADER.unpack_from(data)
            key = data[PROOF_HEADER.size:]
            if pad or length != len(key) or (proofs and key <= proofs[-1].key):
                raise ValueError("invalid or unordered proof")
            proofs.append(Proof(key, support, revision))
        view = witness_view(proofs, **options)
        if view[0] != proofs:
            raise ValueError("inactive membership")
        views[recipient] = view
    if inline != ((0, 0) if is_group else views[target][1:]):
        raise ValueError("invalid inline summary")
    return views


class Disclosure(unittest.TestCase):
    def test_documented_wire_vectors_and_ceilings(self):
        doc, = (Path(__file__).resolve().parents[1] / "subsystems").glob("*/m7-d35-*.md")
        spec = doc.read_text(encoding="utf-8")
        for wire in (FIRST, FIRST + 1, BASE | (1 << 32)):
            self.assertIn(f"0x{wire:016_X}", spec)
        for capacity in (4096, 8192):
            self.assertIn(f"{capacity * MAX_GEN:,}", spec)
        self.assertIn(f"{HEADER.size} + {ROW.size}Q B", spec)

    def test_global_fifo_leak_and_late_public_allocation(self):
        expected = None
        for hidden in range(1097):
            a, b = 8192, 8193 + hidden
            source = [(2, a)] + [(0, n) for n in range(a + 1, b)] + [(1, b)]
            self.assertEqual((BASE | b) == FIRST + 1, hidden == 0)  # Old wire leaks
            view = Projection()
            result = project(view, source, {a: 1, b: 1}, Invocation(revision=len(source)))
            if not hidden:
                expected = result
                self.assertEqual(result[2], struct.pack("<IQIQ", 0, FIRST, 1, FIRST + 1))
                self.assertEqual(result[3], [FIRST + 1, FIRST])
            self.assertEqual(result, expected)
            self.assertEqual(view.frontier, 2)
            self.assertEqual(view.resolve(FIRST + 1, {b: 1}), b)

    def test_hidden_wake_ties_and_snapshot_wrap(self):
        view = Projection()
        grants = {A: 1, B: 1}
        self.assertIsNone(project(view, [], grants))
        self.assertIsNone(project(view, [(0, C)], grants))
        self.assertIsNone(project(view, [(0, A)], grants, suppressed=(A,)))
        self.assertEqual(view.frontier, 0)
        for tick in (2**32 - 1, 2**32, 2**32):
            source = [(1, A), (0, C), (1, B)]
            invocation = Invocation(tick=tick, control=tick + 1)
            hot, batch, _, query, _ = project(view, source, grants, invocation, 1, (B,))
            self.assertEqual(len(hot), 64)
            self.assertEqual(batch, (1, tick % 2**32))
            self.assertEqual(struct.unpack_from("<I", hot, 28)[0], batch[1])
            self.assertEqual(query, [FIRST])  # Native B sorts before A
            self.assertEqual(view.resolve(FIRST, grants), A)
            self.assertEqual(view.frontier, 1)  # No issuance for unselected B

    def test_same_tick_replay_cancels_delayed_native_command(self):
        view, call = Projection(), Invocation()
        grants = {A: 5, B: 6}
        saved = view.save(grants)
        original = project(view, [(0, A)], grants, call)
        native = view.resolve(original[3][0], grants)
        binding = call, native, grants[native]
        self.assertTrue(accepts(binding, call, grants))
        self.assertFalse(accepts(binding, call, {A: 7}))
        view.restore(saved, grants)
        replay = call._replace(branch=2)
        current = project(view, [(0, B)], grants, replay)
        self.assertEqual(original[:4], current[:4])
        self.assertEqual(view.resolve(original[3][0], grants), B)
        for stale in (replay, call._replace(owner=OTHER), call._replace(revision=2),
                      call._replace(nonce=2), call._replace(epoch=2), call._replace(control=2)):
            self.assertFalse(accepts(binding, stale, grants))

    def test_typed_owner_remap_and_cross_domain_guesses(self):
        writer, reader = Projection(), Projection(OTHER)
        grants = {A: 1, B: 2}
        wire, = writer.deliver([A], grants)
        self.assertIsNone(reader.resolve(wire, grants))
        self.assertEqual(reader.deliver([B], grants), [wire])
        self.assertEqual(reader.resolve(wire, grants), B)  # Only the local disclosure
        board = struct.pack("<Q", writer.resolve(wire, grants))
        self.assertEqual(board, bytes.fromhex("0000000001000000"))
        native, = struct.unpack("<Q", board)
        self.assertEqual(reader.deliver([native, 0], {B: 2}), [0, 0])
        self.assertEqual(reader.deliver([native, native], grants), [FIRST + 1] * 2)
        self.assertEqual(writer.deliver([native], grants), [wire])
        self.assertRaises(ValueError, reader.deliver, [wire], grants)

    def test_release_regrant_reuse_and_atomic_rollback(self):
        view = Projection()
        grants = {A: 1, B: 2, C: 3}
        view.deliver([A], grants)
        saved = view.save(grants)
        before = view.work
        self.assertIsNone(view.deliver([B], grants, publish=False))
        self.assertEqual(view.work - before, 5)
        self.assertIsNone(view.deliver([B], grants, current={**grants, B: 4}))
        self.assertRaises(OverflowError, view.deliver, [B, C], grants)
        self.assertEqual(saved, view.save(grants))
        self.assertEqual(view.deliver([B], grants), [FIRST + 1])
        view.restore(saved, grants)
        self.assertIsNone(view.resolve(FIRST + 1, grants))
        self.assertEqual(view.deliver([B], grants), [FIRST + 1])
        renewed = {A: 4, B: 2}
        self.assertIsNone(view.resolve(FIRST, renewed))
        self.assertEqual(view.deliver([A, B], renewed), [FIRST + 2, FIRST + 1])
        replacement = B + (1 << 32)
        live = {replacement: 2}
        for wire in (FIRST, FIRST + 1, FIRST + 2, FIRST + 3):
            before = view.work
            self.assertIsNone(view.resolve(wire, live))
            self.assertEqual(view.work - before, 3)
        self.assertEqual(view.deliver([replacement], live), [FIRST + 3])
        retired = view.save({})
        self.assertEqual(retired[64:], bytes(48))
        view.restore(retired, {})
        self.assertEqual(view.deliver([A], {A: 5}), [FIRST + 4])

    def test_save_frequency_does_not_change_live_work_or_cleanup(self):
        active, silent = Projection(), Projection()
        for view in active, silent:
            view.deliver([A, B], {A: 1, B: 2})
        for _ in range(3):
            raw = active.save({B: 2})
            self.assertEqual(raw[HEADER.size:HEADER.size + ROW.size], bytes(ROW.size))
            self.assertEqual(vars(active), vars(silent))
        restored = Projection()
        restored.restore(raw, {B: 2})
        for view in active, silent, restored:
            before = view.work
            self.assertEqual(view.deliver([C, B], {B: 2, C: 3}), [FIRST + 2, FIRST + 1])
            self.assertEqual(view.work - before, 8)
            self.assertEqual(view.rows, active.rows)

    def test_authenticated_profile_and_row_validation(self):
        view = Projection()
        grants = {A: 5, B: 6}
        view.deliver([A, B], grants)
        saved = view.save(grants)
        self.assertEqual(len(saved), 64 + 2 * 24)
        for other in (Projection(OTHER), Projection(capacity=8192), Projection(quota=1)):
            self.assertRaises(ValueError, other.restore, saved, grants)
        self.assertRaises(ValueError, view.restore, saved, {A: 5, B: 7})
        for offset, value in ((32, 1), (48, 1), (52, 0), (56, 1), (65, 0),
                              (69, 16), (77, 16), (80, 0), (88, 0), (88, 2)):
            bad = bytearray(saved)
            bad[offset] = value
            with self.subTest(offset=offset):
                self.assertRaises(ValueError, view.restore, bad, grants)
        self.assertRaises(ValueError, view.restore, saved[:96] + saved[72:88], grants)
        self.assertEqual(saved, view.save(grants))

    def test_suffix_coexistence_zero_low_word_and_saved_horizon(self):
        for capacity in (4096, 8192):
            view = Projection(capacity=capacity)
            grants = {A: 1, B: 1}
            view.forecast(40 * 366 * 86400 * 60 * 64)
            view.deliver([A], grants)
            view.frontier = (524288 - 1) * capacity  # Skip released disclosures
            wire, = view.deliver([B], grants)
            self.assertEqual(wire, 0x433CB00100000000)
            self.assertEqual(struct.pack("<d", float(wire - (0x433 << 52) + 2**52)),
                             struct.pack("<Q", wire))
            self.assertEqual([view.resolve(w, grants) for w in (FIRST, wire)], [A, B])
            view.deliver([], {})
            view.frontier = capacity * MAX_GEN - 1
            restored = Projection(capacity=capacity)
            restored.restore(view.save({}), {})
            self.assertRaises(OverflowError, restored.forecast, 2)
            last = BASE | (MAX_GEN << 13) | (capacity - 1)
            self.assertEqual(restored.deliver([A, A], grants), [last, last])
            self.assertRaises(OverflowError, restored.deliver, [B], grants)
            for bad in (0, BASE | 1, FIRST ^ (1 << 44), FIRST | (1 << 63)):
                self.assertRaises(ValueError, restored.resolve, bad, grants)

    def test_witness_novelty_under_forced_bloom_collision(self):
        def trace(records):
            proofs, pushes = [], []
            view = witness_view(proofs)
            for key, support, allowed in records:
                if not allowed:
                    continue
                proofs.append(Proof(key.encode(), support))
                updated = witness_view(proofs)
                if updated != view:
                    pushes.append((key, updated[1]))
                    view = updated
            return pushes

        first, second = ("left", 8192, True), ("right", 4096, True)
        expected = [("left", 8192), ("right", 11264)]
        self.assertEqual(trace([first, second]), expected)
        self.assertEqual(trace([first, ("private", 12000, False), second, first]), expected)

    def test_shared_fact_withdrawal_and_restore(self):
        # X is shared. Y is private to observer 11. Force distinct Bloom buckets.
        x, y = Proof(b"X", 4096), Proof(b"Y", 16384)
        options = dict(cap=32767, bucket={b"X": 3, b"Y": 5}.__getitem__)
        headers = {i: PROOF_HEADER.pack(p.revision, len(p.key), p.support, 0) + p.key
                   for i, p in enumerate((x, y), 1)}
        rx, ry = MEMBERSHIP.pack(1), MEMBERSHIP.pack(2)
        before, after = {11: rx + ry, 12: rx}, {11: rx, 12: rx}
        self.assertEqual(sum(map(len, before.values())) + sum(map(len, headers.values())),
                         8 * 3 + 16 * 2 + 2)  # Excludes owner bindings and revision fences
        group = True, 7, (11, 12)
        single = False, 11, (11,)

        def fact(binding, confidence=0, mask=0):
            group_kind, target, _ = binding
            root = 0x9001 | (AUDIENCE if group_kind else 0) | ((confidence >> 14) << 11)
            return FACT.pack(9, target, 1, 3, root, mask, 17, 0x8000 | (confidence & 0x3fff))

        def restore(raw, binding, memberships, retired=None):
            return restore_witnesses(raw, binding, memberships, headers, retired=retired, **options)

        row = fact(group)
        self.assertEqual(len(row), 20)
        original = restore(row, group, before)
        self.assertEqual(original, {11: ([x, y], 18432, 40), 12: ([x], 4096, 8)})
        # A restricted reader of observer 11 sees only X.
        self.assertEqual(witness_view([p for p in original[11][0] if p.key == x.key],
                                      **options), original[12])
        retired = {y.key: y.revision}
        restored = restore(row, group, after, retired)
        replayed = {r: witness_view(view[0], retired=retired, **options)
                    for r, view in original.items()}
        self.assertEqual(restored, replayed)
        self.assertEqual([r for r in replayed if replayed[r] != original[r]], [11])
        self.assertEqual(restored[11], original[12])
        self.assertRaises(ValueError, restore, row, group, before, retired)
        self.assertRaises(ValueError, restore, row, group, {11: rx})
        self.assertEqual(restore(row, group, {11: b"", 12: rx})[11], ([], 0, 0))
        for pair in ((1, 0), (1 << 14, 0), (0, 8), (4096, 8)):
            self.assertRaises(ValueError, restore, fact(group, *pair), group, after)

        one_member = True, 11, (11,)
        self.assertEqual(restore(fact(one_member), one_member, {11: rx})[11], restored[11])
        self.assertRaises(ValueError, restore, fact(one_member, 4096, 8), one_member, {11: rx})
        self.assertRaises(ValueError, restore, fact(one_member), single, {11: b""})
        direct = fact(single, *original[11][1:])
        self.assertEqual(restore(direct, single, {11: rx + ry})[11], original[11])
        self.assertRaises(ValueError, restore, direct, single, {11: rx}, retired)
        self.assertEqual(restore(fact(single, 4096, 8), single, {11: rx}, retired)[11],
                         restored[11])

    def test_damaged_membership_is_refused(self):
        proofs = [PROOF_HEADER.pack(1, 1, 4096, 0) + key for key in (b"X", b"Y")]
        binding = True, 7, (11,)
        fact = FACT.pack(9, 7, 1, 3, 0x9001 | AUDIENCE, 0, 17, 0x8000)

        def restore(column, headers=proofs, raw=fact):
            return restore_witnesses(raw, binding, {11: column}, headers)

        refs = [MEMBERSHIP.pack(i) for i in range(3)]
        good = refs[0] + refs[1]
        for headers in (proofs, dict(enumerate(proofs))):
            self.assertEqual([p.key for p in restore(good, headers)[11][0]], [b"X", b"Y"])
            for ref in (2, 60_000, 2**63, 2**64 - 1):
                self.assertRaises(ValueError, restore, MEMBERSHIP.pack(ref), headers)
        self.assertRaises(ValueError, restore, refs[0], [])
        for size in (1, 3, 7, 9, 15):
            self.assertRaises(ValueError, restore, good[:size])
        with self.assertRaisesRegex(ValueError, "membership extent"):
            restore(good + refs[0])  # one more than the proofs
        self.assertRaises(ValueError, restore, refs[1] + refs[0])
        self.assertRaises(ValueError, restore, refs[0] * 2)
        for size in range(len(proofs[0])):
            self.assertRaises(ValueError, restore, refs[0], [proofs[0][:size]])
        self.assertRaises(ValueError, restore, refs[0], [proofs[0] + b"!"])
        for raw in (b"", fact[:-1], fact + b"\0"):
            self.assertRaises(ValueError, restore, good, raw=raw)

    def test_non_associative_witness_support_and_recovery(self):
        a, b, c = Proof(b"A", 1000), Proof(b"B", 2000), Proof(b"C", 3000)
        canonical = ([a, b, c], 5670, 8)
        self.assertEqual(confidence([a.support, c.support, b.support]), 5671)
        for order in itertools.permutations([a, b, c]):
            self.assertEqual(witness_view(order + (a,)), canonical)
        updated = Proof(b"B", 4000, revision=2, expiry=50)
        self.assertEqual(witness_view([a, c, updated, b])[1], 7432)
        remaining = ([a, c], 3909, 8)
        self.assertEqual(witness_view([a, b, c, updated], now=50), remaining)
        self.assertEqual(witness_view([a, c, b, b], retired={b.key: 1}), remaining)
        self.assertEqual(witness_view([a, b, c], now=100), ([], 0, 0))
        self.assertRaises(ValueError, witness_view, [b, updated, updated._replace(support=0)])
        self.assertEqual(witness_view([Proof(b"A", 32767)])[1], 16383)

        header = PROOF_HEADER
        # Save the immutable support, not the fused contribution at delivery.
        saved = [header.pack(p.revision, len(p.key), p.support, 0) + p.key
                 for p in canonical[0]]
        restored = []
        for row in saved:
            revision, size, support, zero = header.unpack_from(row)
            key = row[header.size:]
            self.assertEqual((size, zero), (len(key), 0))
            restored.append(Proof(key, support, revision))
        self.assertEqual(witness_view(restored), canonical)
        self.assertEqual(witness_view(restored, retired={b.key: 1}), remaining)
        root = Path(__file__).resolve().parents[1] / "subsystems"
        d23, = root.glob("*/m7-d23-*.md")
        d24, = root.glob("*/m7-d24-*.md")
        spec = d23.read_text(encoding="utf-8")
        for vector in (5670, 5671, 3909):
            self.assertIn(f"`{vector:,}`", spec)
        self.assertIn(f"8M + {header.size}P + K", d24.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
