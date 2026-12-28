"""Optional M7 interior proof. Run python3 -ISB designs/tools/test_m7_interior_light.py."""
from dataclasses import replace
from fractions import Fraction as F
from pathlib import Path
import struct
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import valley
    from .interior_light import cook, demo, readback, view
    from .valley import visibility as vis
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import valley
    from interior_light import cook, demo, readback, view
    from valley import visibility as vis


def oracle(mask, channel):
    """Independent full 16-side bounce sum. Keep the diagonal in every step."""
    area = [a / 2 for a in cook.AREAS for _ in range(2)]
    rho = [rgb[channel] / 64 for rgb in cook.RHO64 for _ in range(2)]
    # Encode the baffles independently of exchange() and the interval compiler.
    gaps = [3, 12, 3, 8 * (mask & 1), 3, 14, 3, 4 * (mask & 2), 3, 12, 3, 9 * (mask >> 2), 3, 16, 3]
    edges = []
    for i, a in enumerate(area):
        left = gaps[i - 1] if i else 0
        right = gaps[i] if i < 15 else 0
        row = ((i - 1, left), (i, a - 2 - left - right), (i + 1, right))
        edges.append([(j, g * rho[j] / a) for j, g in row if g])
    result = []
    for room, rgb in cook.SOURCES:
        direct = [float(rgb[channel]) if i // 2 == room else 0.0 for i in range(16)]
        x = [0.0] * 16
        for _ in range(160):  # original contraction <= 0.75
            x = [sum(w * (x[j] + direct[j]) for j, w in row) for row in edges]
        result.append(x[::2])
    return list(zip(*result))


class CookProof(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data, cls.bounds = cook.bake()
        cls.maps = cook.unfold(cls.data)

    def test_exact_two_room_control_and_emitter_reflectance(self):
        for door, expected in ((0, (4, 0)), (1, (F(64, 15), F(16, 15)))):
            t = cook.transport((8, 8), ((4, door), (door, 4)), (F(1), F(1)))
            b = [[F(2)], [F(0)]]
            self.assertEqual([row[0] for row in cook.solve(t, b)], list(expected))
            bound = cook.certify(t, b, [[cook.f32(x)] for x in expected])
            self.assertEqual(bound.q, F(door, 4))
        t = cook.transport((2, 3), ((1, 1), (1, 1)), (F(1, 2), F(1)))
        self.assertEqual(t, [[F(1, 4), F(1, 2)], [F(1, 6), F(1, 3)]])

    def test_reject_invalid_operators(self):
        for c in (((1, 0), (1, 1)), ((1, -1), (-1, 1)), ((2, 1), (1, 1))):
            with self.assertRaises(ValueError):
                cook.transport((2, 2), c, (F(1), F(1)))
        for a, rho in ((0, F(1)), (True, F(1)), (2, F(2)), (2, F(-1)), (2, 1.0)):
            with self.assertRaises(ValueError):
                cook.transport((a,), ((1,),), (rho,))
        for t, failure in (([[F(1)]], "self"), ([[F(0), F(3, 4)], [F(1, 2), F(0)]], "cross")):
            with self.assertRaisesRegex(ValueError, failure):
                cook.certify(t, [[F(1)]] * len(t), [[1.0]] * len(t))
        with self.assertRaisesRegex(ValueError, "irradiance"):
            cook.certify([[F(0)]], [[F(8192)]], [[8192.0]])

    def test_reciprocity_and_identical_room_aggregates(self):
        for mask in range(8):
            c, sides = cook.exchange(mask), cook.exchange(mask, True)
            for i in range(8):
                self.assertEqual(sum(c[i]), cook.AREAS[i] - 4)
                for j in range(8):
                    self.assertEqual(c[i][j], c[j][i])
                    self.assertEqual(c[i][j], sum(sides[2*i+a][2*j+b] for a in range(2) for b in range(2)))
        report = demo.accuracy()
        self.assertEqual((report["bytes"], report["positives"], report["lost_f16"]), (1264, 396, 10))
        self.assertAlmostEqual(report["worst_uniform"]["error"], 70.3921989607)

    def test_full_bounces_meet_rounded_bound_and_exact_support(self):
        self.assertEqual(len(self.bounds), 24)
        for m, field in enumerate(self.maps):
            for ch in range(3):
                truth = oracle(m, ch)
                bound = self.bounds[3 * m + ch]
                self.assertGreater(bound.min_d, F(32, 100))
                self.assertLess(bound.q, F(67, 1000))
                self.assertLess(bound.error, F(1, 10000))
                self.assertLess(bound.relative, F(3, 4_000_000))
                self.assertLess(bound.peak, 205)
                for i, row in enumerate(field):
                    self.assertLess(sum(abs(v[ch] - x) for v, x in zip(row, truth[i])), float(bound.error))
                    for k, rgb in enumerate(row):
                        lo, hi = sorted((i // 2, k))
                        connected = all(m & (1 << door) for door in range(lo, hi))
                        self.assertEqual(rgb[ch] > 0, connected)
                        self.assertEqual(rgb[ch], cook.f32(truth[i][k]))
                        if not connected:
                            self.assertEqual(struct.pack("<f", rgb[ch]), bytes(4))

    def test_all_descriptor_reads_and_no_unfunded_cells(self):
        counts = []
        used = set()
        for m in range(8):
            terms = 0
            for p in range(4):
                begin, first, length = cook.span(self.data, m, p)
                self.assertLessEqual(first + length, 4)
                self.assertGreaterEqual(begin, 64)
                used.update(range(begin, begin + 24 * length))
                terms += 6 * length
            counts.append(terms)
        self.assertEqual(counts, [24, 36, 36, 60, 36, 48, 60, 96])
        self.assertEqual(used, set(range(64, 1264)))
        for corrupt in (self.data[:-1], self.data + b"x", bytearray(self.data)):
            with self.assertRaises(ValueError):
                cook.audit(corrupt)
        for pos in range(64):
            bad = bytearray(self.data)
            bad[pos] ^= 1
            with self.assertRaisesRegex(ValueError, "span"):
                cook.unfold(bytes(bad))

    def test_small_residual_cannot_hide_a_missing_or_false_path(self):
        for mask, room, source in ((0, 2, 0), (7, 7, 0)):
            field = [[rgb[2] for rgb in row] for row in self.maps[mask]]
            self.assertLess(field[room][source], 1e-7)
            field[room][source] = 0.0 if mask else cook.f32(1e-12)
            with self.assertRaisesRegex(ValueError, "false or missing"):
                cook.certify(*cook.model(mask, 2), field)
        # Twice the correct tiny light passes the absolute bound alone.
        field[7][0] = 2 * self.maps[7][7][0][2]
        with self.assertRaisesRegex(ValueError, "relative"):
            cook.certify(*cook.model(7, 2), field)
        for x in (-0.0, 0.0, -1.0, 1e-37, 201.0, float("nan"), float("inf")):
            bad = bytearray(self.data)
            struct.pack_into("<f", bad, 64, x)
            with self.assertRaises(ValueError):
                cook.audit(bytes(bad))

    def test_native_tails_equal_independent_dense_reference(self):
        native = demo.native()
        self.assertEqual(len(native), 256 * 144)
        def rounded(x):
            return struct.unpack("<f", struct.pack("<f", x))[0]
        for n in range(256):
            ambient = [0, 4096, 1]
            s = [(float(bool(n & 8)),) * 3]
            for k in range(3):
                s.append(tuple((ambient[n // 16] if n < 48 else (n*2801+k*487+c*697) % 4097) / 4096
                               for c in range(3)))
            expected = bytearray(144)
            struct.pack_into("<4I", expected, 0, 0x31594151, 255, 0, 0)
            for key, row in zip(view.KEYS, self.maps[n % 8]):
                total = [0.0] * 3
                for rgb, radiance in zip(row, s):
                    for c in range(3):
                        total[c] = rounded(total[c] + rounded(rgb[c] * radiance[c]))
                struct.pack_into("<I3f", expected, 16 * (1 + key % 8), key, *total)
            self.assertEqual(expected, native[n*144:(n+1)*144], n)
            actual = view._encode(bytes(256), view.KEYS, view._apply(self.data, n % 8, s))
            self.assertEqual(actual[112:], expected)

    def test_offline_readback_controls_distinguish_conversion_and_aliases(self):
        # Synthetic bytes exercise the verifier only. Device run is explicit.
        frames = readback.fixture()
        self.assertEqual(len(b"".join(frames)), 16384)
        full, nearest, downward = readback.expected(frames)
        direct = full + downward + nearest
        self.assertEqual(readback.verify(full + nearest * 2, frames)["direct"]["channels_vs_nearest"], 0)
        with self.assertRaisesRegex(ValueError, "differs from nearest"):
            readback.verify(direct, frames)
        control = readback.verify(direct, frames, direct="toward-zero")
        self.assertEqual(control["direct"]["channels_vs_nearest"], 481)
        self.assertEqual(control["packed"]["unit_positive_lost"], 10)
        for bad in (direct[:-1], direct + b"x", full + downward * 2):
            with self.assertRaises(ValueError):
                readback.verify(bad, frames, direct="toward-zero")
        # A truncated binding must not expose row 35 from an oversized allocation.
        pos = lambda y: (64 * y + 35) * 16
        self.assertNotEqual(full[pos(48):pos(48)+16], full[pos(60):pos(60)+16])
        wrong = bytearray(direct)
        wrong[pos(60):pos(60)+16] = full[pos(48):pos(48)+16]
        with self.assertRaisesRegex(ValueError, "RGBA32F"):
            readback.verify(bytes(wrong), frames, direct="toward-zero")


def release(board, result, seq=1, doors=7, device=1, content=1):
    stamp = vis.Stamp("quay", 1, 1, 3, 1, seq, content, seq)
    board.publish(stamp, result)
    return view.Cut(stamp, vis.Ready(stamp, device, True), device, True, doors)


class Quay(unittest.TestCase):
    def setUp(self):
        self.boards = (vis.LocalView("quay"), vis.LocalView("quay"))
        self.pilot = view.Pilot(self.boards)
        self.lane = self.pilot.views[0]
        self.paid = valley.start().advance(3)
        self.cut = release(self.boards[0], self.paid)

    def draw(self, cut):
        ticket = self.lane.prepare(cut)
        ubo = self.lane.submit(ticket, cut)
        self.assertTrue(self.lane.present(ticket, cut))
        self.assertTrue(self.lane.retire(ticket))
        return ubo

    def test_dusk_examples_and_dark_neighbor(self):
        samples = demo.examples()
        a, b, c, d = (samples[k] for k in ("paid_open", "paid_shut", "missed_open", "blue_window"))
        self.assertEqual([v["lamp"] for v in (a, b, c, d)], [True, True, False, False])
        self.assertTrue(all(min(rgb) > 0 for rgb in a["rooms"]))
        self.assertGreater(b["rooms"][0][0], a["rooms"][0][0])
        self.assertEqual(b["rooms"][2:], (view.OFF,) * 6)
        self.assertEqual(c["rooms"], (view.OFF,) * 8)
        self.assertGreater(d["rooms"][3][2], d["rooms"][3][0])

    def test_only_public_settled_lamp_drives_the_source(self):
        expected = self.draw(self.cut)
        cases = (dict(approved=False), dict(stale=True), dict(oil_at=2), dict(oil_at=4),
                 dict(permit=False), dict(donor="Maren", support=False, disclose=False),
                 dict(cancelled=False, delivered=False))
        for seq, options in enumerate(cases, 2):
            owner = valley.start(valley.scenario(**options)).advance(3)
            stamp = vis.Stamp("quay", 1, 1, 3, owner.state.market.topology, seq, 1, seq)
            self.boards[0].publish(stamp, owner)
            cut = view.Cut(stamp, vis.Ready(stamp, 1, True), 1, True, 7)
            lit = vis.local_board(owner, "quay")["lamp"]
            self.assertIs(lit, bool(owner.state.market.ledger.window))
            with patch.object(vis, "_notice", side_effect=AssertionError("owner replay in draw")):
                frame = self.draw(cut)
            if lit:
                self.assertEqual(frame, expected)
            else:
                self.assertTrue(all(view.lookup(frame, 64, key) == view.OFF for key in view.KEYS))

    def test_restore_cannot_resurrect_an_open_attempt(self):
        runner = valley.start()
        runner.advance(2)
        save = runner.checkpoint()
        paid = runner.advance(3)
        before = release(self.boards[0], paid, 2)
        ticket = self.lane.prepare(before)
        restored = runner.restore(save)
        missing = release(self.boards[0], restored, 3)
        self.assertIsNone(self.lane.submit(ticket, before))
        self.assertIsNone(self.lane.prepare(missing))
        again = release(self.boards[0], runner.advance(3), 4, doors=6)
        frame = self.draw(again)
        self.assertEqual(view.lookup(frame, 64, view.KEYS[2]), view.OFF)
        self.assertIsNone(self.lane.prepare(before))
        self.assertIsNone(self.lane.prepare(replace(again, doors=7)))

    def test_pin_until_fence_and_isolate_a_late_view(self):
        other = self.pilot.views[1]
        missed = valley.start(valley.scenario(approved=False)).advance(3)
        b = release(self.boards[1], missed, 2)
        old = self.lane.prepare(self.cut)
        a = self.lane.prepare(self.cut)
        self.assertIsNone(self.lane.submit(old, self.cut))
        t = other.prepare(b)
        self.assertIsNone(other.submit(a, b))
        ubo = self.lane.submit(a, self.cut)
        self.assertIsNone(self.lane.submit(a, self.cut))
        dark = other.submit(t, b)
        self.assertNotEqual(ubo, dark)
        self.assertFalse(self.lane.retire(t))
        closed = release(self.boards[0], self.paid, 2, doors=6)
        self.assertIsNone(self.lane.prepare(closed))
        self.assertFalse(self.lane.present(a, self.cut))
        self.assertTrue(other.present(t, b))
        self.assertTrue(self.lane.retire(a))
        self.assertEqual(view.lookup(self.draw(closed), 64, view.KEYS[2]), view.OFF)
        self.assertTrue(other.retire(t))

    def test_missing_rights_cold_asset_device_loss_and_numeric_aliases(self):
        cut = self.cut
        for bad in (replace(cut, doors=True), replace(cut, doors=8), replace(cut, doors=-1),
                    replace(cut, local=1), replace(cut, local=False), replace(cut, device=True),
                    replace(cut, ready=vis.Ready(cut.stamp, 1, False)), replace(cut, ready=None)):
            self.assertIsNone(self.lane.prepare(bad))
        t = self.lane.prepare(cut)
        self.assertIsNone(self.lane.submit(t, replace(cut, local=False)))
        self.assertIsNone(self.lane.submit(t, cut))
        t = self.lane.prepare(cut)
        self.lane.submit(t, cut)
        self.assertFalse(self.lane.present(t, replace(cut, device=2)))
        self.assertFalse(self.lane.present(t, cut))
        self.assertTrue(self.lane.retire(t))
        self.assertIsNone(self.lane.prepare(cut))
        newer = release(self.boards[0], self.paid, 2, device=2)
        self.assertIsNotNone(self.lane.prepare(newer))
        cold = replace(newer, stamp=replace(newer.stamp, content=2, release=3), ready=None)
        self.assertIsNone(self.lane.prepare(cold))
        self.assertIsNone(self.lane.prepare(newer))

    def test_frozen_tail_and_original_unclamped_material_index(self):
        base = bytes(range(112)) + bytes(144)
        cut = replace(self.cut, base=base)
        ticket = self.lane.prepare(cut)
        self.assertIsNone(self.lane.submit(ticket, self.cut))
        ticket = self.lane.prepare(cut)
        self.assertIsNone(self.lane.submit(ticket, replace(cut, ambient=(view.WHITE,) * 3)))
        ticket = self.lane.prepare(cut)
        ubo = self.lane.submit(ticket, cut)
        self.assertEqual((len(ubo), ubo[:112]), (256, base[:112]))
        self.assertEqual(struct.unpack_from("<4I", ubo, 112), (view.TAG, 255, 0, 0))
        key = view.KEYS[0]
        self.assertIsNone(view.lookup(base, 64, key))
        self.assertIsNone(view.lookup(ubo, key, key))
        self.assertIsNone(view.lookup(ubo, 64, key + 8))
        self.assertIsNone(view.lookup(ubo, 64, True))
        off = bytearray(ubo)
        off[116] &= ~(1 << (key & 7))
        self.assertIsNone(view.lookup(bytes(off), 64, key))
        self.lane.retire(ticket)
        with self.assertRaises(ValueError):
            replace(self.cut, base=ubo)
        for bad in (-1, 4097, True, 1.0, float("nan")):
            with self.assertRaises(ValueError):
                replace(self.cut, ambient=((bad, 0, 0), view.OFF, view.OFF))
        with self.assertRaises(ValueError):
            replace(self.cut, ambient=(view.WHITE,) * 4)

    def test_reject_aliased_or_unbound_receiver(self):
        uses = tuple(zip(view.KEYS, range(8)))
        self.assertEqual(view.receivers(64, uses + (uses[1], (0, None))), view.KEYS)
        for bad in (uses[:-1], uses + ((view.KEYS[1], None),), uses + ((True, 7),),
                    uses + ((64, None),), uses + ((1, 3),), uses + ((3, False),),
                    ((view.KEYS[1] + 8, 0),) + uses[1:], ((view.KEYS[1], 0),) + uses[1:]):
            with self.assertRaises(ValueError):
                view.receivers(64, bad)
        with self.assertRaises(ValueError):
            view.Pilot((self.boards[0],) * 2)


if __name__ == "__main__":
    unittest.main()
