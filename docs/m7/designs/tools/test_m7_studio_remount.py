"""D20 and D41. One dev shard of resolved cell, material and texture sources.

Use --benchmark for host costs. The authoritative inputs are committed slot
edits or a complete replacement snapshot, never watcher hints.
"""
from hashlib import sha256
from pathlib import Path
from random import Random
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from .experiments import studio
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import studio


CELLS = 4096
SIZE = 3 * CELLS
TEXTURES = 2 * CELLS
LARGE = 64 * 1024
_TEXEL_SEAL = object()  # Private unforgeable seal minted strictly by TexelBuffer.load().


class TexelBuffer:
    """Immutable texel payload carrying its content digest in the asset header (all sizes)."""
    __slots__ = ("data", "content_digest", "_seal")

    def __init__(self, data, content_digest, *, _seal=None):
        object.__setattr__(self, "data", data)
        object.__setattr__(self, "content_digest", content_digest)
        object.__setattr__(self, "_seal", _seal)

    def __setattr__(self, name, value):
        raise AttributeError("TexelBuffer is immutable")

    def __eq__(self, other):
        return (type(other) is TexelBuffer and self.data == other.data
                and self.content_digest == other.content_digest)

    def __hash__(self):
        return hash((self.data, self.content_digest))

    @classmethod
    def load(cls, data):
        if type(data) is not bytes:
            raise ValueError("texel payload must be immutable bytes")
        return cls(data, sha256(b"TEXEL" + data).digest(), _seal=_TEXEL_SEAL)


class Source(NamedTuple):
    provider: int
    data: bytes
    refs: tuple = ()
    texels: object = None  # Optional TexelBuffer when content digest is stored in asset header.


class Snapshot(NamedTuple):
    sources: tuple
    parents: tuple
    tree: studio.CellTree
    textures: tuple = ()  # Only present with a reserved dev texture digest index.


class Change(NamedTuple):
    snapshot: Snapshot
    dirty: frozenset
    hashes: int
    path: str


def at(pages, i):
    return pages[i // 64][i % 64]


def validate(i, row):
    if type(i) is not int or not 0 <= i < SIZE:
        raise ValueError("bad ordinal")
    if row is None:
        return
    if (type(row) is not Source or type(row.data) is not bytes
            or type(row.provider) is not int or not 0 <= row.provider < 1 << 32
            or type(row.refs) is not tuple
            or any(type(k) is not int or not 0 <= k < SIZE or k // CELLS != i // CELLS + 1
                   for k in row.refs)
            or len(row.refs) != len(set(row.refs))):
        raise ValueError("invalid source or dependency")
    if row.texels is not None:
        tb = row.texels
        if (type(tb) is not TexelBuffer or type(tb.data) is not bytes
                or (tb.data is not row.data and tb.data != row.data)
                or type(tb.content_digest) is not bytes or len(tb.content_digest) != 32
                or tb._seal is not _TEXEL_SEAL):
            raise ValueError("invalid or forged texel digest")


def canonical(pages, i, memo=None, textures=(), *, content_mode=False):
    """Length-delimited source, provider and ordered dependency identities."""
    row = at(pages, i)
    if row is None:
        return b""
    if textures and i >= TEXTURES:
        cached = at(textures, i - TEXTURES)
        if cached and cached[0] == i and cached[1] is row:
            return cached[2]
    header = i.to_bytes(2, "little") + row.provider.to_bytes(4, "little") + len(row.data).to_bytes(8, "little")
    if i >= TEXTURES and (content_mode or row.texels is not None):
        if row.texels is not None:
            content_digest = row.texels.content_digest
        else:
            content_digest = sha256(b"TEXEL" + row.data).digest()
        h = sha256(header + content_digest)
    elif len(row.data) >= LARGE:
        h = sha256(header)
        h.update(row.data)
    else:
        h = sha256(header + row.data)
    for ref in row.refs:
        if memo is None:
            child = canonical(pages, ref, content_mode=content_mode)
        else:
            if ref not in memo:
                memo[ref] = canonical(pages, ref, memo, textures, content_mode=content_mode)
            child = memo[ref]
        if not child:
            raise ValueError("missing dependency")
        h.update(child)
    return h.digest()


def texture_index(previous, pages, changes, memo):
    """Keep only large immutable terminal sources. Never retain transitive hashes."""
    if not previous:
        return ()
    pending = {}
    for i in changes:
        if i >= TEXTURES and at(previous, i - TEXTURES):
            pending[i - TEXTURES] = None  # Includes deletions and unreachable replacements.
    for i, digest in memo.items():
        if i >= TEXTURES:
            row = at(pages, i)
            cached = at(previous, i - TEXTURES)
            if len(row.data) >= LARGE and (not cached or cached[0] != i or cached[1] is not row):
                pending[i - TEXTURES] = (i, row, digest)
    return studio._patch(previous, pending.items()) if pending else previous


def build(rows, *, reuse=True, retain=False, content_mode=False):
    """Fresh load. Validate even dependencies of currently unused materials."""
    rows = tuple(rows)
    if len(rows) != SIZE:
        raise ValueError("incomplete shard")
    parents = [[] for _ in rows]
    for i, row in enumerate(rows):
        validate(i, row)
        if row is not None:
            for k in row.refs:
                if rows[k] is None:
                    raise ValueError("missing dependency")
                parents[k].append(i)
    sources = studio._chunks(rows)
    # Fully independent chains cannot amortize any extra digest storage.
    memo = {} if retain or (reuse and any(len(group) > 1 for group in parents)) else None
    tree = studio.CellTree.build(canonical(sources, i, memo, content_mode=content_mode) for i in range(CELLS))
    textures = texture_index(((None,) * 64,) * 64, sources, (), memo) if retain else ()
    del memo
    return Snapshot(sources, studio._chunks(list(map(tuple, parents))), tree, textures)


def patch_parents(base, changes):
    # Copy shared adjacency lists only once even when a batch rewires many users.
    pending = {}
    for i, row in changes.items():
        old = at(base.sources, i)
        before = old.refs if old else ()
        after = row.refs if row else ()
        if before == after:
            continue
        targets = set(after)
        for k in set(before) ^ targets:
            if k not in pending:
                pending[k] = set(at(base.parents, k))
            if k in targets:
                pending[k].add(i)
            else:
                pending[k].remove(i)
    if not pending:
        return base.parents
    return studio._patch(base.parents, ((k, tuple(sorted(ids))) for k, ids in pending.items()))


def scan(old, new):
    """Independent comparison in topological order, including removed rows."""
    dirty = set()
    for page in reversed(range(len(old))):
        # Each dependency points into a strictly later tier. Within one
        # page order is arbitrary. Recheck only rows potentially affected.
        for i, (a, b) in enumerate(zip(old[page], new[page]), 64*page):
            if a != b or (b is not None and not dirty.isdisjoint(b.refs)):
                if b is not None and any(at(new, k) is None for k in b.refs):
                    raise ValueError("missing dependency")
                dirty.add(i)
    return dirty


def edit(base, operations, *, full=False, content_mode=False):
    """Use full=True for the same staged edit with exhaustive discovery."""
    changes, seen = {}, set()
    for i, row in operations:
        validate(i, row)
        if i in seen:
            raise ValueError("duplicate ordinal")
        seen.add(i)
        if at(base.sources, i) != row:
            changes[i] = row
    if not changes:
        return Change(base, frozenset(), 0, "unchanged")
    sources = studio._patch(base.sources, changes.items())
    parents = patch_parents(base, changes)
    # The direct scan also pays for index maintenance, so both paths leave
    # the next command with the same validated index and private snapshot.
    if full or len(changes) >= SIZE // 4:
        dirty = scan(base.sources, sources)
        path = "scan"
    else:
        dirty = set(changes)
        path = "indexed"
        for i, row in changes.items():
            if ((row is None and at(parents, i))
                    or (row is not None and any(at(sources, k) is None for k in row.refs))):
                raise ValueError("missing dependency")
        queue = [i for i in dirty if i >= CELLS]  # Cells cannot have parents here.
        for i in queue:
            previous = at(base.parents, i)
            current = at(parents, i)
            if max(len(previous), len(current)) >= SIZE // 4:
                dirty = scan(base.sources, sources)
                path = "fallback"
                break
            for users in ((previous,) if current is previous else (previous, current)):
                for parent in users:
                    if parent not in dirty:
                        dirty.add(parent)
                        if parent >= CELLS:
                            queue.append(parent)
            if len(dirty) >= SIZE // 4:
                dirty = scan(base.sources, sources)
                path = "fallback"
                break
    cells = sorted(i for i in dirty if i < CELLS)
    memo = {}
    tree, hashes = base.tree.edit(
        (i, canonical(sources, i, memo, base.textures, content_mode=content_mode)) for i in cells
    )
    textures = texture_index(base.textures, sources, changes, memo)
    return Change(Snapshot(sources, parents, tree, textures), frozenset(dirty), hashes, path)


class Preview:
    """One serialized editor. A request owns its exact base through activation."""

    def __init__(self, initial, *, content_mode=False):
        self.active = initial
        self.pending = None
        self.content_mode = content_mode

    def stage(self, expected, operations, *, replacement=None):
        if expected is not self.active:
            raise ValueError("stale base")
        self.request = request = object()
        if replacement is None:
            # Validate operation shapes and TexelBuffer digests before clearing self.pending
            # so rejected malformed edits never wipe an active valid pending preview.
            ops = []
            for item in operations:
                if type(item) is not tuple or len(item) != 2:
                    raise ValueError("invalid operation")
                i, row = item
                validate(i, row)
                ops.append((i, row))
            if expected is not self.active or request is not self.request:
                raise ValueError("superseded edit")
            self.pending = None
            candidate = edit(expected, ops, content_mode=self.content_mode)
            # A committed revision can preserve every runtime byte. Give it
            # a new identity without cloning pages or recomputing any hashes.
            if candidate.snapshot is expected:
                candidate = candidate._replace(snapshot=Snapshot(*expected))
        else:
            self.pending = None
            # Watcher overflow or changed lookup policy. Discard hints.
            new = build(replacement, retain=bool(expected.textures), content_mode=self.content_mode)
            candidate = Change(new, frozenset(scan(expected.sources, new.sources)), studio._NODES, "fresh")
        if expected is not self.active or request is not self.request:
            raise ValueError("superseded edit")
        ticket = (expected, candidate)
        self.pending = ticket
        return ticket

    def cancel(self, ticket):
        if ticket is None or ticket is not self.pending:
            return False
        self.pending = self.request = None
        return True

    def activate(self, ticket):
        if ticket is None or ticket is not self.pending or ticket[0] is not self.active:
            return False
        self.active, self.pending = ticket[1].snapshot, None
        return True


def fixture():
    # Four nearby actors share each material, two materials share a texture.
    return ([Source(0, b"actor", (CELLS + i//4,)) for i in range(CELLS)]
            + [Source(1, b"paint", (2*CELLS + i//2,)) for i in range(CELLS)]
            + [Source(2, b"texels") for _ in range(CELLS)])


def edits(rows, keys):
    return [(i, rows[i]._replace(data=b"revision")) for i in keys]


class RemountTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = fixture()
        cls.base = build(cls.rows)

    def compare(self, base, rows, operations):
        staged = edit(base, iter(operations))
        reference = edit(base, iter(operations), full=True)
        self.assertEqual(staged[:3], reference[:3])
        for key, row in operations:
            rows[key] = row
        self.assertEqual(staged.snapshot, build(rows, reuse=False))
        return staged

    def test_source_hash_calls_exclude_the_separate_cell_tree(self):
        digest = sha256

        def counted(data):
            nonlocal calls
            calls += 1
            return digest(data)

        with patch.object(sys.modules[__name__], "sha256", counted):
            for reuse, expected in ((False, 12288), (True, 5632)):
                calls = 0
                self.assertEqual(build(self.rows, reuse=reuse), self.base)
                self.assertEqual(calls, expected)
            calls = 0
            patchset = edit(self.base, edits(self.rows, [2*CELLS]))
            self.assertEqual((calls, len(patchset.dirty), patchset.hashes), (11, 11, 15))

    def test_overlapping_rewires_provider_reveal_and_activation(self):
        rows = self.rows.copy()
        texture = 2*CELLS
        # Detach material zero and reveal the lower provider of texture zero
        # with byte-identical texels. The newly referenced texture changes too.
        ops = [(CELLS, Source(1, b"paint", (texture+2,))),
               (texture, rows[texture]._replace(provider=1)), (texture+2, Source(3, b"new"))]
        result = self.compare(self.base, rows, ops)
        self.assertEqual(result.dirty, {texture, texture+2, CELLS, CELLS+1, CELLS+4, CELLS+5,
                                       *range(8), *range(16, 24)})
        self.assertIsNot(result.snapshot.tree, self.base.tree)
        current = result.snapshot
        for key, expected in ((texture, set(range(4, 8))), (texture+2, {*range(4), *range(16, 24)})):
            changed = self.compare(current, rows, [(key, Source(5, b"later"))])
            self.assertEqual({i for i in changed.dirty if i < CELLS}, expected)
            current = changed.snapshot
        self.assertEqual(self.base, build(self.rows))

    def test_sparse_dense_and_fallback(self):
        rng = Random(20)
        for keys in ([2*CELLS], rng.sample(range(SIZE), 64), range(1000), range(CELLS), range(SIZE)):
            change = self.compare(self.base, self.rows.copy(), edits(self.rows, keys))
            self.assertEqual(change.path, "indexed" if len(keys) < SIZE//4 else "scan")
        rows = self.rows.copy()
        rows[:CELLS] = [rows[0]] * CELLS
        dense = self.compare(build(rows), rows, edits(rows, [2*CELLS]))
        self.assertEqual((dense.path, dense.hashes), ("fallback", studio._NODES))

    def test_repeated_mixed_batches_and_source_changes(self):
        rng = Random(41)
        rows = self.rows.copy()
        active = self.base
        for turn in range(8):
            updates = []
            for key in rng.sample(range(SIZE), 128):
                start = (1 + key // CELLS) * CELLS
                refs = tuple(rng.sample(range(start, start + CELLS), 2)) if start < SIZE else ()
                updates.append((key, Source(turn, rng.randbytes(8), refs)))
            active = self.compare(active, rows, updates).snapshot
            self.assertIs(edit(active, reversed(updates)).snapshot, active)
        self.assertEqual(self.base, build(self.rows))

    def test_tombstones_and_bad_commands(self):
        base = self.base
        rows = self.rows.copy()
        for key in (-1, SIZE, True, 0.0):
            with self.assertRaises(ValueError):
                edit(base, [(1, None), (key, None)])
        for bad in (Source(True, b""), Source(0, bytearray()), Source(1, b"", [CELLS]),
                    Source(1, b"", (CELLS, CELLS)), Source(1, b"", (2*CELLS,))):
            with self.assertRaises(ValueError):
                edit(base, [(0, bad)])
        for ops in ([(CELLS, None)], [(2*CELLS, None)], [(1, None), (1, rows[1])]):
            with self.assertRaises(ValueError):
                edit(base, ops)
        drop = [(CELLS, None), *((i, None) for i in range(4))]
        current = self.compare(base, rows, drop).snapshot
        restore = [(k, self.rows[k]) for k, _ in reversed(drop)]
        self.assertEqual(self.compare(current, rows, restore).snapshot, base)
        self.assertIs(edit(base, restore).snapshot, base)

    def test_stale_completion_overflow_and_cancel(self):
        base = self.base
        ui = Preview(base)
        a = ui.stage(base, edits(self.rows, [1]))
        b = ui.stage(base, edits(self.rows, [2]))
        self.assertFalse(ui.activate(a))
        self.assertFalse(ui.cancel(a))
        self.assertFalse(ui.activate(tuple(list(b))))
        self.assertTrue(ui.activate(b))
        self.assertFalse(ui.activate(b))
        with self.assertRaises(ValueError):
            ui.stage(base, [])
        active = ui.active
        # A lost watcher generation forces complete reconciliation. Neither
        # the incomplete hints nor a late callback can install the old root.
        restart = ui.stage(active, [(0, None)], replacement=self.rows)
        self.assertEqual(restart[1].path, "fresh")
        self.assertTrue(ui.activate(restart))
        self.assertEqual(ui.active, base)
        self.assertIsNot(ui.active, base)
        with self.assertRaises(ValueError):
            ui.stage(base, [])
        pending = ui.stage(ui.active, edits(self.rows, [0]))
        with self.assertRaises(ValueError):
            ui.stage(ui.active, [(CELLS, None)])
        self.assertFalse(ui.activate(pending))
        self.assertEqual(ui.active, base)
        nested = []

        def edits_during_staging():
            nested.append(ui.stage(ui.active, edits(self.rows, [2])))
            yield 1, None

        with self.assertRaisesRegex(ValueError, "superseded edit"):
            ui.stage(ui.active, edits_during_staging())
        self.assertIs(ui.pending, nested[0])
        self.assertTrue(ui.cancel(nested[0]))
        self.assertFalse(ui.activate(nested[0]))
        self.assertEqual(ui.active, base)

    def test_commit_without_recook_advances_the_base_identity(self):
        ui = Preview(self.base)
        first = ui.stage(self.base, [(1, self.rows[1])])
        self.assertEqual((first[1].dirty, first[1].hashes), (set(), 0))
        self.assertTrue(ui.activate(first))
        self.assertIsNot(ui.active, self.base)
        self.assertTrue(all(a is b for a, b in zip(ui.active, self.base)))
        with self.assertRaisesRegex(ValueError, "stale base"):
            ui.stage(self.base, [(1, None)])

    def test_large_textures_only_follow_their_exact_slot_and_provider(self):
        rows = self.rows.copy()
        payload = bytes(LARGE)
        a, b = TEXTURES, TEXTURES + 1
        rows[a] = rows[b] = Source(2, payload)
        rows[CELLS] = Source(1, b"paint", (a, b))
        ui = Preview(build(rows, retain=True))
        first = ui.active
        self.assertNotEqual(at(first.textures, 0)[2], at(first.textures, 1)[2])
        for ops in ([(CELLS, Source(1, b"paint", (b, a)))], [(a, Source(3, payload))],
                    [(CELLS, self.rows[CELLS]), (CELLS+2, None), (CELLS+3, None),
                     (b, None), *((i, None) for i in range(8, 16))],
                    [(b, Source(4, payload))], [(CELLS, Source(1, b"paint", (b,)))],
                    [(b, Source(4, b"small"))]):
            ticket = ui.stage(ui.active, iter(ops))
            self.assertEqual(ticket[1].dirty, edit(ui.active, ops, full=True).dirty)
            self.assertTrue(ui.activate(ticket))
            for i, row in ops:
                rows[i] = row
            self.assertEqual(ui.active[:3], build(rows, reuse=False)[:3])
            if rows[b] is None or rows[b].data == b"small":
                self.assertIsNone(at(ui.active.textures, 1))
        self.assertIs(at(first.textures, 1)[1].data, payload)
        self.assertEqual(at(first.textures, 0)[1].provider, 2)

    def test_rapid_edits_keep_the_previous_reader_and_refuse_stale_completions(self):
        rows = self.rows.copy()
        rows[TEXTURES] = Source(2, bytes(LARGE))
        base = build(rows, retain=True)
        ui = Preview(base)
        for n in range(12):
            pending = ui.stage(ui.active, [(TEXTURES, Source(3, bytes(LARGE)))])
            row = Source(1, bytes([n]), (TEXTURES,))
            current = ui.stage(ui.active, [(CELLS, row)])
            self.assertFalse(ui.activate(pending))
            self.assertTrue(ui.activate(current))
            rows[CELLS] = row
            self.assertIs(ui.active.textures, base.textures)
            self.assertEqual(ui.active[:3], build(rows, reuse=False)[:3])
        pending = ui.stage(ui.active, [(TEXTURES, Source(3, bytes(LARGE)))])
        self.assertTrue(ui.cancel(pending))
        with self.assertRaises(ValueError):
            ui.stage(ui.active, [(TEXTURES, None)])
        self.assertIs(ui.active.textures, base.textures)
        restart = ui.stage(ui.active, [], replacement=rows)
        self.assertTrue(ui.activate(restart))
        self.assertIsNot(ui.active.textures, base.textures)
        self.assertEqual(ui.active, build(rows, retain=True))

    def test_retained_payload_cost_includes_first_hash_and_invalidations(self):
        # Universal embedded TexelBuffer digest eliminates the legacy 64 KiB threshold across all sizes & provider wraps.
        for options in ({}, dict(size=0), dict(size=1), dict(size=64), dict(size=LARGE-1),
                        dict(replace=True), dict(size=64, replace=True)):
            self.assertEqual(texture_counts(**options), ((129, 0), (1, 0)))

    def test_forged_texel_digest_and_invalid_stage_rejected(self):
        raw = b"authentic texel bytes"
        valid_tb = TexelBuffer.load(raw)
        # Forged digest, wrong domain (missing b"TEXEL" prefix), truncated digest, or non-bytes.
        forged_cases = (
            TexelBuffer(raw, bytes(32)),
            TexelBuffer(raw, sha256(raw).digest()),  # missing domain separation b"TEXEL"
            TexelBuffer(raw, valid_tb.content_digest[:-1]),
            TexelBuffer(raw, bytearray(valid_tb.content_digest)),
        )
        ui = Preview(self.base, content_mode=True)
        good_ticket = ui.stage(self.base, [(TEXTURES, Source(2, raw, texels=valid_tb))])
        self.assertIs(ui.pending, good_ticket)
        for bad_tb in forged_cases:
            with self.assertRaisesRegex(ValueError, "forged texel digest"):
                ui.stage(self.base, [(TEXTURES, Source(2, raw, texels=bad_tb))])
            # Rejected malformed edit must NOT wipe the already-staged valid preview.
            self.assertIs(ui.pending, good_ticket)
        with self.assertRaisesRegex(ValueError, "bad ordinal"):
            ui.stage(self.base, [(-1, None)])
        self.assertIs(ui.pending, good_ticket)
        self.assertTrue(ui.activate(good_ticket))


def texture_trial(rounds, embedded, *, size=1024*1024, replace=False, trace=None):
    """Time from resolved inputs through activation, charging the initial build.

    When embedded=True, the immutable TexelBuffer stores its content digest in
    the asset header at load time for ALL sizes with 0
    reserved per-shard digest slots.
    """
    rows = fixture()
    raw = bytes(size)
    texel_buf = TexelBuffer.load(raw) if embedded else None
    rows[TEXTURES] = Source(2, raw, texels=texel_buf)
    ui = Preview(build(rows, retain=False, content_mode=True), content_mode=True)
    for n in range(rounds):
        if replace:
            change = (TEXTURES, Source(3+n, raw, texels=texel_buf))
        else:
            change = (CELLS, Source(1, n.to_bytes(4, "little"), (TEXTURES,)))
        ticket = ui.stage(ui.active, [change])
        if not ui.activate(ticket):
            raise AssertionError("lost activation")
        if trace is not None:
            trace.append((ticket[1].dirty, ticket[1].hashes, ui.active.tree.levels[-1][0][0]))
    if trace is not None:
        return ui.active
    return ui.active[:3]


def texture_counts(**options):
    """Charge target texel payload hashes and reserved digest slots, including cold start."""
    digest = sha256
    size = options.get("size", 1024*1024)
    target_payload = b"TEXEL" + bytes(size)

    def counted(data):
        nonlocal calls
        if data == target_payload:
            calls += 1
        return digest(data)

    with patch.object(sys.modules[__name__], "sha256", counted):
        costs = []
        for embedded in (False, True):
            calls, trace = 0, []
            snapshot = texture_trial(128, embedded, trace=trace, **options)
            if not embedded:
                reference = trace, snapshot.tree
            elif (trace, snapshot.tree) != reference:
                raise AssertionError("TexelBuffer digest changed an activation or the final snapshot")
            costs.append((calls, sum(map(len, snapshot.textures))))
    return tuple(costs)


def comparison_rows():
    for label, options, detail in (
            ("material edits", {}, "128 paint changes over one immutable 1 MiB TexelBuffer."),
            ("tiny texture", dict(size=64), "64 B TexelBuffer stores immutable content digest at load for 128 paint changes."),
            ("provider changes", dict(replace=True), "128 new providers wrap the same immutable 1 MiB TexelBuffer without re-hashing texels.")):
        before, after = texture_counts(**options)
        yield ("D41 " + label, "target texture hashes", before[0], after[0],
               "Per-candidate texel rehash vs TexelBuffer embedded content digest including fresh load. " + detail)
        if not options:
            yield ("D41 texture index", "reserved digest slots", before[1], after[1],
                   "Extra logical slots per admitted shard generation. Content digest lives in immutable TexelBuffer header (0 reserved shard slots).")


def benchmark():
    """Alternate paired calls, then trace one peak separately. Inputs are pinned."""
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    def compare(name, baseline, indexed):
        a, b = baseline(), indexed()
        if isinstance(b, Change):
            if a[:3] != b[:3]:
                raise AssertionError("edits differ")
            print(name, b.path, len(b.dirty), b.hashes, end=" ")
        elif a != b:
            raise AssertionError("fresh builds differ")
        else:
            print(name, end=" ")
        methods = (baseline, indexed)
        costs = ([], [])
        for n in range(11):
            for i in (n % 2, 1 - n % 2):
                start = process_time_ns()
                result = methods[i]()
                duration = process_time_ns() - start
                del result
                if n >= 2:
                    costs[i].append(duration // 1000)
        peaks = []
        for method in methods:
            tracemalloc.start()
            try:
                result = method()
                peaks.append(tracemalloc.get_traced_memory()[1])
                del result
            finally:
                tracemalloc.stop()
        print(*map(median, costs), *peaks)

    rows = fixture()
    compare("fresh", lambda: build(rows, reuse=False), lambda: build(rows))
    independent = [Source(0, b"actor", (CELLS+i,)) for i in range(CELLS)]
    independent += [Source(1, b"paint", (2*CELLS+i,)) for i in range(CELLS)]
    independent += rows[2*CELLS:]
    compare("unshared", lambda: build(independent, reuse=False), lambda: build(independent))
    base = build(rows)
    rewires = [(i, rows[i]._replace(refs=(CELLS + 32 + i//4,))) for i in range(128)]
    compare("rewire", lambda: edit(base, rewires, full=True), lambda: edit(base, rewires))
    for name, keys in (("one", [2*CELLS]), ("mixed", Random(20).sample(range(SIZE), 64)),
                       ("large", range(1000)), ("all", range(SIZE)), ("fanout", [2*CELLS])):
        if name == "fanout":
            rows[:CELLS] = [rows[0]] * CELLS
            base = build(rows)
        batch = edits(rows, keys)
        compare(name, lambda: edit(base, batch, full=True), lambda: edit(base, batch))
    for name, rounds, options in (("cold-texture", 0, {}), ("paint", 128, {}),
                                  ("tiny", 128, dict(size=64)), ("provider", 128, dict(replace=True))):
        compare(name, lambda: texture_trial(rounds, False, **options),
                lambda: texture_trial(rounds, True, **options))


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark"]:
        benchmark()
    else:
        unittest.main()
