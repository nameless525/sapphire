"""D42 design oracles for fixed snapshots, timed effects and PR1 prepayment."""

from fractions import Fraction
from itertools import permutations
from math import ceil
from pathlib import Path
from random import Random
import re
from struct import Struct
from typing import NamedTuple
import unittest


def chapter(number):
    root = Path(__file__).resolve().parents[1] / "subsystems"
    return next(root.glob(f"*/m7-d{number}-*.md")).read_text(encoding="utf-8")


IS = chapter(42)
U32 = (1 << 32) - 1
U64 = (1 << 64) - 1
PRESENT = 1 << 29
DENOM = 60 * 256


def projection(fact):
    return ((fact % PRESENT) | PRESENT, fact >> 29) if fact else (0, 0)


def restore_links(links, column, bindings, capacity):
    """Validate the authenticated u24 (3 B LE, 19-bit upper gen) column before publication."""
    if len(column) != 3 * len(links) or len(bindings) != len(links):
        raise ValueError
    out = []
    for i, (low, expected) in enumerate(zip(links, bindings)):
        high = int.from_bytes(column[3 * i:3 * i + 3], "little")
        if low == 0 and high == 0 and expected is None:
            out.append(None)
            continue
        if high >= 1 << 19:
            raise ValueError
        fact = (high << 29) | (low % PRESENT)
        if (low >> 29 != 1 or not 1 <= fact >> 13 < 1 << 35
                or fact % 8192 >= capacity or fact != expected):
            raise ValueError
        out.append(fact)
    return out


def decode_wake(now, flags, low):
    armed, due = flags & 64, flags & 128
    if armed:
        distance = (low - now) & U32
        if due or not 0 < distance < 1 << 31 or now + distance > U64:
            raise ValueError
        return now + distance
    if low:
        raise ValueError
    return now if due else None


def issue(cursor):
    if cursor == U64:
        raise OverflowError
    return cursor, cursor + 1


class Minimum(NamedTuple):
    opening: tuple
    index: int


def first_minimum(volumes):
    """Shared by all queries at one frozen opening. Keep the first tie."""
    if type(volumes) is not tuple:
        raise ValueError("mutable opening")
    lowest, index = 513, None
    for i, row in enumerate(volumes):
        center, radius, scale, exempt, ttl = row
        if (type(row) is not tuple or type(center) is not tuple or len(center) != 3
                or any(type(v) is not int for v in (*center, radius, scale, exempt, ttl))
                or not 0 <= scale <= 512 or min(radius, exempt, ttl) < 0):
            raise ValueError("invalid opening")
        if ttl and scale < lowest:
            lowest, index = scale, i
    return Minimum(volumes, index) if index is not None else None


def sample_rate(volumes, mask, slot, point, first=None):
    """One conservative grid mask in volume-slot order. Count exact tests."""
    if type(mask) is not int or mask < 0 or mask >> len(volumes):
        raise ValueError("invalid volume mask")
    # An old opening may give the same slot a different rate or lifetime.
    first = first.index if type(first) is Minimum and first.opening is volumes else None
    bit = 1 << slot
    best, tests = 513, 0
    while mask:
        i = first if first is not None and mask & (1 << first) else (mask & -mask).bit_length() - 1
        mask ^= 1 << i
        center, radius, rate, exempt, ttl = volumes[i]
        if ttl and not exempt & bit and rate < best:
            tests += 1
            x, y, z = (p - c for p, c in zip(point, center))
            if (max(abs(x), abs(y), abs(z)) <= radius
                    and x*x + y*y + z*z <= radius*radius):
                best = rate
                if i == first or best == 0:
                    break
        first = None
    return (best if best != 513 else 256), tests


def advance_projectile(state, q):
    """D36 one-axis fixture at velocity +1 Q8 with zero shift."""
    ttl, elapsed, position, code = state
    owed, elapsed = divmod(elapsed + q, 256)
    executed = 0
    for _ in range(owed):
        delta, code = divmod(code + 4, 15)
        position += delta
        executed += 1
        ttl -= 1
        if not ttl:
            return executed, None
    return executed, (ttl, elapsed, position, code)


def interrupted_step(state, q, lifetime, destination):
    """At most one new interruption per opening. Count only force applications here."""
    owner, ttl, phase, pending = state
    if owner != lifetime:
        raise ValueError
    if not q or (pending and destination == "waiting"):
        return state, 0
    forces = 0
    if pending:
        if destination == "blocked":
            return None, 0
        ttl -= 1  # finish the prepaid segment
        pending -= 1
    else:
        whole, phase = divmod(phase + q, 256)
        pending = min(whole, ttl)
    while pending:
        forces += 1
        if destination == "second hit":
            return (owner, ttl, phase, pending), forces
        ttl -= 1
        pending -= 1
    return ((owner, ttl, phase, 0) if ttl else None), forces


def demand(rate, throttle):
    if not 0 <= rate <= 65535 or not -127 <= throttle <= 127:
        raise ValueError
    return (rate * abs(throttle) + 126) // 127


def hold_closure(direct, links, capacity=8):
    """Compute prospective bodily holds without changing the direct rates."""
    held = {body for body, rate in direct.items() if rate == 0}
    while len(held) <= capacity:
        before = len(held)
        for a, b in links:
            if a in held or b in held:
                held.update((a, b))
                if len(held) > capacity:
                    raise OverflowError
        if len(held) == before:
            return held
    raise OverflowError


def pay(balance, credit, amount):
    if not 0 <= credit < DENOM:
        raise ValueError
    debit = (max(0, amount - credit) + DENOM - 1) // DENOM
    if debit > balance:
        return balance, credit, False
    return balance - debit, credit + debit * DENOM - amount, True


class SimulationTests(unittest.TestCase):
    def test_reordered_or_expired_minimum_cannot_short_circuit(self):
        origin = (0, 0, 0)
        old = tuple((origin, 10, q, 0, 1) for q in (64, 128))
        stale = first_minimum(old)
        for new in (old[::-1], ((origin, 10, 512, 0, 1), old[1]),
                    ((origin, 10, 64, 0, 0), old[1])):
            args = new, 3, 0, origin
            self.assertEqual(sample_rate(*args, stale), sample_rate(*args))
        for mutable in (list(old), (list(old[0]), old[1])):
            self.assertRaises(ValueError, first_minimum, mutable)
        for mask in (-1, True, 4):
            self.assertRaises(ValueError, sample_rate, old, mask, 0, origin)

    def test_global_minimum_probe_cannot_add_exact_tests(self):
        origin = (0, 0, 0)
        for rates, old in ((range(512, 0, -32), 512), (range(32, 513, 32), 32)):
            volumes = tuple((origin, 31, q, 0, 1) for q in rates)
            first = first_minimum(volumes)
            for seed, count in ((None, old), (first, 32)):
                samples = [sample_rate(volumes, 65535, i, (i, 0, 0), seed) for i in range(32)]
                self.assertEqual(sum(n for _, n in samples), count)
                self.assertEqual([q for q, _ in samples], [32] * 32)

        # Expired freeze, lowest rate outside, exempt and tied minima, fast
        # scale, exact Q8 boundary. A later tied probe would add work on a miss.
        rows = [(origin, 5, 0, 0, 0), ((-9, 0, 0), 1, 32, 0, 1),
                (origin, 5, 32, 1 << 255, 1), (origin, 5, 512, 0, 1)]
        for volumes in permutations(rows):
            first = first_minimum(volumes)
            for mask in range(16):
                for slot in (0, 255):
                    args = volumes, mask, slot, (3, 4, 0)
                    direct, n = sample_rate(*args)
                    actual, tests = sample_rate(*args, first)
                    self.assertEqual(actual, direct)
                    self.assertLessEqual(tests, n)

        rng = Random(0x1542)
        for capacity in (16, 64):
            for _ in range(25):
                volumes = tuple(((rng.randint(-10, 10), 0, 0), rng.randrange(15),
                            rng.choice((0, 1, 32, 256, 512)), rng.getrandbits(256),
                            rng.randrange(3)) for _ in range(capacity))
                first = first_minimum(volumes)
                for slot in (0, 31, 63, 255):
                    mask = rng.getrandbits(capacity)
                    point = rng.randint(-8, 8), 3, 4
                    reference = min((q for i, ((x, _, _), r, q, e, t) in enumerate(volumes)
                                     if mask >> i & 1 and t and not e >> slot & 1
                                     and (point[0] - x)**2 + 25 <= r*r), default=256)
                    _, previous = sample_rate(volumes, mask, slot, point)
                    actual, tests = sample_rate(volumes, mask, slot, point, first)
                    self.assertEqual(actual, reference)
                    self.assertLessEqual(tests, previous)

    def test_cr2_and_is3_lease_storage(self):
        cr = chapter(38)
        link = Struct("<4Q4IQ4H")
        tame = Struct("<7IH2B")
        for links, pets, spare, budget in ((8, 4, 128, 768), (64, 64, 0, 6144)):
            self.assertEqual(links * link.size + pets * tame.size + spare, budget)
            self.assertIn(f"{budget:,} B", cr)
            self.assertIn(f"{links * Struct('<QQ').size:,}", IS)

    def test_connected_holds_preserve_exempt_clocks(self):
        links = [(1, 2), (2, 3), (2, 4), (3, 2)]  # mount, rider, carry, grip
        for seed in range(1, 5):
            rates = {body: (0 if body == seed else 256) for body in range(1, 6)}
            for order in permutations(links):
                held = hold_closure(rates, order)
                self.assertEqual(held, {1, 2, 3, 4})
                self.assertEqual(sum(rates[b] for b in held), 3 * 256)
                # At 150 m/s a free mount would cover 2.5 m in one step.
                self.assertEqual([0 if b in held else 150 / 60 for b in range(1, 6)],
                                 [0, 0, 0, 0, 2.5])
        # Two sources, a late split and independent input suppression.
        direct = {1: 0, 2: 0, 3: 256, 4: 256}
        control_locks = {2}
        direct[1] = 256
        self.assertEqual(hold_closure(direct, links), {1, 2, 3, 4})
        self.assertEqual(hold_closure(direct, links[1:]), {2, 3, 4})
        direct[2] = 256
        thawed = hold_closure(direct, links[1:])
        self.assertEqual(thawed, set())
        self.assertEqual(set(direct) - thawed - control_locks, {1, 3, 4})
        for cap in (8, 64):
            occupied = {b: 0 for b in range(cap - 1)}
            self.assertEqual(len(hold_closure(occupied, [(0, cap)], cap)), cap)
            with self.assertRaises(OverflowError):
                hold_closure(occupied, [(cap, cap + 1), (0, cap)], cap)
            self.assertEqual(len(occupied), cap - 1)

    def test_frozen_support_loss_handoff(self):
        # Two overlapping freezes, one pending rider impulse and a pre-hold
        # mount moving at 12 m/s with angular speed +3 rad/s and offset +2 m.
        snapshot = Struct("<B5i")
        initial = snapshot.pack(1, 41, 100, 12, 4, 2)

        def release(saved, cause):
            linked, generation, x, velocity, pending, holds = snapshot.unpack(saved)
            if not linked or generation != 41 or cause == "voluntary":
                return saved
            # Forced loss wins over dismount. The same unhorsing event supplies
            # one +5 m/s knock, separate from the deferred +4 m/s impulse.
            return snapshot.pack(0, generation, 103, velocity + 3 * 2 + 5, pending, holds)

        def thaw(saved):
            linked, generation, x, velocity, pending, holds = snapshot.unpack(saved)
            if not holds:
                return saved
            if holds == 1:
                velocity, pending = velocity + pending, 0
            return snapshot.pack(linked, generation, x, velocity, pending, holds - 1)

        for order in permutations(("support removed", "poise", "voluntary")):
            cut = initial
            for event in order:
                cut = release(cut, event)
            self.assertEqual(snapshot.unpack(cut), (0, 41, 103, 23, 4, 2))
            restored = snapshot.pack(*snapshot.unpack(cut))
            first = thaw(restored)
            self.assertEqual(snapshot.unpack(first), (0, 41, 103, 23, 4, 1))
            self.assertEqual(snapshot.unpack(thaw(first)), (0, 41, 103, 27, 0, 0))
            self.assertEqual(thaw(thaw(first)), thaw(first))
            self.assertEqual(thaw(thaw(release(initial, "poise"))), thaw(first))
        reused = snapshot.pack(1, 42, 105, 3, 0, 0)
        self.assertEqual(release(reused, "poise"), reused)

    def test_section9_owner_columns(self):
        self.assertRegex(IS, r"perpetrator_witness_fact_link:\s*u32")
        ledger = next(row for row in IS.splitlines() if "IS1 `u24`" in row)
        is7 = next(row for row in IS.splitlines() if row.startswith("| **`IS7`**"))
        self.assertIn("24,192 B", is7)
        # ML: 17,344 + 96 (32x3 u24) + 96 (IS0/IS8) = 17,536 B exact.
        # DA: 138,368 (incl. IS7 24,192 B) + 768 (256x3 u24) + 128 (IS0/IS8) = 139,264 B exact.
        self.assertEqual(10240 + 43008 + 18432 + 22016 + 12288 + 8192 + 24192, 138368)
        for n, slots, shared, base, hdr, total in (
                (32, 4096, 416, 17344, 96, 17536),
                (256, 8192, 3328, 138368, 128, 139264)):
            ids = [g << 13 for g in (1, 65535, 65536, 65537, 524288, 524289)]
            ids.append(((1 << 35) - 1) * 8192 + slots - 1)
            ids.extend([None] * (n - len(ids)))
            links, high = zip(*map(projection, ids))
            column = b"".join(v.to_bytes(3, "little") for v in high)
            self.assertEqual(len(column), 3 * n)
            self.assertEqual(base + len(column) + hdr, total)
            self.assertIn(f"{n}×3 = {len(column)} B", ledger)
            self.assertIn(f"{base:,} + {len(column)} + {hdr} == {total:,} B", ledger)
            self.assertIn(f"{3 * (shared + n):,}", chapter(33))
            self.assertEqual(restore_links(links, column, ids, slots), ids)
            self.assertEqual(links[2], PRESENT)
            self.assertEqual(ids[2] & U32, PRESENT)
            self.assertEqual(ids[4] & U32, 0)
            self.assertEqual(links[0], links[3])
            self.assertEqual(ids[0] & U32, ids[5] & U32)
            swapped = bytearray(column)
            swapped[0:3], swapped[9:12] = swapped[9:12], swapped[0:3]
            for damaged in (swapped, column[:-3], column + b"\0\0\0", column[:-1] + b"\1"):
                with self.assertRaises(ValueError):
                    restore_links(links, damaged, ids, slots)
        for link, high in ((PRESENT, 0), (0, 1), (PRESENT, 1 << 19),
                           (PRESENT | 4096, 1), (PRESENT | 1 << 31, 1),
                           (PRESENT | 1 << 30, 1), (1, 2)):
            with self.assertRaises(ValueError):
                restore_links([link], high.to_bytes(3, "little"),
                              [(high << 29) | (link % PRESENT)], 4096)

    def test_wake_at_zero_and_late_thaw(self):
        self.assertIsNone(decode_wake(U32, 0, 0))
        self.assertEqual(decode_wake(U32, 64, 0), U32 + 1)
        # A control with no gameplay carry retains the same pending deadline.
        now, phase, flags, low = U32, 19, 64, 0
        checkpoint = Struct("<QBBI")
        for rate in [0] * 4 + [1]:
            carry, phase = divmod(phase + rate, 20)
            deadline = decode_wake(now, flags, low)
            now += carry
            if now == deadline:
                flags, low = 128, 0  # still blocked
            now, phase, flags, low = checkpoint.unpack(checkpoint.pack(now, phase, flags, low))
            self.assertEqual(bool(flags & 128), bool(carry))
        now += (1 << 32) + 1  # ineligible for an entire low-word cycle
        self.assertEqual(decode_wake(now, flags, low), now)
        for invalid in ((0, 64, 0), (0, 64, 1 << 31), (0, 192, 1),
                        (0, 128, 1), (U64, 64, 0)):
            with self.assertRaises(ValueError):
                decode_wake(*invalid)

    def test_clock_rollover_and_host_bank(self):
        header = Struct("<16s5QHB5x").size
        entry = Struct("<QIB3x").size
        world, local = header + 8 * entry + 16, header + 4 * entry
        request = Struct("<QIHHB7x")
        self.assertEqual((world, local, request.size), (208, 128, 24))
        costs = re.search(r"([\d,]+)/([\d,]+) B\*\* for one world", IS).groups()
        for n, cost in zip((64, 256), costs):
            offset = world + n * local
            bank = bytearray(int(cost.replace(",", "")))
            self.assertEqual((offset + request.size + 63) & ~63, len(bank))
            self.assertEqual(len(bank) - offset, 48)
            for state in ((U64, 0, 0, 2, 0), (7, 500, 0, 2, 1), (7, 500, 65535, 2, 1)):
                request.pack_into(bank, offset, *state)
                self.assertEqual(bank[offset+17:], bytes(7+24))
                snapshot = bytes(bank)
                bank[offset:] = bytes(48)
                self.assertEqual(request.unpack_from(snapshot, offset), state)
        owner, next_owner = issue(U32)
        old = (owner, 0)
        _, cursor = issue(U32)
        newest = owner, issue(cursor)[0]
        self.assertEqual(newest[1] & U32, old[1])
        live = [old, newest]  # serial U32 already removed
        snapshot = Struct("<6Q").pack(next_owner, cursor + 1, *old, *newest)
        live.remove(newest)
        self.assertEqual(live, [old])
        restored = Struct("<6Q").unpack(snapshot)
        self.assertEqual([restored[2:4], restored[4:]], [old, newest])
        respawn = (issue(next_owner + 1)[0], 0)
        self.assertEqual(respawn[0] & U32, 1)
        self.assertNotEqual(respawn, (1, 0))
        self.assertEqual(issue(U64 - 1), (U64 - 1, U64))
        with self.assertRaises(OverflowError):
            issue(U64)

    def test_clock_horizon(self):
        peak = (1000 * 10**27 * 512 + 256 * 10**18 - 1) // (256 * 10**18)
        steps, tail = divmod(U64, peak)
        self.assertIn(f"{steps:,} full steps plus {tail:,} subticks", IS)
        self.assertLess(40 * 365 * 86400 * 60 * 1000, U64)
        self.assertGreater((steps + 1) * peak, U64)
        # An individually legal step can strand a mandatory future deadline.
        now = U64 - peak
        self.assertEqual(now + peak, U64)
        self.assertGreater(now + peak + 1, U64)

    def test_projectile_ttl_and_reuse(self):
        for elapsed in range(256):
            for q in (0, 1, 64, 255, 256, 257, 511, 512):
                state = (1, elapsed, 0, 7)
                count, after = advance_projectile(state, q)
                self.assertEqual(count, min(1, (elapsed + q) // 256))
                self.assertEqual(after is None, bool(count))
        _, retired = advance_projectile((1, 255, 100, 12), 512)
        self.assertIsNone(retired)
        fresh = (4095, 0, 0, 7)
        count, state = advance_projectile(fresh, 1)
        self.assertEqual((count, state), (0, (4095, 1, 0, 7)))
        elapsed = 1
        snapshot = Struct("<HBiB")
        for q in (300, 0, 127, 512, 256, 1) * 100:
            elapsed += q
            _, state = advance_projectile(snapshot.unpack(snapshot.pack(*state)), q)
            ttl, remainder, position, code = state
            self.assertEqual(divmod(elapsed, 256), (4095 - ttl, remainder))
            self.assertEqual(position * 15 + code - 7, 4 * (4095 - ttl))

    def test_parked_grants(self):
        snapshot = Struct("<QHBB")
        for ttl in (1, 2, 3):
            initial = (42, ttl, 255, 0)
            parked, first = interrupted_step(initial, 512, 42, "second hit")
            self.assertEqual(parked, (42, ttl, 255, min(2, ttl)))
            restored = snapshot.unpack(snapshot.pack(*parked))
            self.assertEqual(interrupted_step(restored, 0, 42, "clear"), (parked, 0))
            self.assertEqual(interrupted_step(restored, 512, 42, "waiting"), (parked, 0))
            self.assertEqual(interrupted_step(restored, 512, 42, "blocked"), (None, 0))
            with self.assertRaises(ValueError):
                interrupted_step(restored, 512, 43, "clear")
            drained, resumed = interrupted_step(restored, 1, 42, "clear")
            self.assertEqual((drained, first + resumed),
                             interrupted_step(initial, 512, 42, "clear"))
            if drained:
                self.assertEqual(drained, (42, 1, 255, 0))
                self.assertEqual(interrupted_step(drained, 1, 42, "clear"), (None, 1))

    def test_owner_wide_stasis_exit(self):
        # Primary and supplemental actors share slot 2. The third actor belongs
        # to slot 3. All entry decisions are spent. Only actor 11 is frozen.
        original = {(11, 4): 2, (7, 6): 2, (13, 2): 3}
        affected = [(7, 6), (11, 4)]
        frozen = {(11, 4)}
        extension = bytes(256)
        urgent = Struct("<IB")
        self.assertEqual(len(extension) + 8 * urgent.size + 88, 384)

        for loss_first in (False, True):
            owners = original.copy()
            inside = set(owners)
            pending, approvals, exited = set(), set(), []
            rate, phase = 0, 19

            def revoke(owner):
                approvals.discard(owner)
                pending.update(key for key in inside if owners[key] == owner)

            def control(flags):
                nonlocal rate, phase
                if flags & 1:
                    revoke(2)
                carry, phase = divmod(phase + rate, 20)
                if flags & 2:  # H13 approves resume for the next control
                    rate = 20
                if carry:
                    for key in sorted(pending):
                        inside.remove(key)
                        exited.append(key)
                    pending.clear()

            if loss_first:
                revoke(2)  # departure consumes the outgoing binding
                for key in affected:
                    owners[key] = 1
            # On departure only the remaining host submits a resume request.
            flags = 2 if loss_first else 3
            group, packed = urgent.unpack(urgent.pack(42, flags << 6))
            self.assertEqual(group, 42)
            control((packed >> 6) & 3)
            self.assertEqual((inside, sorted(pending), exited), (set(original), affected, []))
            self.assertEqual((rate, phase), (20, 19))
            # Rekey, reset permissions and replace the controller while paused.
            row = Struct("<II")
            saved = b"".join(row.pack(*key) for key in sorted(pending))
            approvals.clear()
            pending = set(row.iter_unpack(saved))
            if not loss_first:
                revoke(2)
            for key in affected:
                owners[key] = 1
            control(0)
            control(0)
            self.assertEqual(exited, affected)
            self.assertEqual(inside, {(13, 2)})
            self.assertEqual(inside | frozen, {(13, 2), (11, 4)})
            self.assertFalse(approvals or pending)

    def test_summon_transaction(self):
        def deploy(state, cost, reserve):
            owner, corpse, credit, current, held, deployments, pacts = state
            if (pacts >= 256 or deployments >= 128
                    or not 0 <= current - cost <= 100 - held - reserve):
                return state
            return (owner, None, credit, current - cost, held + reserve,
                    deployments + 1, pacts + 1)

        self.assertIn("32/128", chapter(30))
        self.assertIn("32/128", IS)
        before = (23, 55, 513, 100, 0, 127, 63)
        self.assertEqual(deploy(before, 19, 20), before)
        after = deploy(before, 20, 20)
        self.assertEqual(after, (23, None, 513, 80, 20, 128, 64))
        next_corpse = (23, 56, *after[2:])
        self.assertEqual(deploy(next_corpse, 5, 5), next_corpse)

    def test_shared_compound_admission(self):
        source = Path(__file__).resolve().parents[1] / "m7-capacity.md"
        row = next(line for line in source.read_text(encoding="utf-8").splitlines()
                   if "Mutable compounds / throwables / debris" in line)
        tiers = [tuple(map(int, lane)) for lane in re.findall(r"(\d+) / (\d+) / (\d+)", row)]
        compounds, bodies, _ = zip(*tiers[::-1])
        for column in (compounds, bodies):
            self.assertIn("/".join(map(str, column)), IS)
            self.assertIn("/".join(map(str, reversed(column))), chapter(8))

        def fits(tier, compounds, bodies, m9=0, retiring=0):
            compound_cap, body_cap, _ = tier
            return (compounds + m9 + retiring <= compound_cap
                    and bodies + retiring <= body_cap)

        dh, dl, mh, ml = tiers
        self.assertFalse(fits(ml, 5, 5))
        self.assertTrue(fits(ml, 1, 1, m9=3))
        self.assertFalse(fits(ml, 2, 2, m9=3))
        self.assertTrue(fits(ml, 2, 2, retiring=1))
        self.assertEqual([fits(t, 0, 16, retiring=1) for t in (ml, mh, dl, dh)],
                         [False, False, True, True])

    def test_asymmetric_last_compound_reader(self):
        # Three M9 claims remain live. The fourth slot retires at step 40.
        retirement = (70, 80, 90, 40)
        checkpoint = (40, 7, 5, 1)  # step, last generation, balance, open route
        packed = Struct("<4Q")

        def attempt(prior, pinned):
            step, generation, balance, route = prior
            free = [i for i, release in enumerate(retirement) if release <= step]
            if not free:
                return prior, "deny"
            slot = free[0]
            if slot in pinned:
                return prior, None  # no simulation event, no clock or debit
            receipt = (slot, generation + 1, step + 4, route)
            return (step + 1, generation + 1, balance - 1, route), receipt

        immediate = attempt(checkpoint, set())
        self.assertEqual(immediate, ((41, 8, 4, 1), (3, 8, 44, 1)))
        restored = packed.unpack(packed.pack(*checkpoint))
        for _ in range(11):
            restored, receipt = attempt(restored, {3})
            self.assertIsNone(receipt)
            self.assertEqual(restored, checkpoint)
        self.assertEqual(attempt(restored, set()), immediate)
        # Physical availability cannot free a logical claim early.
        before = (39, *checkpoint[1:])
        self.assertEqual(attempt(before, set()), (before, "deny"))
        self.assertEqual(attempt(before, {3}), (before, "deny"))
        # A different free slot on the slow peer cannot change the issued ID.
        later = (70, *checkpoint[1:])
        self.assertEqual(attempt(later, {0}), (later, None))
        self.assertEqual(attempt(later, set())[1][0], 0)

    def test_asymmetric_child_placement_and_joint_reindex(self):
        # One axis, opposing orientations and unequal masses.
        shapes = [(1, 3, 2, -1), (3, 7, 1, 1)]
        centers = [o + r * s for _, o, s, r in shapes]
        center = Fraction(sum(m * x for (m, *_), x in zip(shapes, centers)), 4)
        origins = [o - center for _, o, _, _ in shapes]
        self.assertEqual([center + o + r * s for o, (_, _, s, r) in zip(origins, shapes)],
                         centers)
        self.assertEqual(sum(m * (o + r * s) for o, (m, _, s, r) in zip(origins, shapes)), 0)
        def resolve(graph, ordinal, expected, live):
            if ordinal == 255 and expected is None:
                return None
            if not 0 <= graph < 64 or not 0 <= ordinal < len(live) <= 8:
                raise ValueError
            if live[ordinal] != expected:
                raise ValueError
            return 8 * graph + ordinal

        joints = [(12, 4), (23, 7), (42, 2)]  # stable ID, generation
        retained = joints[2]
        compacted = joints[1:] + [(42, 3)]
        for stale in (2, 8, 255):
            with self.assertRaises(ValueError):
                resolve(63, stale, retained, compacted)
        self.assertEqual(resolve(63, compacted.index(retained), retained, compacted), 505)
        self.assertIsNone(resolve(63, 255, None, compacted))
        self.assertEqual({resolve(g, j, j, range(8)) for g in range(64) for j in range(8)},
                         set(range(512)))

    def test_stance_gates_and_blocked_rise(self):
        for plan in (IS, chapter(8)):
            self.assertRegex(plan, r"Crouch=9, Prone=10")

        def change(old, tag, enabled, height):
            if tag not in (0, 9, 10) or (tag and not enabled):
                raise ValueError
            target = {0: 180, 9: 125, 10: 60}[tag]
            if target > height:
                return old
            return tag, target, target, tag, old[-1] - 1

        crouched = change((0, 180, 180, 0, 10), 9, True, 200)
        saved = tuple(bytes(crouched))
        self.assertEqual(saved[0], 9)
        self.assertEqual(change(saved, 0, True, 150), crouched)
        self.assertEqual(change(saved, 0, True, 200)[0], 0)
        for tag in (9, 10):
            with self.assertRaises(ValueError):
                change(saved, tag, False, 200)

    def test_actuator_credit_budget_and_throttle(self):
        pr1 = chapter(30)
        for rows, users in ((8, 24), (64, 256)):
            for plan in IS, pr1:
                self.assertIn(f"{rows * 16 * 2 + users:,}", plan)
                self.assertIn(f"{DENOM:,}", plan)
        self.assertIn(f"{512 * demand(65535, -127):,}", IS)
        for rate in (0, 1, 126, 127, 256, 65535):
            for throttle in range(-127, 128):
                self.assertEqual(demand(rate, throttle), ceil(Fraction(rate * abs(throttle), 127)))
        with self.assertRaises(ValueError):
            demand(1, -128)
        with self.assertRaises(ValueError):
            pay(1, DENOM, 0)

    def test_joint_debit_and_restore(self):
        state = 1, 0
        for step in range(60):
            state = pay(*state, demand(256, 127))[:2]
            self.assertEqual(state, (0, (59 - step) * 256))
        self.assertEqual(pay(*state, 1), (0, 0, False))
        rng = Random(42)
        state = (1_000_000, 0)
        total = 0
        for step in range(4000):
            machines = [demand(rng.randrange(65536), rng.randint(-127, 127))
                        for _ in range(rng.randrange(9))]
            amount = sum(machines) if step % 17 else 0
            balance, credit, funded = pay(*state, amount)
            self.assertTrue(funded)
            total += amount
            paid = 1_000_000 - balance
            self.assertEqual(paid, ceil(Fraction(total, DENOM)))
            self.assertEqual(paid * DENOM - total, credit)
            self.assertEqual(pay(0, credit, credit + 1), (0, credit, False))
            # Replay from the prior owner snapshot with the machines regrouped.
            snapshot = Struct("<IH")
            prior = snapshot.unpack(snapshot.pack(*state))
            self.assertEqual(pay(*prior, sum(reversed(machines)) if amount else 0),
                             (balance, credit, True))
            state = balance, credit


if __name__ == "__main__":
    unittest.main()
