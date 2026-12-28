"""D6/D10 desktop host-tile selection against ordered dense O17 replay."""
from pathlib import Path
import random
import struct
import sys
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


def replay(zones, proxies, contact, rows, scratch=0):
    """Model one validated generation. Costs count O17 candidate visits only."""
    # The validation and selection passes require the same materialized rows.
    # A one-shot iterator would be exhausted after validation.
    if (type(rows) not in (list, tuple) or
            any(type(a) not in (tuple, list, range, bytes, bytearray) for a in (zones, proxies, contact))
            or len(proxies) != 24 or len(zones) != len(contact)
            or type(scratch) is not int or scratch < 0
            or any(type(v) is not int or not 0 <= v <= 255 for v in contact)):
        raise ValueError("chart")
    if any(type(p) is not int or not 0 <= p < 32 for p in proxies):
        raise ValueError("zone mapping")
    # Validate before selecting chains. An off-zone row can escape unpacking
    # entirely in the indexed path while the dense path still visits it.
    if any(type(row) not in (tuple, list, bytes) or len(row) != 4
           or any(type(v) is not int or not 0 <= v <= 255 for v in row)
           or row[0] >= 32 for row in rows):
        raise ValueError("unmapped contributor")
    # In production carry mixed/uniform out of the mandatory overlap-list build.
    mixed = len({row[0] for row in rows}) > 1
    indexed = scratch >= 256 and mixed and len(rows) <= 224
    visits = 0
    if indexed:
        head = bytearray([255])*32
        link = bytearray(224)
        for i in reversed(range(len(rows))):
            p = rows[i][0]
            link[i], head[p] = head[p], i
            visits += 1

    pixels = bytearray()
    order = []
    for x, zone in enumerate(zones):
        if type(zone) is not int or not 0 <= zone < 24:
            raise ValueError("zone")
        proxy = proxies[zone]
        g, b, a = contact[x], 0, 0
        i = head[proxy] if indexed else 0
        while i != (255 if indexed else len(rows)):
            visits += 1
            p, wetness, coverage, height = rows[i]
            if p == proxy:
                order.append((x, i))
                g, b, a = max(g, wetness), max(b, coverage), max(a, height)
            i = link[i] if indexed else i+1
        pixels.extend((g, b, a))
    return pixels, order, visits


def tile_masks(alpha, extent, gutter):
    """Destination-indexed O17 masks for the square nearest-chart fixture.

    An invalid zone has no receiver. A gutter copies the nearest interior
    texel, including at corners. A changed mapping requires fresh masks.
    """
    if (type(alpha) is not bytes or len(alpha) != 256**2 or type(extent) is not int
            or extent not in (256, 512) or type(gutter) is not int or not 0 <= 2*gutter < extent):
        raise ValueError("mapping")
    width = extent-2*gutter
    def source(i):
        inside = max(0, min(i-gutter, width-1))
        return (2*inside+1)*128//width
    masks = bytearray()
    for y in range(0, extent, 16):
        top, bottom = source(y), source(y+15)
        for x in range(0, extent, 16):
            left, right = source(x), source(x+15)
            mask = 0
            # Bound the complete reference footprint of the destination tile.
            # Full 24-bit u32 mask (zero aliasing between zones 0..7 and 16..23).
            for v in range(top, bottom+1):
                for u in range(left, right+1):
                    zone = alpha[256*v+u]
                    if zone < 24:
                        mask |= 1 << zone
            masks.extend(struct.pack("<I", mask))
    return bytes(masks)


class DeformMarks(unittest.TestCase):
    def test_single_pass_aliases_cannot_disappear_in_validation(self):
        class Rows(list):
            def __iter__(self):
                return iter(())
        rows = [(7, 255, 100, 1)]
        for bad in (iter(rows), Rows(rows), [None], [iter(rows[0])]):
            with self.assertRaises(ValueError):
                replay([7], range(24), [0], bad, 256)

    def test_destination_tiles_gutters_and_promotion(self):
        # A lone source texel in zone 23 dirties tile (15,15) at 256,
        # and (31,31) when promoted to a 512 target — bit 23 in u32 (0x00800000), never aliased to bit 7!
        chart = b"\xff"*(256**2-1)+b"\x17"
        for extent in (256, 512):
            masks = tile_masks(chart, extent, 0)
            self.assertEqual(len(masks), 4*(extent//16)**2)
            self.assertEqual(masks, bytes(len(masks)-4)+struct.pack("<I", 1 << 23))
        chart = bytes((x//16 + 7*(y//16))%25 for y in range(256) for x in range(256))
        for extent, gutter in ((256, 0), (512, 0), (256, 4), (512, 3)):
            masks = [m for m, in struct.iter_unpack("<I", tile_masks(chart, extent, gutter))]
            width = extent-2*gutter
            # Exhaustively project individual texel centers, independently
            # of the rectangle bounds used by the mask cooker.
            ref = [int(256*(max(gutter, min(i, extent-gutter-1))-gutter+0.5)/width)
                   for i in range(extent)]
            n = extent//16
            for y, v in enumerate(ref):
                for x, u in enumerate(ref):
                    zone = chart[v*256+u]
                    if zone < 24 and not masks[(y//16)*n+x//16] & (1 << zone):
                        self.fail((extent, gutter, x, y, zone))
        for bad in (True, 128, -1, 0.0):
            with self.assertRaises(ValueError):
                tile_masks(chart, 256, bad)

    def test_off_zone_corruption_rejected_before_chain_selection(self):
        for invalid in ((1,), (1, 2, 3, 4, 5), (1, -1, 0, 0), (1, 0, 256, 0), (1, 0, 0, True)):
            for scratch in (0, 256):
                with self.assertRaises(ValueError):
                    replay([0], range(24), [1], [(0, 1, 2, 3), invalid], scratch)

    def test_full_dh_mixed_and_uniform(self):
        zones = list(range(16))*16
        proxies = list(range(24))
        for active in (1, 16):
            rows = [(i % active, i, 255-i, (13*i) % 256) for i in range(224)]
            control = replay(zones, proxies, range(256), rows)
            trial = replay(zones, proxies, range(256), rows, 256)
            self.assertEqual(trial[:2], control[:2])
            self.assertEqual(control[2], 57344)
            self.assertEqual(trial[2], 3808 if active == 16 else 57344)
            self.assertIn((15 if active == 16 else 0, 223), trial[1])
            self.assertEqual(replay(zones, proxies, range(256), rows, 255), control)
        overflow = rows + [(31, 210, 20, 12)]
        self.assertEqual(replay(zones, proxies, range(256), overflow, 256),
                         replay(zones, proxies, range(256), overflow))

    def test_alias_is_dirty_but_not_a_match_and_deletion_restores_green(self):
        # 0 and 16 alias in the dirty mask. Only 0 and 23 share a logical proxy.
        proxies = list(range(24))
        proxies[0] = proxies[23] = 31
        zones = (0, 16, 23)
        contact = (71, 72, 73)
        rows = [(31, 199, 200, 201), (16, 23, 1, 2), (31, 171, 4, 66)]
        for live in (rows, rows[1:], rows[1:2], []):
            a = replay(zones, proxies, contact, live, 256)
            b = replay(zones, proxies, contact, live)
            self.assertEqual(a[:2], b[:2])
        self.assertEqual(replay(zones, proxies, contact, rows, 256)[0],
                         bytes([199, 200, 201, 72, 1, 2, 199, 200, 201]))
        self.assertEqual(a[0], bytes([71, 0, 0, 72, 0, 0, 73, 0, 0]))
        for zone in (24, 255, -1):
            with self.assertRaises(ValueError):
                replay([zone], proxies, [71], rows, 256)
        with self.assertRaises(ValueError):
            replay(zones, proxies, contact, rows + [(32, 0, 0, 0)], 256)

    def test_sparse_trails_across_all_candidate_counts(self):
        rng = random.Random(17)
        for count in range(225):
            zones = [rng.randrange(24) for _ in range(17)]
            proxies = [rng.randrange(32) for _ in range(24)]
            rows = [(rng.randrange(32), *rng.randbytes(3)) for _ in range(count)]
            self.assertEqual(replay(zones, proxies, range(17), rows, 256)[:2],
                             replay(zones, proxies, range(17), rows)[:2])


if __name__ == "__main__":
    unittest.main()
