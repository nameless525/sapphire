"""D32/D35/D40 joint registration and confirmed installation controls.

Logical packed bytes for one serialized scratch tracker. The authenticated
owner registry, independent captures, oracle images, native stacks and work
are separate costs. No live owner budget or timing is inferred.
"""
from pathlib import Path
from struct import Struct
import sys
import unittest

if __package__:
    from . import test_m7_disclosure as disclosure, test_m7_joint_undo as joint
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_disclosure as disclosure
    import test_m7_joint_undo as joint


S = joint.S
PAGE = 65536
MAP = disclosure.HEADER.size + 64 * disclosure.ROW.size
# Epoch, fixed count, guest count, fixed bits, persistent slot count.
HEADER = Struct('<Q4H')
# Pinned owner ordinal, first stripe, length, persistent end (exclusive).
SPAN = Struct('<4I')
KEY = Struct('<H')
FREE = 0xffff
BOARD = 0x1f00 // S
ABI_END = 0x3000
# 16 KiB pages for Pool 3, Pool 5, optional UltraCarve extension.
PAGES = {'ML': (109, 43, 0), 'MH': (115, 43, 0),
         'DA': (427, 348, 0), 'Ultra': (427, 348, 136)}
# Guest part of the 512 KiB mobile mod arena. The host and metadata have the rest.
MC_GUESTS = 320 * 1024


class Tracker:
    """Static aligned banks. Each guest has a board plus one persistent
    prefix above the ABI. Other manifests need their own span declarations.
    The header epoch pins the complete profile and ordered owner registry.
    """

    def __init__(self, profile, epoch, guests):
        mc = profile in ('ML', 'MH')
        namespaces, slots, budget = (16, 4, 1024) if mc else (32, 8, 4096)
        # Separate counters and native keys. Namespace is implicit in each
        # bank's fixed [namespace][row] index. Price other bindings separately.
        fixed = tuple(p * 16384 for p in PAGES[profile] if p) + (
            208 * 1024, namespaces * MAP, namespaces * 64 * 8, namespaces * 64 * 8)
        bits = sum(fixed) // S
        first = HEADER.size + SPAN.size * (len(fixed) + len(guests))
        peak = first + ((bits + 63) // 64) * 8 + slots * KEY.size
        if peak > budget:
            raise BufferError("unfunded tracker")
        if type(epoch) is not int or not 0 < epoch < 1 << 64:
            raise ValueError("epoch")
        self.raw = bytearray(peak)
        HEADER.pack_into(self.raw, 0, epoch, len(fixed), len(guests), bits, slots)
        stripe = 0
        for i, size in enumerate(fixed):
            SPAN.pack_into(self.raw, HEADER.size + i * SPAN.size, i, stripe, size, size)
            stripe += size // S
        # Guest IDs form a separate consecutive range in resolved lock order.
        stripe = 0
        total = 0
        for i, (size, end) in enumerate(guests, len(fixed)):
            if (type(size) is not int or type(end) is not int
                    or not ABI_END <= end <= size <= 4 * 1024**2):
                raise ValueError("guest")
            SPAN.pack_into(self.raw, HEADER.size + i * SPAN.size, i, stripe, size, end)
            stripe += (size + S - 1) // S
            total += size
        if (stripe > FREE or mc and (len(guests) > 8 or total > MC_GUESTS)
                or total >= 4 * 1024**2):
            raise BufferError("guest maxima")
        self.reset()

    def reset(self):
        # Only after each independent consumer has taken its own copy.
        _, fixed, guests, _, slots = HEADER.unpack_from(self.raw)
        boundary = len(self.raw) - slots * KEY.size
        for p in range(HEADER.size + SPAN.size * (fixed + guests), len(self.raw)):
            self.raw[p] = 255 if p >= boundary else 0

    def mark_fixed(self, epoch, bank, offset):
        pinned, fixed, guests, _, _ = HEADER.unpack_from(self.raw)
        if type(epoch) is not int or epoch != pinned:
            raise ValueError("stale epoch")
        if type(bank) is not int or not 0 <= bank < fixed:
            raise ValueError("bank")
        _, base, size, _ = SPAN.unpack_from(self.raw, HEADER.size + bank * SPAN.size)
        if type(offset) is not int or not 0 <= offset < size:
            raise ValueError("offset")
        byte, bit = divmod(base + offset // S, 8)
        pos = HEADER.size + SPAN.size * (fixed + guests) + byte
        fresh = not self.raw[pos] & (1 << bit)
        self.raw[pos] |= 1 << bit
        return fresh

    def reserve(self, epoch, ranges):
        """Trusted, already authorized persistent writes. All or none before
        capture or mutation. Append into empty slots and undo only this tail
        on a failed preflight. The independent D32 byte guard remains mandatory.
        """
        pinned, fixed, guests, _, slots = HEADER.unpack_from(self.raw)
        if type(epoch) is not int or epoch != pinned:
            raise ValueError("stale epoch")
        start = len(self.raw) - slots * KEY.size
        cut = start
        while cut < len(self.raw) and KEY.unpack_from(self.raw, cut)[0] != FREE:
            cut += KEY.size
        try:
            for index, lo, hi in ranges:
                if (any(type(n) is not int for n in (index, lo, hi))
                        or not 0 <= index < guests):
                    raise ValueError("unknown guest")
                pos = HEADER.size + (fixed + index) * SPAN.size
                _, base, size, end = SPAN.unpack_from(self.raw, pos)
                if not 0 <= lo <= hi <= size:
                    raise ValueError("extent")
                if lo == hi:
                    continue
                if not (0x1f00 <= lo < hi <= 0x2000 or ABI_END <= lo < hi <= end):
                    raise ValueError("transient byte")
                for key in range(base + lo // S, base + (hi - 1) // S + 1):
                    for p in range(start, len(self.raw), KEY.size):
                        old = KEY.unpack_from(self.raw, p)[0]
                        if old == key:
                            break
                        if old == FREE:
                            KEY.pack_into(self.raw, p, key)
                            break
                    else:
                        raise BufferError("persistent cap")
        except (ValueError, BufferError):
            for p in range(cut, len(self.raw), KEY.size):
                KEY.pack_into(self.raw, p, FREE)
            raise


def keys(raw):
    slots = HEADER.unpack_from(raw)[-1]
    return [k for k, in KEY.iter_unpack(raw[-slots * KEY.size:]) if k != FREE]


class JointCoverage(unittest.TestCase):
    def test_all_bytes_and_registration_boundary(self):
        for profile, pages, bits, peak in (('ML', 5, 5362, 840), ('MH', 5, 5554, 864),
                                            ('DA', 61, 25380, 3352),
                                            ('Ultra', 27, 29732, 3912)):
            for total in (pages - 1, pages):
                guests = [(n * PAGE, n * PAGE) for n in (1, 1, total - 2)]
                tracker = Tracker(profile, 7, guests)
                raw = tracker.raw
                self.assertEqual(len(raw), peak)
                _, fixed, count, used, slots = HEADER.unpack_from(raw)
                self.assertEqual((count, used), (3, bits))
                # Reference walks the complete physical image, including
                # shared namespace boundaries, the final stripe and padding.
                for i in range(fixed):
                    _, _, length, _ = SPAN.unpack_from(raw, HEADER.size + i * SPAN.size)
                    for offset in range(S - 1, length, S):
                        self.assertTrue(tracker.mark_fixed(7, i, offset))
                begin = HEADER.size + SPAN.size * (fixed + count)
                self.assertEqual(int.from_bytes(raw[begin:-2*slots], 'little'), (1 << bits) - 1)
                self.assertEqual(keys(raw), [])
                tracker.reset()
                tracker.reserve(7, [(i, size - 1, size) for i, (size, _) in enumerate(guests)])
                self.assertEqual(keys(raw), [127, 255, 128 * total - 1])
                self.assertEqual(sum(raw[begin:-2*slots]), 0)
        small = [(PAGE, PAGE)]
        self.assertEqual(len(Tracker('Ultra', 7, small * 14).raw), 4088)
        with self.assertRaisesRegex(BufferError, "unfunded"):
            Tracker('Ultra', 7, small * 15)
        with self.assertRaisesRegex(BufferError, "guest maxima"):
            Tracker('DA', 7, [(64 * PAGE, 64 * PAGE)])
        for profile in ('ML', 'MH'):
            Tracker(profile, 7, small * 5)
            with self.assertRaisesRegex(BufferError, "guest maxima"):
                Tracker(profile, 7, small * 6)

    def test_shared_host_stripe_is_independent_of_guest_quota(self):
        tracker = Tracker('ML', 17, [(PAGE, PAGE)])
        tracker.reserve(17, [(0, ABI_END, ABI_END + 4*S)])
        previous = keys(tracker.raw)
        self.assertTrue(tracker.mark_fixed(17, 3, MAP - 1))
        self.assertFalse(tracker.mark_fixed(17, 3, MAP))
        self.assertTrue(tracker.mark_fixed(17, 4, 0))
        self.assertTrue(tracker.mark_fixed(17, 5, 0))
        self.assertEqual(keys(tracker.raw), previous)
        snapshot = bytes(tracker.raw)
        for args in ((16, 3, 0), (17, 3, MAP * 16), (17, 6, 0)):
            with self.assertRaises(ValueError):
                tracker.mark_fixed(*args)
            self.assertEqual(tracker.raw, snapshot)

    def test_full_lifetime_coverage_with_tick_bounded_marks(self):
        for profile, limit, pages in (('ML', 4, 5), ('DA', 8, 61), ('Ultra', 8, 27)):
            size = pages * PAGE
            tracker = Tracker(profile, 5, [(size, size)])
            # Across ticks, force every possible persistent key. Compare
            # against an unbounded independent dense bitmap for the lifetime.
            visited = bytearray(size // S)
            for lo in range(ABI_END, size, S * limit):
                hi = min(lo + S * limit, size)
                tracker.reserve(5, [(0, lo, hi)] * 2)
                self.assertEqual(keys(tracker.raw), list(range(lo // S, hi // S)))
                for index in keys(tracker.raw):
                    visited[index] = 1
                tracker.reset()
            tracker.reserve(5, [(0, 0x1f00, 0x2000)])
            self.assertEqual(keys(tracker.raw), [BOARD])
            visited[BOARD] = 1
            expected = bytearray([1]) * (size // S)
            expected[:24] = bytes(24)
            expected[15] = 1
            self.assertEqual(visited, expected)

    def test_bulk_denial_preserves_previous_marks_and_independent_copy(self):
        for profile, limit in (('ML', 4), ('DA', 8)):
            size = PAGE + 3
            tracker = Tracker(profile, 5, [(size, size - 1)] * 2)
            board = (0, 0x1f00, 0x1f01)
            tracker.reserve(5, [board, board, (1, *board[1:]), (1, PAGE, PAGE + 2)])
            self.assertEqual(keys(tracker.raw), [15, 129 + 15, 129 + 128])
            snapshot = bytes(tracker.raw)
            new = (0, ABI_END, ABI_END + (limit - 3) * S)
            for epoch, bad in ((4, board), (5, (1, 0x1eff, 0x1f01)),
                               (5, (1, PAGE + 2, size)), (5, (-1, 0, 0)),
                               (5, (0, size, size + 1)), (5, (True, PAGE, PAGE + 1))):
                with self.assertRaises(ValueError):
                    tracker.reserve(epoch, [new, bad])
                self.assertEqual(tracker.raw, snapshot)
            with self.assertRaises(BufferError):
                tracker.reserve(5, [(0, ABI_END, new[2] + 1)])
            self.assertEqual(tracker.raw, snapshot)
            tracker.reserve(5, [new, board, (1, size, size)])
            self.assertEqual(len(keys(tracker.raw)), limit)
            tracker.reset()
            self.assertEqual(keys(tracker.raw), [])
            self.assertEqual(keys(snapshot), [15, 144, 257])


def bank(count, step, active):
    """Sixteen independent D35 images. Grants already exist and stay fixed."""
    rows = []
    for i in range(16):
        view = disclosure.Projection(owner=bytes([i + 1]) * 32, quota=64)
        start = step * i
        grants = {8192 + j: 1 for j in range(start + count)}
        view.deliver(tuple(grants)[:start], grants)
        old = view.save(grants)
        if i < active:
            view.deliver(tuple(grants)[start:], grants)
        rows.append((old, view.save(grants)))
    return tuple(zip(*rows))


def columns(rows):
    # Physical layout only. Restore, hash and save use canonical namespaces.
    return b''.join(row[k:k+4] for k in range(0, MAP, 4) for row in rows)


def canonical(raw, i):
    return b''.join(raw[k:k+4] for k in range(i * 4, len(raw), 64))


class ConfirmedDisclosure(unittest.TestCase):
    def test_joint_crossing_and_inverse(self):
        regions, extra, hold = joint.fixture(True)
        opening = hold.spent, hold.private, hold.delivered
        cases = (
            # New rows, prior rows per ordinal, active owners, layout, peak, guard.
            (3, 0, 16, b''.join, 10212, 1904),
            (4, 0, 16, b''.join, 10304, 2288),
            (4, 0, 16, columns, 9944, 608),
            (6, 0, 16, columns, 10172, 656),
            (7, 0, 16, columns, 10286, 680),
            (4, 4, 16, b''.join, 10480, 2288),
            (4, 4, 16, columns, 10934, 2048),
            (2, 3, 12, b''.join, 10110, 1264),
            (2, 3, 12, columns, 10241, 1088),
        )
        for count, step, active, layout, peak, guard in cases:
            old, new = bank(count, step, active)
            if layout is columns:
                for rows in (old, new):
                    physical = columns(rows)
                    self.assertEqual(tuple(canonical(physical, i) for i in range(16)), rows)
            pressure = joint.descriptor_pressure(extra)
            pressure['disclosure'] = layout(old), layout(new)
            before, after, plan = joint.placement(regions, pressure)
            exact = joint.undo.reference(before, after)
            self.assertEqual((len(after), len(exact) + 64, len(plan) * 8),
                             (49664, peak, guard))
            image = bytearray(before)
            ring = bytearray(joint.undo.RING)
            if peak > joint.undo.RESERVE:
                with self.assertRaisesRegex(BufferError, "exceeds reservation"):
                    joint.FrozenInstall(image, ring, 0, joint.undo.RESERVE, plan, after,
                                        opening=before, agreed=True,
                                        candidate_budget=len(after), guard_budget=guard)
                self.assertEqual(image, before)
                self.assertFalse(any(ring))
                continue
            with self.assertRaises(BufferError):
                joint.install(before, after, plan, guard_budget=guard - 1)
            with self.assertRaises(BufferError):
                joint.install(before, after, plan, candidate_budget=len(after) - 1)
            writer = joint.install(before, after, plan)
            self.assertEqual(writer.peak, peak)
            used = writer.seal()
            self.assertEqual(writer.ring[-19:] + writer.ring[:used-19], exact)
            self.assertEqual(writer.image, after)
            if layout is columns:
                for i in range(16):
                    data = canonical(writer.image[-16*MAP:], i)
                    self.assertEqual(data, new[i])
                    grants = {8192 + j: 1 for j in range(count)}
                    replica = disclosure.Projection(owner=bytes([i+1])*32, quota=64)
                    replica.restore(data, grants)
                    self.assertEqual(replica.save(grants), data)
                    with self.assertRaises(ValueError):
                        replica.restore(canonical(writer.image[-16*MAP:], i ^ 1), grants)
            writer.undo()
            self.assertEqual(writer.image, before)
            # Interrupt before and after each shared physical stripe, including
            # the terminal publication check. Keep all older paid work intact.
            for cut in range(37, writer.done + 1):
                trial = joint.install(before, after, plan)
                with self.assertRaises(BufferError):
                    trial.seal(cut)
                self.assertEqual((trial.done, trial.image), (cut, before))
        self.assertEqual((hold.spent, hold.private, hold.delivered), opening)


if __name__ == '__main__':
    unittest.main()
