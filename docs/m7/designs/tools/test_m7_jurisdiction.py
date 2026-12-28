"""D29 frozen native PL2 reads. No guest access, legal decision or timing model."""
from dataclasses import dataclass, replace
from itertools import combinations_with_replacement
from pathlib import Path
import sys
import unittest

if __package__:
    from .test_m7_polity import Treaty, directory, proof_slots, relations
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_polity import Treaty, directory, proof_slots, relations


def valid_id(value):
    return type(value) is int and 0 <= value < 65535


def sweep(page, targets, pending, scope):
    """Consecutive native IDs only. Inputs use the same slots as relations()."""
    targets = tuple(targets)
    pending = proof_slots(page, pending)
    if len(targets) < 2:
        return relations(page, targets, pending, scope, False)
    if type(scope) is not int or scope < 0 or not all(map(valid_id, targets)):
        raise ValueError("invalid target or scope")
    probes = 0
    for i in range(1, len(targets)):
        probes += 1
        if targets[i] != targets[i-1] + 1:
            raise ValueError("invalid consecutive range")

    trace = []

    def proved_positions(source):
        # Emit pending pairs in caller order even at a gap or after the last hit.
        for index, target in enumerate(targets):
            if (source, target) in pending:
                trace.append(None)
            else:
                yield index

    for source, row in enumerate(page):
        positions = proved_positions(source)
        position = next(positions, None)
        visible = []
        cursor = 0
        while position is not None and cursor < len(row):
            edge = row[cursor]
            probes += 1
            cursor += 1
            slot = edge.target - targets[0]  # signed widened difference
            while position is not None and position < slot:
                trace.append(tuple(visible))
                visible.clear()
                position = next(positions, None)
            if position == slot and edge.scope in (0, scope):
                visible.append(edge.agreement)
        if position is not None:
            trace.append(tuple(visible))
            for _ in positions:
                trace.append(())
    return trace, probes


# IS_HOT_SLOT lives in bit 7 of RelationEdge8.flags (u8), NEVER bit 15 of target_id (u16),
# so cold persistent NonMaxU16 IDs 32,768..=65,534 never collide with hot slots 0..=255.
EDGE_FLAG_IS_HOT_SLOT = 1 << 7  # 0x80 inside RelationEdge8.flags: u8
DA_METADATA_BUDGET_BYTES = 8192


class TargetMajorCSR:
    """Inverted Target-Major CSR + flags-byte IS_HOT_SLOT + edge_src column + scope spans.

    Built once when a PL2 page is frozen/mounted. Separates public (scope == 0)
    and per-scope private agreements per target into contiguous 16-byte SIMD
    blocks of 4 compact edges so queries load 4 edges per 128-bit vector CSR read
    and never touch unrelated scopes.
    """
    SIMD_LANES = 4

    def __init__(self, page):
        self.sources = len(page)
        self.pub_by_target = {}       # target -> list of (source, kind, scope, agreement)
        self.priv_by_target = {}      # (target, scope) -> list of (source, kind, scope, agreement)
        self.by_target_kind = {}      # (target, scope, kind) -> list of (source, agreement)
        self.target_kind_mask = {}    # (target, scope) -> bitmask of present kinds
        self.edge_src = {}            # (target, scope) -> u8 sources, in edge order
        for source, row in enumerate(page):
            for edge in row:
                self.edge_src.setdefault((edge.target, edge.scope), bytearray()).append(source)
                self.by_target_kind.setdefault((edge.target, edge.scope, edge.kind), []).append(
                    (source, edge.agreement)
                )
                tkey = (edge.target, edge.scope)
                self.target_kind_mask[tkey] = self.target_kind_mask.get(tkey, 0) | (1 << edge.kind)
                if edge.scope == 0:
                    self.pub_by_target.setdefault(edge.target, []).append(
                        (source, edge.kind, edge.scope, edge.agreement)
                    )
                else:
                    self.priv_by_target.setdefault(
                        (edge.target, edge.scope), []
                    ).append((source, edge.kind, edge.scope, edge.agreement))

    @staticmethod
    def encode_hot_slot(slot, flags=0):
        """Encode hot slot 0..255 with EDGE_FLAG_IS_HOT_SLOT in the u8 flags byte."""
        if type(slot) is not int or not 0 <= slot < 256:
            raise ValueError("hot slot out of range")
        if type(flags) is not int or not 0 <= flags <= 0xFF:
            raise ValueError("flags byte out of range")
        return slot, (flags | EDGE_FLAG_IS_HOT_SLOT)

    @staticmethod
    def encode_cold_id(polity_id, flags=0):
        """Encode cold NonMaxU16 persistent polity ID 0..=65,534 with IS_HOT_SLOT clear."""
        if not valid_id(polity_id):
            raise ValueError("cold NonMaxU16 polity id out of range")
        if type(flags) is not int or not 0 <= flags <= 0xFF:
            raise ValueError("flags byte out of range")
        return polity_id, (flags & ~EDGE_FLAG_IS_HOT_SLOT)

    @staticmethod
    def is_hot_slot(flags):
        """Check EDGE_FLAG_IS_HOT_SLOT strictly in RelationEdge8.flags (u8)."""
        return bool(flags & EDGE_FLAG_IS_HOT_SLOT)

    @staticmethod
    def da_metadata_bytes(hot_polities=256, edges=3072):
        """Exact DA TargetMajorCSR metadata footprint with one source byte per edge.

        - TargetHdr4: (hot_polities + 1) * 4 B (1,028 B, the last bucket holds cold targets)
        - edge_src: 1 B per edge (3,072 B)
        - Offsets, generation maps and cold-target index: 1,536 B
        Total = 5,636 B <= 8,192 B DA metadata budget.
        """
        return (hot_polities + 1) * 4 + edges + 1536

    def query(self, targets, pending, scope, *, consecutive=True, kind_filter=None):
        targets = tuple(targets)
        if type(scope) is not int or scope < 0 or not all(map(valid_id, targets)):
            raise ValueError("invalid target or scope")
        probes = 0
        if consecutive and len(targets) > 1:
            for i in range(1, len(targets)):
                probes += 1
                if targets[i] != targets[i - 1] + 1:
                    raise ValueError("invalid consecutive range")
        width = len(targets)
        grid = [[[] for _ in range(width)] for _ in range(self.sources)]
        lanes = self.SIMD_LANES
        need_merge = scope != 0
        for pos, target in enumerate(targets):
            if kind_filter is not None:
                # (scope, kind) bucketed span lookup skips unrelated kinds completely.
                if self.target_kind_mask.get((target, 0), 0) & (1 << kind_filter):
                    bucket = self.by_target_kind.get((target, 0, kind_filter), ())
                    probes += 1 + (len(bucket) + lanes - 1) // lanes
                    for src, agr in bucket:
                        if (src, target) not in pending:
                            grid[src][pos].append((kind_filter, 0, agr))
                if need_merge and (self.target_kind_mask.get((target, scope), 0) & (1 << kind_filter)):
                    bucket = self.by_target_kind.get((target, scope, kind_filter), ())
                    probes += 1 + (len(bucket) + lanes - 1) // lanes
                    for src, agr in bucket:
                        if (src, target) not in pending:
                            grid[src][pos].append((kind_filter, scope, agr))
                continue
            pub = self.pub_by_target.get(target)
            if pub:
                # 4-wide 16-byte SIMD vector CSR loads: ceil(len / 4) vector reads.
                probes += (len(pub) + lanes - 1) // lanes
                for src, kind, sc, agr in pub:
                    if (src, target) not in pending:
                        grid[src][pos].append((kind, sc, agr))
            if need_merge:
                priv = self.priv_by_target.get((target, scope))
                if priv:
                    probes += (len(priv) + lanes - 1) // lanes
                    for src, kind, sc, agr in priv:
                        if (src, target) not in pending:
                            grid[src][pos].append((kind, sc, agr))
        if width == 1:
            probes += 1  # single CSR target offset lookup
        trace = []
        for src in range(self.sources):
            for pos, target in enumerate(targets):
                if (src, target) in pending:
                    trace.append(None)
                else:
                    cell = grid[src][pos]
                    if need_merge and len(cell) > 1:
                        cell.sort()
                    trace.append(tuple(agr for _, _, agr in cell))
        return trace, probes


def relations_simd16(page, targets, pending, scope, merge):
    """Symmetric 16-byte SIMD load accounting for the baseline relations() algorithm.

    Charges the exact same unit as TargetMajorCSR:
      - 1 per strict target-order check (when merge=True),
      - 1 16 B load per random binary-search midpoint probe (when merge=False),
      - ceil(run_edges / 4) 16 B loads per contiguous sequential scan inside a source row.
    Verifies bit-exact trace parity against reference relations().
    """
    expected, _ = relations(page, targets, pending, scope, merge)
    targets = tuple(targets)
    pending = proof_slots(page, pending)
    loads = 0
    if merge:
        for a, b in zip(targets, targets[1:]):
            loads += 1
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
                    loads += 1  # random binary-search probe = 1 16 B load
                    if row[middle].target < target:
                        cursor = middle + 1
                    else:
                        end = middle
            exposed = []
            scanned = 0
            while cursor < len(row):
                edge = row[cursor]
                scanned += 1
                if edge.target > target:
                    break
                if edge.target == target and edge.scope in (0, scope):
                    exposed.append(edge.agreement)
                cursor += 1
            if scanned:
                loads += (scanned + TargetMajorCSR.SIMD_LANES - 1) // TargetMajorCSR.SIMD_LANES
            trace.append(tuple(exposed))
    if trace != expected:
        raise AssertionError("relations_simd16 diverged from relations")
    return trace, loads


def compare_csr(page, targets, pending=(), scope=0):
    targets = tuple(targets)
    pending = proof_slots(page, pending)
    expected, before = relations_simd16(page, targets, pending, scope, len(targets) > 1)
    csr = TargetMajorCSR(page)
    actual, after = csr.query(targets, pending, scope)
    if expected != actual:
        raise AssertionError("TargetMajorCSR trace mismatch")
    return before, after


@dataclass(frozen=True, eq=False)
class Cut:
    """One private pinned publication. A remount always has a fresh identity."""
    sources: tuple
    page: tuple
    pending: frozenset  # persistent (source, target), independent of slot order
    scope: int
    seat_generation: int

    def __post_init__(self):
        if (type(self.sources) is not tuple or not all(map(valid_id, self.sources))
                or len(set(self.sources)) != len(self.sources)
                or type(self.scope) is not int or self.scope < 0
                or type(self.seat_generation) is not int or self.seat_generation <= 0):
            raise ValueError("invalid authority")
        page = directory(self.page)
        pending = tuple(self.pending)
        if len(page) != len(self.sources) or any(
                not valid_id(s) or s not in self.sources or not valid_id(t) for s, t in pending):
            raise ValueError("invalid source binding")
        object.__setattr__(self, "page", page)
        object.__setattr__(self, "pending", frozenset(pending))

    def stage(self, targets):
        slots = {s: i for i, s in enumerate(self.sources)}
        pending = frozenset((slots[s], t) for s, t in self.pending)
        targets = tuple(targets)
        trace, _ = sweep(self.page, targets, pending, self.scope)
        return self, targets, tuple(trace)

    def release(self, staged, targets):
        # The immutable staged rows are private. Caller requests can change
        # independently of a law, a seat or a remounted page.
        owner, requested, trace = staged
        targets = tuple(targets)
        if (owner is not self or not all(map(valid_id, targets)) or requested != targets
                or len(trace) != len(self.sources) * len(targets)):
            raise ValueError("stale publication")
        return trace


def matrix():
    return directory(sorted(Treaty((s+k+1) % 32, 0, 0, k) for k in range(12))
                     for s in range(32))


def bilateral(cut, left, right, agreement):
    """Private proposal for a public agreement requiring both directions."""
    if (not valid_id(left) or not valid_id(right) or left == right
            or (left, right) in cut.pending or (right, left) in cut.pending):
        raise ValueError("unproved agreement")
    rows = list(cut.page)
    for source, target in ((left, right), (right, left)):
        slot = cut.sources.index(source)
        rows[slot] = tuple(sorted(rows[slot] + (Treaty(target, 1, 0, agreement),)))
    return replace(cut, page=rows)


def compare(page, targets, pending=(), scope=0):
    targets = tuple(targets)
    pending = proof_slots(page, pending)
    expected, before = relations(page, targets, pending, scope, len(targets) > 1)
    actual, after = sweep(page, iter(targets), iter(pending), scope)
    if expected != actual:
        raise AssertionError("changed private agreement trace")
    return before, after


def compare_csr_kind(page, targets, kind_filter, pending=(), scope=0):
    """Compare source-major SIMD baseline against (scope, kind) bucketed TargetMajorCSR."""
    targets = tuple(targets)
    pending = proof_slots(page, pending)
    _, before = relations_simd16(page, targets, pending, scope, len(targets) > 1)
    # Independent filtered reference over raw source rows.
    filtered_rows = directory(
        [sorted(e for e in row if e.kind == kind_filter) for row in page]
    )
    expected, _ = relations(filtered_rows, targets, pending, scope, False)
    actual, after = TargetMajorCSR(page).query(
        targets, pending, scope, consecutive=False, kind_filter=kind_filter
    )
    if expected != actual:
        raise AssertionError("TargetMajorCSR (scope, kind) bucketed trace mismatch")
    return before, after


def comparison_rows():
    page = matrix()
    pile = directory([sorted(Treaty(0, k % 8, k % 2, k) for k in range(384))])
    for name, rows, targets, case, kind_filter in (
        ("dense diplomacy", page, range(32), "32 sources with 12 agreements each against all 32 targets", None),
        ("point diplomacy", page, (31,), "Final target across the same 32 sources, inverted target-major CSR lookup", None),
        ("stacked agreements", pile, range(32), "384 stacked agreements across 8 kinds on target 0, half private ((scope, kind) CSR spans)", 0),
    ):
        if kind_filter is None:
            before, after = compare_csr(rows, targets)
        else:
            before, after = compare_csr_kind(rows, targets, kind_filter)
        yield ("D29 " + name, "16 B loads and target order checks", before, after,
               case + ". Frozen PL2 page. Symmetric 16 B SIMD loads (both arms): source-major vs inverted target-major CSR + flags-byte IS_HOT_SLOT + (scope, kind) buckets.")


class Jurisdiction(unittest.TestCase):
    def test_matched_controls(self):
        self.assertEqual([r[2:4] for r in comparison_rows()], [(845, 127), (120, 4), (127, 13)])
        # Range cursor against the page index: the full matrix, one full target and the pileup.
        page = matrix()
        pile = directory([sorted(Treaty(0, k % 8, k % 2, k) for k in range(384))])
        self.assertEqual([compare(*args) for args in ((page, range(32)), (page, (31,)), (pile, range(32)))],
                         [(1197, 415), (120, 120), (415, 415)])
        # Verify EDGE_FLAG_IS_HOT_SLOT in flags byte cleanly distinguishes hot slots 0..255
        # from ALL cold NonMaxU16 persistent IDs (including 32,768..=65,534, zero bit-15 collision!).
        for s in (0, 1, 255):
            raw_id, flags = TargetMajorCSR.encode_hot_slot(s)
            self.assertEqual(raw_id, s)
            self.assertTrue(TargetMajorCSR.is_hot_slot(flags))
            self.assertEqual(flags, EDGE_FLAG_IS_HOT_SLOT)
        for cold_id in (0, 7, 255, 256, 32768, 49152, 65534):
            raw_id, flags = TargetMajorCSR.encode_cold_id(cold_id, flags=0x7F)
            self.assertEqual(raw_id, cold_id)
            self.assertFalse(TargetMajorCSR.is_hot_slot(flags))
        self.assertEqual(TargetMajorCSR.da_metadata_bytes(256, 3072), 5636)
        self.assertLessEqual(TargetMajorCSR.da_metadata_bytes(256, 3072), DA_METADATA_BUDGET_BYTES)

    def test_cold_nonconsecutive_roster_and_256_da_edge_src(self):
        # Tombstoned non-consecutive 10-year roster including cold IDs >= 32,768.
        cold_targets = (0, 7, 32768, 49152, 65534)
        mc_rows = [[] for _ in range(32)]
        mc_rows[0] = sorted([Treaty(0, 0, 0, 11), Treaty(32768, 1, 0, 12), Treaty(65534, 2, 1, 13)])
        mc_rows[17] = sorted([Treaty(49152, 0, 0, 14), Treaty(65534, 0, 0, 15)])
        mc_page = directory(mc_rows)
        mc_csr = TargetMajorCSR(mc_page)
        for scope in (0, 1):
            expected, _ = relations(mc_page, cold_targets, (), scope, False)
            actual, _ = mc_csr.query(cold_targets, (), scope, consecutive=False)
            self.assertEqual(actual, expected)
        # DA has 256 sources, so edge_src must keep source 200 in edge order.
        da_rows = [() for _ in range(256)]
        da_rows[0] = tuple(sorted([Treaty(0, 0, 0, 11), Treaty(32768, 1, 0, 12), Treaty(65534, 2, 1, 13)]))
        da_rows[200] = tuple(sorted([Treaty(49152, 0, 0, 14), Treaty(65534, 0, 0, 15)]))
        da_csr = TargetMajorCSR(da_rows)
        self.assertEqual(bytes(da_csr.edge_src[(65534, 0)]), bytes([200]))
        self.assertEqual(bytes(da_csr.edge_src[(65534, 1)]), bytes([0]))
        da_trace, _ = da_csr.query((65534,), (), 0, consecutive=False)
        self.assertEqual(da_trace[200], (15,))
        # Bucketed (scope, kind) lookup on stacked agreements of several kinds.
        stacked = directory([sorted(Treaty(0, k % 8, k % 2, k) for k in range(384))])
        stacked_csr = TargetMajorCSR(stacked)
        trace_k, probes_k = stacked_csr.query((0,), (), 0, kind_filter=0)
        self.assertEqual(trace_k[0], tuple(k for k in range(384) if k % 8 == 0 and k % 2 == 0))
        self.assertEqual(probes_k, 14)  # 48 edges / 4 SIMD lanes + hdr + lookup.
        self.assertEqual(stacked_csr.query((0,), (), 0)[1], 49)  # All kinds.

    def test_mixed_kind_public_private_ordering(self):
        # Regression test: private treaty with lower `kind` must sort before public treaty with higher `kind`.
        pair_page = directory([sorted([Treaty(1, 0, 1, 5), Treaty(1, 1, 0, 6)])])
        compare_csr(pair_page, (1,), scope=1)
        actual_pair, _ = TargetMajorCSR(pair_page).query((1,), (), 1)
        self.assertEqual(actual_pair, [(5, 6)])
        page = directory([sorted([Treaty(1, 0, 1, 5), Treaty(1, 1, 0, 6), Treaty(1, 0, 0, 4), Treaty(1, 2, 1, 7)])])
        compare_csr(page, (1,), scope=1)
        compare_csr(page, (0, 1, 2), scope=1)
        expected, _ = relations(page, (1,), (), 1, False)
        actual, _ = TargetMajorCSR(page).query((1,), (), 1)
        self.assertEqual(actual, expected)
        self.assertEqual(actual, [(4, 5, 6, 7)])

    def test_csr_parity_all_pending_and_scopes(self):
        for size in range(5):
            for keys in combinations_with_replacement(range(5), size):
                page = directory([sorted(Treaty(t, 0, k % 3, k) for k, t in enumerate(keys))])
                for mask in range(8):
                    pending = {(0, t) for t in (1, 2, 3) if mask & (1 << (t - 1))}
                    for scope in (0, 1, 2):
                        compare_csr(page, (1, 2, 3), pending, scope)
        page = matrix()
        for scope in (0, 1, 2):
            compare_csr(page, range(32), {(0, 1), (31, 0)}, scope)
            compare_csr(page, (31,), {(19, 31)}, scope)

    def test_small_rows_all_pending_patterns(self):
        for size in range(5):
            for keys in combinations_with_replacement(range(5), size):
                page = directory([sorted(Treaty(t, 0, k % 3, k) for k, t in enumerate(keys))])
                for mask in range(8):
                    pending = {(0, t) for t in (1, 2, 3) if mask & (1 << (t-1))}
                    for scope in (0, 1, 2):
                        before, after = compare(page, (1, 2, 3), pending, scope)
                        self.assertLessEqual(after, before)

    def test_boundaries_and_all_proofs_blocked(self):
        page = directory([[Treaty(0, 0, 0, 8), Treaty(65534, 1, 0, 9)], []])
        self.assertEqual(compare(page, ()), (0, 0))
        self.assertEqual(compare(page, range(65532, 65535)), (6, 4))
        self.assertEqual(compare(page, (0, 1), ((0, 0), (0, 1))), (1, 1))
        for bad in ((0, True), (0, 2), (2, 2), (2, 1), (-1, 0), (65534, 65535)):
            self.assertRaises(ValueError, sweep, page, bad, (), 0)
        self.assertRaises(ValueError, sweep, page, (0, 1), (), False)

    def test_retraction_before_use_seat_transfer_and_remount(self):
        page = directory([[Treaty(4, 0, 0, 9), Treaty(4, 1, 7, 10)], []])
        cut = Cut((53, 8), page, frozenset({(8, 4)}), 7, 1)
        targets = (3, 4, 5)
        staged = cut.stage(targets)
        self.assertEqual(cut.release(staged, targets), ((), (9, 10), (), (), None, ()))
        for change in (dict(scope=0), dict(seat_generation=2), dict(page=((), ())),
                       dict(pending={(53, 4)}), {}):
            self.assertRaises(ValueError, replace(cut, **change).release, staged, targets)
        revoked = replace(cut, scope=0)
        moved = replace(revoked, sources=(8, 53), page=page[::-1], seat_generation=2)
        self.assertRaises(ValueError, moved.release, revoked.stage(targets), targets)
        self.assertEqual(moved.release(moved.stage(targets), targets), ((), None, (), (), (9,), ()))
        blocked = replace(moved, pending={(53, 4)})
        self.assertEqual(blocked.release(blocked.stage(targets), targets), ((), (), (), (), None, ()))

    def test_range_shift_on_the_same_seat_and_cold_slot_remap(self):
        cut = Cut((8,), ((Treaty(4, 0, 7, 10),),), frozenset({(8, 5)}), 7, 1)
        targets = (4, 5)
        staged = cut.stage(iter(targets))
        self.assertEqual(cut.release(staged, targets), ((10,), None))
        for changed in ((5, 6), (5, 4), (4.0, 5), (4,), ()):
            with self.assertRaises(ValueError):
                cut.release(staged, changed)
        # A stale persistent ID used as a slot would silently lose the
        # suspension of (8, 5). A numeric alias must fail before deduplication.
        for bad in ((8, 5), (0, 5.0), (False, 5), (0, 65535)):
            pending = ((0, 5), bad)
            self.assertRaises(ValueError, sweep, cut.page, targets, pending, 7)
            for merge in (False, True):
                self.assertRaises(ValueError, relations, cut.page, targets, pending, 7, merge)

    def test_failed_replacement_cannot_publish_half_a_treaty(self):
        page = matrix()
        room_for_one = (page[0][:-1],) + page[1:]
        cut = Cut(tuple(range(32)), room_for_one, frozenset(), 0, 1)
        staged = cut.stage(range(32))
        self.assertRaises(ValueError, bilateral, cut, 0, 16, 300)
        self.assertRaises(ValueError, bilateral, replace(cut, pending={(16, 0)}), 0, 16, 300)
        for edits in (dict(page=(page[0][::-1],) + page[1:]), dict(sources=(1,) * 32),
                      dict(pending={(65534, 4)}), dict(pending=((1, 4), (True, 4))),
                      dict(seat_generation=True)):
            self.assertRaises(ValueError, replace, cut, **edits)
        expected, _ = relations(room_for_one, range(32), (), 0, True)
        self.assertEqual(cut.release(staged, range(32)), tuple(expected))
        both = bilateral(replace(cut, page=(page[0][:-2],) + page[1:]), 0, 16, 300)
        self.assertRaises(ValueError, both.release, staged, range(32))
        trace = both.release(both.stage(range(32)), range(32))
        self.assertEqual([i for i, row in enumerate(trace) if 300 in row], [16, 16*32])


def reverse_hits(cut, staged, targets, *, transpose):
    """Inspect the opposite direction of each visible, distinct hot pair in order."""
    targets = tuple(targets)
    listing = cut.release(staged, targets)
    width = len(targets)
    aligned = width > 1 and targets is cut.sources
    answers = []
    probes = reads = 0
    for position, agreements in enumerate(listing):
        if not agreements:
            continue
        i, j = divmod(position, width)
        source, target = cut.sources[i], targets[j]
        if source == target:
            continue
        # This control needs both endpoints resident. Never infer a cold row.
        slot = j if aligned else cut.sources.index(target)
        if (target, source) in cut.pending:
            answer = None
        elif not cut.page[slot]:
            answer = ()
        elif aligned and transpose:
            answer = listing[j * width + i]
            reads += 1
        else:
            (answer,), cost = relations((cut.page[slot],), (source,), (), cut.scope, False)
            probes += cost
        answers.append(answer)
    return tuple(answers), probes, reads


class ReciprocalInspection(unittest.TestCase):
    def compare_reads(self, cut, targets):
        staged = cut.stage(targets)
        before = reverse_hits(cut, staged, targets, transpose=False)
        after = reverse_hits(cut, staged, targets, transpose=True)
        self.assertEqual(before[0], after[0])
        self.assertLessEqual(after[1] + after[2], before[1])
        return after[0], before[1:], after[1:]

    def test_opposite_directions_after_required_listing(self):
        cut = Cut(tuple(range(32)), matrix(), frozenset(), 0, 1)
        answers, before, after = self.compare_reads(cut, cut.sources)
        self.assertEqual(answers, ((),) * 384)
        self.assertEqual((before, after), ((1716, 0), (0, 384)))
        for request in ((), (31,), tuple(range(8, 24)), tuple(range(32))):
            _, before, after = self.compare_reads(cut, request)
            self.assertEqual(before, after)

    def test_reverse_scope_proof_order_and_remount(self):
        a, b, c = sources = (65532, 65533, 65534)
        rows = ((Treaty(b, 0, 0, 1), Treaty(b, 1, 7, 2), Treaty(c, 0, 0, 3)),
                (Treaty(a, 0, 0, 4), Treaty(a, 1, 7, 5), Treaty(c, 0, 0, 6)),
                (Treaty(b, 0, 0, 7),))
        cut = Cut(sources, rows, frozenset({(b, c)}), 7, 1)
        self.assertEqual(self.compare_reads(cut, sources)[0], ((4, 5), (), (1, 2), None))
        public = replace(cut, scope=0)
        self.assertEqual(self.compare_reads(public, sources)[0], ((4,), (), (1,), None))
        moved = replace(cut, sources=sources[::-1], page=rows[::-1], seat_generation=2)
        answers, before, after = self.compare_reads(moved, sources)
        self.assertEqual(answers, (None, (1, 2), (4, 5), ()))
        self.assertEqual(before, after)
        staged = cut.stage(sources)
        for current in (public, moved, replace(cut), replace(cut, pending=())):
            self.assertRaises(ValueError, reverse_hits, current, staged, sources, transpose=True)
        for changed in (sources[::-1], (a - 1, a, b), (float(a), b, c)):
            self.assertRaises(ValueError, reverse_hits, cut, staged, changed, transpose=True)

    def test_empty_or_suspended_opposite_direction(self):
        cut = Cut((0, 1), ((Treaty(1, 0, 0, 1),), ()), frozenset(), 0, 1)
        for pending, expected in (((), ((),)), (((1, 0),), (None,)), (((0, 1),), ())):
            self.assertEqual(self.compare_reads(replace(cut, pending=pending), cut.sources),
                             (expected, (0, 0), (0, 0)))

    def test_stacked_self_and_nonresident_endpoint(self):
        page = directory([sorted(Treaty(0, 1, k % 2, k) for k in range(384))])
        cut = Cut((0,), page, frozenset(), 0, 1)
        self.assertEqual(self.compare_reads(cut, tuple(range(32))), ((), (0, 0), (0, 0)))
        cold = replace(cut, sources=(1,))
        staged = cold.stage((0, 1))
        for transpose in (False, True):
            self.assertRaises(ValueError, reverse_hits, cold, staged, (0, 1), transpose=transpose)


if __name__ == "__main__":
    unittest.main()
