"""MC field samples across a BS1 sweep and the four-page DEN1 install.

Offline control for one fixed pack. The authenticated parent cut, lease
and check that only the two predicates are read are external obligations.
"""
from hashlib import sha256
from pathlib import Path
from struct import Struct
import sys
import unittest

if __package__:
    from . import test_m7_ambient_join as field, test_m7_den_install as den
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_ambient_join as field
    import test_m7_den_install as den


eco = den.r.eco
HEADER = Struct("<7QHBBI")
# Census, opening step, realm lifetime, program, mapping, plane revisions,
# realm, channels and format. The fixture starts census zero at step four.
CUT = (2**32, 2**36 + 4, 7, 9, 3, 2**31, 2**31, eco.ORCHARD_REALM, 2, 3, 1)
START = den.r.BASE + 94_272


def header(cut):
    if (type(cut) is not tuple or len(cut) != 11
            or any(type(n) is not int or not 0 <= n < 2**64 for n in cut)
            or cut[1] != 16*cut[0] + 4 or cut[7] >= 65535
            or cut[8:] != (2, 3, 1)):
        raise ValueError("wrong census cut")
    return HEADER.pack(*cut)


def freeze(cut, planes):
    """Each habitat samples the even/even corner of its 2x2 block."""
    if type(planes) is not tuple or len(planes) != 2:
        raise ValueError("missing plane")
    image = bytearray(header(cut))
    for plane in planes:
        if type(plane) is not tuple or len(plane) != 1024:
            raise ValueError("missing coverage")
        mask = bytearray(32)
        for i in range(256):
            value = plane[64*(i//16) + 2*(i%16)]
            if type(value) is not int or not -128 <= value <= 127:
                raise ValueError("invalid density")
            mask[i//8] |= (value >= 0) << (i%8)
        image.extend(mask)
    return bytes(image)


def restore(image, cut, trusted):
    # The digest stands in for authentication of the whole Section 6 cut.
    if (type(image) is not bytes or len(image) != 128 or image[:64] != header(cut)
            or sha256(image).digest() != trusted):
        raise ValueError("torn or stale input")
    return tuple(int.from_bytes(image[i:i+32], "little") for i in (64, 96))


def opening():
    # Exercise every signed byte on each channel. A one-cell eastward
    # gather at phase 8 reverses both predicates in every habitat.
    def density(i, stride):
        v = (field.region(i) * stride) % 256 - 128
        return -1-v if i % 2 else v
    return tuple(tuple(density(i, s) for i in range(1024)) for s in (1, 73))


class Ecosystems(unittest.TestCase):
    def test_phase_eight_replaces_both_planes(self):
        first = opening()
        image = freeze(CUT, first)
        digest = sha256(image).digest()
        later = tuple(field.advance(plane, ((-128, 0),)*256, field.ALL)[0] for plane in first)
        saved = restore(image, CUT, digest)
        next_cut = (CUT[0]+1, CUT[1]+16, *CUT[2:5], CUT[5]+1, CUT[6]+1, *CUT[7:])
        fresh = freeze(next_cut, later)
        updated = restore(fresh, next_cut, sha256(fresh).digest())

        def capacities(masks, i):
            wet, shelter = ((mask >> i) & 1 for mask in masks)
            return (4 + 4*wet)*eco.Q, (2 + 2*shelter)*eco.Q

        def census(planes, i):
            # Direct read from the immutable opening with no packed data.
            y, x = divmod(i, 16)
            return tuple(mass if plane[32*2*y+2*x] >= 0 else mass//2
                         for plane, mass in zip(planes, (8*eco.Q, 4*eco.Q)))

        def grow(masks, i):
            return tuple(eco.step(mass, 0, cap)
                         for mass, cap in zip((8*eco.Q, 4*eco.Q), capacities(masks, i)))

        expected = [census(first, i) for i in range(256)]
        self.assertEqual([grow(saved, i) for i in range(256)], expected)
        self.assertEqual([grow(updated, i) for i in range(256)],
                         [census(later, i) for i in range(256)])
        stale = expected[:128] + [grow(updated, i) for i in range(128, 256)]
        self.assertEqual(sum(a != b for a, b in zip(expected, stale)), 128)
        # A phase-12 veto can require replay even of a first-half row.
        row = eco.Habitat(0)
        harvest = ((7, 0, eco.FA, 6*eco.Q),)
        staged = eco.prepare(row, None, harvest)[0]
        retried = eco.prepare(row, None, harvest, invalid=(7,))[0]
        self.assertNotEqual(staged.lanes, retried.lanes)
        lanes = eco.trophic(retried.lanes, eco.EMPTY, (*capacities(saved, 0), 0, 0))
        self.assertEqual(tuple(map(sum, lanes)), (*expected[0], 0, 0))

    def test_authenticated_cut_and_long_run(self):
        self.assertEqual(40*365*86400*60//16, 4_730_400_000)
        image = freeze(CUT, opening())
        digest = sha256(image).digest()
        for i in range(len(image)):
            changed = image[:i] + bytes([image[i] ^ 1]) + image[i+1:]
            self.assertRaises(ValueError, restore, changed, CUT, digest)
        for other in ((0, 4, *CUT[2:]), CUT[:7]+(float(CUT[7]), *CUT[8:]),
                      CUT[:-1]+(True,), CUT[:7]+(65535, *CUT[8:])):
            self.assertRaises(ValueError, restore, image, other, digest)
        for i in range(2, len(CUT)):
            self.assertRaises(ValueError, restore, image, CUT[:i]+(CUT[i]+1, *CUT[i+1:]), digest)
        for bad in (image[:-1], image+b"x", bytearray(image)):
            self.assertRaises(ValueError, restore, bad, CUT, digest)
        for bad in ((), (field.EMPTY,), (field.EMPTY, field.EMPTY[:-1]),
                    (field.EMPTY, (128,)+field.EMPTY[1:])):
            self.assertRaises(ValueError, freeze, CUT, bad)

    def test_joined_install_and_wrapped_undo(self):
        self.assertEqual((START%64, START-den.r.BASE-94240, den.COHORT-START), (0, 32, 128))
        for cases, quote in ((den._clustered(123), (6992, 15, 7242, 56)),
                             (set(range(0, 246, 2)), (8528, 18, 8796, 40))):
            old, draft = den._clock(cases)
            base = den._stores(old, draft)
            plan = ((START, den.COHORT), *base)
            self.assertEqual(den._quote(plan), quote)
            peak = den._preflight(plan, save=quote[1] == 15)
            self.assertRaisesRegex(BufferError, "fence", den._preflight, plan, held=1)
            before, after = den._images(old, draft, den.HOT)
            target = after[:START] + freeze(CUT, opening()) + after[den.COHORT:]
            live, ring = bytearray(before), bytearray(den.undo.RING)
            writer = den.undo.PlannedWriter(live, ring, len(ring)-13, den.undo.RESERVE,
                                            plan, guard_budget=quote[3])
            self.assertEqual(writer.peak, peak)
            for a, b in plan:
                writer.store(a, target[a:b])
            self.assertEqual(live, target)
            writer.seal()
            writer.undo()
            self.assertEqual(live, before)
        # Interleaved prices with the three extra disjoint stripes of D25.
        more = (den.r.END, den.r.END+1536)
        self.assertEqual(den._preflight(sorted((*base, more)), save=False), 10222)
        joined = sorted((*plan, more))
        self.assertEqual(den._quote(joined)[2], 10350)
        self.assertRaisesRegex(BufferError, "confirmed", den._preflight, joined, save=False)


if __name__ == "__main__":
    unittest.main()
