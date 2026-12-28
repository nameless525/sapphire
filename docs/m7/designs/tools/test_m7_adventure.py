"""Offline oracles for the D36, D37 and D42 planning contracts."""

from array import array
from cmath import exp
from fractions import Fraction
from itertools import combinations, product
from math import cos, log10, pi, prod
from pathlib import Path
import re
from struct import Struct, calcsize
import unittest


def chapter(number):
    root = Path(__file__).resolve().parents[1] / "subsystems"
    return next(root.glob(f"04*/m7-d{number}-*.md")).read_text(encoding="utf-8")


def voice_taps():
    match = re.search(r"Q15 sequence is `\[([-\d, ]+)\]", chapter(37))
    half = list(map(int, match[1].split(",")))
    return half + half[::-1]


def voice_blocks(chunks, draws, first=0):
    """One worker stream. draws[0] supplies the predecessor of frame zero.

    Exhausting chunks ends the line and trims the final block. A paused
    preview keeps the iterator alive with both scale candidates private.
    """
    if first < 0 or first % 128:
        raise ValueError("restore block context")
    index = first
    pending = [[], []]
    for chunk in chunks:
        for acc in chunk:
            noise = draws[index + 1] - draws[index]
            for scale, value in enumerate((2 * acc, acc)):
                if pending[scale] is None:
                    continue
                q, r = divmod(value + noise, 65536)
                q += r > 32768 or (r == 32768 and q % 2)
                if -32768 <= q <= 32767:
                    pending[scale].append(q)
                else:
                    pending[scale] = None
            index += 1
            if not any(pending):
                raise OverflowError("unrepresentable voice block")
            if index % 128 == 0:
                yield int(pending[0] is None), pending[0] or pending[1], 128
                pending = [[], []]
    if index % 128:
        count = index % 128
        yield int(pending[0] is None), (pending[0] or pending[1]) + [0] * (128 - count), count


def packed_voice_blocks(chunks, draws, first=0):
    """D37 candidate. One private i16 array and two correction bits per frame."""
    if first < 0 or first % 128:
        raise ValueError("restore block context")

    def nearest(value):
        q, r = divmod(value, 65536)
        return q + int(r > 32768 or (r == 32768 and q % 2))

    pcm = array("h", [0]) * 128
    corrections = bytearray(32)
    index, scale = first, 0
    for chunk in chunks:
        for acc in chunk:
            i = index % 128
            d = draws[index + 1] - draws[index]
            coarse = nearest(acc + d)
            if not -32768 <= coarse <= 32767:
                raise OverflowError("unrepresentable voice block")
            if not scale:
                fine = nearest(2 * acc + d)
                if -32768 <= fine <= 32767:
                    pcm[i] = fine
                    delta = coarse - fine // 2
                    assert -1 <= delta <= 1
                    if not i % 4:
                        corrections[i // 4] = 0
                    corrections[i // 4] |= (delta + 1) << (2 * (i % 4))
                else:
                    scale = 1
                    for j in range(i):
                        code = (corrections[j // 4] >> (2 * (j % 4))) & 3
                        pcm[j] = pcm[j] // 2 + code - 1
            if scale:
                pcm[i] = coarse
            index += 1
            if i == 127:
                yield scale, list(pcm), 128
                scale = 0
    if index % 128:
        count = index % 128
        yield scale, list(pcm[:count]) + [0] * (128 - count), count


def key_closure(edges, gates, grants):
    """BT2's monotone room discovery, with one waiter per missing key."""
    pending, opened, touched = [0], set(), {0}
    waiting, missing, keys = {}, {}, set()
    while pending:
        room = pending.pop()
        opened.add(room)
        for key in grants[room] - keys:
            keys.add(key)
            for other in waiting.pop(key, []):
                missing[other] -= 1
                if missing[other] == 0:
                    pending.append(other)
        for other in edges[room] - touched:
            touched.add(other)
            absent = gates[other] - keys
            if absent:
                missing[other] = len(absent)
                for key in absent:
                    waiting.setdefault(key, []).append(other)
            else:
                pending.append(other)
    return opened


def physical_walk(edges, gates, grants):
    """Exact playable states with a single traveler and no teleportation."""
    pending = [(0, grants[0])]
    seen = set()
    while pending:
        room, held = pending.pop()
        if (room, held) in seen:
            continue
        seen.add((room, held))
        for other in edges[room]:
            if gates[other] <= held:
                pending.append((other, held | grants[other]))
    return {room for room, _ in seen}


def balanced(value, denominator):
    quotient, code = divmod(value + denominator // 2, denominator)
    return quotient, code - denominator // 2


def force_step(p, v, shift, gravity_mm, wind=0, drag=0):
    """Single-axis CB1 reference. Round the combined acceleration exactly once."""
    rel = v - wind
    v += round(Fraction(128 * gravity_mm, 60)
               - Fraction(drag * abs(rel) * rel, 2**24 * 128000 * 60))
    stride = 500 << shift
    coarse, low = balanced(v, stride)
    if not all(-32768 <= part <= 32767 for part in (coarse, low)):
        raise OverflowError
    v = stride * coarse + low
    pos, remainder = balanced(p + v, 1875)
    r, p_low = balanced(remainder, 125)
    if not (-7 <= r <= 7 and -62 <= p_low <= 62):
        raise OverflowError
    return 1875 * pos + 125 * r + p_low, v


class StatusWheel:
    """Compact periodic and expiry words. Links are rebuilt, never replayed."""
    def __init__(self, now, rows=None):
        self.now, self.rows = now, dict(rows or {})
        self.buckets = [set() for _ in range(16)]
        self.pending = set()
        for key in self.rows:
            self.arm(key)

    def arm(self, key):
        periodic, expiry, _ = self.rows[key]
        distance = min((t - self.now) % 65536 for t in (periodic, expiry))
        if not 0 < distance < 32768:
            raise OverflowError
        self.buckets[(self.now + distance) % 16].add(key)

    def edit(self, key, duration, refresh=None):
        for bucket in self.buckets:
            bucket.discard(key)
        if refresh is None:
            due, _, period = self.rows[key]
        else:
            due, period = (self.now + refresh) % 65536, refresh
        self.rows[key] = due, (self.now + duration) % 65536, period
        self.arm(key)

    def step(self, blocked=False):
        self.now += 1
        bucket = self.buckets[self.now % 16]
        for key in sorted(bucket):
            bucket.remove(key)
            due, expiry, period = self.rows[key]
            if expiry == self.now % 65536:
                del self.rows[key]
                continue
            if due == self.now % 65536:
                self.pending.add((self.now, key))
                self.rows[key] = (due + period) % 65536, expiry, period
            self.arm(key)
        if blocked:
            return []
        ready = sorted(self.pending)
        self.pending.clear()
        return ready


class AdventureTests(unittest.TestCase):
    def test_dungeon_timing_is_for_the_same_64_room_fixture(self):
        root = Path(__file__).resolve().parents[1]
        capacity = (root / "m7-capacity.md").read_text(encoding="utf-8")
        acceptance = (root / "m7-acceptance.md").read_text(encoding="utf-8")
        plan = (root / "m7-plan.md").read_text(encoding="utf-8")
        design = chapter(36)
        # A target miss is distinct from crossing the hard stop.
        for source, pattern in (
            (design, r"`BT2-LW-BFS` Off-Step Dungeon Gen.*?`([\d.]+) µs` ML full \(`64` rooms\).*?stop `> ([\d.]+) µs` ML"),
            (capacity, r"`BT2-LW-BFS` 64-room generation \(ML target `([\d.]+) µs`, stop above `([\d.]+) µs`\)"),
            (acceptance, r"\| S74 \|.*?64-room.*?`([\d.]+) µs` `ML` gen target, stop above `([\d.]+) µs`"),
        ):
            match = re.search(pattern, source)
            self.assertIsNotNone(match, pattern)
            self.assertEqual(tuple(map(float, match.groups())), (78, 120))
        self.assertRegex(design, r"`BT2-LW-BFS` 64-room gen `> 120 µs` ML")
        self.assertRegex(acceptance, r"\| CB0 \|.*?`BT2` ML gen `>120 µs`")
        self.assertRegex(plan, r"\| \*\*BT2\*\* \|.*?`78\.0 µs` ML gen")

    def test_idle_counter_pins_original_window(self):
        # Set revision 7, final dodge sample 9, local window [9, 13).
        library = {7: (("dodge", "retaliate", "old sibling"), b"rig v1")}
        allows = {(7, 0): "retaliate", (8, 1): "retaliate"}
        window = (7, 0, 9, 13)
        running = None
        references = {ref[0] for ref in (running, window) if ref is not None}

        def reload(revision, candidate):
            # Treat the prefilter hash as constant to force collisions.
            current, deps = library[revision]
            if candidate == (current, deps):
                return revision
            if revision == 2**32 - 1:
                raise OverflowError
            if candidate[1] != deps or not {"retaliate", "dodge"} <= set(candidate[0]):
                raise ValueError
            library[revision + 1] = candidate
            for old in list(library):
                if old not in references and old != revision + 1:
                    del library[old]
            return revision + 1

        revised = (("new sibling", "dodge", "retaliate"), b"rig v1")
        self.assertEqual(reload(7, revised), 8)
        self.assertEqual(reload(8, revised), 8)
        with self.assertRaises(ValueError):
            reload(8, (("dodge",), b"rig v1"))
        with self.assertRaises(ValueError):
            reload(8, (revised[0], b"rig v2"))
        saved = dict(library)
        self.assertEqual(set(saved), {7, 8})

        def resume(pins, counter, clock=10):
            starts = []
            for advance, press in [(0, False)] * 17 + [(1, True), (1, True)]:
                clock += advance
                if not advance or not counter:
                    continue
                revision, at, opens, closes = counter
                if pins[revision][0][at] != "dodge":
                    raise ValueError
                if press and opens <= clock < closes:
                    target = allows[(revision, at)]
                    starts.append((clock, pins[8][0].index(target)))
                    counter = None
                elif clock >= closes:
                    counter = None
            return starts

        self.assertEqual(resume(saved, window), [(11, 2)])
        self.assertEqual(resume(saved, window, clock=12), [])
        with self.assertRaises(KeyError):
            resume({8: revised}, window)  # running-only retention drops revision 7
        library[2**32 - 1] = revised
        with self.assertRaises(OverflowError):
            reload(2**32 - 1, saved[7])

    def test_forced_retirement_and_sealed_input(self):
        def handoff(defeated, held, occupied):
            if held and not defeated:
                return "old"
            if occupied + 1 > 4:
                return "neutral" if defeated else "old"
            return "new"

        self.assertEqual(handoff(False, True, 3), "old")
        self.assertEqual(handoff(False, False, 4), "old")
        self.assertEqual(handoff(True, True, 4), "neutral")
        sealed = [(actor, generation, 1) for actor, generation in [(2, 5)] * 17]
        self.assertEqual(handoff(True, True, 3), "new")
        accepted, armed = [], False
        for actor, generation, level in sealed + [(2, 6, 1), (2, 6, 0), (2, 6, 1)]:
            if (actor, generation) != (2, 6):
                continue
            if level and armed:
                accepted.append((actor, generation))
            armed = not level
        self.assertEqual(accepted, [(2, 6)])

    def test_reaction_cut_does_not_advance_held_clocks(self):
        def react(order, frozen):
            remaining, phase, hp, ap = {2, 3}, {2: 17, 3: 29}, 1, 4
            for initiative, actor in sorted(order):
                if hp and actor not in frozen and actor in remaining:
                    hp -= 1
                    remaining.remove(actor)
            if hp:
                ap -= 1
            return remaining, phase, ap

        tied = [(10, 3), (10, 2)]
        for frozen, expected in [(set(), ({3}, 4)), ({2}, ({2}, 4)), ({2, 3}, ({2, 3}, 3))]:
            result = react(tied, frozen)
            self.assertEqual(result, react(reversed(tied), frozen))
            self.assertEqual((result[0], result[2]), expected)
            self.assertEqual(result[1], {2: 17, 3: 29})

    def test_parked_crossing_keeps_fraction_across_save(self):
        def rotate(p):
            x, y = p
            return (round(Fraction(3*x - 4*y, 5)), round(Fraction(4*x + 3*y, 5)))

        # Coarse position and residues survive even though spatial readers
        # currently see only the parked safe point.
        wire = Struct("<2i2b2b2q2q")
        for offset in (0, -900003, 12345679):
            coarse, tail = balanced(offset, 1875)
            rem, low = balanced(tail, 125)
            packed = wire.pack(coarse, 0, rem, 0, low, 0, offset+1, 0, offset+3, 1)
            high, _, r, _, p, _, safe, _, end, y = wire.unpack(packed)
            start = 1875 * high + 125 * r + p
            d0, d1 = offset + 1 - start, offset + 1 - end
            t = Fraction(d0, d0 - d1)
            self.assertEqual(t, Fraction(1, 3))
            hit = (start + t * (end - start) - offset, t * y)
            self.assertEqual(rotate(hit), (0, 1))
            self.assertEqual(rotate((safe - offset, 0)), (1, 1))

    def test_pending_dialogue_survives_ingress_release(self):
        row = Struct("<5Q5I4B")
        header = Struct("<QQIII36x")
        self.assertEqual((row.size, header.size), (64, 64))
        for host, slots, expected in [(30528, 32, 32640), (230784, 128, 239040)]:
            self.assertEqual(host + header.size + row.size * slots, expected)
        # Current bank: rows, PortalCont96 pool, hook owners, dialogue, epoch table, hurtboxes, knockback.
        for n, pool, pairs, combatants, slots, expected in [(192, 32, 16, 32, 32, 21120), (1536, 128, 64, 256, 128, 130496)]:
            bank = 64 + 24*n + 96*pool + 1856 + header.size + row.size*slots + 64*pairs + 16*16*combatants + 6*combatants
            self.assertEqual(bank, expected)
        queue, accepted, retired = [], 0, 0
        for control in range(1, 34):
            # 19 no-carry controls followed by an indefinite pause.
            ingress = bytearray(row.pack(control, 3, 21, control, 0,
                                         9, 10, 11, 12, 15, 1, 0, 1, 0))
            if len(queue) < 32:
                queue.append(bytes(ingress))
                accepted += 1
            ingress.clear()
        self.assertEqual(accepted, 32)
        snapshot = header.pack(accepted, retired, len(queue), 32, 1) + b"".join(queue)
        queue.clear()
        admitted, retired, count, capacity, schema = header.unpack_from(snapshot)
        self.assertEqual((admitted-retired, count, capacity, schema), (32, 32, 32, 1))
        records = list(row.iter_unpack(snapshot[header.size:]))
        self.assertEqual([entry[0] for entry in records], list(range(1, 33)))

        def settle(rows, roster, hit=False, reset=False, owner_proof=False, expiry=36):
            if hit:
                return "abort", None
            for control, epoch, _, _, permission, *tail in rows:
                if roster != epoch or (tail[-1] and (reset or not owner_proof or expiry <= 35)):
                    continue
                if tail[:4] == [9, 10, 11, 12]:
                    return "choice", (control, 35)  # first carry after resume
            return "neutral timeout", None

        # Revocation and resume at 34 use independent urgent capacity.
        self.assertEqual(divmod(19 + 1, 20), (1, 0))
        self.assertEqual(settle(records, 3, reset=True), ("choice", (1, 35)))
        self.assertEqual(settle(records, 3, hit=True), ("abort", None))
        self.assertEqual(settle(records, 4), ("neutral timeout", None))
        protected = [(*records[0][:4], 22, *records[0][5:-1], 1)]
        self.assertEqual(settle(protected, 3)[0], "neutral timeout")
        self.assertEqual(settle(protected, 3, owner_proof=True)[0], "choice")
        self.assertEqual(settle(protected, 3, reset=True, owner_proof=True)[0],
                         "neutral timeout")
        self.assertEqual(settle(protected, 3, expiry=35, owner_proof=True)[0],
                         "neutral timeout")
        protected[0] = (*protected[0][:4], 0, *protected[0][5:])
        self.assertEqual(settle(protected, 3, reset=True, owner_proof=True)[0],
                         "neutral timeout")

    def test_skip_only_counts_bound_owners_once(self):
        def skipped(inputs, epoch, eligible):
            votes = 0
            for roster, owner, turn in inputs:
                if roster == epoch and turn == 7 and owner in eligible:
                    votes |= 1 << owner
            return 2 * bin(votes).count("1") > len(eligible)

        eligible = {0, 1, 3}
        inputs = [(9, 3, 7), (9, 3, 7), (9, 2, 7), (9, 1, 6)]
        self.assertFalse(skipped(inputs, 9, eligible))
        inputs.append((9, 1, 7))
        self.assertTrue(skipped(inputs, 9, eligible))
        self.assertFalse(skipped(inputs, 10, eligible))

    def test_deferred_credit_exchange(self):
        width = calcsize("<5Q6Q2H3I6I")
        header = calcsize("<2Q3I36x")
        self.assertEqual((width, header), (128, 64))
        total = header + 14 * width
        self.assertEqual(total, 1856)
        for base, slots, size, pages in [(4096, 192, 32320, 2), (32320, 1536, 232576, 15)]:
            peak = base + 128 * slots + total + 14 * width
            self.assertEqual(peak, size)
            self.assertEqual((peak + 16383) // 16384, pages)

        def stage(owed, retiring, mandatory, groups):
            if len(set(retiring)) != len(retiring) or not set(retiring) <= owed:
                raise ValueError
            held = owed - set(retiring)
            if len(held) + mandatory > 14:
                raise OverflowError
            effects = []
            for group in groups:
                if len(set(group)) != len(group) or set(group) & (owed | set(effects)):
                    raise ValueError
                if len(held) + mandatory + len(effects) + len(group) <= 14:
                    effects.extend(group)
            return held | set(effects)

        # One prior notice retires. Nine remain plus a reserved BT2 request.
        owed = frozenset(range(10)) | {"BT2"}
        retiring = {9}
        over, valid = [10, 11, 12], [13, 14]
        expected = frozenset(range(9)) | {"BT2", 13, 14}
        self.assertEqual(stage(owed, retiring, 2, [over, valid]), expected)
        self.assertIn(9, owed)  # abort restores the old dispatch unchanged
        self.assertEqual(stage(owed, retiring, 2, [valid, over]), expected)
        with self.assertRaises(OverflowError):
            stage(owed, retiring, 5, [])
        # All fourteen paid slots can turn over together, without borrowing
        # scratch-only credits. A duplicate retirement cannot buy a 15th.
        old = frozenset(range(14))
        new = list(range(14, 28))
        self.assertEqual(stage(old, old, 0, [new]), frozenset(new))
        self.assertEqual(stage(old, old, 0, [new + [28]]), frozenset())
        with self.assertRaises(ValueError):
            stage(old, old | {14}, 0, [new])
        with self.assertRaises(ValueError):
            stage(old, [*old, 0], 0, [new])
        with self.assertRaises(ValueError):
            stage(old, old, 0, [[14], [14]])

    def test_floor_admission_is_atomic(self):
        ring = next(row for row in chapter(35).splitlines()
                    if row.startswith("| `WorldHookEventRing`"))
        slots, width, saved, payload = map(int, re.search(
            r"(\d+) × (\d+) B.*?Persist up to `(\d+)` active entries \(`(\d+) B", ring
        ).groups())
        self.assertEqual((slots - saved, saved * width), (2, payload))
        self.assertEqual(saved, 14)
        self.assertEqual(calcsize("<8Q32s8I"), 128)
        self.assertEqual(calcsize("<2Q4I"), 32)
        for rooms, image, edges, scratch, other in (
            (64, 1536, 512, 672, 384), (256, 6656, 4080, 8832, 400)
        ):
            self.assertEqual(image - edges - 8 * rooms - 128, other)
            self.assertEqual(rooms**2 // 8 + 2 * rooms + 4 * (rooms // 8), scratch)

        # One operation, one durable notice, one receipt, one candidate and
        # one sample two-record hook command. Transient slots cannot help.
        cost = (1, 1, 32, 1, 2)

        def admit(free, work):
            if any(have < need for have, need in zip(free, cost)):
                return False
            free[:] = [have - need for have, need in zip(free, cost)]
            work.append("prepare")
            return True

        for i in range(len(cost)):
            free, work = list(cost), []
            free[i] -= 1
            before = free.copy()
            self.assertFalse(admit(free, work))
            self.assertEqual((before, []), (free, work))
        for existing in range(saved + 1):
            free, work = [1, saved - existing, 32, 1, 2], []
            self.assertEqual(admit(free, work), existing < saved)
            self.assertFalse(admit(free, work))
            self.assertEqual(free[1], max(0, saved - existing - 1))

    def test_floor_receipt_and_hook_have_independent_lifetimes(self):
        event = Struct("<HHIQQQ")
        self.assertEqual(event.size, 32)
        # Example kind, producer, control, gameplay and operation sequence.
        def restore(owner, records, delivered):
            required = [] if delivered else [(0x8003, 134, *owner)]
            if [event.unpack(data) for data in records] != required:
                raise ValueError
            return list(records)

        for commit in (1, 19, 20):
            owner = (7, 2**32 + commit, 72 + (commit == 20), 91)
            row = event.pack(0x8003, 134, *owner)
            stale = event.pack(0x8003, 134, *owner[:3], 90)
            for bad in ([], [row, row], [stale]):
                with self.assertRaises(ValueError):
                    restore(owner, bad, False)
            with self.assertRaises(ValueError):
                restore(owner, [row], True)
            stage, debt, hooks = [], [], []
            world, pose, support = 8, 8, 8
            queried, pending, remainder = [], [], 0
            for control in range(1, 21):
                if control == 1:
                    pending.extend(("climb", "jump"))
                if control == commit:
                    stage.append(91)
                    debt.append(row)
                carry, remainder = divmod(remainder + 1, 20)
                if not carry:
                    self.assertEqual((world, pose, support), (8, 8, 8))
                    self.assertFalse(queried or hooks)
                    if remainder == 19 and debt:
                        debt = restore(owner, debt, False)  # Stage already released
                    continue
                if debt:
                    world, pose, support = 9, 9, None
                for action in ("volume", *pending):
                    queried.append((action, world, pose, support))
                # First dispatch aborts. Restore the unconsumed notice.
                checkpoint = debt.copy()
                debt.pop()
                debt = restore(owner, checkpoint, False)
                kind, bit, _, _, _, sequence = event.unpack(debt.pop())
                hooks.append((kind & 0x7fff, bit, sequence))
                pending.clear()
            self.assertEqual([q[0] for q in queried], ["volume", "climb", "jump"])
            self.assertTrue(all(q[1:] == (9, 9, None) for q in queried))
            self.assertEqual((stage, hooks), ([91], [(3, 134, 91)]))
            self.assertEqual(restore(owner, debt, True), [])

    def test_combat_companions_fit_without_growing_pool(self):
        doc = chapter(36)
        def listed_pair(pattern):
            return tuple(int(n.replace(",", "")) for n in re.search(pattern, doc).groups())

        queue = 8 * (2 * 4 + 8 + 40 + 1) + 4 * calcsize("<3I4B")
        self.assertEqual((2048 - 64 * 16 - 32 * 12 - queue,
                          12288 - 512 * 16 - 256 * 12 - queue),
                         listed_pair(r"leaving (\d+)/(\d+) B for encounter"))
        per_clash = 32 + 8 + 4 + 4 + 3 * 8
        self.assertEqual((8 * per_clash, 64 * per_clash),
                         listed_pair(r"At 8/64 rows reserve ([\d,]+)/([\d,]+) B"))
        self.assertEqual((192 * 12 // 8, 1536 * 12 // 8),
                         listed_pair(r"three nibbles cost ([\d,]+)/([\d,]+) B"))

    def test_move_order_retirement_and_checkpoint(self):
        def lift(counter, low):
            delta = ((low - counter + 2**31) % 2**32) - 2**31
            if not -2**31 < delta <= 1 or not 0 < counter + delta < 2**64:
                raise ValueError("outside proved-live span")
            return counter + delta

        for boundary in (2**16, 2**32, 5 * 2**32):
            starts = list(range(boundary - 1, boundary + 7))
            # Back-references can span both sides of the rollover in the
            # same equal-time, equal-target bin.
            for checkpoint in (starts[-1], starts[1], starts[-1]):
                issued = [n for n in starts if n <= checkpoint]
                decoded = [lift(checkpoint, n % 2**32) for n in reversed(issued)]
                self.assertEqual(sorted(decoded), issued)
                self.assertNotEqual(sorted(decoded, key=lambda n: n % 65536), issued)
            for slots in (256, 32):
                book = {(boundary - 1, i) for i in range(slots)}
                # No remaining reader of the previous instance. Retire first.
                book = {(n, key) for n, key in book if n >= boundary}
                self.assertLess(len(book), slots)
                book.add((boundary, 0))
                self.assertNotIn((boundary - 1, 0), book)
        with self.assertRaises(ValueError):
            lift(2**32, 2**31)
        with self.assertRaises(ValueError):
            lift(2**64 - 1, 0)

    def test_position_carry_for_variable_velocity(self):
        for factor, limit in ((2, 128), (4, 32768), (4 << 3, 32768)):
            for initial in range(-7, 8):
                # Sweep signed edge values and both directions through zero.
                pos, r, total = 0, initial, initial
                for v in [0, 5, 0] * 15 + list(range(-128, 128)) + [-limit, limit - 1]:
                    delta, code = divmod(r + factor * v + 7, 15)
                    pos += delta
                    r = code - 7
                    total += factor * v
                    self.assertEqual(pos, round(Fraction(total, 15)))
                    self.assertEqual(15 * pos + r, total)
                    self.assertLess(code, 15)
        self.assertEqual(round(Fraction(2 * sum([0, 5, 0] * 15), 15)), 10)
        self.assertEqual(divmod(4 * 4095 + 7, 15), (1092, 7))

    def test_soldier_partial_packet_transfer(self):
        for phase, demote, promote, v in product(range(4), range(4), range(1, 9),
                                                 (-128, -5, -1, 1, 5, 60, 127)):
            if promote <= demote:
                continue
            pos, residual, age = 0, 0, 0
            for tick in range(demote, promote):
                if tick % 4 == phase:
                    delta, residual = balanced(residual + (age + 1) * v, 30)
                    pos += delta
                    age = 0
                else:
                    age += 1
                # Pause/save. Recover the same position before promotion.
                code = residual + 15
                self.assertTrue(0 <= code <= 29 and 0 <= age <= 3)
                packed = (age << 5) | code
                age, residual = packed >> 5, (packed & 31) - 15
                self.assertEqual(30 * pos + residual + age * v, (tick + 1 - demote) * v)
            delta, residual = balanced(residual + age * v, 30)
            self.assertEqual(Fraction(30 * (pos + delta) + residual, 480),
                             Fraction((promote - demote) * v, 8 * 60))

    def test_force_accumulation_survives_velocity_shift(self):
        for shift in (0, 3, 7):
            p, v = 0, 0
            for n in range(1, 601):
                p, v = force_step(p, v, shift, -9810)
                self.assertEqual(v, -20928 * n)
                self.assertEqual(p, -20928 * n * (n + 1) // 2)
            self.assertEqual(Fraction(p, 7680000), Fraction('-491.3175'))
            _, reverse = force_step(0, 128000, shift, 0, -128000, 20 << 24)
            self.assertTrue(-128000 < reverse < 0)
            self.assertEqual(reverse, force_step(0, 128000, 0, 0, -128000, 20 << 24)[1])
        for low in range(-937, 938):
            self.assertEqual(force_step(low, 0, 7, 0), (low, 0))

    def test_projectile_bank_capacity(self):
        record = calcsize("<HHHBB7Q6qQ8B")
        self.assertEqual(record, 128)
        for n, base, total, pages in ((192, 4096, 28672, 2), (1536, 32320, 228928, 14)):
            self.assertEqual(base, 64 + n * calcsize("<QI3h3b"))
            self.assertEqual(total, base + n * record)
            self.assertEqual((total + 16383) // 16384, pages)
        self.assertEqual((640 - 512 // 2 - 16, 2048 - 2048 // 2 - 128), (368, 896))
        self.assertEqual((366 - 8 * 40, 720 - 16 * 40), (46, 80))

    def test_interrupted_second_portal_and_next_grant(self):
        for lifetime, blocked in product((1, 2), (False, True)):
            grants = min(lifetime, 512 // 256)
            # Sweep one unit. The first portal transports the remainder +1.
            side = Fraction(1, 4)
            endpoint = side + 1 + (1 - side)
            stop = Fraction(3, 2)
            self.assertLess(stop, endpoint)
            saved = (stop, endpoint, grants, lifetime, 1)
            # A frozen service step changes neither force nor grants.
            x, end, owed, ttl, force_count = saved
            if blocked:
                self.assertEqual((x, ttl - 1, force_count), (stop, lifetime - 1, 1))
                continue  # terminal impact
            x = x + 2 + (end - x)
            ttl, owed = ttl - 1, owed - 1
            while owed:
                x, force_count = x + 1, force_count + 1
                ttl, owed = ttl - 1, owed - 1
            self.assertEqual((x, force_count, ttl), (3 + lifetime, lifetime, 0))

    def test_status_extension_keeps_phase_across_restore(self):
        for start in (0, 65520, 2**32 - 16):
            wheel = StatusWheel(start)
            for key in (5, 1):
                wheel.edit(key, 12, refresh=16)
            wheel.step()
            wheel.step()
            wheel.edit(3, 10, refresh=16)
            for _ in range(6):
                wheel.step()
            for key in (1, 3, 5):
                wheel.edit(key, 22)
            wheel = StatusWheel(wheel.now, reversed(list(wheel.rows.items())))
            for _ in range(10):
                self.assertEqual(wheel.step(blocked=True), [])
            self.assertEqual(wheel.step(), [(start + 16, 1), (start + 16, 5),
                                            (start + 18, 3)])
            wheel.edit(3, 17, refresh=17)
            for _ in range(17):
                self.assertEqual(wheel.step(), [])
            self.assertFalse(wheel.rows)

    def test_projectile_ttl_inside_double_step(self):
        ttl, clock, pos_code = 1, 255, 14
        updates, clock = divmod(clock + 512, 256)
        executed = 0
        for _ in range(updates):
            ttl -= 1
            executed += 1
            if not ttl:
                clock, pos_code = 0, 7
                break
        self.assertEqual((executed, pos_code), (1, 7))
        self.assertEqual(divmod(clock + 1, 256), (0, 1))

    def test_status_expiry_precedes_or_ties_period(self):
        for start in (65534, 2**32 - 2):
            for period, lifetime in product((1, 2, 16), (2, 16, 33)):
                now = start
                expiry = start + lifetime
                visits = []
                while now < expiry:
                    low = min(now + period, expiry) % 65536
                    delta = (low - now) % 65536
                    self.assertTrue(0 < delta < 32768)
                    now += delta
                    if now < expiry:
                        visits.append(now)
                self.assertEqual(now, expiry)
                self.assertEqual(visits, list(range(start + period, expiry, period)))

    def test_omitted_release_preserves_each_button_origin(self):
        for pattern in range(256):
            held, owners = 0, 0
            for bit in range(8):
                level = held | (1 << bit)
                if pattern & (1 << bit):
                    owners |= level & ~held
                held = level
            # A new epoch with unchanged bindings preserves all holds.
            held, owners = bytes((held, owners))
            for neutral in (0, 0):
                releases = held & ~neutral
                self.assertEqual(owners & releases, pattern if held else 0)
                owners &= ~releases
                held = neutral
            self.assertEqual(owners, 0)

    def test_da_projectile_plane_bits(self):
        row = next(line for line in chapter(36).splitlines()
                   if line.startswith("|") and "BallisticProjectileSoA24" in line
                   and "projectiles" in line)
        count = int(re.search(r"([\d,]+)` projectiles", row)[1].replace(",", ""))
        self.assertEqual((2 * count + 7) // 8, 384)
        self.assertEqual(1536 - 32 - 144 - 192 - 64 - 384, 720)
        for planes in product(range(8), repeat=4):
            low = [plane & 1 for plane in planes]
            high = sum((plane >> 1) << (2 * i) for i, plane in enumerate(planes))
            self.assertLess(high, 256)
            for i in range(4):
                self.assertEqual(low[i] + 2 * ((high >> (2 * i)) & 3), planes[i])

    def test_hiir_and_vocal_ramp(self):
        values = re.search(r"Q30 numerators `\[([\d, ]+)\]", chapter(37))[1]
        coefficients = [int(n) / 2**30 for n in values.split(",")]

        def gain(hz):
            z = exp(-2j * pi * hz / 32000)
            lanes = [(c + z*z) / (1 + c*z*z) for c in coefficients]
            return abs(prod(lanes[::2]) + z * prod(lanes[1::2])) / 2

        peak = max(gain(f) for f in range(9100, 16001))
        self.assertAlmostEqual(20 * log10(peak), -89.56, places=2)
        self.assertAlmostEqual(20 * log10(gain(8800)), -49.43, places=2)
        ramp = [round(16384 * (1 - cos(pi * j / 384))) for j in range(385)]
        self.assertEqual((ramp[0], ramp[-1]), (0, 32768))
        self.assertEqual(max(b - a for a, b in zip(ramp, ramp[1:])), 134)
        self.assertTrue(all(a + b == 32768 for a, b in zip(ramp, reversed(ramp))))

    def test_silk_signed_high_unsigned_low(self):
        halves = (0, 1, 32767, 32768, 32769, 65534, 65535)
        for hi, lo, b in product(halves, repeat=3):
            a = (hi - 32768) * 65536 + lo
            t = (b ^ 32768) - 32768
            split = (a >> 16) * t + (((a & 65535) * t) >> 16)
            self.assertEqual(split, (a * t) // 65536)

    def test_rag_slice_vs_independent_page_charges(self):
        scratch = 512 + 256 + 32 * 8 + 10 * 8 + 304
        for hot, clusters, extra, expected in ((2048, 32, 0, 65474),
                                               (32768, 256, 0, 985474),
                                               (32768, 256, 2, 993666)):
            payload = hot * (24 + 3 + 2) + hot * extra // 8
            used = payload + clusters * 128 + 512 + 2 * (clusters + 1) + scratch
            self.assertEqual(used, expected)
            if hot == 32768:
                aligned = (used + 16383) // 16384 * 16384
                self.assertGreater(aligned, 950 * 2**20 // 1000)

    def test_deferred_control_edges(self):
        # One queue lifetime. Each bit in an admitted group expands to one
        # intent except bit 1, which exercises two authored bindings.
        def queue(levels, occupied=0, opening=0, holds=()):
            events = []
            refused = []
            raw = accepted = opening
            reserved = presses = 0
            for index, buttons in enumerate(levels):
                buttons &= 0xff
                rising = buttons & ~raw
                raw = buttons
                if index in holds:
                    accepted = reserved = presses = 0
                    events.clear()
                    continue
                released = accepted & ~buttons
                accepted &= buttons
                events.extend(-bit for bit in range(1, 9) if released >> (bit - 1) & 1)
                group = [bit for bit in range(1, 9) if rising >> (bit - 1) & 1]
                demand = len(group) + (2 in group)
                if presses + len(group) > 16 or occupied + reserved + demand > 16:
                    refused.append(index)
                    continue
                presses += len(group)
                reserved += demand
                events.extend(group)
                accepted |= rising
            return events, accepted, refused

        self.assertEqual(queue([1, 0, 257, 1]), ([1, -1, 1], 1, []))
        self.assertEqual(queue([256, 0]), ([], 0, []))
        self.assertEqual(queue([2, 2, 0], occupied=15), ([], 0, [0]))
        self.assertEqual(queue([1, 1, 1, 0], holds=(1,)), ([], 0, []))
        events, held, refusals = queue([0] + [1, 0] * 16 + [1, 0], opening=255)
        self.assertEqual((len(events), held, refusals), (40, 0, [33]))
        # An independent resume request changes the next control's rate,
        # preserving a partial twentieth and dispatching the entire queue once.
        rate, phase = 0, 19
        dispatched = []
        for requested in (20, 20, 20):
            carry, phase = divmod(phase + rate, 20)
            rate = requested
            if carry and events:
                dispatched.append(len(events))
                events.clear()
        self.assertEqual((phase, dispatched), (19, [40]))
        for levels in product((0, 1), repeat=8):
            expected = [now - prev for now, prev in zip(levels, (0,) + levels)
                        if now != prev]
            self.assertEqual(queue(levels), (expected, levels[-1], []))

    def test_fork_requires_return_traversal(self):
        empty, key = frozenset(), frozenset({1})
        edges = [{1, 2}, set(), set()]
        grants, gates = [empty, key, empty], [empty, empty, key]
        self.assertIn(2, key_closure(edges, gates, grants))
        self.assertNotIn(2, physical_walk(edges, gates, grants))
        edges[1].add(0)
        self.assertIn(2, physical_walk(edges, gates, grants))

    def test_waiters_match_exact_walk_for_every_four_room_layout(self):
        pairs = list(combinations(range(4), 2))
        empty, a, b = frozenset(), frozenset({0}), frozenset({1})
        for mask in range(1 << len(pairs)):
            edges = [set() for _ in range(4)]
            for bit, (i, j) in enumerate(pairs):
                if (mask >> bit) & 1:
                    edges[i].add(j)
                    edges[j].add(i)
            for layout in product((empty, a, b, a | b), repeat=3):
                gates = (empty,) + layout
                for grants in [(empty, a, b, empty), (b, empty, a, b)]:
                    self.assertEqual(key_closure(edges, gates, grants),
                                     physical_walk(edges, gates, grants))

    def test_triangle_addresses_and_metadata(self):
        doc = chapter(36)
        row = next(line for line in doc.splitlines()
                   if line.startswith("|") and "ActiveDungeonDagState" in line)
        n, csr, rooms, meta, kib = re.search(
            r"`([0-9,]+)` rooms \(`([0-9,]+) B` var-deg CSR\+masks \+ `([0-9,]+) B` rooms "
            r"\+ `([0-9,]+) B` meta = `([0-9.]+) KiB", row).groups()
        n = int(n.replace(",", ""))
        csr, rooms, meta = (int(v.replace(",", "")) for v in (csr, rooms, meta))
        self.assertEqual(n, 256)
        # Variable-degree CSR: off: [u16; 257] (520 B aligned) + edges: [u8; 1,024] + 128 B bitmasks.
        off_bytes = ((n + 1) * 2 + 7) // 8 * 8
        edges_bytes = 1024
        masks_bytes = 4 * (n // 8)
        self.assertEqual((off_bytes, edges_bytes, masks_bytes), (520, 1024, 128))
        self.assertEqual(off_bytes + edges_bytes + masks_bytes, csr)
        self.assertEqual(n * 8, rooms)
        self.assertEqual(meta, 528)
        total = csr + rooms + meta
        self.assertEqual(total, 4248)
        self.assertEqual(f"{total / 1024:.2f}", kib)
        # Verify variable-degree CSR supports arbitrary hub degree <= 255 without upper-triangle waste.
        offsets = [i * (2 * n - i - 1) // 2 + j - i - 1
                   for i, j in combinations(range(n), 2)]
        self.assertEqual(offsets, list(range(n * (n - 1) // 2)))
        legacy_total = (len(offsets) + 7) // 8 + n * 8 + meta
        self.assertEqual(legacy_total, 6656)
        self.assertAlmostEqual((1 - csr / legacy_total) * 100, 74.9, places=1)

    def test_d37_q15_multirate_reference(self):
        taps = voice_taps()
        half = taps[:24]
        self.assertEqual(len(taps), 48)
        for phase in range(3):
            self.assertEqual(sum(taps[phase::3]), 32768)

        # Compare the three-phase implementation to explicit zero insertion
        # followed by full-rate convolution and decimation.
        samples = [0] * 16 + [-32768, 32767, 101, 23, -119] * 4
        up = [v for s in samples for v in (s, 0, 0)]
        for k in range(48, len(up), 2):
            direct = sum(x * up[k - j] for j, x in enumerate(taps))
            poly = sum(x * samples[k // 3 - j] for j, x in enumerate(taps[k % 3::3]))
            self.assertEqual(direct, poly)

        def amplitude(hz):
            w = 2 * pi * hz / 96000
            return abs(sum(a * cos(w * (23.5 - i)) for i, a in enumerate(half))) / sum(half)

        ripple = max(abs(20 * log10(amplitude(hz))) for hz in range(7201))
        stop = max(amplitude(hz) for hz in range(24000, 48001))
        self.assertAlmostEqual(ripple, 0.00031823, places=8)
        self.assertAlmostEqual(20 * log10(stop), -92.02096, places=5)

    def test_nv3_fir_headroom_and_block_selection(self):
        taps = voice_taps()
        norms = [sum(map(abs, taps[p::3])) for p in range(3)]
        self.assertEqual(norms, [47154, 59348, 47154])
        self.assertLess(2 * max(norms) * 2**31 + 65535, 2**63)
        wave = [round(35000 * cos(pi * (j - 7.5) / 4)) for j in range(16)]
        self.assertEqual(max(map(abs, wave)), 32336)
        peak = sum(x * h for x, h in zip(wave, taps[1::3]))
        self.assertEqual(peak, 1_146_886_716)
        for sign in (-1, 1):
            self.assertEqual(round(Fraction(sign * peak, 32768)), sign * 35000)
            # Only the last frame needs Q14. Halving rounded Q15 would
            # incorrectly turn the first frame into zero at the coarse scale.
            block = [sign * 32769] * 127 + [sign * peak]
            for split in range(128):
                out = list(voice_blocks([block[:split], block[split:]], [0] * 129))
                self.assertEqual(out, [(1, [sign] * 127 + [sign * 17500], 128)])
            with self.assertRaises(OverflowError):
                list(voice_blocks([[sign * 65538 * 32768]], [0, 0]))
        # Ties at the signed endpoints round to -32768 (fits) and +32768 (fails).
        edge = 65537 * 32768
        self.assertEqual(next(voice_blocks([[-edge]], [0, 0]))[1][0], -32768)
        with self.assertRaises(OverflowError):
            list(voice_blocks([[65535 * 32768]], [0, 0]))
        # An otherwise exact endpoint can exceed Q15 only after dithering.
        maximum = 32767 * 32768
        self.assertEqual(next(voice_blocks([[maximum]], [65535, 0]))[0], 0)
        shifted = next(voice_blocks([[maximum]], [0, 65535]))
        self.assertEqual((shifted[0], shifted[1][0]), (1, 16384))
        ties = [n * 16384 for n in (-3, -1, 1, 3)]
        self.assertEqual(list(voice_blocks([ties], [0] * 5)),
                         [(0, [-2, 0, 0, 2] + [0] * 124, 4)])

    def test_nv3_packet_splits_dither_and_seek(self):
        # Fixed fixture draws. Use a separate rational whole-block oracle.
        draws = [(i * i * 2999 + i * 71) % 65536 for i in range(2881)]
        sums = [i * 32749 - 3000 for i in range(2880)]
        sums[920] = 35000 * 32768
        expected = []
        for base in range(0, len(sums), 128):
            for scale in (0, 1):
                row = [round(Fraction(a, 32768 << scale) + Fraction(draws[i+1] - draws[i], 65536))
                       for i, a in enumerate(sums[base:base+128], base)]
                if all(-32768 <= x <= 32767 for x in row):
                    expected.append((scale, row + [0] * (128 - len(row)), len(row)))
                    break
        packets = [sums[i:i+960] for i in range(0, len(sums), 960)]
        self.assertEqual(list(voice_blocks(packets, draws)), expected)
        self.assertEqual(list(packed_voice_blocks(packets, draws)), expected)
        self.assertEqual(expected[-1][2], 64)
        # A seek to 960 must account for the peak in the first half of block 7.
        self.assertEqual(expected[7][0], 1)
        self.assertEqual(list(voice_blocks([sums[896:960], *packets[1:]], draws, 896)), expected[7:])
        self.assertEqual(list(packed_voice_blocks([sums[896:960], *packets[1:]], draws, 896)),
                         expected[7:])
        with self.assertRaises(ValueError):
            list(voice_blocks(packets[1:], draws, 960))

    def test_nv3_private_corrections_at_every_promotion_and_trim(self):
        self.assertEqual((128 * array("h").itemsize + 32, 2560 - 288), (288, 2272))
        # Same draws for both candidates, including alternating extrema and half ties.
        draws = [0, 65535, 0, 0, 32768, 65535, 32767, 32767] * 49
        pattern = [0, 24576, -16384, 16384, 81921, -81921, 32769, -32769]
        # The first two both round near zero. Their coarse corrections have
        # opposite signs. Neither a fixed bias nor halving the fine value works.
        probe = [*pattern[:3], 35000 * 32768]
        self.assertEqual(next(packed_voice_blocks([probe], draws))[1][:4], [1, -1, 0, 17500])
        src = pattern * 48
        for i in range(128):
            block = src[:256 + i]
            block[128 + i] = (-1 if i % 2 else 1) * 35000 * 32768
            chunks = [block[:192], [], block[192:]]
            self.assertEqual(list(packed_voice_blocks(chunks, draws)),
                             list(voice_blocks(chunks, draws)))
        for sign in (-1, 1):
            for emit in (voice_blocks, packed_voice_blocks):
                with self.assertRaises(OverflowError):
                    next(emit([src[:127], [sign * 65540 * 32768]], draws))
                with self.assertRaises(ValueError):
                    next(emit([src], draws, -128))

    def test_nv3_preview_holds_partial_block_until_resume(self):
        published = []

        def packets():
            for _ in range(3):
                yield [2 * 32768] * 960
            # At 60 ms the worker has 64 more frames than the reader.
            self.assertEqual(published, [(0, [2] * 128, 128)] * 22)
            # Frame 2880 overflows Q15 and forces both halves to Q14.
            yield [35000 * 32768] + [4 * 32768] * 63

        for block in voice_blocks(packets(), [0] * (2880 + 64 + 1)):
            published.append(block)
        self.assertEqual(len(published), 23)
        self.assertEqual(published[-1], (1, [1] * 64 + [17500] + [2] * 63, 128))

    def test_dense_visit_overflow_is_prepaid(self):
        doc = chapter(37)
        hub_counts = (256, 2048)
        spill = re.search(r"cold block \(([\d,]+)/([\d,]+) B", doc).groups()
        row = next(line for line in doc.splitlines()
                   if line.startswith("|") and "RoaringVisitedPages" in line)
        local = [int(float(x) * 1024) for x in re.findall(r"`(\d+\.\d+)(?: KiB)?`", row)]
        self.assertEqual(len(local), 2)
        for hubs, available, extra in zip(hub_counts, local, spill):
            self.assertEqual(hubs * (1 + 256 // 8), available + int(extra.replace(",", "")))

    def test_stasis_holds_and_clock_storage(self):
        doc = chapter(42)
        row = next(line for line in doc.splitlines()
                   if line.startswith("|") and "VelocitySnapshotHold" in line and "SpatialTimeVolume32" in line)
        mc, da = [int(v.replace(",", "")) for v in re.findall(r"`([\d,]+)(?: B)?`", row)]
        remaining = 192 + 64 + 8 * 128 + 4 * 4 * 4 + 16 * 16 + 192
        self.assertEqual(mc, 16 * 32 + remaining)
        self.assertEqual(da, 64 * (32 + 4 * 8) + 8 * remaining)

    def test_stasis_withdrawal_survives_paused_save(self):
        # The pending bit belongs to this occupant's generation. Duplicate
        # withdrawals and a no-carry restore must not publish another exit.
        for opening, other_freeze in product(range(20), (False, True)):
            state = (opening, True, False, True)  # phase, inside, pending, authorized
            publications = []
            for control in range(24):
                rate = 0 if control < 3 else 1
                phase, inside, pending, authorized = state
                if control in (0, 1, 22) and inside:
                    authorized, pending = False, True
                carry, phase = divmod(phase + rate, 20)
                if carry and pending:
                    publications.append(control)
                    inside, pending = False, False
                state = phase, inside, pending, authorized
                self.assertFalse(authorized)
                if control == 1:
                    state = tuple(bytes(state))  # round-trip the small logical fields
                    self.assertEqual(state, (opening, True, True, False))
                self.assertEqual(inside or other_freeze,
                                 control < 22 - opening or other_freeze)
            self.assertEqual(publications, [22 - opening])

    def test_inherited_actor_clock_is_lossless(self):
        # A two-part save must retain the sub-byte contribution from a
        # fractional actor scale even when the next volume is neutral.
        unit = 10**18
        subticks, legacy, low = 0, 0, 0
        reference = Fraction(0)
        steps = [(1, 1, False), (unit, 256, True), (unit, 0, False)]
        steps += [(unit // 5, 512, False)] * 5
        steps += [(unit, 512, False), (unit, 256, False), (unit - 1, 1, False)]
        crossings = []
        for factor, scale, stopped in steps:
            effective = 0 if stopped else factor
            delta, carry = divmod(256 * legacy + low + 1000 * effective * scale,
                                  256 * unit)
            legacy, low = divmod(carry, 256)
            crossings.append((subticks + delta) // 1000 - subticks // 1000)
            subticks += delta
            reference += Fraction(1000 * effective, unit) * Fraction(scale, 256)
            self.assertEqual(subticks + Fraction(legacy, unit) + Fraction(low, 256 * unit),
                             reference)
            if len(crossings) <= 3:
                self.assertEqual((subticks, legacy, low), (0, 3, 232))
        self.assertEqual(crossings, [0, 0, 0, 0, 0, 1, 0, 1, 2, 1, 0])

    def test_split_scale_composition_then_spatial_rate(self):
        unit, cap = 10**18, 10**27
        for world, local in product((0, 1, unit - 1, unit, cap - 1, cap), repeat=2):
            w, x = divmod(world, unit)
            a, b = divmod(local, unit)
            combined = min(cap, w * a * unit + w * b + a * x + x * b // unit)
            self.assertEqual(combined, min(cap, world * local // unit))
            numerator = 256 * (unit - 1) + 255 + 1000 * combined * 512
            self.assertLess(numerator, 2**128)
            self.assertLessEqual(numerator // (256 * unit), 2 * 10**12)


if __name__ == "__main__":
    unittest.main()
