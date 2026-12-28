"""D24 WS5 control projection at a verified owner cut. SHA-256 compares test
inputs only. Copies and scalar rebuilds here are reference work.
"""
from hashlib import sha256
from struct import Struct
import unittest

if __package__:
    from . import test_m7_promotions as ws
    from .test_m7_resident_delta import rebuilt
    from .test_m7_resident_map import MC, DA, colliders, location
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_promotions as ws
    from test_m7_resident_delta import rebuilt
    from test_m7_resident_map import MC, DA, colliders, location


HEADER = Struct("<32s32sIHHQQQII24x")
COUNTS = Struct("<QQ")
SEED = bytes(range(1, 33))
ALICE, BOB, FRESH = (bytes([n]) * 32 for n in (0xa1, 0xb2, 0xc3))


def native(world, key, live, pending):
    ops, slices, target, before, after = ws.CONTROL.unpack_from(world.image)
    return HEADER.pack(SEED, key, 17, ops, slices, target, live, pending, before, after)


def project(header):
    if len(header) != HEADER.size:
        raise ValueError("extent")
    return header[:32] + bytes(32) + header[64:80] + bytes(16) + header[96:]


def xor(a, b):
    if len(a) != len(b):
        raise ValueError("extent")
    return bytes(x ^ y for x, y in zip(a, b))


def delta(before, after):
    return xor(project(before), project(after))


def receive(wire, world, size, *, fresh_key=None, rollback_from=None):
    """The other owners have independently verified the destination world.
    Inject a local replacement key on transfer. Keep the receiver's on undo.
    """
    if project(wire) != wire:
        raise ValueError("noncanonical lane")
    if rollback_from is None:
        if type(fresh_key) is not bytes or len(fresh_key) != 32:
            raise ValueError("invalid transfer key")
        key, image = fresh_key, wire
    else:
        key = rollback_from[32:64]
        image = xor(project(rollback_from), wire)
    if image != SEED + bytes(32) + (17).to_bytes(4, "little") + world.image[68:128]:
        raise ValueError("owner cut")
    probes = rebuilt(world.residents, size).meter.used["probes"]
    return image[:32] + key + image[64:80] + COUNTS.pack(probes, 0) + image[96:]


def split(size):
    # Fill the union. Only the projected right fragment occupies bit 31.
    start = ws.MESO + 32
    army = (start, 4, 7, 2**32 + 8, 2**32 + 9)
    left = (start, 1, 7, 10, army[4])
    right = (start + 2, 2, 7, 11, army[4])
    others = tuple((ws.MESO + i, 1, 100 + i, 1, 2) for i in range(29))
    pins = {s: (2**32 + s, 2, 23, 41) for s in (1, 2)}
    fill = (start + 1, 0, 1, pins[1], army, None)
    plan = ws.Backing(44, others + (army,), others + (left, right), (fill,))
    # A real collision makes the projected P differ from both live P and N.
    home = location(start + 1, size)[0]
    other = next(k for k in colliders(size, home) if k >= start + 4)
    opening = ws.live((0, other), pins, plan.opening, gameplay=43)
    held = ws.restore(ws.seal(opening, plan), plan)
    return held, ws.restore(held, plan, install_at=44)


def flip(image, i, bit):
    return image[:i] + bytes([image[i] ^ bit]) + image[i+1:]


class ResidentImageTests(unittest.TestCase):
    def test_transfer_requires_a_fixed_width_immutable_local_key(self):
        for size in (MC, DA):
            held, _ = split(size)
            wire = project(native(held, ALICE, 1, 0))
            for key in (None, b"", FRESH[:-1], FRESH + b"\0", bytearray(FRESH),
                        memoryview(FRESH), "x" * 32):
                length = None if key is None else len(key)
                with self.subTest(size=size, key_type=type(key), length=length):
                    with self.assertRaisesRegex(ValueError, "transfer key"):
                        receive(wire, held, size, fresh_key=key)
            self.assertEqual(receive(wire, held, size, fresh_key=FRESH),
                             native(held, FRESH, 1, 0))

    def test_hold_transfer_install_and_inverse(self):
        for size in (MC, DA):
            held, installed = split(size)
            # Poison private counters independently, including unpublished work.
            a = native(held, ALICE, 1, 3)
            b = native(held, BOB, 2**63, 2**64 - 1)
            saved = project(a)
            self.assertEqual(len(saved), 128)
            self.assertEqual(saved, project(b))
            self.assertEqual(sha256(saved).digest(), sha256(project(b)).digest())
            self.assertEqual(delta(a, b), bytes(128))
            self.assertEqual(saved[96:104], bytes.fromhex("ffffff5f ffffffbf"))
            joined = receive(saved, held, size, fresh_key=FRESH)
            self.assertEqual(joined, native(held, FRESH, 1, 0))
            self.assertEqual(project(joined), saved)

            after = native(installed, BOB, 3, 0)
            committed = project(after)
            self.assertEqual(committed[96:104], bytes.fromhex("ffffff7f ffffff7f"))
            self.assertEqual(receive(committed, installed, size, fresh_key=FRESH),
                             native(installed, FRESH, 3, 0))
            edge = delta(a, after)
            self.assertEqual(edge, delta(b, native(installed, FRESH, 0, 17)))
            self.assertEqual(edge, xor(saved, committed))
            self.assertEqual(receive(edge, held, size, rollback_from=after),
                             native(held, BOB, 1, 0))

    def test_both_memberships_matter_even_with_identical_physical_union(self):
        held, _ = split(MC)
        saved = project(native(held, ALICE, 1, 0))
        # Retain a projected fragment in the opening or the predecessor in
        # the projection. Counts, row order, pins and union are unchanged.
        for bad in (flip(saved, 99, 0x80), flip(saved, 103, 0x40)):
            _, _, _, opening, projected = ws.CONTROL.unpack(bad)
            self.assertEqual(opening | projected, 2**32 - 1)
            self.assertNotEqual(sha256(project(bad)).digest(), sha256(saved).digest())
            with self.assertRaisesRegex(ValueError, "owner"):
                receive(bad, held, MC, fresh_key=FRESH)

    def test_reject_poisoned_import_and_delta_before_publication(self):
        held, installed = split(MC)
        saved = project(native(held, ALICE, 1, 0))
        after = native(installed, BOB, 3, 0)
        for source, args in ((saved, dict(fresh_key=FRESH)),
                             (delta(saved, after), dict(rollback_from=after))):
            for i in range(128):
                private = 32 <= i < 64 or 80 <= i < 96
                bad = flip(source, i, 128)
                with self.subTest(offset=i, undo="rollback_from" in args):
                    # Check every boundary, including the hand, target, both
                    # masks and reserved tail. Wire validation must not scrub.
                    self.assertEqual(project(bad) == source, private)
                    with self.assertRaisesRegex(ValueError, "lane" if private else "owner"):
                        receive(bad, held, MC, **args)
            for bad in (source[:-1], source + bytes(1)):
                with self.assertRaisesRegex(ValueError, "extent"):
                    receive(bad, held, MC, **args)


if __name__ == "__main__":
    unittest.main()
