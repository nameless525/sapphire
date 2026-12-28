"""FM4 second span under the full-strip copy budget. CPU byte controls only."""
from itertools import product
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import rendering as film
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import rendering as film


def strip_plan(w, h, old, new, reusable, *, min_saved=0, ranked=False):
    """One 64-bit mask per 32-row strip. At most one split per active row.

    Original route spends splits in row order. The optional byte ranking
    uses one u32 candidate per strip before emitting the command stream.
    """
    if any(type(n) is not int or not 1 <= n <= 4096 for n in (w, h)):
        raise ValueError("outside 64-column film trial")
    if type(min_saved) is not int or min_saved < 0:
        raise ValueError("invalid byte threshold")
    rows = (h + 31) // 32
    full = [((0, w),)] * rows
    if (reusable is not True or not isinstance(old, (tuple, list))
            or not isinstance(new, (tuple, list)) or len(old) + len(new) > 256):
        return full
    masks = [0] * rows
    for boxes in (old, new):
        for box in boxes:
            if (not isinstance(box, (tuple, list)) or len(box) != 4
                    or any(type(x) is not int for x in box)):
                return full
            a, b, c, d = box
            if c < a or d < b:
                return full
            a, b, c, d = max(a, 0), max(b, 0), min(c, w), min(d, h)
            if a >= c or b >= d:
                continue
            # Inclusive last column avoids a shift by 64 on the native path.
            left, right = a // 64, (c - 1) // 64
            bits = ((1 << 64) - 1) >> (63 - right)
            bits &= ~((1 << left) - 1)
            for i in range(b // 32, (d - 1) // 32 + 1):
                masks[i] |= bits
    spare = masks.count(0)
    out = []
    candidates = []
    for i, mask in enumerate(masks):
        if not mask:
            out.append(())
            continue
        low, high = (mask & -mask).bit_length()-1, mask.bit_length()
        left, right = 64*low, min(w, 64*high)
        best = gap = 0
        if spare:
            for j in range(low, high):
                gap = 0 if mask & (1 << j) else gap + 1
                if gap > best:
                    best, cut = gap, 64*(j+1)
        # All interior cuts lie on 64 px boundaries. For every staging
        # format removing that gap preserves the final pitch rounding.
        score = best * min(32, h-32*i)
        if best and score*64*108 > min_saved:
            if ranked:
                # Larger score first, then lower strip index. Interior gaps
                # cannot end beyond column 63. 11 + 7 + 6 + 6 bits.
                candidates.append(score << 19 | (127-i) << 12 | best << 6 | cut//64)
                out.append(((left, right),))
            else:
                out.append(((left, cut-64*best), (cut, right)))
                spare -= 1
        else:
            out.append(((left, right),))
    if len(candidates) > spare:
        candidates.sort(reverse=True)
    for item in candidates[:spare]:
        i, gap, cut = 127-((item >> 12) & 127), (item >> 6) & 63, (item & 63)*64
        ((left, right),) = out[i]
        out[i] = ((left, cut-64*gap), (cut, right))
    return out


def costs(commands, h):
    byte_count = calls = 0
    for i, pair in enumerate(commands):
        for left, right in pair:
            for size in film.PLANES:
                byte_count += film.roundup(size*(right-left), 256)*min(32, h-32*i)
                calls += 1
    return byte_count, calls


class StripReadback(unittest.TestCase):
    def test_raw_planes_with_padding_and_disappearances(self):
        rng = Random(816)
        for w, h in ((1, 1), (65, 97), (317, 127), (769, 169), (4096, 33)):
            prior = {s: bytearray(w*h*s) for s in set(film.PLANES)}
            old = []
            for frame in range(18):
                new = []
                for _ in range(rng.randrange(6)):
                    x, y = rng.randint(-32, w), rng.randint(-32, h)
                    new.append((x, y, x+rng.randint(0, 72), y+rng.randint(0, 21)))
                if frame == 4:
                    new = [(0, h-1, 1, h), (w-1, h-1, w, h)]
                if frame in (3, 5):
                    new = []
                reusable = frame not in (0, 8)
                original = strip_plan(w, h, old, new, reusable)
                plan = strip_plan(w, h, old, new, reusable, ranked=True)
                before = film.plan(w, h, old, new, reusable)
                size, calls = costs(plan, h)
                self.assertLessEqual(size, costs(original, h)[0])
                self.assertEqual(calls, costs(original, h)[1])
                self.assertLessEqual(size, film.cost(before, h))
                self.assertLessEqual(calls, 13*len(before))
                for bpp, pixels in prior.items():
                    direct = film._raster(w, h, bpp, bytes(len(pixels)), new, frame+1)
                    for i, spans in enumerate(plan):
                        for left, right in spans:
                            count = bpp*(right-left)
                            padding = b"\xff" * (-count % 256)
                            for y in range(32*i, min(h, 32*i+32)):
                                p = (w*y + left)*bpp
                                copy = direct[p:p+count] + padding
                                pixels[p:p+count] = copy[:count]
                    self.assertEqual(pixels, direct)
                old = new

    def test_optimal_single_gap_and_budget_guard(self):
        for bits in product((0, 1), repeat=8):
            cols = [i for i, active in enumerate(bits) if active]
            if not cols:
                continue
            boxes = [(64*i, 0, 64*i+1, 1) for i in cols]
            plan = strip_plan(512, 64, [], boxes, True)
            cheapest = min(sum(max(c)-min(c)+1 for c in (cols[:i], cols[i:]) if c)
                           for i in range(len(cols)))
            self.assertEqual(costs(plan, 64)[0], cheapest*64*108*32)
        edges = [(0, 0, 1, 64), (511, 0, 512, 64)]
        for h, threshold in ((64, 0), (96, 384*108*32)):
            plan = strip_plan(512, h, [], edges, True, min_saved=threshold)
            self.assertEqual(plan[:2], [((0, 512),)]*2)
        self.assertEqual(strip_plan(512, 96, [], edges, True),
                         [((0, 64), (448, 512)), ((0, 512),), ()])
        for bad in (None, [None], [(1, 0, 0, 1)], [(1, 1, 1, 1)]*257, [(False, 0, 1, 1)]):
            self.assertEqual(strip_plan(512, 65, [], bad, True), [((0, 512),)]*3)
        with self.assertRaises(ValueError):
            strip_plan(4097, 128, [], [], True)

    def test_limited_credits_choose_largest_actual_byte_savings(self):
        # One spare set, two eligible strips. A tiny upper gap otherwise
        # consumes the credit needed for the 62-column gap below.
        edges = [(0, 0, 1, 64), (128, 0, 129, 1), (4095, 32, 4096, 33)]
        top = strip_plan(4096, 96, [], edges, True)
        best = strip_plan(4096, 96, [], edges, True, ranked=True)
        self.assertEqual(costs(top, 96), (66*64*32*108, 39))
        self.assertEqual(costs(best, 96), (5*64*32*108, 39))
        # Exhaust every allocation on four strips including a short final
        # strip. A column in the final strip can be worth just one scanline.
        for h, widths in product((97, 112, 128), product((0, 3, 5, 8), repeat=4)):
            boxes = []
            for i, width in enumerate(widths):
                if width:
                    for x in (0, 64*(width-1)):
                        boxes.append((x, 32*i, x+1, 32*i+1))
            want = min(sum((2 if split else width)*min(32, h-32*i)
                           for i, (split, width) in enumerate(zip(bits, widths)))
                       for bits in product((0, 1), repeat=4)
                       if sum(bits) <= widths.count(0)
                       and all(not flag or width for flag, width in zip(bits, widths)))
            actual = strip_plan(512, h, [], boxes, True, ranked=True)
            self.assertEqual(costs(actual, h)[0], 64*108*want)
        self.assertEqual(strip_plan(512, 96, [], [(0, 0, 1, 64), (511, 0, 512, 64)],
                                    True, ranked=True),
                         [((0, 64), (448, 512)), ((0, 512),), ()])

    def test_uhd_locked_shot(self):
        w, h = 3840, 2160
        saved = baseline = calls = old_calls = 0
        old = []
        for frame in range(24):
            x = frame*2
            new = [(x, 512, x+128, 1600), (w-128-x, 512, w-x, 1600)]
            reuse = frame not in (0, 12)
            reference = film.plan(w, h, old, new, reuse)
            plan = strip_plan(w, h, old, new, reuse)
            self.assertEqual(strip_plan(w, h, old, new, reuse, ranked=True), plan)
            size, count = costs(plan, h)
            baseline += film.cost(reference, h)
            old_calls += 13*sum(a < b for a, b in reference)
            saved += size
            calls += count
            self.assertLessEqual(count, 884)
            old = new
        self.assertEqual((baseline, saved), (11718328320, 2784264192))
        self.assertEqual((old_calls, calls), (11492, 21216))


if __name__ == "__main__":
    unittest.main()
