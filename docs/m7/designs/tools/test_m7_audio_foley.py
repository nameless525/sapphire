"""D43 shatter history across Step 12. Count three-way key comparisons, not time."""
from random import Random
import unittest


def advance(buckets, tick, keys):
    """Current tick's public, selected, resolved M9 break IDs in cue order.

    Each bucket already holds just that tick's primaries, sorted by break.
    Sort indices only. Keep all three old buckets intact until comparisons finish.
    """
    if (type(tick) is not int or not 0 <= tick < 2**64 or len(keys) > 16
            or any(type(k) is not int or not 0 <= k < 2**64 for k in keys)):
        raise ValueError("invalid receipt")
    order = []
    checks = 0
    for i, key in enumerate(keys):
        j = i
        while j:
            checks += 1
            other = keys[order[j - 1]]
            if other == key:
                raise ValueError("M9 fragments must be grouped first")
            if other < key:
                break
            j -= 1
        order.insert(j, i)
    keep = (1 << len(keys)) - 1
    for old in buckets:
        cursor = 0
        for i in order:
            if not keep & (1 << i):
                continue
            while cursor < len(old):
                checks += 1
                if old[cursor] > keys[i]:
                    break
                if old[cursor] == keys[i]:
                    keep &= ~(1 << i)
                    cursor += 1
                    break
                cursor += 1
    buckets[tick % 3] = tuple(keys[i] for i in order if keep & (1 << i))
    return tuple(k for i, k in enumerate(keys) if keep & (1 << i)), checks


def direct(buckets, tick, keys):
    checks = 0
    primary = []
    for key in keys:
        for old in buckets:
            for prior in old:
                checks += 1
                if prior == key:
                    break
            else:
                continue
            break
        else:
            primary.append(key)
    buckets[tick % 3] = tuple(primary)
    return tuple(primary), checks


class History:
    """One epoch. Require contiguous physics receipts, including empty buckets."""
    def __init__(self, epoch, last=None, rows=()):
        if type(epoch) is not int or not 0 <= epoch < 2**64:
            raise ValueError("invalid epoch")
        if last is not None and (type(last) is not int or not 0 <= last < 2**64):
            raise ValueError("invalid history clock")
        self.epoch, self.last = epoch, last
        self.buckets = [()] * 3
        seen = set()
        for stamp, keys in rows:
            if (last is None or type(stamp) is not int or not max(0, last-2) <= stamp <= last
                    or self.buckets[stamp % 3] or not 1 <= len(keys) <= 16
                    or any(type(k) is not int or not 0 <= k < 2**64 for k in keys)
                    or any(a >= b for a, b in zip(keys, keys[1:])) or seen.intersection(keys)):
                raise ValueError("invalid history bucket")
            seen.update(keys)
            self.buckets[stamp % 3] = tuple(keys)

    def checkpoint(self):
        rows = tuple((self.last - (self.last-i) % 3, keys)
                     for i, keys in enumerate(self.buckets) if keys)
        return self.epoch, self.last, rows

    def consume(self, epoch, tick, keys):
        if (type(epoch) is not int or epoch != self.epoch or
                (self.last is not None and tick != self.last+1)):
            raise ValueError("stale or missing receipt")
        result = advance(self.buckets, tick, keys)
        self.last = tick
        return result


class Shatters(unittest.TestCase):
    def test_checkpoint_expires_on_physics_time_only(self):
        tick = 2**32-2
        stream = History(7)
        stream.consume(7, tick, (9, 7))
        stream.consume(7, tick+1, ())
        saved = stream.checkpoint()
        resumed = History(*saved)
        for epoch, step in ((7, tick+1), (7, tick+4), (8, tick+2)):
            self.assertRaises(ValueError, resumed.consume, epoch, step, (7,))
            self.assertEqual(resumed.checkpoint(), saved)
        for offset, expected in ((2, ()), (3, ()), (4, (7,))):
            self.assertEqual(resumed.consume(7, tick+offset, (7,))[0], expected)
        self.assertEqual(History(8).consume(8, tick+2, (7,))[0], (7,))
        # A stale stamp, unsorted cache, or repeated primary would invalidate
        # the forward-only search. Validate once on restore, before routing.
        for rows in (((tick-3, (7,)),), ((tick, (9, 7)),),
                     ((tick, (7,)), (tick-2, (7,))), ((tick, (7,)), (tick, (9,)))):
            self.assertRaises(ValueError, History, 7, tick, rows)
        last = History(7, 2**64-1)
        self.assertRaises(ValueError, last.consume, 7, 0, (7,))

    def test_dense_misses_and_adverse_early_hit(self):
        old = [tuple(4 * i + j for i in range(16)) for j in range(3)]
        for order, cost in ((range(16), 108), (reversed(range(16)), 213)):
            incoming = tuple(4 * i + 3 for i in order)
            self.assertEqual(direct(old.copy(), 3, incoming), (incoming, 768))
            self.assertEqual(advance(old.copy(), 3, incoming), (incoming, cost))
        descending = [row[::-1] for row in old]
        self.assertEqual(direct(descending, 3, (60,)), ((), 1))
        self.assertEqual(advance(old, 3, (60,)), ((), 16))

    def test_rolling_history_with_empty_and_no_carry_controls(self):
        rng = Random(43)
        pool = list(range(32)) + [2**64 - 1, 2**63, 2**32 + 1]
        controls = [(1,), None, (), (1,), (1,), (1,)]
        controls.extend(rng.sample(pool, rng.randrange(17)) for _ in range(1024))
        history = History(1)
        slow = [()] * 3
        tick = 2**32 - 1
        starts = []
        for c, keys in enumerate(controls):
            if keys is None:
                continue
            expected, _ = direct(slow, tick, keys)
            if c % 23 == 0:
                history = History(*history.checkpoint())
            actual, comparisons = history.consume(1, tick, keys)
            self.assertEqual(expected, actual)
            self.assertEqual(history.buckets, [tuple(sorted(b)) for b in slow])
            self.assertLessEqual(comparisons, 213)
            starts.extend((800 * c, k) for k in actual)
            tick += 1
        self.assertEqual(starts[:2], [(0, 1), (4000, 1)])

    def test_invalid_break_set_does_not_advance(self):
        old = [(1,), (2,), (3,)]
        for keys in ((True,), (-1,), (2**64,), (7, 1, 7), tuple(range(17))):
            self.assertRaises(ValueError, advance, old, 3, keys)
            self.assertEqual(old, [(1,), (2,), (3,)])


if __name__ == "__main__":
    unittest.main()
