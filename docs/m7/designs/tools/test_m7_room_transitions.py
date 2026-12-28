"""S27/S28. W6 static cover through streamed WL12 rooms. No device timing.

The fixture uses integer 1/32 m heights and exact grid pitches. Each immutable
tile generation stands for an authenticated payload in its zone epoch.
"""
from itertools import product
from math import floor
from typing import NamedTuple
import unittest


class Grid(NamedTuple):
    epoch: int = 1
    cell: int = 32
    pitch: float = 1
    lift: int = 0

    @property
    def side(self):
        return int(self.cell / self.pitch)


class Tile(NamedTuple):
    grid: Grid
    cell: tuple
    generation: int
    words: tuple
    address: int = 0  # synthetic M6 placement, ignored by the candidate


class Room(NamedTuple):
    revision: int
    sealed: bool


class Window(NamedTuple):
    grid: Grid
    corner: tuple  # minimum logical cell, in zone coordinates
    room: Room
    keys: tuple
    pixels: tuple

    def load(self, x, z):
        """One integer tap after conversion to logical window coordinates."""
        n = self.grid.side
        if not (0 <= x < 3*n and 0 <= z < 3*n):
            raise LookupError("outside W6 coverage")
        col, i = divmod(x, n)
        row, j = divmod(z, n)
        sx = (self.corner[0] + col) % 3
        sz = (self.corner[1] + row) % 3
        y, u = divmod(j*n + i, 128)
        return self.pixels[sz * (n*n//128) + y][128*sx + u]


def rectangles(dirty):
    """Disjoint writes. Extend a physical run down as far as possible."""
    remaining = set(dirty)
    while remaining:
        z, x = min(remaining)
        w = h = 1
        while (z, x+w) in remaining:
            w += 1
        cols = range(x, x+w)
        while all((z+h, i) in remaining for i in cols):
            h += 1
        remaining.difference_update(product(range(z, z+h), cols))
        yield x, z, w, h


def cells(corner):
    for j, i in product(range(3), repeat=2):
        yield corner[0] + i, corner[1] + j


def legacy_key(grid, corner, loaded):
    """M6 Stage equality at fixed zone ID and zero horizontal translation."""
    addresses = tuple(loaded[c].address if c in loaded and loaded[c].grid.side == grid.side
                      else 0 for c in cells(corner))
    return corner, grid.lift, addresses


def publish(previous, grid, corner, room, manifest, loaded):
    """Stage a private candidate. None in the manifest explicitly means open."""
    n = grid.side
    if n not in (16, 32, 64) or grid.pitch * n != grid.cell:
        raise ValueError("unsupported layout")
    rows = n*n // 128
    compatible = previous is not None and previous.grid == grid
    keys = [None] * 9
    dirty = {}
    for c in cells(corner):
        generation = manifest[c]
        tile = None if generation is None else loaded[c]
        if generation is not None and (
                (tile.grid, tile.cell, tile.generation) != (grid, c, generation)
                or len(tile.words) != n*n):
            raise ValueError("stale or incompatible tile")
        x, z = c[0] % 3, c[1] % 3
        k = 3*z + x
        keys[k] = (c, generation)
        if compatible and previous.keys[k] == keys[k]:
            continue
        if tile is None:
            dirty[z, x] = (0,) * (n*n)
        else:
            # A nonzero source that rebases to zero would alias open sky.
            if any(v and not 1 <= v-grid.lift <= 65535 for v in tile.words):
                raise ValueError("live height needed")
            dirty[z, x] = tuple(v-grid.lift if v else 0 for v in tile.words)

    # The private copy models the result of all writes, not a free allocation.
    pixels = (list(previous.pixels) if compatible else [(0,)*384] * (rows*3))
    pitched = 0
    copies = tuple(rectangles(dirty))
    for x, z, w, h in copies:
        for y in range(z*rows, (z+h)*rows):
            slot, offset = divmod(y, rows)
            start = offset*128
            line = tuple(v for col in range(x, x+w)
                         for v in dirty[slot, col][start:start+128])
            pitched += w * 256
            pixels[y] = pixels[y][:128*x] + line + pixels[y][128*(x+w):]
    return Window(grid, corner, room, tuple(keys), tuple(pixels)), pitched, len(copies)


def source(grid, corner):
    manifest, loaded = {}, {}
    for x, z in cells(corner):
        base = 1000 + (x*757 + z*3251) % 50000
        words = tuple(range(base, base + grid.side**2))
        manifest[x, z] = 1
        loaded[x, z] = Tile(grid, (x, z), 1, words)
    return manifest, loaded


def dense(grid, corner, manifest, loaded):
    """Independent Stage control. Paste whole tiles into a logical square."""
    n = grid.side
    out = [[0]*(3*n) for _ in range(3*n)]
    for (x, z), generation in manifest.items():
        if generation is None:
            continue
        left, top = n*(x-corner[0]), n*(z-corner[1])
        for i, word in enumerate(loaded[x, z].words):
            if word:
                ticks = word - 32768 - grid.lift
                out[top+i//n][left+i%n] = 32768 + min(32767, max(-32767, ticks))
    return out


def rain(window, room, x, y, slant):
    """One x-section of a drop above ground. The glass room covers x in [0,1)."""
    if room != window.room:
        raise ValueError("mixed weather receipts")

    def height(at):
        g = window.grid
        word = window.load(floor(at/g.pitch) - window.corner[0]*g.side,
                           -window.corner[1]*g.side)
        return (word-32768)/32 if word else float("-inf")

    back = x - slant*max(0, height(x) - y)
    w6_open = y >= height(back)
    # Intersect the entire fall segment below the room top with its x span.
    top = x - slant*(3-y)
    blocked = room.sealed and y < 3 and min(x, top) < 1 and max(x, top) >= 0
    return w6_open, w6_open and not blocked


class RoomTransitions(unittest.TestCase):
    def check_dense(self, image, manifest, loaded):
        expected = dense(image.grid, image.corner, manifest, loaded)
        for z, row in enumerate(expected):
            self.assertEqual([image.load(x, z) for x in range(len(row))], row)

    def test_crossing_reversal_jump_and_held_readers(self):
        for pitch in (1, .5):
            g = Grid(pitch=pitch)
            tile_bytes = 2*g.side**2
            previous = None
            for corner, writes in (((-2, -1), 9), ((-1, -1), 3), ((-2, -1), 3),
                                   ((-2, -2), 3), ((-1, -1), 5), ((-1, -1), 0),
                                   ((2, -1), 9)):
                manifest, loaded = source(g, corner)
                image, size, copies = publish(previous, g, corner, Room(1, False), manifest, loaded)
                self.assertEqual(size, writes*tile_bytes)
                if writes in (3, 9):
                    self.assertEqual(copies, 1)
                self.check_dense(image, manifest, loaded)
                if previous is not None:
                    self.check_dense(previous, *source(g, previous.corner))
                for x, z in ((-1, 0), (0, -1), (3*g.side, 0), (0, 3*g.side)):
                    self.assertRaises(LookupError, image.load, x, z)
                previous = image

    def test_slant_missing_reload_and_reopen(self):
        g, corner = Grid(), (-1, -1)
        c = (0, 0)
        manifest = {cell: None for cell in cells(corner)}
        manifest[c] = 1
        roof = Tile(g, c, 1, (32768 + 3*32,) + (0,)*1023, address=4096)
        sealed, door, removed = Room(7, True), Room(8, False), Room(9, False)
        held, _, _ = publish(None, g, corner, sealed, manifest, {c: roof})
        # The slanted probe steps from x=.25 to x=-1.75, outside the roof.
        self.assertEqual(rain(held, sealed, .25, 1, 1), (True, False))
        # Both endpoints outside, but the ray passes through the room.
        self.assertEqual(rain(held, sealed, 1.5, 1, 1), (True, False))
        self.assertEqual(rain(held, sealed, 1, 1, 0), (True, True))
        self.assertRaises(ValueError, rain, held, door, .25, 1, 1)
        opened, size, _ = publish(held, g, corner, door, manifest, {c: roof})
        self.assertEqual(size, 0)
        self.assertEqual(rain(opened, door, .25, 1, 1), (True, True))

        # Removing the glass roof reveals the terrace below it. Reuse the
        # same storage address. The historical Stage key cannot see this edit.
        terrace = roof._replace(generation=2, words=(32768 + 2*32,) + (0,)*1023)
        self.assertEqual(legacy_key(g, corner, {c: roof}), legacy_key(g, corner, {c: terrace}))
        manifest[c] = 2
        self.assertRaises(KeyError, publish, opened, g, corner, removed, manifest, {})
        for bad in (roof, terrace._replace(cell=(1, 0)), terrace._replace(words=(1,)),
                    terrace._replace(grid=Grid(cell=16, pitch=.5))):
            self.assertRaises(ValueError, publish, opened, g, corner, removed, manifest, {c: bad})
        changed, size, _ = publish(opened, g, corner, removed, manifest, {c: terrace})
        self.assertEqual(size, 2048)
        self.assertFalse(rain(opened, door, .25, 2.5, 0)[1])
        self.assertTrue(rain(changed, removed, .25, 2.5, 0)[1])
        self.assertFalse(rain(changed, removed, .25, 1, 0)[1])
        manifest[c] = None
        clear, size, _ = publish(changed, g, corner, Room(10, False), manifest, {c: terrace})
        self.assertEqual(size, 2048)
        self.assertTrue(rain(clear, clear.room, .25, 1, 0)[1])

    def test_same_side_scale_change_rebase_and_epoch(self):
        corner = (0, -2)
        held = None
        for grid in (Grid(cell=16), Grid(cell=16, pitch=.5), Grid(), Grid(lift=300),
                     Grid(lift=-5000), Grid(epoch=2, lift=-5000)):
            manifest, loaded = source(grid, corner)
            image, size, _ = publish(held, grid, corner, Room(1, False), manifest, loaded)
            self.assertEqual(size, 18*grid.side**2)
            self.check_dense(image, manifest, loaded)
            held = image

    def test_rebase_saturation_is_not_geometric_coverage(self):
        corner = (0, 0)
        manifest = {cell: None for cell in cells(corner)}
        manifest[corner] = 1
        for g, word in ((Grid(lift=-32), 65535), (Grid(lift=1), 1)):
            loaded = {corner: Tile(g, corner, 1, (word,) + (0,)*1023)}
            # The clamped Stage answer differs from the true rebased height.
            self.assertEqual(dense(g, corner, manifest, loaded)[0][0], word)
            self.assertNotEqual(word, word-g.lift)
            with self.assertRaisesRegex(ValueError, "live height"):
                publish(None, g, corner, Room(1, False), manifest, loaded)

    def test_patch_cover_and_staging_pitch(self):
        peak = 0
        for mask in range(512):
            dirty = {divmod(i, 3) for i in range(9) if mask & (1 << i)}
            covered = []
            writes = tuple(rectangles(dirty))
            peak = max(peak, len(writes))
            for x, z, w, h in writes:
                covered.extend(product(range(z, z+h), range(x, x+w)))
            self.assertCountEqual(covered, dirty)
        self.assertEqual(peak, 5)
        # Full reserved rows for an ordinary ML R16Uint square vs a column.
        def charge(width):
            return ((2*width+255)//256)*256*96
        self.assertEqual((charge(96), charge(32)), (24576, 24576))
        self.assertEqual(3 * 32**2 * 2, 6144)


if __name__ == "__main__":
    unittest.main()
