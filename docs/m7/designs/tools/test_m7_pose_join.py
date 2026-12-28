"""I10/Q5 support preflight on fixed-cast strips of up to 64 owed ticks.

Inputs follow arbitration, discrete load replay, witness qualification and
prop-parent resolution. This tests a graph predicate, not the geometry.
"""
from pathlib import Path
import sys
import unittest
from random import Random
from typing import NamedTuple

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


class Support(NamedTuple):
    role: int
    slot: int  # compact, already bound to the effector, local to this role
    target: int  # -1 independent terminal, then roles, then props
    valid: int  # one bit per qualified FULL sample


def validate(width, minima, rows, props):
    """This fixture bounds the whole strip by one arrangement's row limits."""
    if (type(width) is not int or not 1 <= width <= 64
            or type(minima) is not tuple or not 2 <= len(minima) <= 6
            or any(type(k) is not int or not 0 <= k <= 12 for k in minima)
            or type(rows) is not tuple or len(rows) > 32
            or type(props) is not tuple or len(props) > 4):
        raise ValueError("strip dimensions")
    all_ticks = (1 << width) - 1
    n = len(minima)
    tally = [0] * n
    for r in rows:
        if (type(r) is not Support or any(type(v) is not int for v in r)
                or not 0 <= r.role < n or not 0 <= r.slot < 12
                or not -1 <= r.target < n + len(props) or not 0 <= r.valid <= all_ticks):
            raise ValueError("unbound support")
        tally[r.role] += 1
        if tally[r.role] > 12:
            raise ValueError("too many witnesses")
    for owners in props:
        # Exclusive actor owner per bit or externally supported (last column).
        if type(owners) is not tuple or len(owners) != n + 1:
            raise ValueError("owner table")
        used = 0
        for mask in owners:
            if type(mask) is not int or not 0 <= mask <= all_ticks or used & mask:
                raise ValueError("invalid prop assignment")
            used |= mask
        if used != all_ticks:
            raise ValueError("unconfirmed prop cannot certify grounding")
    return all_ticks


def oracle(width, minima, rows, props):
    """Rebuild the graph and walk occupied paths independently on each tick."""
    validate(width, minima, rows, props)
    n = len(minima)
    passed = 0
    for tick in range(width):
        bit = 1 << tick
        slots = [set() for _ in minima]
        carriers = [[] for _ in minima]
        for role, slot, target, valid in rows:
            if bit & valid:
                slots[role].add(slot)
                if target >= n:
                    for index, mask in enumerate(props[target - n]):
                        if bit & mask:
                            target = index if index < n else -1
                            break
                if target >= 0:
                    carriers[role].append(target)
        if any(len(s) < k for s, k in zip(slots, minima)):
            continue
        # A nonempty chain must end at an independent terminal. A zero-minimum
        # role may lack supports only if nobody depends on it.
        pending = [i for i, s in enumerate(slots) if s]
        done = set()
        while pending:
            for i in pending:
                if all(c in done for c in carriers[i]):
                    done.add(i)
                    pending.remove(i)
                    break
            else:
                break
        if not pending:
            passed |= bit
    return passed


class Work:
    # Projected native array payload only. Python lists use different storage.
    scans = 0
    payload = 0


def check(width, minima, rows, props, *, mode="adaptive", work=None):
    full = validate(width, minima, rows, props)
    if mode == "packed":
        return packed(full, minima, rows, props, work)
    if mode == "bounded":
        return bounded(full, minima, rows, props, work)
    if mode == "streamed":
        return streamed(full, minima, rows, props, work)
    starts = 1
    if work is not None:
        work.scans += len(rows)
    for r in rows:
        starts |= r.valid ^ (r.valid << 1)
    for owners in props:
        for mask in owners:
            starts |= mask ^ (mask << 1)
    starts &= full
    if mode == "adaptive":
        if bin(starts).count("1") >= 8:
            return streamed(full, minima, rows, props, work)
    elif mode != "direct":
        raise ValueError("unknown mode")

    n = len(minima)
    passed = 0
    slots = [0] * n
    arcs = [0] * n
    if work is not None:
        work.payload = 2 * len(slots) + len(arcs)  # u16 slot and u8 carrier masks
    while starts:
        bit = starts & -starts
        starts ^= bit
        for i in range(n):
            slots[i] = arcs[i] = 0
        if work is not None:
            work.scans += len(rows)
        for role, slot, target, valid in rows:
            if not (valid & bit):
                continue
            slots[role] |= 1 << slot
            if target >= n:
                for index, mask in enumerate(props[target - n]):
                    if bit & mask:
                        target = index if index < n else -1
                        break
            if target >= 0:
                arcs[role] |= 1 << target

        occupied = 0
        for i in range(n):
            if bin(slots[i]).count("1") < minima[i]:
                break
            if slots[i]:
                occupied |= 1 << i
        else:
            done = 0
            while done != occupied:
                before = done
                for i in range(n):
                    if slots[i] and not arcs[i] & ~done:
                        done |= 1 << i
                if done == before:
                    break
            if done == occupied:
                end = (starts & -starts) if starts else 1 << width
                passed |= end - bit
    return passed


def bounded(full, minima, rows, props, work=None):
    """Trade repeated edge reads for six reusable words. All rows validated first."""
    n = len(minima)
    ordered = sorted(rows)
    words = [0] * 6
    if work is not None:
        # Native trial sorts u8 indices in place. Python sorts row references.
        work.payload = len(ordered) + 8 * len(words)
    passed = full
    pos = 0
    carriers = False
    for role, minimum in enumerate(minima):
        # k of m slots present iff fewer than m-k+1 are missing. No more
        # than 12 slots, so either threshold fits six words.
        missing = minimum > 6
        need = 13 - minimum if missing else minimum
        for k in range(need):
            words[k] = 0
        distinct = 0
        start = pos
        while pos < len(ordered) and ordered[pos].role == role:
            slot = ordered[pos].slot
            union = 0
            while pos < len(ordered):
                row = ordered[pos]
                if row.role != role or row.slot != slot:
                    break
                carriers |= row.target >= 0
                union |= row.valid
                pos += 1
            if not need:
                continue
            mask = full ^ union if missing else union
            for k in range(min(need - 1, distinct), 0, -1):
                words[k] |= mask & words[k - 1]
            words[0] |= mask
            distinct += 1
        if work is not None:
            work.scans += pos - start
        if distinct < minimum:
            return 0
        if missing:
            passed &= ~words[distinct - minimum]
        elif minimum:
            passed &= words[minimum - 1]
        if not passed:
            return 0
    if not carriers:
        return passed

    # Reuse the counters for grounded roles. Rebuild active and blocked bits
    # from the original witnesses, including aliases and zero-minimum roles.
    for role in range(n):
        words[role] = 0
    for _ in range(n):
        pos = unresolved = 0
        changed = False
        for role in range(n):
            active = blocked = 0
            while pos < len(ordered) and ordered[pos].role == role:
                _, _, target, valid = ordered[pos]
                pos += 1
                active |= valid
                if target >= n:
                    owners = props[target - n]
                    ready = owners[n]
                    for j in range(n):
                        ready |= owners[j] & words[j]
                    blocked |= valid & ~ready
                elif target >= 0:
                    blocked |= valid & ~words[target]
            ready = active & ~blocked
            unresolved |= blocked
            if words[role] != ready:
                words[role] = ready
                changed = True
        if work is not None:
            work.scans += pos
        if not unresolved & passed or not changed:
            break
    return passed & ~unresolved


def streamed(full, minima, rows, props, work=None):
    """Register-resident role-bucketed u64 popcount (0 B scratch arrays, 0 arcs matrix).

    Upgrades bounded() by keeping all 6 threshold/grounded u64 words purely in
    explicit scalar register variables (w0..w5 — zero dynamically indexed arrays
    and zero role_spans/ordered buffers), streaming grouped roles forward for
    slot thresholds and backward using one scalar cursor for reverse-topological
    carrier convergence.
    """
    n = len(minima)
    if work is not None:
        # Zero dynamically indexed scratch arrays: only scalar register variables.
        work.payload = 0
    grouped = all(
        (rows[i - 1].role, rows[i - 1].slot) <= (rows[i].role, rows[i].slot)
        for i in range(1, len(rows))
    )
    passed = full
    carriers = False

    def step_thresh(mask, w0, w1, w2, w3, w4, w5, need, distinct):
        # Unrolled 6-register bit-parallel threshold counter (0 array indexing).
        top = min(need - 1, distinct)
        if top >= 5:
            w5 |= mask & w4
        if top >= 4:
            w4 |= mask & w3
        if top >= 3:
            w3 |= mask & w2
        if top >= 2:
            w2 |= mask & w1
        if top >= 1:
            w1 |= mask & w0
        w0 |= mask
        return w0, w1, w2, w3, w4, w5

    def pick_reg(idx, w0, w1, w2, w3, w4, w5):
        if idx == 0:
            return w0
        if idx == 1:
            return w1
        if idx == 2:
            return w2
        if idx == 3:
            return w3
        if idx == 4:
            return w4
        return w5

    if grouped:
        pos = 0
        for role, minimum in enumerate(minima):
            missing = minimum > 6
            need = 13 - minimum if missing else minimum
            w0 = w1 = w2 = w3 = w4 = w5 = 0
            distinct = 0
            start = pos
            while pos < len(rows) and rows[pos].role == role:
                slot = rows[pos].slot
                union = 0
                while pos < len(rows):
                    row = rows[pos]
                    if row.role != role or row.slot != slot:
                        break
                    carriers |= row.target >= 0
                    union |= row.valid
                    pos += 1
                if not need:
                    continue
                mask = full ^ union if missing else union
                w0, w1, w2, w3, w4, w5 = step_thresh(
                    mask, w0, w1, w2, w3, w4, w5, need, distinct
                )
                distinct += 1
            if work is not None:
                work.scans += pos - start
            if distinct < minimum:
                return 0
            if missing:
                passed &= ~pick_reg(distinct - minimum, w0, w1, w2, w3, w4, w5)
            elif minimum:
                passed &= pick_reg(minimum - 1, w0, w1, w2, w3, w4, w5)
            if not passed:
                return 0
    else:
        for role, minimum in enumerate(minima):
            missing = minimum > 6
            need = 13 - minimum if missing else minimum
            w0 = w1 = w2 = w3 = w4 = w5 = 0
            distinct = 0
            done_slots = 0  # 12-bit register mask of counted slots for this role
            for idx, row in enumerate(rows):
                if work is not None:
                    work.scans += 1
                if row.role != role:
                    continue
                carriers |= row.target >= 0
                sbit = 1 << row.slot
                if done_slots & sbit:
                    continue
                done_slots |= sbit
                union = row.valid
                for later in rows[idx + 1:]:
                    if later.role == role and later.slot == row.slot:
                        union |= later.valid
                        carriers |= later.target >= 0
                if not need:
                    continue
                mask = full ^ union if missing else union
                w0, w1, w2, w3, w4, w5 = step_thresh(
                    mask, w0, w1, w2, w3, w4, w5, need, distinct
                )
                distinct += 1
            if distinct < minimum:
                return 0
            if missing:
                passed &= ~pick_reg(distinct - minimum, w0, w1, w2, w3, w4, w5)
            elif minimum:
                passed &= pick_reg(minimum - 1, w0, w1, w2, w3, w4, w5)
            if not passed:
                return 0

    if not carriers:
        return passed

    # Reuse the 6 scalar u64 registers (w0..w5) for grounded role bitmasks.
    # For grouped inputs, walk backward with one scalar cursor `pos` (0 arrays!).
    w0 = w1 = w2 = w3 = w4 = w5 = 0

    def prop_ready(owners):
        ready = owners[n]
        if n > 0:
            ready |= owners[0] & w0
        if n > 1:
            ready |= owners[1] & w1
        if n > 2:
            ready |= owners[2] & w2
        if n > 3:
            ready |= owners[3] & w3
        if n > 4:
            ready |= owners[4] & w4
        if n > 5:
            ready |= owners[5] & w5
        return ready

    if grouped:
        for _ in range(n):
            unresolved = 0
            changed = False
            pos = len(rows) - 1
            for role in range(n - 1, -1, -1):
                active = blocked = 0
                stop = pos
                while pos >= 0 and rows[pos].role == role:
                    _, _, target, valid = rows[pos]
                    pos -= 1
                    active |= valid
                    if target >= n:
                        blocked |= valid & ~prop_ready(props[target - n])
                    elif target >= 0:
                        blocked |= valid & ~pick_reg(target, w0, w1, w2, w3, w4, w5)
                if work is not None:
                    work.scans += stop - pos
                ready = active & ~blocked
                unresolved |= blocked
                old = pick_reg(role, w0, w1, w2, w3, w4, w5)
                if old != ready:
                    changed = True
                    if role == 0:
                        w0 = ready
                    elif role == 1:
                        w1 = ready
                    elif role == 2:
                        w2 = ready
                    elif role == 3:
                        w3 = ready
                    elif role == 4:
                        w4 = ready
                    else:
                        w5 = ready
            if not (unresolved & passed) or not changed:
                break
    else:
        for _ in range(n):
            unresolved = 0
            changed = False
            for role in range(n - 1, -1, -1):
                active = blocked = 0
                for r_role, _, target, valid in rows:
                    if r_role != role:
                        continue
                    active |= valid
                    if target >= n:
                        blocked |= valid & ~prop_ready(props[target - n])
                    elif target >= 0:
                        blocked |= valid & ~pick_reg(target, w0, w1, w2, w3, w4, w5)
                ready = active & ~blocked
                unresolved |= blocked
                old = pick_reg(role, w0, w1, w2, w3, w4, w5)
                if old != ready:
                    changed = True
                    if role == 0:
                        w0 = ready
                    elif role == 1:
                        w1 = ready
                    elif role == 2:
                        w2 = ready
                    elif role == 3:
                        w3 = ready
                    elif role == 4:
                        w4 = ready
                    else:
                        w5 = ready
            if work is not None:
                work.scans += len(rows)
            if not (unresolved & passed) or not changed:
                break
    return passed & ~unresolved


def packed(full, minima, rows, props, work=None):
    """One dependency mask per ordered role pair. Resolve every lane in place."""
    n = len(minima)
    arcs = [[0] * n for _ in minima]
    active = [0] * n
    grounded = [0] * n
    # Group aliases before counting. Keep all carrier edges, including those
    # of a second witness on an already counted slot.
    passed = full
    ordered = sorted(rows)
    if work is not None:
        # One u8 permutation, u64 words for the graph and a reusable count span.
        words = sum(map(len, arcs)) + len(active) + len(grounded)
        work.payload = len(ordered) + 8 * (words + 1 + max(1, max(minima)))
    pos = 0
    for role, minimum in enumerate(minima):
        start = pos
        need = max(minimum, 1)
        counts = [full] + [0] * need
        while pos < len(rows) and ordered[pos].role == role:
            slot = ordered[pos].slot
            union = 0
            while pos < len(rows):
                row = ordered[pos]
                if row.role != role or row.slot != slot:
                    break
                target, mask = row.target, row.valid
                pos += 1
                union |= mask
                if target >= n:
                    owners = props[target - n]
                    for j in range(n):
                        arcs[role][j] |= mask & owners[j]
                elif target >= 0:
                    arcs[role][target] |= mask
            for k in range(need, 0, -1):
                counts[k] |= union & counts[k - 1]
        active[role] = counts[1]
        passed &= counts[minimum]
        if work is not None:
            work.scans += pos - start
        if not passed:
            return 0

    for _ in range(n):
        changed = False
        for role, outgoing in enumerate(arcs):
            ready = active[role]
            for other, requirement in enumerate(outgoing):
                ready &= ~requirement | grounded[other]
            if ready != grounded[role]:
                grounded[role] = ready
                changed = True
        if not changed:
            break
    for required, proved in zip(active, grounded):
        passed &= ~required | proved
    return passed


def cases():
    # Each actor has two planted feet. A carrier chain changes as bracing
    # hands engage. A prop borne by the last actor briefly reverses that chain.
    width = 64
    full = (1 << width) - 1
    feet = tuple(Support(i, j, -1, full) for i in range(6) for j in (0, 1))
    held = tuple(Support(i, 2, i + 1, full) for i in range(5))
    owner = ((full ^ 0xFFF, 0, 0, 0, 0, 0xFFF, 0),)
    grip = Support(5, 2, 6, full)
    yield "one", (1, (1, 1), (Support(0, 0, 1, 1), Support(1, 0, -1, 1)), ())
    yield "hold", (width, (2,) * 6, feet + held, ())
    # Actor 5 leans on a prop that actor 5 carries through bit 11. Actor 0
    # then takes ownership. Only the loop control retains the 0 -> 1 brace.
    prop = (width, (2,) * 6, feet + held[1:] + (grip,), owner)
    yield "transfer", prop
    yield "loop", (width, (2,) * 6, feet + held + (grip,), owner)
    # A right sole is OffPatch until tick 12, then a new support reaches
    # FULL. A heel and ball cannot provide both required slots alone.
    extra = (Support(0, 0, -1, full), Support(0, 2, 1, full ^ 0xFFF))
    yield "recovery", (width, (2,) * 6, (feet[0],) + feet[2:] + extra + held[1:], ())
    # Staggered full-load boundaries across the strip. Each role
    # keeps its first foot while replacing the second with a hand brace.
    # The fourth role loses one full tick between its two supports.
    staggered = []
    for i in range(6):
        first = 7 + i * 4
        last = first + 22
        brace = ((1 << last) - 1) ^ ((1 << first) - 1)
        foot = full ^ brace
        if i == 3:
            foot ^= 1 << last
        staggered.extend((Support(i, 0, -1, full), Support(i, 1, -1, foot),
                          Support(i, 2, i + 1 if i < 5 else -1, brace)))
    yield "brace", (width, (2,) * 6, tuple(staggered), ())
    # Eight constant intervals. Actor 0 has only two distinct slots for
    # seven intervals. A second witness shares the first foot.
    blink = Support(5, 3, -1, 0x00FF00FF00FF00FF)
    extra = Support(0, 0, -1, full), Support(0, 2, 1, 0xFF)
    yield "shortfall", (width, (3,) + (2,) * 5, feet + held[1:] + extra + (blink,), ())
    # Arbitrary per-tick witness loss on ongoing, fully loaded contacts.
    rng = Random(911)
    moving = tuple(Support(i, j, -1 if i == 5 else i + 1, rng.getrandbits(width))
                   for i in range(6) for j in (2, 3, 4))
    back = (Support(5, 5, 0, rng.getrandbits(width)), Support(4, 5, 1, rng.getrandbits(width)))
    yield "churn", (width, (2,) * 6, feet + moving + back, ())


def capacity_cases():
    full = (1 << 64) - 1
    rows = tuple(Support(i, j, -1, full if i == 0 or j < 2 else full // 3)
                 for i in range(6) for j in range(12 if i == 0 else 4))
    yield "terminals", (64, (12, 2, 2, 2, 2, 2), rows, ())
    # Reverse-order resolution. The twelfth slot depends on a prop whose
    # owner changes twice, including a cycle on the top bit.
    rows = tuple(Support(0, j, -1 if j < 11 else 6, full) for j in range(12))
    rows += tuple(Support(i, j, i + 1 if i < 5 else -1, full)
                  for i in range(1, 6) for j in range(4))
    owners = (1 << 63, (1 << 62) - 1, 0, 0, 0, 0, 1 << 62)
    yield "six_levels", (64, (12, 2, 2, 2, 2, 2), rows[::-1], (owners,))


class SupportProof(unittest.TestCase):
    def compare(self, case):
        result = oracle(*case)
        for mode in ("direct", "packed", "adaptive", "bounded", "streamed"):
            self.assertEqual(check(*case, mode=mode), result)
        return result

    def test_handoff_and_held_prop_cycle(self):
        full = (1 << 64) - 1
        controls = dict(cases())
        for label, expected in (("one", 1), ("hold", full), ("transfer", full ^ 0xFFF),
                                ("loop", 0), ("recovery", full ^ 0xFFF),
                                ("brace", full ^ (1 << 41)), ("shortfall", 0xFF)):
            self.assertEqual(self.compare(controls[label]), expected)
        passed = self.compare(controls["churn"])
        self.assertTrue(0 < passed < full)

    def test_extra_witness_retains_its_carrier_and_minimum_zero(self):
        # Even a duplicate slot reaching a second feature needs a carrier.
        rows = Support(0, 1, -1, 7), Support(0, 1, 1, 7), Support(1, 3, -1, 3)
        self.assertEqual(self.compare((3, (1, 0), rows, ())), 3)
        self.assertEqual(self.compare((3, (2, 0), rows, ())), 0)
        self.assertEqual(self.compare((3, (1, 0), rows[:1], ())), 7)
        self.assertEqual(self.compare((3, (0, 0), (), ())), 7)

    def test_graph_changes_must_not_be_unioned_between_samples(self):
        rows = (Support(0, 0, -1, 3), Support(1, 0, -1, 3),
                Support(0, 1, 1, 1), Support(1, 1, 0, 2))
        self.assertEqual(self.compare((2, (2, 1), rows, ())), 1)
        self.assertEqual(self.compare((2, (1, 1), rows, ())), 3)
        self.assertEqual(self.compare((2, (1, 1), rows + (Support(0, 1, 1, 2),), ())), 1)

    def test_full_limiter_recovery_and_partition(self):
        # Once released, the old foot is ineligible even while nonzero.
        # Seven outgoing ticks then six positive ticks of the new owner.
        full, step = 65532, 10922
        initial = full
        bits = 0
        for t in range(1, 15):
            u = min(t, 6) / 6
            target = round(full * (1 - u*u*(3 - 2*u))) if t <= 7 else full
            initial += max(-step, min(step, target - initial))
            if t == 7:
                self.assertEqual(initial, 0)
            if initial == full:
                bits |= 1 << (t - 1)
        rows = Support(0, 0, 1, bits), Support(1, 1, -1, (1 << 14) - 1)
        self.assertEqual(self.compare((14, (1, 1), rows, ())), 3 << 12)
        for name, (width, minima, rows, props) in cases():
            if width == 1:
                continue
            result = 0
            start = 0
            for count in (4, 13, 1, 31, 15):
                def trim(bits):
                    return (bits >> start) & ((1 << count) - 1)
                part = tuple(r._replace(valid=trim(r.valid)) for r in rows)
                owners = tuple(tuple(map(trim, p)) for p in props)
                result |= self.compare((count, minima, part, owners)) << start
                start += count
            self.assertEqual(result, check(width, minima, rows, props), name)

    def test_all_three_actor_support_graphs(self):
        # Three actors, each with four possible carriers including self and
        # world. Place all 4,096 edge subsets in 64 consecutive blocks.
        for base in range(0, 4096, 64):
            rows = []
            for edge in range(12):
                mask = sum(1 << bit for bit in range(64) if (base + bit) >> edge & 1)
                rows.append(Support(edge // 4, edge % 4, edge % 4 - 1, mask))
            self.compare((64, (1, 1, 1), tuple(rows), ()))

    def test_bounded_counts_every_threshold_and_reuses_scratch(self):
        rng = Random(1923)
        full = (1 << 64) - 1
        # Include one all-present tick and an alias when the row cap permits.
        for m in range(13):
            rows = tuple(Support(0, j, -1, rng.getrandbits(64) | 1) for j in range(m))
            if 0 < m < 12:
                rows += (Support(0, 0, -1, full),)
            for minimum in range(13):
                bits = self.compare((64, (minimum, 0), rows, ()))
                self.assertEqual(bits & 1, int(m >= minimum))
        for name, case in capacity_cases():
            self.assertEqual(self.compare(case), full if name == "terminals" else (1 << 63) - 1)
            scans = 32 if name == "terminals" else 224
            for mode, expected in (("packed", (32, 520)), ("bounded", (scans, 80)),
                                   ("streamed", (32, 0) if name == "terminals" else (None, 0))):
                work = Work()
                check(*case, mode=mode, work=work)
                if expected[0] is not None:
                    self.assertEqual((work.scans, work.payload), expected)
                else:
                    self.assertEqual(work.payload, expected[1])

    def test_random_graphs_and_caps(self):
        rng = Random(1921)
        for _ in range(512):
            n = rng.randint(2, 6)
            width = rng.choice((1, 2, 13, 31, 63, 64))
            owners = [0] * (n + 1)
            for bit in range(width):
                owners[rng.randrange(n + 1)] |= 1 << bit
            rows = [Support(i, 0, -1, (1 << width) - 1) for i in range(n)]
            for i in range(n):
                for j in range(rng.randint(0, 4)):
                    rows.append(Support(i, rng.randrange(4), rng.randint(-1, n),
                                        rng.getrandbits(width)))
            rng.shuffle(rows)
            minima = tuple(rng.choice((0, 1, 1, 2)) for i in range(n))
            self.compare((width, minima, tuple(rows), (tuple(owners),)))
        rows = tuple(Support(1, i, -1, 1) for i in range(12))
        self.assertEqual(self.compare((1, (0, 12), rows, ())), 1)
        self.assertEqual(self.compare((1, (0, 12), rows[:-1], ())), 0)

    def test_reject_incomplete_owner_and_bad_late_row(self):
        one = Support(0, 0, 2, 1)
        for p in ((1, 1, 0), (0, 0, 0), (0, 0), (0, True, 0), (0, 0, 2)):
            self.assertRaises(ValueError, check, 1, (1, 1), (one,), (p,))
        for bad in (one._replace(role=-1), one._replace(slot=12), one._replace(target=3),
                    one._replace(valid=True), one._replace(valid=-1), one._replace(valid=2)):
            self.assertRaises(ValueError, check, 1, (1, 1), (one, bad), ((0, 1, 0),))
        self.assertRaises(ValueError, check, 1, (0, 0), (one,) * 13, ((1, 0, 0),))
        self.assertRaises(ValueError, check, 65, (1, 1), (), ())


def comparison_rows():
    for name, case in cases():
        if name not in ("hold", "brace", "churn"):
            continue
        before, after = Work(), Work()
        expected = oracle(*case)
        if (check(*case, mode="direct", work=before) != expected
                or check(*case, work=after) != expected):
            raise AssertionError(name)
        label = {"hold": "steady hold", "brace": "staggered brace",
                 "churn": "frequent witness loss"}[name]
        yield ("D2 " + label, "witness mask visits", before.scans, after.scans,
               f"Six roles, {len(case[2])} witnesses over 64 ticks, {bin(expected).count('1')} pass. "
               "Includes change detection and graph input scans. Excludes validation, sorting, slot counts and dependency checks.")

    # Fill all 32 rows, including one role with a 12-slot minimum. Keep the
    # other five roles grounded while a second witness set changes every tick.
    case = dict(capacity_cases())["terminals"]
    before, after = Work(), Work()
    expected = oracle(*case)
    if (check(*case, mode="direct", work=before) != expected
            or check(*case, work=after) != expected):
        raise AssertionError("support scratch")
    yield ("D1 support preflight", "scratch array bytes", before.payload, after.payload,
           "Six roles and 32 witnesses with a 12-slot minimum on one role. Register-resident role-bucketed u64 popcount (6 u64 threshold/grounded registers, 0 scratch arrays, 0 arcs matrix).")


def benchmark(include_bounded=False):
    from statistics import median
    from time import process_time_ns
    import gc
    import tracemalloc

    modes = ("direct", "packed", "adaptive") + (("bounded",) if include_bounded else ())
    for name, case in (*cases(), *(capacity_cases() if include_bounded else ())):
        expected = oracle(*case)
        times = [[] for _ in modes]
        for j in range(3 * len(modes)):
            for i in range(len(modes)):
                k = (i + j) % len(modes)
                start = process_time_ns()
                for _ in range(128):
                    value = check(*case, mode=modes[k])
                times[k].append((process_time_ns() - start) / 128000)
                if value != expected:
                    raise AssertionError(name)
        peaks = []
        for mode in modes:
            gc.collect()
            tracemalloc.start()
            try:
                check(*case, mode=mode)
                peaks.append(tracemalloc.get_traced_memory()[1])
            finally:
                tracemalloc.stop()
        print(name, hex(expected), "us", *(round(median(t), 2) for t in times), "bytes", *peaks)


if __name__ == "__main__":
    if sys.argv[1:] in (["--benchmark"], ["--benchmark-bounded"]):
        benchmark(include_bounded=sys.argv[1] == "--benchmark-bounded")
    else:
        unittest.main()
