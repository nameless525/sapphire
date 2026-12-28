"""Boundary checks for the executable M7 workload models."""
from random import Random
import unittest

if __package__:
    from .experiments import (bind_groups, contact, deformation, dispatch, fields,
                              gameplay, network, pose, rendering, society, spatial, world)
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import (bind_groups, contact, deformation, dispatch, fields,
                             gameplay, network, pose, rendering, society, spatial, world)


class ConservativeBounds(unittest.TestCase):
    def test_four_control_ingress_retains_both_future_rows(self):
        for start in (7, 2**32 - 2):
            batches = [[(start + i, s, v) for i, v in enumerate((s, 127, 0, -127), 1)]
                       for s in (3, 1, 2)]
            self.assertEqual(network._partial_group(start, batches), (6, 2))
            self.assertEqual(network._partial_group(start, batches[:1]), (2, 2))
            for bad in (batches[0][:2], batches[0][::-1],
                        batches[0][:3] + [(start + 4, 3, -128)]):
                with self.assertRaises(ValueError):
                    network._partial_group(start, [bad])

    def test_signed_byte_halving_identities(self):
        # Scalar reference for the D21 butterfly. Python shifts negatives
        # arithmetically. Explicit sign extension keeps this a byte operation.
        def signed(byte):
            return (byte & 127) - (byte & 128)
        for a in range(-128, 128):
            for b in range(-128, 128):
                add = signed(a & b) + (signed(a ^ b) >> 1)
                sub = signed(a | ~b) - (signed(a ^ ~b) >> 1)
                self.assertEqual((add, sub), ((a + b) // 2, (a - b) // 2))

    def test_invalid_sweeps_never_certify_separation(self):
        point = (0,) * 6
        far = (10,) * 6
        for bad in ((3, 0, 0, 2, 0, 0), (float("nan"),) * 6, (1 << 31,) * 6):
            with self.subTest(box=bad):
                parents = [far] * 31 + [bad]
                masks, _ = contact.gather(parents, [point] * 8, [0xffffffff] * 8)
                self.assertEqual(masks, [1 << 31] * 8)
                masks, _ = contact.gather([far] * 32, [bad] + [point] * 7, [3] * 8)
                self.assertEqual(masks, [3] + [0] * 7)

    def test_invalid_extent_keeps_scalar_result(self):
        planes = spatial._planes([((1, 0, 0), 0)])
        boxes = [((1, 0, 0), (-2, 1, 1)), ((1, 0, 0), (1, 1, 1))]
        self.assertEqual(spatial._blocked(boxes, planes), ([False, True], 2))
        for x in (float("nan"), float("inf"), 12.5):
            self.assertEqual(rendering.plan(120, 40, [], [(x, 0, 15, 1)], True),
                             [(0, 120), (0, 120)])

    def test_surface_nets_all_corner_signs(self):
        self.assertEqual(fields.MAGNITUDES, (25, 50, 90, 145, 225, 350, 575, 1050))
        for bits in range(256):
            field = {p: fields.MAGNITUDES[i] * (-1 if bits >> i & 1 else 1)
                     for i, p in enumerate(fields.OFFSETS)}
            cell = (0, 0, 0)
            self.assertEqual(fields._vertex(field, cell, {}),
                             fields._reference_vertex(field, cell), bits)

    def test_one_unknown_box_forces_full_readback(self):
        known = [(0, 0, 1, 1)]
        for invalid in (None, 1, (), (1, 2, 3), {0, 1, 2, 3}):
            for old, new in ((known + [invalid], known), (known, known + [invalid])):
                self.assertEqual(rendering.plan(120, 40, old, new, True), [(0, 120)] * 2)


class LayoutAndLifetime(unittest.TestCase):
    def test_abi_reset_uses_cache_end_and_clears_old_tail(self):
        entry = society._AbiEntry
        calls = [entry(b'x' * 3584, abort=True),
                 entry(b'a' * 32, cache_at=600, cache=b'last'),
                 entry(), entry(b'b' * 12), entry()]
        # The first canceled entry leaves an entirely live inbound region.
        # The next zeroes its alignment gap and the tail after the cache.
        copied = 7936 + sum(256 + live for live in (3584, 604, 12, 12, 0))
        self.assertEqual(society._abi_trace((), (), calls),
                         (6 * 2 * 7936, 2 * copied + 4 + 6 * 8))
        for offset in (-1, 31, 3581):
            with self.assertRaises(ValueError):
                society._abi_trace((), (), [calls[1]._replace(cache_at=offset)])

    def test_abi_mask_survives_traps_false_counts_and_rollback(self):
        entry = society._AbiEntry
        guest = ((0x1f00, 0x2000), (0x1fff, 0x2001), (0x2fff, 0x3000))
        bridges = ((0x23ff, 0x2401),)
        self.assertEqual(society._abi_plan(guest, bridges)[1], 0b10000111)
        committed = b'c' * 256
        calls = [entry(writes=((0, committed),)),
                 entry(writes=((0, bytes(256)), (3, b'xy')), abort=True),
                 entry(writes=((1, b'yz'), (2, b'!')), reported=0),
                 entry(writes=((0, bytes(256)),), reported=170),
                 entry(restore=(bytes(range(128)), committed)),
                 entry(restore=(bytes(128), bytes(256)))]
        # Each restoration forces a full refresh. All other warm entries
        # clear four stripes, even after an entry with no executed stores.
        copied = 3 * 7936 + 4 * (256 + 4 * 512)
        self.assertEqual(society._abi_trace(guest, bridges, calls),
                         (7 * 2 * 7936, 2 * copied + 3 * 4 + 7 * 8))

    def test_abi_reset_requires_complete_checked_store_sites(self):
        for bad in (None, (None,), ((0x1eff, 0x1f01),), ((0x2fff, 0x3001),),
                    ((0x2001, 0x2000),), ((0x2000, 8193.0),)):
            for catalogs in (((), bad), (bad, ())):
                with self.assertRaises(ValueError):
                    society._abi_trace(*catalogs, [society._AbiEntry()])
        for store in ((-1, b'x'), (1, b'x'), (0, b'xy')):
            with self.assertRaises(ValueError):
                society._abi_trace(((0x2fff, 0x3000),), (),
                                   [society._AbiEntry(writes=(store,))])

    def test_abi_reset_workloads_include_first_refresh_and_final_cleanup(self):
        self.assertEqual([counts for _, counts in society._abi_results()],
                         [(8_253_440, 426_080), (1_031_680, 1_032_204),
                          (1_031_680, 637_968)])

    def test_missed_extraction_retries_until_acknowledged(self):
        changes = pose._Changes()
        a, b, held = [pose._Proxy(i, (i, 1), pose._pose(i)) for i in (4, 5, 6)]
        changes.commit([(a.mesh, None)], {})
        changes.begin()
        changes.commit([(b.mesh, None)], {})
        for _ in range(2):
            changes.begin()
            self.assertTrue(all(changes.matches(p.mesh) for p in (a, b, held)))
        self.assertEqual(pose._compare([a, b, held], changes, {a.mesh, b.mesh}, full=True),
                         (3, 3))
        changes.begin()
        self.assertEqual(pose._compare([a, b, held], changes, set()), (3, 0))

    def test_dense_reset_control_includes_store_granularity(self):
        image = bytes(65536)
        writes = [(society.SCRATCH, bytes(len(image) - society.SCRATCH))]
        split = [(i, bytes(512)) for i in range(society.SCRATCH, len(image), 512)]
        self.assertEqual(len(split), 104)
        def traffic(operations):
            return society._guest_trace(image, [(operations, True)] * 64 + [([], True)])
        dense, bulk = traffic(writes)
        reference, individual = traffic(split)
        self.assertEqual(dense, reference)
        # One bulk store visits two words. Each individual store visits one.
        self.assertEqual(individual - bulk, (104 - 2) * 2 * 8 * 64)
        self.assertEqual((dense, bulk, individual), (7_953_920, 7_958_064, 8_062_512))

    def test_guest_header_has_independent_clocks_and_wrapping_public_revision(self):
        meta = bytes(range(128))
        for tick in (0, 1, 2**32 - 1, 2**32, 2**32 + 1, 2**64 - 1):
            control = 2**64 - 1 - tick
            expected = (tick.to_bytes(8, "little") + control.to_bytes(8, "little")
                        + bytes(12) + tick.to_bytes(8, "little")[:4] + bytes(96))
            actual = society._snapshot(tick, meta, b"", control=control)
            self.assertEqual(actual, expected + meta + bytes(3584))
            self.assertEqual(len(actual), 0x1f00 - 0x1000)
        for bad in (-1, 2**64, True, 1.0):
            with self.assertRaises(ValueError):
                society._snapshot(bad, meta, b"")
            with self.assertRaises(ValueError):
                society._snapshot(5, meta, b"", control=bad)

    def test_full_trapped_batch_then_empty_keeps_guest_metadata(self):
        static = bytes(range(128))
        full = society._snapshot(0, static, b'x' * 3584)
        empty = society._snapshot(1, static, b'')
        self.assertEqual(full[128:], static + b'x' * 3584)
        self.assertEqual(empty[128:], static + bytes(3584))
        with self.assertRaises(ValueError):
            society._snapshot(0, static, bytes(3585))
        with self.assertRaises(ValueError):
            society._snapshot(0, static[:-1], b'')
        image = bytearray(65536)
        image[0x1080:0x1100] = static
        # The entry checks inside _guest_trace inspect both actual memories.
        trap = [(0x1f00, b'board'), (0x2000, b'cmd'), (0x3000, b'work')]
        society._guest_trace(image, [(trap, False), ([], True)])

    def test_weld_without_outline_and_nonzero_tail_rejected(self):
        planes = [bytes(16), bytes(8), b"", b""]
        bad = deformation.HEADER.pack(4, 2, 4, 0) + bytes(16)
        with self.assertRaises(AssertionError):
            deformation._verify_draw(bad, planes)
        planes = deformation._inputs(Random(0), 5, 2, 4, True, True)
        encoded = deformation._store(planes, 2)
        encoded[-1] = 1
        with self.assertRaises(AssertionError):
            deformation._verify_draw(encoded, planes)

    def test_retirement_releases_every_old_binding_only(self):
        cache = bind_groups.PostCache(16, 4)
        for i in range(3):
            cache.get(bind_groups._request(i))
        old = bind_groups._request(3)
        mask = old.views[-1]
        new = old._replace(views=old.views[:-1] + (mask._replace(generation=2),))
        cache.get(new)
        cache.retire(mask)
        self.assertEqual(cache.entries, [new])

    def test_index_fits_without_allocating_a_sentinel_label(self):
        labels = [world.INF] * 4096
        tree = world._Winners(labels)
        self.assertEqual(memoryview(tree.tree).nbytes, 2048)
        labels[-1] = (2**32, 2, 3, 4095)
        self.assertEqual(tree.repair(1 << 511), 4095)
        labels[-1] = world.INF
        self.assertEqual(tree.repair(1 << 511), 0xffff)
        self.assertEqual(tree.comparisons, 2 * (7 + 9))
        with self.assertRaises(ValueError):
            world._route([[(1, -1, 1)]] + [[]] * 7, 1, True)

    def test_rejoin_rejects_cross_page_and_mutable_hits(self):
        data = b"region"
        records = [(len(data), network._root(data))]
        page = network._root(network._manifest(records))
        with self.assertRaises(ValueError):
            network._request(page, [(len(data), network._root(b"staler"))], {})
        mutable = {0: bytearray(data)}
        self.assertEqual(network._request(page, records, mutable), (page + b"\0", {}))
        with self.assertRaises(ValueError):
            network._assemble(page, records, mutable, b"")

    def test_rejoin_rejects_generation_switch_before_activation(self):
        records = [(3, network._root(b"one"))]
        page = network._root(network._manifest(records))
        request, hits = network._request(page, records, {})
        original = network._respond(page, [b"one"], request)
        self.assertEqual(network._assemble(page, records, hits, original), (b"one",))
        with self.assertRaises(ValueError):
            network._respond(page, [b"two"], request)
        records[0] = (3, network._root(b"two"))
        other = network._root(network._manifest(records))
        response = network._respond(other, [b"two"], other + b"\0")
        with self.assertRaises(ValueError):
            network._assemble(page, records, hits, response)
        with self.assertRaises(ValueError):
            network._assemble(page, records, {0: b"two"}, b"")


class Selection(unittest.TestCase):
    def test_scope_union_and_mixed_priorities(self):
        scopes = [(None, [(255, 2, 0), (255, 0, 1), (255, 0, 2)]),
                  (1, [(255, 0, 0)])]
        events = [(3, 1), (255, 1), (255, 2)]
        self.assertEqual(dispatch.compare(scopes, events, 3), (4, 4))
        self.assertEqual(dispatch.route(scopes, events, 3, dispatch.invert(scopes))[1],
                         [(1, 0, 0, 1), (1, 0, 0, 2), (1, 0, 1, 0), (1, 2, 0, 0),
                          (2, 0, 0, 1), (2, 0, 0, 2), (2, 2, 0, 0)])

    def test_reject_masks_outside_the_snapshot(self):
        for mask in (-1, 2):
            with self.assertRaises(ValueError):
                dispatch.compare([(None, [])], [(0, 1)], mask)
            with self.assertRaises(ValueError):
                gameplay._batches([mask], [[]], [(0, 0, 0)])


if __name__ == "__main__":
    unittest.main()
