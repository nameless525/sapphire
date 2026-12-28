"""S48 FD1 replay into D18's existing stationary sight witness.

One channel, periodic 32² domain. S2 reads frozen signed densities. The next
mask includes changed outputs, producer retirement and later weather edits.
"""
from pathlib import Path
from itertools import product
import random
import sys
import unittest

if __package__:
    from . import test_m7_wcs as wcs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_wcs as wcs


ALL = (1 << 256) - 1
CALM = ((0, 0),) * 256
EMPTY = (0,) * 1024


def replay(old, flow, producers=()):
    """Independent dense gather. Use signed differences, x before y."""
    def interpolate(a, b, t):
        return a + ((b - a)*abs(t) + 64)//128

    result = []
    for y in range(32):
        for x in range(32):
            dx, dy = flow[16*(y//2) + x//2]
            column = (x - (dx > 0) + (dx < 0)) % 32
            row = (y - (dy > 0) + (dy < 0)) % 32
            a = interpolate(old[y*32+x], old[y*32+column], dx)
            b = interpolate(old[row*32+x], old[row*32+column], dx)
            result.append(interpolate(a, b, dy))
    for _, index, delta in sorted(producers):
        result[index] += delta
    return tuple(min(127, max(-128, v)) for v in result)


def region(i):
    return (i >> 6)*16 + (i >> 1 & 15)


def halo(changed):
    """Separable 3x3 macro dilation. Rotations apply only on the periodic domain."""
    rows = []
    for r in range(16):
        m = (changed >> (16*r)) & 65535
        rows.append((m | m << 1 | m >> 1 | m >> 15 | m << 15) & 65535)
    return sum((rows[r-1] | rows[r] | rows[(r+1)%16]) << (r*16) for r in range(16))


def receivers(i, flow):
    """Periodic 2x2 blocks. A changed texel borders exactly three other blocks."""
    k = region(i)
    sx = 1 if i & 1 else -1
    sy = 1 if i & 32 else -1
    col = (k+sx) % 16
    row = (k+sy*16) & 240
    x, y, diagonal = (k & 240) | col, row | (k & 15), row | col
    wake = 1 << k
    if flow[x][0]*sx > 0:
        wake |= 1 << x
    if flow[y][1]*sy > 0:
        wake |= 1 << y
    if flow[diagonal][0]*sx > 0 and flow[diagonal][1]*sy > 0:
        wake |= 1 << diagonal
    return wake


def advance(old, flow, due, producers=(), late=(), *, reuse=True, directed=False):
    """One slot. Cache entries are private to this pinned source traversal."""
    if type(due) is not int or not 0 <= due <= ALL:
        raise ValueError("invalid obligation")
    touched = 0
    for _, i, _ in producers:
        touched |= 1 << region(i)
    due |= touched
    writes = list(old)
    cache = [None]*32
    mixes = visits = 0

    def mix(a, b, t):
        nonlocal mixes
        mixes += 1
        return ((a*(128-t) + b*t + 64) >> 7)

    for y in range(32):
        bits = (due >> (16*(y//2))) & 65535
        while bits:
            k = (bits & -bits).bit_length()-1
            bits &= bits-1
            dx, dy = flow[(y//2)*16+k]
            for x in (2*k, 2*k+1):
                visits += 1
                def horizontal(row):
                    hit = cache[x]
                    if reuse and hit and hit[:2] == (row, dx):
                        return hit[2]
                    a = old[32*row+x]+128
                    if dx == 0:
                        return a
                    neighbor = (x + (1 if dx < 0 else -1)) & 31
                    return mix(a, old[32*row+neighbor]+128, abs(dx))

                a = horizontal(y)
                if dy:
                    row = (y + (1 if dy < 0 else -1)) & 31
                    b = horizontal(row)
                    cache[x] = (row, dx, b) if dy < 0 else (y, dx, a)
                    a = mix(a, b, abs(dy))
                else:
                    # BUG-FD-07 fix: cache horizontal interpolation even when dy == 0
                    cache[x] = (y, dx, a)
                writes[32*y+x] = a-128

    events = []
    for occurrence, i, delta in sorted(producers):
        events.append((occurrence, i, writes[i]))
        writes[i] += delta
    result = tuple(max(-128, min(127, v)) for v in writes)
    changed = 0
    for i, (a, b) in enumerate(zip(old, result)):
        if a != b:
            changed |= receivers(i, flow) if directed else 1 << region(i)
    later = list(flow)
    following = (changed if directed else halo(changed)) | touched
    for _, index, vector in sorted(late):
        following |= 1 << index
        later[index] = vector
    return result, tuple(later), following, events, (visits, mixes)


def advance_slab(old, flow, due, producers=(), late=(), *, directed=False):
    """Separable 2-pass slab advection with symmetric |dx|==64 edge-midpoint reuse.

    Counts every individual scalar rounded mix identically to advance(..., reuse=False).
    Pass 1 computes horizontal mixes per needed (row, dx_key), folding dx=+64 and
    dx=-64 into the same undirected edge-midpoint table edge_h[row][x] =
    mix(old[row, x], old[row, (x+1)&31], 64) so X-reversals and row-0 wrap incur
    0 redundant horizontal mixes. Bit-exact against replay(old, flow, producers).
    """
    if type(due) is not int or not 0 <= due <= ALL:
        raise ValueError("invalid obligation")
    touched = 0
    for _, i, _ in producers:
        touched |= 1 << region(i)
    due |= touched
    writes = list(old)
    mixes = visits = 0
    h_cache = {}

    def ensure_h_cols(row, key, cols):
        nonlocal mixes
        buf = h_cache.get((row, key))
        if buf is None:
            buf = [None] * 32
            h_cache[(row, key)] = buf
        for c in cols:
            if buf[c] is not None:
                continue
            a = old[32 * row + c] + 128
            if key == 0:
                buf[c] = a
                continue
            mixes += 1
            if key == "mid64":
                b = old[32 * row + ((c + 1) & 31)] + 128
                buf[c] = (a + b + 1) >> 1
            else:
                nb = (c + (1 if key < 0 else -1)) & 31
                b = old[32 * row + nb] + 128
                t = abs(key)
                buf[c] = (a * (128 - t) + b * t + 64) >> 7
        return buf

    for y in range(32):
        bits = (due >> (16 * (y // 2))) & 65535
        if not bits:
            continue
        active_cols = []
        while bits:
            k = (bits & -bits).bit_length() - 1
            bits &= bits - 1
            dx, dy = flow[(y // 2) * 16 + k]
            active_cols.append((2 * k, dx, dy))
            active_cols.append((2 * k + 1, dx, dy))
        visits += len(active_cols)
        # Pass 1: horizontal requests grouped by (row, key)
        h_reqs = {}
        for x, dx, dy in active_cols:
            key = "mid64" if abs(dx) == 64 else dx
            col = ((x - 1) & 31) if dx == 64 else x
            h_reqs.setdefault((y, key), set()).add(col)
            if dy:
                row2 = (y + (1 if dy < 0 else -1)) & 31
                h_reqs.setdefault((row2, key), set()).add(col)
        for (row, key), cols in h_reqs.items():
            ensure_h_cols(row, key, cols)
        # Pass 2: scalar vertical interpolation (1 mix per non-zero dy pixel)
        for x, dx, dy in active_cols:
            key = "mid64" if abs(dx) == 64 else dx
            col = ((x - 1) & 31) if dx == 64 else x
            a = h_cache[(y, key)][col]
            if dy == 0:
                writes[32 * y + x] = a - 128
            else:
                row2 = (y + (1 if dy < 0 else -1)) & 31
                b = h_cache[(row2, key)][col]
                t = abs(dy)
                mixes += 1
                writes[32 * y + x] = ((a * (128 - t) + b * t + 64) >> 7) - 128

    events = []
    for occurrence, i, delta in sorted(producers):
        events.append((occurrence, i, writes[i]))
        writes[i] += delta
    result = tuple(max(-128, min(127, v)) for v in writes)
    changed = 0
    for i, (a, b) in enumerate(zip(old, result)):
        if a != b:
            changed |= receivers(i, flow) if directed else 1 << region(i)
    later = list(flow)
    following = (changed if directed else halo(changed)) | touched
    for _, index, vector in sorted(late):
        following |= 1 << index
        later[index] = vector
    return result, tuple(later), following, events, (visits, mixes)


class AmbientJoin(unittest.TestCase):
    def test_directional_support_is_destination_local(self):
        # Invert independently enumerated gathers. The center is always due
        # even at an exact one-cell shift. Both axes use symmetric [-127, +127] destination flow.
        rng = random.Random(413)
        for flow in (CALM, ((-127, -127),)*256, ((1, 1),)*256,
                     tuple((rng.randint(-1, 1), rng.randint(-1, 1)) for _ in range(256))):
            inverse = [0]*1024
            for y, x in product(range(32), repeat=2):
                k = (y//2)*16+x//2
                u, v = flow[k]
                for a in (x, (x - (u > 0) + (u < 0)) % 32):
                    for b in (y, (y - (v > 0) + (v < 0)) % 32):
                        inverse[b*32+a] |= 1 << k
            self.assertEqual([receivers(i, flow) for i in range(1024)], inverse)

    def test_diagonal_density_blocks_stationary_sight(self):
        old = list(EMPTY)
        old[2] = 96
        flow = ((64, 64),) + CALM[1:]
        first, _, due, _, _ = advance(old, flow, 0, [(1, 1023, 127)])
        self.assertEqual(first, replay(old, flow, [(1, 1023, 127)]))
        self.assertTrue(due & 1)
        second, _, _, _, (visits, _) = advance(first, flow, due)
        self.assertEqual((second, visits, second[0]), (replay(first, flow), 36, 32))
        pulse = advance(old, flow, 0, [(1, 1023, 127)], directed=True)
        reduced = advance(first, flow, pulse[2], directed=True)
        self.assertEqual((pulse[0], reduced[0], reduced[-1][0]), (first, second, 8))
        missed = advance(first, flow, due & ~1)[0]
        self.assertEqual(missed[0], 0)
        corridor = {(7, 0), (7, 2)}
        def smoke(values):
            return wcs.Effect(wcs.SMOKE, tuple(((7, i), v) for i, v in enumerate(values) if v))
        self.assertTrue(wcs.clear_corridor(smoke(missed), corridor))
        opening = smoke(first), smoke(second), (0,)*6
        held = wcs.opening(*opening, carry=False)
        self.assertEqual(held[:3], opening)
        active, _, revisions, dirty = wcs.opening(*held[:3])
        self.assertEqual(revisions, (0, 1, 0, 0, 0, 1))
        self.assertIn((7, 0), dirty)
        self.assertFalse(wcs.clear_corridor(active, corridor))

    def test_same_macro_receives_weather_after_capture(self):
        old = EMPTY[:-1] + (1,)
        # Ordered closing writes target the same bit the slot just consumed (symmetric [-127, +127] flow).
        late = ((9, 0, (64, 64)), (7, 0, (0, -127)))
        frozen, flow, following, _, _ = advance(old, CALM, 1, late=late)
        self.assertEqual((frozen, following), (old, 1))
        self.assertEqual(flow[0], (64, 64))
        result = advance(frozen, flow, following)[0]
        self.assertEqual(result, replay(old, flow))
        self.assertEqual(result[0], 1)  # two half-ties, single bilinear round gives 0
        self.assertEqual(advance(frozen, flow, following & ~1)[0][0], 0)
        self.assertEqual(advance(frozen, flow, following)[0], result)

    def test_one_shot_cancels_advection_but_retirement_must_wake(self):
        flow = ((64, 64),) + CALM[1:]
        old = EMPTY[:-1] + (127,)
        source = [(1, 0, -32)]
        same, _, due, events, _ = advance(old, flow, 0, source)
        self.assertEqual((same, events), (old, [(1, 0, 32)]))
        self.assertEqual(same, replay(old, flow, source))
        self.assertEqual(due, 1)
        self.assertEqual(advance(same, flow, due)[0], replay(old, flow))
        self.assertEqual(advance(same, flow, 0)[0][0], 0)
        self.assertEqual(replay(old, flow)[0], 32)

    def test_all_macro_seams_and_both_directions(self):
        for k in range(256):
            area = {16*((k//16+y)%16) + (k%16+x)%16 for x in (-1, 0, 1) for y in (-1, 0, 1)}
            self.assertEqual(halo(1 << k), sum(1 << i for i in area))
        old = tuple((i*31 & 255)-128 for i in range(1024))
        for vector in ((64, 64), (-127, -127), (37, -79)):
            flow = (vector,)*256
            plain = advance(old, flow, ALL, reuse=False)
            cached = advance(old, flow, ALL)
            self.assertEqual(cached[:-1], plain[:-1])
            self.assertEqual(cached[0], replay(old, flow))
            self.assertEqual((plain[-1], cached[-1]), ((1024, 3072), (1024, 2080)))
        self.assertEqual(advance(old, CALM, ALL)[-1], (1024, 0))

    def test_competing_sources_and_sparse_replay(self):
        rng = random.Random(714)
        old, flow, due, directed = EMPTY, CALM, ALL, ALL
        for slot in range(64):
            sources = [(1, 0, 200), (2, 0, -200)]
            sources += [(3+i, rng.randrange(1024), rng.randint(-128, 127))
                        for i in range(128 if slot % 9 == 8 else slot % 4)]
            late = [(i, rng.randrange(256), (rng.randint(-127, 127), rng.randint(-127, 127)))
                    for i in range(256 if slot % 7 == 6 else slot % 5)]
            expected_flow = dict(enumerate(flow))
            for _, index, vector in late:
                expected_flow[index] = vector
            expected = replay(old, flow, sources)
            rng.shuffle(sources)
            rng.shuffle(late)
            result, new_flow, following, events, _ = advance(old, flow, due, sources, late)
            trial = advance(old, flow, directed, sources, late, directed=True)
            self.assertEqual((trial[0], trial[1], trial[3]), (expected, new_flow, events))
            directed = trial[2]
            self.assertEqual(directed & ~following, 0)
            self.assertEqual(result, expected)
            self.assertEqual(new_flow, tuple(expected_flow.values()))
            self.assertEqual(events[:2], [(1, 0, events[0][2]), (2, 0, events[0][2]+200)])
            self.assertEqual([e[0] for e in events], list(range(1, 1+len(sources))))
            old, flow, due = result, new_flow, following


    def test_dy_zero_cache_fix_and_slab_parity(self):
        # BUG-FD-07: row with dy==0 must still populate horizontal cache for next row.
        old = tuple((i * 31 & 255) - 128 for i in range(1024))
        flow = tuple((64, 0 if k // 16 % 2 == 0 else 64) for k in range(256))
        plain = advance(old, flow, ALL, reuse=False)
        cached = advance(old, flow, ALL, reuse=True)
        slab = advance_slab(old, flow, ALL)
        self.assertEqual(cached[:-1], plain[:-1])
        self.assertEqual(slab[:-1], plain[:-1])
        self.assertEqual(slab[0], replay(old, flow))
        # Row 2,6,... reuse row 1,5,... (which had dy==0) via cache -> exact 1536 scalar mixes (vs 1792 buggy, 2048 plain)
        self.assertEqual(plain[-1][1], 2048)
        self.assertEqual(cached[-1][1], 1536)
        self.assertEqual(slab[-1][1], 1536)
        # Random arbitrary flows parity for advance_slab under D26 symmetric [-127, +127] clamp.
        rng = random.Random(901)
        rand_flow = tuple((rng.randint(-127, 127), rng.randint(-127, 127)) for _ in range(256))
        self.assertEqual(advance_slab(old, rand_flow, ALL)[0], replay(old, rand_flow))

    def test_symmetric_k14_and_ingress_flow_clamp(self):
        # D26: ingress clamps macro flow to [-127, +127] (-128 -> -127), and K14 uses exact
        # symmetric round-half-away-from-zero (for alpha=4096 [1/8]: (s+2c+3)>>3 if s<6c, (s+2c+4)>>3 if s>6c).
        clamp_flow = lambda v: max(-127, min(127, v))
        self.assertEqual((clamp_flow(-128), clamp_flow(-127), clamp_flow(127)), (-127, -127, 127))

        def k14_eighth_ref(c, s):
            d = s - 6 * c
            if d == 0:
                return c
            # Round half away from zero: sign(d) * ((|d| + 4) // 8)
            step = (abs(d) + 4) // 8
            return c + (step if d > 0 else -step)

        def k14_eighth_fast(c, s):
            if s < 6 * c:
                return (s + 2 * c + 3) >> 3
            if s > 6 * c:
                return (s + 2 * c + 4) >> 3
            return c

        # Exhaustive parity across all 256 x 1,531 = 391,936 (c, s) pairs + symmetry & 0-ghost check.
        for c in range(256):
            for s in range(6 * 255 + 1):
                fast = k14_eighth_fast(c, s)
                self.assertEqual(fast, k14_eighth_ref(c, s))
        # Exact antisymmetry around equilibrium: delta(c, 6c - d) == -delta(c, 6c + d).
        for c in (0, 1, 64, 128, 200):
            for d in range(1, min(6 * c, 6 * (255 - c)) + 1, 7):
                self.assertEqual(k14_eighth_fast(c, 6 * c - d) - c,
                                 -(k14_eighth_fast(c, 6 * c + d) - c))
        # Isolated cell (s=0) with unconditional saturating evap_step=1 decays monotonically to 0
        # (matching D26 L60: gauge = saturating_sub(clamp_u8(c + delta), evap_step)).
        val = 255
        ticks = 0
        while val > 0 and ticks < 30:
            nxt = k14_eighth_fast(val, 0)
            val = max(0, nxt - 1)
            ticks += 1
        self.assertEqual(val, 0)
        self.assertLessEqual(ticks, 30)


def comparison_rows():
    old = list(EMPTY)
    old[2] = 96
    flow = ((64, 64),) + CALM[1:]
    pulse = [(1, 1023, 127)]
    first, _, due, _, _ = advance(old, flow, 0, pulse)
    if first != replay(old, flow, pulse):
        raise AssertionError("pulse placement")
    dense = advance(first, flow, ALL, reuse=False)
    sparse = advance(first, flow, due)
    if (sparse[:-1] != dense[:-1] or sparse[0] != replay(first, flow)
            or sparse[0][0] + sparse[0][2] != 128):
        raise AssertionError("diagonal plume")
    yield ("D26 FD1 diagonal wake", "destination visits", dense[-1][0], sparse[-1][0],
           "Second slot after a corner pulse on a periodic 32² plane. Expand changed blocks across both seams. Charge mask formation and output preservation separately.")
    old = tuple((i*31 & 255)-128 for i in range(1024))
    for name, flow in (("uniform flow", ((64, 64),)*256),
                       ("reversing X", tuple((64 if k//16 % 2 else -64, 64) for k in range(256)))):
        plain = advance(old, flow, ALL, reuse=False)
        trial = advance_slab(old, flow, ALL)
        if trial[:-1] != plain[:-1] or trial[0] != replay(old, flow):
            raise AssertionError("rounded interpolation or wake mismatch")
        yield ("D26 FD1 " + name, "rounded mixes", plain[-1][1], trial[-1][1],
               "One full 32² periodic sweep at half-cell speed per axis. Separable 2-pass scalar slab with symmetric |dx|==64 edge-midpoint reuse (0 wrap/reversal misses).")


if __name__ == "__main__":
    unittest.main()
