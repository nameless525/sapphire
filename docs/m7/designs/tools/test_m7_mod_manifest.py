"""D20/D32/D40/D43 decoded .smod v1 and exact-lock reference checks."""
from dataclasses import replace
from itertools import permutations
from struct import pack
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from .mods import manifest as m
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from mods import manifest as m


class ManifestTests(unittest.TestCase):
    def setUp(self):
        self.catalogue, self.backing, self.lock = m.fixture(m.ASTC)
        self.core, self.mod = map(m.read, self.catalogue)

    def test_decoded_bytes_and_gameplay_vectors(self):
        for section in self.catalogue:
            self.assertEqual(m.read(section).encode(), section)
        self.assertEqual([row[2].hex() for row in self.lock], [
            "cc13fdc9c5bbd034cb1c29b91d23b0a673e3aa6408f88310cc7afbce6554d4f0",
            "07f4c29d7bdfc85716df514bd38836709e85b9c13cbe51dc87c2f85c9f63df53",
        ])
        wire = m.lock_bytes(self.lock)
        self.assertEqual(m.decode_lock(wire), self.lock)
        self.assertEqual(m.short_root(wire).hex(),
                         "58569e4b645052348e7843d02352e6501d43d24b709e5620e698b5a24642ac2d")
        self.assertEqual(m.restore((), (), m.Backing({}, {}), m.ASTC), ())

    def test_every_prefix_and_trailing_data(self):
        for parser, data in [(m.read, s) for s in self.catalogue] + [(m.decode_lock, m.lock_bytes(self.lock))]:
            for end in range(len(data)):
                self.assertRaises(ValueError, parser, data[:end])
            self.assertRaisesRegex(ValueError, "trailing", parser, data + b"\0")
        self.assertRaisesRegex(ValueError, "manifest limit", m.read, bytes(m.MIB + 1))
        self.assertRaisesRegex(ValueError, "lock size", m.decode_lock, pack("<H", 201))
        self.assertRaisesRegex(ValueError, "lock IDs", m.lock_bytes, self.lock * 2)

    def test_reject_noncanonical_and_out_of_bounds(self):
        section = self.catalogue[0]
        counts = 1 + len(self.core.name) + m.HEADER.size - 6
        for off, value in ((counts, 1025), (counts + 2, 4097), (counts + 4, 4096)):
            changed = section[:off] + pack("<H", value) + section[off+2:]
            self.assertRaisesRegex(ValueError, "manifest counts", m.read, changed)
        self.assertRaisesRegex(ValueError, "package ID", m.read, section.replace(b"sapphire", b"Sapphire"))
        asset, = self.core.common
        for payload in (asset._replace(asset=bytes(16)), asset._replace(length=0),
                        asset._replace(length=128 * m.MIB + 1), asset._replace(schema=2),
                        asset._replace(kind=73), asset._replace(kind=82), asset._replace(kind=21)):
            self.assertRaises(ValueError, m.read, replace(self.core, common=(payload,)).encode())
        for common in ((asset, asset), (asset._replace(asset=b"z"*16), asset)):
            self.assertRaises(ValueError, m.read, replace(self.core, common=common).encode())
        # Payloads are charged per reference even if every digest aliases one blob.
        large = tuple(asset._replace(asset=bytes([i])*16, length=128*m.MIB) for i in range(1, 10))
        self.assertRaisesRegex(ValueError, "payload limit", m.read, replace(self.core, common=large).encode())
        edge, = self.mod.edges
        self.assertRaisesRegex(ValueError, "edge order", m.read, replace(self.mod, edges=(edge, edge)).encode())

    def test_equal_cross_target_identity_and_changed_style(self):
        desktop, backing, lock = m.fixture(m.BC7)
        self.assertEqual(self.lock, lock)
        key = self.mod.name, self.mod.version
        for store, target, tag, expected in (
            (self.backing, m.ASTC, b"astc", [(1056//2, 123904), (264, 30976)]),
            (backing, m.BC7, b"bc7", [(1024, 1048576), (512, 262144), (256, 65536)]),
        ):
            children = store.levels[key]
            self.assertEqual([r[:4] for r in children],
                             [(b"t"*16, i, 26, 2) for i in range(len(expected))])
            for i, (side, size) in enumerate(expected):
                self.assertEqual(store.blobs[children[i].digest],
                                 pack("<16sIBII", b"t"*16, i, target, side, size) + tag)
        self.assertNotEqual(m.short_root(self.catalogue[1]), m.short_root(desktop[1]))
        self.assertEqual(m.restore(self.lock, desktop, backing, m.BC7), lock)
        self.assertRaisesRegex(ValueError, "wrong target", m.restore, lock, desktop, backing, m.ASTC)
        self.assertRaisesRegex(ValueError, "missing payload", m.restore, lock, desktop, self.backing, m.BC7)
        swapped = replace(self.mod, leaves=m.read(desktop[1]).leaves)
        self.assertRaisesRegex(ValueError, "decoded type", m.restore, lock,
                               (desktop[0], swapped.encode()), backing, m.ASTC)
        style, asset, kind, schema = self.mod.styles[0]
        for key, binding in ((b"x"*16, asset), (style, b"y"*16)):
            changed = replace(self.mod, styles=((key, binding, kind, schema),))
            self.assertNotEqual(self.mod.root(), changed.root())

    def test_texture_level_inventory_and_decoded_children(self):
        key = self.mod.name, self.mod.version
        first, last = self.backing.levels[key]
        _, recooked, lock = m.fixture(m.ASTC, recook=True)
        self.assertEqual(self.lock, lock)
        stale = recooked.levels[key][0]
        blobs = {**self.backing.blobs, **recooked.blobs}
        for reason, rows in (
            ("missing texture", (first,)),
            ("extra texture", (first, last, last)),
            ("binding", (last, first)),
            ("binding", (first, first)),
            ("binding", (first._replace(parent=b"x"*16), last)),
            ("binding", (first._replace(kind=2), last)),
            ("binding", (first._replace(schema=1), last)),
            ("integrity", (first._replace(length=first.length+1), last)),
            ("missing payload", (first._replace(digest=bytes(32)), last)),
            ("decoded texture", (first._replace(digest=last.digest), last)),
            ("decoded texture", (stale, last)),
        ):
            with self.subTest(reason=reason, rows=rows):
                backing = m.Backing(blobs, {key: rows})
                self.assertRaisesRegex(ValueError, reason, m.compose, (self.core, self.mod), backing, m.ASTC)
                self.assertRaisesRegex(ValueError, reason, m.restore, self.lock, self.catalogue, backing, m.ASTC)

    def test_physical_root_count_and_versioned_inventory_identity(self):
        # Even with a valid common handle, a missing visual root cannot
        # silently disappear when pairing visual slots with target roots.
        mixed = replace(self.mod, common=self.core.common)
        for leaves in ((), mixed.leaves * 2):
            incomplete = replace(mixed, leaves=leaves)
            empty = self.backing._replace(levels={})
            with self.assertRaisesRegex(ValueError, "physical root count"):
                m.compose((self.core, incomplete), empty, m.ASTC)
            with self.assertRaisesRegex(ValueError, "physical root count"):
                m.verify_backing(incomplete, empty, m.ASTC)
        name, version = self.mod.name, self.mod.version
        levels = self.backing.levels[name, version]
        for alias in ((True, 4, 0), (1, 4., 0), (1, 4, False)):
            self.assertEqual(alias, version)
            bad = self.backing._replace(levels={(name, alias): levels})
            with self.assertRaisesRegex(ValueError, "texture inventory ID"):
                m.restore(self.lock, self.catalogue, bad, m.ASTC)
            with self.assertRaisesRegex(ValueError, "texture inventory ID"):
                m.verify_backing(self.mod, bad, m.ASTC)

    def test_physical_limits_include_children_before_deduplication(self):
        key = self.mod.name, self.mod.version
        child = self.backing.levels[key][0]
        for rows, error in (((child,) * 4096, "reference count"),
                            ((child._replace(length=128*m.MIB),) * 8, "payload limit"),
                            ((child._replace(length=128*m.MIB + 1),), "payload limit")):
            backing = m.Backing({}, {key: rows})
            self.assertRaisesRegex(ValueError, error, m.verify_backing, self.mod, backing, m.ASTC)

    def test_declared_guest_requires_real_backing_and_channel_approval(self):
        catalogue, backing, lock = m.fixture(m.ASTC, guest=True)
        self.assertNotEqual(lock[0][2], self.lock[0][2])
        self.assertEqual(m.restore(lock, catalogue, backing, m.ASTC, allow_guest=True), lock)
        self.assertRaisesRegex(ValueError, "channel", m.restore, lock, catalogue, backing, m.ASTC)
        guest_digest = m.short_root(b"guest")
        del backing.blobs[guest_digest]
        self.assertRaisesRegex(ValueError, "missing payload sapphire:core_world",
                               m.restore, lock, catalogue, backing, m.ASTC, allow_guest=True)
        backing.blobs[guest_digest] = b"wrong"
        self.assertRaisesRegex(ValueError, "integrity", m.restore, lock, catalogue, backing,
                               m.ASTC, allow_guest=True)
        # Omitting the handle while retaining the declaration is a malformed section.
        start = 1 + len(self.core.name) + 10
        data = self.catalogue[0]
        for mask in (1, 2, 1 << 63):
            self.assertRaisesRegex(ValueError, "guest mask", m.read, data[:start] + pack("<Q", mask) + data[start+8:])

    def test_guest_schema_is_the_current_host_abi_major(self):
        catalogue, backing, lock = m.fixture(m.ASTC, guest=True)
        self.assertEqual(m.CURRENT_ABI_MAJOR, 5)
        core = m.read(catalogue[0])
        guest = core.common[1]
        self.assertEqual((guest.role, guest.kind, guest.schema), (m.GUEST, 0, 5))
        body = b"guest4"
        backing.blobs[m.short_root(body)] = body
        bridged = replace(core, common=(core.common[0], guest._replace(
            schema=4, length=len(body), digest=m.short_root(body)))).encode()
        self.assertRaisesRegex(ValueError, "guest schema 4, expected", m.read, bridged)
        old = m.read(bridged, allow_abi4=True)
        rows = m.compose((old, m.read(catalogue[1])), backing, m.ASTC, allow_guest=True)
        opened = (bridged, catalogue[1])
        self.assertEqual(m.restore(rows, opened, backing, m.ASTC, allow_guest=True, allow_abi4=True), rows)
        self.assertRaisesRegex(ValueError, "guest schema 4, expected", m.restore, rows, opened, backing, m.ASTC,
                               allow_guest=True)
        # The bridge also reads current guests, and no flag admits another major version.
        self.assertEqual(m.restore(lock, catalogue, backing, m.ASTC, allow_guest=True, allow_abi4=True), lock)
        for schema in (0, 3, 6):
            data = replace(core, common=(core.common[0], guest._replace(schema=schema))).encode()
            for bridge in (False, True):
                with self.subTest(schema=schema, bridge=bridge):
                    self.assertRaisesRegex(ValueError, f"guest schema {schema}, expected", m.read, data,
                                           allow_abi4=bridge)

    def test_limits_are_separate_and_indirect_code_is_denied(self):
        catalogue, backing, _ = m.fixture(m.ASTC, guest=True)
        core = m.read(catalogue[0])
        guests = tuple(replace(core, name=f"example:guest{i}") for i in range(9))
        self.assertEqual(len(m.compose(guests[:8], backing, m.ASTC, allow_guest=True)), 8)
        self.assertRaisesRegex(ValueError, "slot limit", m.compose, guests, backing, m.ASTC, allow_guest=True)
        packs = tuple(replace(self.core, name=f"example:pack{i}") for i in range(201))
        self.assertEqual(len(m.compose(packs[:200], backing, m.ASTC)), 200)
        self.assertRaisesRegex(ValueError, "profile", m.compose, packs, backing, m.ASTC)
        hidden = core.common[1]._replace(role=m.ASSET, kind=80, schema=1)
        mislabeled = m.read(replace(core, common=(hidden,)).encode())
        self.assertRaisesRegex(ValueError, "decoded type", m.compose, (mislabeled,), backing, m.ASTC)

    def test_order_constraints_conflicts_and_missing_dependencies(self):
        self.assertGreater(self.core.priority, self.mod.priority)
        self.assertEqual(m.compose((self.mod, self.core), self.backing, m.ASTC), self.lock)
        self.assertRaisesRegex(ValueError, "lock order", m.restore, self.lock[::-1],
                               self.catalogue, self.backing, m.ASTC)
        self.assertRaisesRegex(ValueError, "dependency", m.compose, (self.mod,), self.backing, m.ASTC)
        incompatible = replace(self.core, version=(0, 3, 0))
        self.assertRaisesRegex(ValueError, "dependency", m.compose, (incompatible, self.mod), self.backing, m.ASTC)
        requires, = self.mod.edges
        for relation, reason in ((m.BEFORE, "cycle"), (m.CONFLICT, "conflict")):
            altered = replace(self.mod, edges=(requires, (relation, *requires[1:])))
            self.assertRaisesRegex(ValueError, reason, m.compose,
                                   (self.core, m.read(altered.encode())), self.backing, m.ASTC)
        independent = replace(self.mod, edges=())
        order = m.compose((independent, self.core), self.backing, m.ASTC, priorities={self.core.name: -1})
        self.assertEqual(order[0][0], self.core.name)
        self.assertEqual(m.restore(order, (independent.encode(), self.core.encode()), self.backing, m.ASTC), order)

    def test_exact_continue_and_explicit_migration(self):
        newer, backing, proposed = m.fixture(m.ASTC, patch=10)
        both = (newer[0], *self.catalogue)
        self.assertEqual(m.restore(self.lock, both, backing, m.ASTC), self.lock)
        self.assertRaisesRegex(ValueError, r"missing sapphire:core_world 0\.2\.7",
                               m.restore, self.lock, newer, backing, m.ASTC)
        receipt = (m.lock_bytes(self.lock), m.lock_bytes(proposed))
        for denied in (None, receipt[::-1]):
            self.assertRaisesRegex(ValueError, "migration receipt", m.migrate, self.lock, proposed,
                                   both, backing, m.ASTC, receipt=denied)
        self.assertEqual(m.migrate(self.lock, proposed, both, backing, m.ASTC, receipt=receipt), proposed)
        self.assertEqual(m.restore(self.lock, both, backing, m.ASTC), self.lock)

    def test_migration_receipt_cannot_grant_guest_permission(self):
        newer, backing, proposed = m.fixture(m.ASTC, patch=10, guest=True)
        catalogue = (newer[0], *self.catalogue)
        receipt = m.lock_bytes(self.lock), m.lock_bytes(proposed)
        self.assertRaisesRegex(ValueError, "channel", m.migrate, self.lock, proposed,
                               catalogue, backing, m.ASTC, receipt=receipt)
        self.assertEqual(m.restore(self.lock, catalogue, backing, m.ASTC), self.lock)
        self.assertEqual(m.migrate(self.lock, proposed, catalogue, backing, m.ASTC,
                                   receipt=receipt, allow_guest=True), proposed)
        # Approval for migration has no effect on a later Continue.
        self.assertRaisesRegex(ValueError, "channel", m.restore, proposed, catalogue, backing, m.ASTC)

    def test_same_version_drift_and_version_bound(self):
        digest = m.short_root(b"alternate")
        changed = replace(self.core, common=(self.core.common[0]._replace(length=9, digest=digest),))
        backing = self.backing._replace(blobs={**self.backing.blobs, digest: b"alternate"})
        altered = (changed.encode(), self.catalogue[1])
        self.assertRaisesRegex(ValueError, "content drift", m.restore, self.lock, altered, backing, m.ASTC)
        self.assertRaisesRegex(ValueError, "ambiguous version", m.restore, self.lock,
                               (changed.encode(), *self.catalogue), backing, m.ASTC)
        proposed = m.compose((changed, self.mod), backing, m.ASTC)
        receipt = (m.lock_bytes(self.lock), m.lock_bytes(proposed))
        self.assertRaisesRegex(ValueError, "content drift", m.migrate, self.lock, proposed,
                               altered, backing, m.ASTC, receipt=receipt)
        catalogue = tuple(replace(self.core, version=(0, 2, i)).encode() for i in range(65))
        self.assertRaisesRegex(ValueError, "version count", m.restore, self.lock, catalogue, backing, m.ASTC)
        self.assertEqual(m.restore(self.lock, (*catalogue[:64], self.catalogue[1]), backing, m.ASTC), self.lock)

    def test_typed_lock_and_inventories(self):
        name, version, digest, priority = self.lock[0]
        for changed in ((name, (False, 2, 7), digest, priority),
                        (name, version, bytearray(digest), priority),
                        (name, version, digest, True), (name, version, digest, 2**31),
                        (name, version[:-1], digest, priority)):
            with self.assertRaises(ValueError):
                m.restore((changed, self.lock[1]), self.catalogue, self.backing, m.ASTC)
        for target in (True, 1.0):
            self.assertRaises(ValueError, m.restore, self.lock, self.catalogue, self.backing, target)
        guest, backing, lock = m.fixture(m.ASTC, guest=True)
        self.assertRaises(ValueError, m.restore, lock, guest, backing, m.ASTC, allow_guest=1)
        key = self.mod.name, self.mod.version
        first, last = self.backing.levels[key]
        for change in (dict(parent=bytearray(first.parent)), dict(level=False), dict(kind=26.0),
                       dict(schema=2.0), dict(length=float(first.length))):
            fake = self.backing._replace(levels={key: (first._replace(**change), last)})
            self.assertRaises(ValueError, m.restore, self.lock, self.catalogue, fake, m.ASTC)

    def test_newly_ready_ties_duplicate_arcs_and_full_id_collision_fallback(self):
        # A before C and C requires A and loads after A describe one arc.
        # C outranks B, but can enter the ready set only after A is emitted.
        low, high = (0, 2, 0), (0, 3, 0)
        a = replace(self.core, name="pack:a", edges=((m.BEFORE, "pack:c", low, high),))
        b = replace(self.core, name="pack:b")
        c = replace(self.core, name="pack:c", priority=-1,
                    edges=((m.REQUIRES, a.name, low, high), (m.AFTER, a.name, low, high)))
        real = m.short_root
        with patch.object(m, "short_root", lambda data: bytes(32) if data.startswith(b"pack:") else real(data)):
            for order in permutations((a, b, c)):
                lock = m.compose(order, self.backing, m.ASTC)
                self.assertEqual([row[0] for row in lock], [a.name, c.name, b.name])
                self.assertEqual(m.restore(lock, tuple(p.encode() for p in order), self.backing, m.ASTC), lock)

    def test_selected_roots_and_shared_bodies_per_open(self):
        # Scale to 200 distinct package IDs. This deliberately maximizes
        # sharing under independent per-reference checks and typed budgets.
        rows = tuple(self.core.common[0]._replace(asset=bytes([i])*16) for i in range(1, 15))
        packs = tuple(replace(self.core, name=f"x:pack{i:03}", common=rows) for i in range(200))
        catalogue = tuple(p.encode() for p in packs)
        lock = m.compose(packs, self.backing, m.ASTC)
        real = m.short_root
        with patch.object(m, "short_root", wraps=real) as digest:
            self.assertEqual(m.restore(lock, catalogue[::-1], self.backing, m.ASTC), lock)
            self.assertEqual(digest.call_count, 401)  # 200 roots, 200 ordering keys, one body
            self.assertEqual(sum(call.args == (b"loot",) for call in digest.call_args_list), 1)
        # A new open rechecks the bytes, even under unchanged handles.
        self.backing.blobs[rows[0].digest] = b"fake"
        self.assertRaisesRegex(ValueError, "integrity", m.restore, lock, catalogue, self.backing, m.ASTC)

    def test_eviction_and_disagreeing_alias_lengths(self):
        # Nine distinct synthetic bodies in a cycle exceed the eight entries.
        bodies = [bytes([i]) for i in range(9)] * 2
        rows = tuple(self.core.common[0]._replace(asset=bytes([i])*16, length=1, digest=m.short_root(body))
                     for i, body in enumerate(bodies, 1))
        pack_ = replace(self.core, common=rows[:9])
        other = replace(self.core, name="pack:other", common=rows[9:])
        backing = m.Backing({r.digest: b for r, b in zip(rows, bodies)}, {})
        with patch.dict(m.INSPECTED, {b: (m.ASSET, 80, 1, 0) for b in bodies}):
            with patch.object(m, "short_root", wraps=m.short_root) as digest:
                m.compose((pack_, other), backing, m.ASTC)
                self.assertEqual(digest.call_count, 22)
            bad = replace(pack_, common=(rows[0], rows[9]._replace(length=2)))
            self.assertRaisesRegex(ValueError, "integrity", m.compose, (bad,), backing, m.ASTC)


def memory_trial():
    """Measure decoded object retention only. Same cold parse, lock and backing checks."""
    import gc
    import tracemalloc

    sections, backing, _ = m.fixture(m.ASTC)
    core = m.read(sections[0])
    selected = tuple(replace(core, name=f"x:pack{i:03}") for i in range(200))
    lock = m.compose(selected, backing, m.ASTC)
    for versions in (1, 64):
        catalogue = tuple(replace(p, version=(0, 2, v)).encode()
                          for p in selected for v in range(7, 7+versions))
        for retain in (True, False):
            retained = []

            def read(data):
                mod = m.read(data)
                if retain:
                    retained.append(mod)
                return mod

            gc.collect()
            tracemalloc.start()
            try:
                m.lock_bytes(lock)
                result = m._restore_decoded(lock, map(read, catalogue), backing, m.ASTC, False)
                _, peak = tracemalloc.get_traced_memory()
            finally:
                tracemalloc.stop()
            if result != lock:
                raise AssertionError("changed lock")
            print(versions, "versions,", "retain all" if retain else "selected only", peak, "peak B")


if __name__ == "__main__":
    if sys.argv[1:] == ["--memory"]:
        memory_trial()
    else:
        unittest.main()
