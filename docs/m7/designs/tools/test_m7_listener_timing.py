"""D21/D42 opening and cadence checks plus D32 sparse guest delivery.

These are logical model checks. Audibility, owner validation and disclosure
are inputs from their respective owners. No engine timings are inferred.
"""
from dataclasses import dataclass
from random import Random
import unittest


def bits(word):
    while word:
        yield (word & -word).bit_length() - 1
        word &= word - 1


# A single validated D18 block. Entries are local slot numbers.
def phase_rows(period, offset, tail):
    rows = [0] * period
    for slot in range(60):
        rows[(slot + offset) % period] |= 1 << slot
    for slot, phase in enumerate(tail, 60):
        rows[phase] |= 1 << slot
    return tuple(rows)


FAST = phase_rows(6, 0, (0, 1, 3, 4))
SLOW = phase_rows(15, 1, (2, 5, 8, 11))


def due(step, live):
    fast, slow = FAST[step % 6], SLOW[step % 15]
    return tuple(sum((row << shift) & live for shift in range(0, 256, 64))
                 for row in (fast, slow))


def expiry(checkpoint, low):
    """Live nonperiodic scene tag at the last committed gameplay step."""
    distance = (low - checkpoint) % 2**32
    if not 0 < distance < 2**31 or checkpoint + distance >= 2**64:
        raise ValueError("ambiguous, expired or unrepresentable scene tag")
    return checkpoint + distance


@dataclass(frozen=True)
class Cut:
    step: int
    frozen: int
    # Pairs of remaining gameplay steps and eligible, covered lifetimes.
    volumes: tuple

    def opening(self, live, same, carry=True):
        if not carry:
            return self, (0, 0, 0)
        frozen = 0
        remaining = []
        for ttl, eligible in self.volumes:
            frozen |= eligible & live
            if ttl > 1:
                remaining.append((ttl - 1, eligible))
        state = Cut(self.step + 1, frozen, tuple(remaining))
        fast, slow = due(state.step, live)
        ready = live & ~frozen
        first = ready & (~same | self.frozen)
        return state, (ready & (fast | first), ready & (slow | first), first)

    def hear(self, clear, muffled, permitted):
        """D18 has already applied the vocal-band rule at this event."""
        return (clear | muffled) & ~self.frozen, clear & permitted & ~self.frozen


class ListenerTiming(unittest.TestCase):
    def test_full_tick_and_block_local_phase(self):
        self.assertEqual(8 * (len(FAST) + len(SLOW)), 168)
        for cap, period_total in ((24, 168), (32, 224), (64, 448), (256, 1792)):
            slots = (1 << cap) - 1
            total = 0
            for tick in range(2**32 - 10, 2**32 + 20):
                fast, slow = due(tick, slots)
                self.assertFalse(fast & slow)
                total += len(list(bits(fast | slow)))
                for slot in range(cap):
                    i = slot % 64
                    a, b = ((i, i + 1) if i < 60 else
                            ((0, 2), (1, 5), (3, 8), (4, 11))[i - 60])
                    self.assertEqual(bool(fast & 1 << slot), (tick - a) % 6 == 0)
                    self.assertEqual(bool(slow & 1 << slot), (tick - b) % 15 == 0)
            self.assertEqual(total, period_total)
        self.assertNotEqual(due(2**32, 1), due(0, 1))

    def test_last_interval_overlap_no_carry_and_restore(self):
        # An exempt companion remains physically linked. Its own senses work.
        a, b = 1 << 63, 1 << 64
        pair = a | b
        state = Cut(0, 0, ((1, a), (2, a)))
        state, _ = state.opening(pair, pair)
        self.assertEqual(state.hear(pair, 0, pair), (b, b))
        state, _ = state.opening(pair, pair)
        self.assertFalse(state.volumes)
        # Restoring from surviving volumes alone would reveal both voices.
        self.assertEqual(state.hear(pair, 0, pair), (b, b))
        saved = state.step, state.frozen, state.volumes
        for current in (state, Cut(*saved)):
            for _ in range(19):
                current, work = current.opening(pair, pair, carry=False)
                self.assertEqual(work, (0, 0, 0))
                self.assertEqual(current, state)
            current, work = current.opening(pair, pair)
            self.assertEqual(work, (a, a, a))
            # A newly audible opening and a changed closing aperture.
            self.assertEqual(current.hear(a, b, pair), (pair, a))
            self.assertEqual(current.hear(b, a, pair), (pair, b))
            self.assertEqual(current.opening(pair, pair)[1], (a, 0, 0))

    def test_replacement_and_first_sample_coincident_with_due(self):
        # Slot 255 is due on fast phase four. A replacement gets one
        # sample per sense, even if its predecessor had no frozen bit.
        actor = 1 << 255
        state = Cut(3, 0, ())
        self.assertEqual(state.opening(actor, 0)[1], (actor, actor, actor))
        self.assertEqual(state.opening(actor, actor)[1], (actor, 0, 0))
        # Thaw on a non-due step samples both without shifting the phase.
        state, work = Cut(1, actor, ()).opening(actor, actor)
        self.assertEqual(work, (actor, actor, actor))
        self.assertEqual(state.opening(actor, actor)[1], (0, 0, 0))

    def test_scene_expiry_on_thaw_before_next_slow_visit(self):
        # Opening step 2**32 is phase 0 of a 16-step wheel. The prior
        # phase 15 still had one step left. Both display counters read 0.
        for width in (32, 64, 256):
            actor = 1 << (width - 1)
            prior = 2**32 - 1
            state = Cut(prior, actor, ())
            state, (_, slow, first) = state.opening(actor, actor)
            self.assertEqual((slow, first), (actor, actor))
            ends = [expiry(prior, low) for low in (0, 1)]
            self.assertEqual([(end - prior) // 4 for end in ends], [0, 0])
            self.assertEqual([state.step < end for end in ends], [False, True])
            self.assertEqual(state.step % 16, 0)
        for checkpoint, low in ((0, 0), (0, 2**31), (4, 3), (2**64-1, 0)):
            with self.assertRaises(ValueError):
                expiry(checkpoint, low)


def guest_batches(events, listeners, roster, scheduled=0):
    """One SF4 lane, stable subscriptions and resolved, projected inputs.

    An event provides its validated bit_idx, an audience word, and a public
    value. Source positions are private. Output includes dense ordinals only.
    """
    if len(events) > 16 or len(listeners) != 256 or not 0 <= roster < 1 << 64:
        raise ValueError("unsupported frontier")
    positions = [0] * (8 if roster < 1 << 8 else 64)
    wake = scheduled & roster
    probes = 0
    for index, (kind, allowed, _) in enumerate(events):
        if not 0 <= kind < 256:
            raise ValueError("invalid event bit")
        candidates = listeners[kind] & roster
        for guest in bits(candidates):
            probes += 1
            if allowed & (1 << guest):
                positions[guest] |= 1 << index
                wake |= 1 << guest
    return tuple((g, tuple(enumerate(events[i][2] for i in bits(positions[g]))))
                 for g in bits(wake)), probes


class GuestTiming(unittest.TestCase):
    def test_hidden_only_repeated_and_due_without_input(self):
        subscriptions = [0] * 256
        subscriptions[255] = 7
        events = [(255, 1, "bell"), (255, 0, "private"), (255, 1, "bell")]
        batches, probes = guest_batches(events, subscriptions, 7, scheduled=2)
        self.assertEqual(probes, 9)
        self.assertEqual(batches, ((0, ((0, "bell"), (1, "bell"))), (1, ())))
        self.assertEqual(batches, guest_batches(events[::2], subscriptions, 7, 2)[0])

    def test_dispatch_against_each_guests_ordered_scan(self):
        rng = Random(0xD32)
        for width in (8, 64):
            all_slots = (1 << width) - 1
            events = [(i, all_slots, i) for i in range(14)]
            sparse = [1 << (i % width) for i in range(256)]
            dense = [all_slots] * 256
            batches, probes = guest_batches(events, sparse, all_slots)
            self.assertEqual(probes, 14)
            # Count the old second pass over all rows per candidate guest.
            # This fixture has neither hidden rows nor independent wakes.
            self.assertEqual(len(events) * len(batches), 112 if width == 8 else 196)
            self.assertEqual(guest_batches(events, [1] * 256, all_slots)[1], 14)
            self.assertEqual(guest_batches(events, dense, all_slots)[1], 14 * width)
            for n in range(17):
                subscriptions = [rng.getrandbits(256) for _ in range(width)]
                listeners = [sum(1 << g for g, row in enumerate(subscriptions) if row & 1 << k)
                             for k in range(256)]
                events = [(rng.randrange(256), rng.getrandbits(width), i) for i in range(n)]
                roster = rng.getrandbits(width)
                scheduled = rng.getrandbits(width)
                expected = []
                for g, row in enumerate(subscriptions):
                    visible = [v for k, mask, v in events if mask & (1 << g) and row & (1 << k)]
                    if roster & (1 << g) and (visible or scheduled & (1 << g)):
                        expected.append((g, tuple(enumerate(visible))))
                self.assertEqual(guest_batches(events, listeners, roster, scheduled)[0],
                                 tuple(expected))

    def test_position_limit_and_high_bit(self):
        high = 1 << 63
        events = [(255, 0, 1)] * 15 + [(255, high, 2)]
        self.assertEqual(guest_batches(events, [high] * 256, high)[0], ((63, ((0, 2),)),))
        with self.assertRaises(ValueError):
            guest_batches(events * 2, [high] * 256, high)


if __name__ == "__main__":
    unittest.main()
