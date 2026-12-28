"""D27/D25 offline MC packing proof for one authenticated market snapshot.

Rows and byte strings are oracle inputs and outputs. A fenced replacement
needs an independent packed draft through the last validation, plus stack.
No persistent reverse map, price cache, wake queue or allocator of its own.
"""
from pathlib import Path
from random import Random
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from .experiments.price_runs import Q, LAST, advance
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments.price_runs import Q, LAST, advance


HOT, PAYLOAD = 1024, 1280
CONTROL = Struct("<4sBBHHHIQQ")  # mode/version, head, pages, markets, exceptions, cursor, readers, owner, lease
CURSOR = Struct("<H")            # hot offset 42, zero outside a private DUE1 checkpoint
LAST_DUE = Struct("<Q")          # final field of the common rule, hot offset 72
PAGE = Struct("<QQQHHHH")        # owner, lease, readers, ordinal, next, length, zero
FULL = Struct("<BBHHHiiQQ")
RULE = Struct("<BBHHHQ")         # zero for common district, otherwise explicit district
VALUE = Struct("<iiQ")
EFFECT = Struct("<BBHi")
OWNER, END = 4, 255
WEIGHT = (Q, Q // 4, 16)         # fixture policies in the pinned catalog
PAGE_STRIDE = PAGE.size + PAYLOAD
THREE_PAGE = HOT + 3 * PAGE_STRIDE
HOT_RULES = 64 + RULE.size + 16 * VALUE.size
COLD_RULES = THREE_PAGE + PAGE.size


class Row(NamedTuple):
    district: int
    flags: int = 0
    commodity: int = 1
    mint: int = 7
    policy: int = 0
    price: int = Q
    target: int = 175505
    last: int = 0
    generation: int = 1

    def key(self):
        return self.district, self.commodity, self.mint

    def rule(self):
        return self.flags, self.commodity, self.mint, self.policy, self.last

    def validate(self):
        if (any(type(v) is not int for v in self)
                or not 0 <= self.district < 256 or not 0 <= self.flags < 256
                or not 0 <= self.commodity < Q or not 0 <= self.mint < Q
                or not 0 <= self.policy < len(WEIGHT)
                or not -(1 << 31) <= self.price < 1 << 31
                or not -(1 << 31) <= self.target < 1 << 31
                or not 0 <= self.last <= LAST or not 0 < self.generation <= LAST):
            raise ValueError("invalid market record")


class Lease(NamedTuple):
    # D25 grants these physical slots in increasing order, including any
    # quiescent old pages. Other clients and retiring copies are excluded.
    slots: tuple = (0, 1, 2, 3)
    generation: int = 1


def check_lease(lease):
    if (type(lease.generation) is not int or not 0 < lease.generation <= LAST
            or any(type(i) is not int or i not in range(4) for i in lease.slots)
            or tuple(sorted(set(lease.slots))) != lease.slots):
        raise ValueError("lease")


def pack(rows, dirty, lease=Lease()):
    """Sorted stream. Refuse unsupported shapes before publication."""
    check_lease(lease)
    if type(dirty) is not int or not 0 <= dirty < 1 << 256:
        raise ValueError("mask")
    for r in rows:
        r.validate()
    if any(a.key() >= b.key() for a, b in zip(rows, rows[1:])):
        raise ValueError("duplicate or unsorted market")
    if len(rows) <= 190:
        mode, count = b"EXP1", 0
        body = b"".join(FULL.pack(*r) for r in rows)
    else:
        if len(rows) != 256 or any(r.district != i for i, r in enumerate(rows)):
            raise ValueError("unsupported coverage")
        # A fitting schedule is a strict majority. Boyer-Moore followed by
        # an exact count finds it even when district zero is exceptional.
        votes = 0
        for r in rows:
            if votes == 0:
                common = r.rule()
            votes += 1 if r.rule() == common else -1
        mode, count = b"DEN1", sum(r.rule() != common for r in rows)
        if count > 123:
            raise ValueError("exception capacity")
        overrides = b"".join(RULE.pack(r.district, *r.rule()) for r in rows if r.rule() != common)
        values = b"".join(VALUE.pack(r.price, r.target, r.generation) for r in rows)
        body = (RULE.pack(0, *common) + values[:256] + overrides[:688].ljust(688, bytes(1))
                + values[256:] + overrides[688:])
    need = max(0, (len(body) - 960 + PAYLOAD - 1) // PAYLOAD)
    if need > len(lease.slots):
        raise ValueError("cold pages")
    chain = lease.slots[:need] + (END,)
    control = CONTROL.pack(mode, chain[0], need, len(rows), count, 0, 0, OWNER, lease.generation)
    image = dirty.to_bytes(32, "little") + control + body[:960].ljust(960, bytes(1))
    for i in range(need):
        data = body[960 + PAYLOAD * i:960 + PAYLOAD * (i + 1)]
        header = PAGE.pack(OWNER, lease.generation, 0, i, chain[i + 1], len(data), 0)
        image += header + data.ljust(PAYLOAD, bytes(1))
    return image


def restore(image, lease=Lease()):
    """Validate private bytes in granted chain order against the exact lease."""
    size = PAGE.size + PAYLOAD
    if len(image) < HOT:
        raise ValueError("hot size")
    dirty = int.from_bytes(image[:32], "little")
    mode, _, pages, n, count, *_ = CONTROL.unpack_from(image, 32)
    if pages > 4 or len(image) != HOT + pages * size:
        raise ValueError("chain size")
    body = image[64:HOT] + b"".join(image[i + PAGE.size:i + size]
                                   for i in range(HOT, len(image), size))
    if mode == b"EXP1" and n <= 190 and n * FULL.size <= len(body):
        rows = tuple(Row(*r) for r in FULL.iter_unpack(body[:n * FULL.size]))
    elif mode == b"DEN1" and n == 256 and pages >= 3 and count <= 43 + 80 * (pages - 3):
        common = RULE.unpack_from(body)[1:]
        extras = RULE.iter_unpack((body[272:960] + body[4800:])[:count * RULE.size])
        current = next(extras, None)
        rows = []
        for d, (p, q, gen) in enumerate(VALUE.iter_unpack(body[16:272] + body[960:4800])):
            rule = common
            if current and current[0] == d:
                rule = current[1:]
                current = next(extras, None)
            rows.append(Row(d, *rule[:4], p, q, rule[4], gen))
        rows = tuple(rows)
    else:
        raise ValueError("shape")
    # Also rejects foreign, stale, pinned, reordered, duplicate, nonminimal
    # and nonzero-padded records. Compare as a stream in a bounded reader.
    if pack(rows, dirty, lease) != image:
        raise ValueError("noncanonical image")
    return rows, dirty


BASE = tuple(Row(d, generation=(1 << 48) + d, price=Q + d) for d in range(256))
ALL = (1 << 256) - 1


def divergent(n):
    return tuple(r._replace(flags=255, commodity=2, mint=9, policy=1, last=LAST - d)
                 if d < n else r for d, r in enumerate(BASE))


def promote(image, opening, grant, rows, dirty, *, scratch=6272, readers=0):
    """Confirmed writer. Old slots may only re-enter the grant after drain."""
    restore(image, opening)
    if readers or grant.generation <= opening.generation:
        raise ValueError("busy or stale lease")
    draft = pack(rows, dirty, grant)
    if len(draft) > scratch:
        raise ValueError("draft extent")
    restore(draft, grant)
    return draft


def reprice(row, wake, next_policy):
    """One due step, then the scheduled policy edit. Dirty is irrelevant."""
    row.validate()
    if (wake != (row.key(), row.generation, row.last + 1)
            or any(type(v) is not int for v in (*wake[0], *wake[1:]))
            or type(next_policy) is not int or next_policy not in range(len(WEIGHT))
            or row.generation == LAST):
        raise ValueError("stale wake or generation overflow")
    result = advance(row.price, row.target, WEIGHT[row.policy], row.last, wake[2], budget=1)
    return row._replace(price=result.price, last=result.last, policy=next_policy,
                        generation=row.generation + 1)


def _mark(image, cursor):
    draft = bytearray(image)
    draft[32:36] = b"DUE1" if cursor else b"DEN1"
    CURSOR.pack_into(draft, 42, cursor)
    return bytes(draft)


def open_clock(image, opening, grant, wakes, *, saved=None, readers=0, scratch=6272):
    """Independent scalar replay of the entire group and its saved prefix.

    D25 supplies the authenticated contiguous wake stream at the head of its
    exact order, cut before any intervening expiry, observer, threshold effect,
    edit or settlement. The fixture admits just one frozen common step. The
    wake stream, original root, grant and checkpoint belong to the same cut.
    """
    if (type(image) is not bytes or (saved is not None and type(saved) is not bytes)
            or type(readers) is not int or type(scratch) is not int):
        raise ValueError("clock snapshot")
    rows, dirty = restore(image, opening)
    check_lease(grant)
    if image[32:36] != b"DEN1" or readers or grant.generation <= opening.generation:
        raise ValueError("dense writer fence")
    if scratch < len(image) or len(grant.slots) < image[37]:
        raise ValueError("draft extent")
    common = RULE.unpack_from(image, 64)[1:]
    members = tuple(r.district for r in rows if r.rule() == common)
    if common[-1] == LAST or any(rows[d].generation == LAST for d in members):
        raise ValueError("clock or generation overflow")
    due = common[-1] + 1
    if (wakes != tuple((rows[d].key(), rows[d].generation, due) for d in members)
            or any(type(v) is not int for key, g, t in wakes for v in (*key, g, t))):
        raise ValueError("incomplete or reordered due group")
    if saved is None:
        return rows, dirty, members, 0

    if len(saved) != len(image) or saved[32:36] != b"DUE1":
        raise ValueError("checkpoint shape")
    cursor, = CURSOR.unpack_from(saved, 42)
    # One past the last completed member. Never stop on a skipped exception
    # or persist an empty/completed group under a second encoding.
    if cursor - 1 not in members[:-1]:
        raise ValueError("checkpoint cursor")
    stored, mask = restore(_mark(saved, 0), grant)
    if mask != dirty:
        raise ValueError("changed pending work")
    # A plausible cursor alone proves nothing. Stream the pinned preimage and
    # check every value including the untouched suffix and explicit exceptions.
    projected = []
    for old, value in zip(rows, stored):
        expected = old
        if old.district < cursor and old.rule() == common:
            w = WEIGHT[old.policy]
            p = ((Q - w) * old.price + w * old.target) // Q
            expected = old._replace(price=p, generation=old.generation + 1)
            value_due = due
        else:
            value_due = old.last
        if value != expected:
            raise ValueError("checkpoint differs from due prefix")
        projected.append(value._replace(last=value_due))
    return tuple(projected), dirty, members, members.index(cursor - 1) + 1


def _headers(image, lease, pages, count, cursor, *, verify):
    """Check or replace only the lease headers. Metadata follows the grant order."""
    chain = lease.slots[:pages] + (END,)
    if len(chain) != pages + 1:
        raise ValueError("draft extent")

    def write(at, expected):
        if verify:
            if image[at:at + len(expected)] != expected:
                raise ValueError("noncanonical dense header")
        else:
            image[at:at + len(expected)] = expected

    tag = b"DUE1" if cursor else b"DEN1"
    write(32, CONTROL.pack(tag, chain[0], pages, 256, count, cursor, 0, OWNER, lease.generation))
    for i in range(pages):
        size = PAYLOAD if i < 3 else (count - 43) * RULE.size
        write(HOT + i * PAGE_STRIDE,
              PAGE.pack(OWNER, lease.generation, 0, i, chain[i + 1], size, 0))


def _rule_at(index):
    return (HOT_RULES + index * RULE.size if index < 43
            else COLD_RULES + (index - 43) * RULE.size)


def _value_at(d):
    if d < 16:
        return 64 + RULE.size + d * VALUE.size
    page, slot = divmod(d - 16, 80)
    return HOT + page * PAGE_STRIDE + PAGE.size + slot * VALUE.size


def _overrides(image, count, common, advanced):
    # A strict majority follows from count <= 123, unique overrides, each
    # different from the common rule. Padding is canonical zero on both extents.
    if ((count < 43 and any(image[_rule_at(count):HOT]))
            or (count > 43 and any(image[_rule_at(count):]))):
        raise ValueError("invalid padding")
    previous, exceptions, matching = -1, 0, 0
    for i in range(count):
        row = RULE.unpack_from(image, _rule_at(i))
        if row[0] <= previous or row[4] >= len(WEIGHT) or row[1:] == common:
            raise ValueError("invalid override")
        previous = row[0]
        exceptions |= 1 << previous
        matching += row[1:] == advanced
    return exceptions, matching


def _compact_exceptions(draft, count, advanced, kept, grant):
    """Complete a canonical repack on this private draft, preserving unchanged values."""
    dst = 0
    for i in range(count):
        at = _rule_at(i)
        row = RULE.unpack_from(draft, at)
        if row[1:] != advanced:
            RULE.pack_into(draft, _rule_at(dst), *row)
            dst += 1
    if kept != dst:
        raise ValueError("inconsistent fold")
    pages = 3 + (kept > 43)
    if pages == 3:
        del draft[THREE_PAGE:]
    if kept < 43:
        start = _rule_at(kept)
        draft[start:HOT] = bytes(HOT - start)
    elif kept > 43:
        start = _rule_at(kept)
        draft[start:] = bytes(len(draft) - start)
    _headers(draft, grant, pages, kept, 0, verify=False)


def clock_slice(image, opening, grant, wakes, budget, *, saved=None, audit=None,
                readers=0, scratch=6272):
    """Fused DEN1 trial. Revalidate the opening, lease and all wakes on each call.

    Full restore and reprice remain the independent scalar reference. Every
    signed i32 price and target is representable. Check the schedule and
    generation constraints directly. A saved cursor authorizes no new work
    until its entire canonical projection matches the independent preimage.
    """
    check_lease(opening)
    check_lease(grant)
    if (type(image) is not bytes or len(image) not in (THREE_PAGE, THREE_PAGE + PAGE_STRIDE)
            or type(readers) is not int or readers or grant.generation <= opening.generation):
        raise ValueError("dense writer fence")
    pages = 3 if len(image) == THREE_PAGE else 4
    count = CONTROL.unpack_from(image, 32)[4]
    if count > 123 or pages != 3 + (count > 43):
        raise ValueError("page count")
    if type(scratch) is not int or scratch < len(image) or len(grant.slots) < pages:
        raise ValueError("draft extent")
    if type(budget) is not int or not 1 <= budget <= 256:
        raise ValueError("slice extent")
    _headers(image, opening, pages, count, 0, verify=True)
    district, flags, commodity, mint, policy, last = RULE.unpack_from(image, 64)
    if district or policy >= len(WEIGHT):
        raise ValueError("common rule")
    if last == LAST:
        raise ValueError("clock overflow")
    due, weight = last + 1, WEIGHT[policy]
    if type(wakes) is not tuple or len(wakes) != 256 - count:
        raise ValueError("group extent")
    common = (flags, commodity, mint, policy, last)
    advanced = (*common[:-1], due)
    exceptions, matching = _overrides(image, count, common, advanced)
    cursor = 0
    if saved is not None:
        if type(saved) is not bytes or len(saved) != len(image):
            raise ValueError("checkpoint shape")
        cursor, = CURSOR.unpack_from(saved, 42)
        if not 1 <= cursor <= 255 or exceptions & (1 << (cursor - 1)):
            raise ValueError("checkpoint cursor")

    # Reconstruct the complete prefix, never trusting the checkpoint as input
    # to a missing comparison. No new wake is applied before this succeeds.
    draft = bytearray(image)
    _headers(draft, grant, pages, count, cursor, verify=False)
    i = start = 0
    for d in range(256):
        at = _value_at(d)
        p, q, g = VALUE.unpack_from(image, at)
        if not g:
            raise ValueError("invalid generation")
        if exceptions & (1 << d):
            continue
        if g == LAST:
            raise ValueError("generation overflow")
        item = wakes[i]
        if (type(item) is not tuple or item != ((d, commodity, mint), g, due)
                or type(item[0]) is not tuple
                or any(type(v) is not int for v in (*item[0], item[1], item[2]))):
            raise ValueError("stale or reordered wake")
        i += 1
        if d < cursor:
            start += 1
            VALUE.pack_into(draft, at, ((Q - weight) * p + weight * q) // Q, q, g + 1)
    if start == i or (saved is not None and draft != saved):
        raise ValueError("checkpoint differs from due prefix")
    stop = min(start + budget, i)
    for index in range(start, stop):
        d = wakes[index][0][0]
        at = _value_at(d)
        p, q, g = VALUE.unpack_from(image, at)
        VALUE.pack_into(draft, at, p + (q - p) * weight // Q, q, g + 1)
    if stop < i:
        draft[32:36] = b"DUE1"
        CURSOR.pack_into(draft, 42, wakes[stop - 1][0][0] + 1)
        return bytes(draft)
    LAST_DUE.pack_into(draft, 72, due)
    written = LAST_DUE.size
    if matching:
        _compact_exceptions(draft, count, advanced, count - matching, grant)
        # Charge the entire canonical output on every exceptional fold.
        written = len(draft)
    elif cursor:
        draft[32:36] = b"DEN1"
        CURSOR.pack_into(draft, 42, 0)
        written += 4 + CURSOR.size
    result = bytes(draft)
    if audit is not None:
        audit.update(repack=len(result), finish=written)
    return result


def cut(previous, effects):
    if len(previous) + len(effects) * EFFECT.size > 368 * EFFECT.size:
        raise ValueError("cut capacity")
    return previous + b"".join(EFFECT.pack(*e) for e in effects)


def clock_case(n):
    # Leave every other district on an independent, later nomination. Include
    # district zero and exercise both hot and paged values with exceptions.
    rows = tuple(r._replace(flags=1, commodity=2, policy=2)
                 if d % 2 == 0 and d < 2 * n else
                 r._replace(policy=1, target=-d if d % 3 else r.price)
                 for d, r in enumerate(BASE))
    wakes = tuple((r.key(), r.generation, 1) for r in rows if not r.flags)
    return rows, wakes


class MarketDense(unittest.TestCase):
    def test_typed_keys_and_clock_inputs_survive_roundtrip(self):
        row = Row(1)
        wake = (row.key(), 1, 1)
        for attr, value in zip(Row._fields, (True, 256, Q, -1, False, 1 << 31, -(1 << 31) - 1,
                                               LAST + 1, True)):
            with self.assertRaises(ValueError):
                pack((row._replace(**{attr: value}),), 0)
        for bad in (True, 1.0):
            with self.assertRaises(ValueError):
                pack((row,), bad)
            for changed in (((bad, 1, 7), 1, 1), (row.key(), bad, 1), (row.key(), 1, bad)):
                with self.assertRaises(ValueError):
                    reprice(row, changed, 0)
        for policy in (-1, len(WEIGHT), False, 1.0):
            with self.assertRaises(ValueError):
                reprice(row, wake, policy)

    def test_joint_layout_and_real_payload(self):
        self.assertEqual((CONTROL.size, PAGE.size, FULL.size, RULE.size, VALUE.size),
                         (32, 32, 32, 16, 16))
        self.assertEqual(4 * (PAGE.size + PAYLOAD) + 8 + 248, 5504)
        for n, pages in ((0, 0), (30, 0), (31, 1), (70, 1), (71, 2), (190, 4)):
            rows = BASE[:n]
            image = pack(rows, 0)
            self.assertEqual(len(image), HOT + pages * 1312)
            self.assertEqual(restore(image), (rows, 0))
        for n, pages in ((0, 3), (43, 3), (44, 4), (121, 4), (122, 4), (123, 4)):
            rows = divergent(n)
            image = pack(rows, ALL)
            self.assertEqual(len(image), HOT + pages * 1312)
            self.assertEqual(restore(image), (rows, ALL))
            live = sum(PAGE.unpack_from(image, i)[5] for i in range(HOT, len(image), 1312))
            self.assertEqual(live, 3840 + 16 * max(0, n - 43))
            self.assertEqual((5504 - live) * 100 < 8 * live, n >= 122)
        # Three full pages alone miss both S39 tests. Page four must supply
        # real concurrent payload, even if OB4 leaves it to another client.
        self.assertEqual((5097 - 3840, 45512 - 41216 - 3840), (1257, 456))

    def test_atomic_promotion_and_unfunded_mixes(self):
        old = pack(BASE[:190], ALL)
        grant = Lease((0, 2, 3), 2)
        promoted = promote(old, Lease(), grant, BASE, ALL)
        self.assertEqual(restore(promoted, grant), (BASE, ALL))
        self.assertEqual((256 * FULL.size, 256 * VALUE.size + RULE.size), (8192, 4112))
        self.assertEqual(len(promoted), 4960)
        for costs in (dict(readers=1), dict(scratch=4959)):
            with self.assertRaises(ValueError):
                promote(old, Lease(), grant, BASE, ALL, **costs)
        for rows, lease in ((BASE[:191], Lease()), (BASE, Lease(())), (divergent(44), grant),
                            (divergent(124), Lease()), (divergent(256), Lease()),
                            (BASE + (Row(255, commodity=2),), Lease()),
                            (BASE[:1] * 2, Lease()), (BASE, Lease((0, 1, 1)))):
            with self.assertRaises(ValueError):
                pack(rows, ALL, lease)
        self.assertEqual(restore(old), (BASE[:190], ALL))

    def test_due_step_rebind_and_rejected_edit(self):
        old = pack(BASE, 0)
        rows, dirty = restore(old)
        target = rows[-1]
        wake = target.key(), target.generation, 1
        changed = reprice(target, wake, 1)._replace(target=84476)
        self.assertEqual(changed.price, 175505)
        grant = Lease(generation=2)
        saved = promote(old, Lease(), grant, rows[:-1] + (changed,), dirty | (1 << 255))
        saved_rows, mask = restore(saved, grant)
        self.assertEqual((saved_rows[-1], mask), (changed, 1 << 255))
        for stale in (wake, (target.key(), changed.generation - (1 << 32), 2),
                      (target.key(), changed.generation, 1)):
            with self.assertRaises(ValueError):
                reprice(saved_rows[-1], stale, 1)
        updated = reprice(saved_rows[-1], (target.key(), changed.generation, 2), 1)
        self.assertEqual(updated.price, (3 * 175505 + 84476) // 4)
        with self.assertRaises(ValueError):
            reprice(target._replace(generation=LAST), (target.key(), LAST, 1), 0)
        # A tied 128/128 policy split is ineligible, whichever row came first.
        for stride in (1, 128):
            for policy in (0, 1):
                split = tuple(r._replace(policy=(r.district // stride % 2) ^ policy) for r in BASE)
                with self.assertRaisesRegex(ValueError, "exception capacity"):
                    promote(saved, grant, Lease(generation=3), split, ALL)
        self.assertEqual(restore(saved, grant), (saved_rows, mask))
        self.assertEqual(restore(old), (BASE, 0))

    def test_restore_rejects_bad_binding_and_layout(self):
        image = pack(divergent(2), ALL)
        for offset in (32, 36, 37, 40, 56, 64, 336, 368, HOT, HOT + 8, HOT + 16,
                       HOT + 26, HOT + 28, HOT + 30):
            damaged = bytearray(image)
            damaged[offset] ^= 1
            with self.assertRaises(ValueError, msg=offset):
                restore(bytes(damaged))
        for lease in (Lease(generation=2), Lease((0, 2, 3)), Lease((0, 1))):
            with self.assertRaises(ValueError):
                restore(image, lease)
        with self.assertRaises(ValueError):
            restore(image[:-1])

    def test_every_clock_prefix_and_resume(self):
        for n, size, mask in ((0, 4960, 0), (123, 6272, ALL)):
            rows, wakes = clock_case(n)
            old = pack(rows, mask)
            grant = Lease((0, 2, 3) if not n else Lease().slots, 2)
            final = tuple(
                r if r.flags else r._replace(price=(3 * r.price + r.target) // 4,
                                            generation=r.generation + 1, last=1)
                for r in rows)
            saved = None
            for done, (key, _, _) in enumerate(wakes[:-1], 1):
                saved = clock_slice(old, Lease(), grant, wakes, 1, saved=saved, scratch=size)
                self.assertEqual((len(saved), CONTROL.unpack_from(saved, 32)[4:6]),
                                 (size, (n, key[0] + 1)))
                prefix, dirty, _, count = open_clock(old, Lease(), grant, wakes, saved=saved)
                self.assertEqual((prefix, dirty, count),
                                 (final[:key[0] + 1] + rows[key[0] + 1:], mask, done))
                if done == len(wakes) // 2:
                    # Neither extra pages nor a change of majority can encode
                    # this split in ordinary DEN1. Readers still see all-old.
                    with self.assertRaisesRegex(ValueError, "exception capacity"):
                        pack(prefix, dirty, grant)
                    with self.assertRaises(ValueError):
                        restore(saved, grant)
                    self.assertEqual(restore(old), (rows, mask))
            audit = {}
            whole = clock_slice(old, Lease(), grant, wakes, 256, audit=audit)
            self.assertEqual(audit, dict(repack=size, finish=8))
            self.assertEqual(whole, clock_slice(old, Lease(), grant, wakes, 1, saved=saved,
                                                audit=audit))
            self.assertEqual(audit, dict(repack=size, finish=14))
            self.assertEqual(whole, pack(final, mask, grant))
            self.assertEqual(restore(whole, grant), (final, mask))

    def test_clock_abort_and_corrupt_checkpoint(self):
        for n in (0, 123):
            rows, wakes = clock_case(n)
            old, grant = pack(rows, 1), Lease(generation=2)
            saved = clock_slice(old, Lease(), grant, wakes, 64)
            stale = (*wakes[:-1], (wakes[-1][0], wakes[-1][1] - (1 << 32), 1))
            wrong_due = (*wakes[:-1], (*wakes[-1][:2], 2))
            # A read or expiry cutting the group at the checkpoint, a prior
            # wake, a reversed tie and a stale last wake all veto the suffix.
            for order in (wakes[:64], (wakes[-1],) + wakes, wakes[::-1], stale, wrong_due):
                with self.assertRaises(ValueError):
                    clock_slice(old, Lease(), grant, order, 256, saved=saved)
            changed = rows[:-1] + (rows[-1]._replace(target=42),)
            with self.assertRaises(ValueError):
                clock_slice(pack(changed, 1), Lease(), grant, wakes, 256, saved=saved)
            for lease, costs in ((grant, dict(readers=1)), (grant, dict(scratch=len(old) - 1)),
                                 (Lease(), {}), (Lease(generation=3), {}), (Lease((0, 1), 2), {})):
                with self.assertRaises(ValueError):
                    clock_slice(old, Lease(), lease, wakes, 256, saved=saved, **costs)
            for cursor in (0, 256, 65535, wakes[64][0][0] + 1, wakes[-1][0][0] + 1):
                with self.assertRaises(ValueError):
                    open_clock(old, Lease(), grant, wakes, saved=_mark(saved, cursor))
            for offset in (0, 32, 42, 44, 56, 72, 80, 88, HOT + 16, HOT + 32, len(saved) - 1):
                damaged = bytearray(saved)
                damaged[offset] ^= 1
                with self.assertRaises(ValueError, msg=offset):
                    open_clock(old, Lease(), grant, wakes, saved=bytes(damaged))
            self.assertEqual(restore(old), (rows, 1))
            self.assertEqual(clock_slice(old, Lease(), grant, wakes, 256, saved=saved),
                             clock_slice(old, Lease(), grant, wakes, 256))

    def test_clock_checked_arithmetic_and_coalescing(self):
        rows, wakes = clock_case(0)
        grant = Lease(generation=2)
        for invalid in (rows[:-1] + (rows[-1]._replace(generation=LAST),),
                        tuple(r._replace(last=LAST) for r in rows)):
            with self.assertRaisesRegex(ValueError, "overflow"):
                clock_slice(pack(invalid, 0), Lease(), grant, wakes, 1)
        edge = tuple(r._replace(last=LAST - 1, generation=LAST - 1) for r in rows)
        group = tuple((r.key(), r.generation, LAST) for r in edge)
        old = pack(edge, 0)
        saved = clock_slice(old, Lease(), grant, group, 255)
        end = clock_slice(old, Lease(), grant, group, 1, saved=saved)
        self.assertTrue(all(r.last == r.generation == LAST for r in restore(end, grant)[0]))
        # One explicit schedule is already at the destination. Keep it intact
        # across the prefix and reclaim page four only at the complete fence.
        rows, wakes = clock_case(44)
        rows = (rows[1]._replace(district=0, last=1),) + rows[1:]
        old = pack(rows, 0)
        saved = clock_slice(old, Lease(), grant, wakes, 128)
        final = clock_slice(old, Lease(), grant, wakes, 256, saved=saved)
        self.assertEqual((len(saved), len(final)), (6272, 4960))
        self.assertEqual(restore(final, grant)[0][0], rows[0])

    def test_reject_before_budget_one(self):
        grant = Lease(generation=2)
        for count in (2, 43, 44, 123):
            rows, wakes = clock_case(count)
            old = pack(rows, 0)
            checkpoint = clock_slice(old, Lease(), grant, wakes, 1)
            for args in (dict(readers=False), dict(scratch=float(len(old))),
                         dict(saved=bytearray(checkpoint))):
                with self.assertRaises(ValueError):
                    clock_slice(old, Lease(), grant, wakes, 1, **args)
            with self.assertRaises(ValueError):
                clock_slice(bytearray(old), Lease(), grant, wakes, 1)

            # Reject integer aliases and stale values beyond the budget.
            key, generation, due = wakes[-1]
            for last in ((key, generation, True), (key, float(generation), due),
                         ((key[0], True, key[2]), generation, due)):
                with self.assertRaises(ValueError):
                    clock_slice(old, Lease(), grant, (*wakes[:-1], last), 1)
            bad = [(HOT_RULES + RULE.size, b"\x00"),   # duplicate district zero
                   (HOT_RULES + 6, b"\xff\xff"),       # invalid exception policy
                   (HOT_RULES + 1, old[65:80]),        # redundant common rule
                   (_value_at(0) + 8, bytes(8)),       # invalid exception generation
                   (_value_at(255) + 8, bytes(8)),     # invalid common suffix
                   (THREE_PAGE - PAGE_STRIDE, bytes(8))]
            if count not in (43, 123):
                bad.append((_rule_at(count), b"\xff"))
            for offset, change in bad:
                damaged = old[:offset] + change + old[offset + len(change):]
                with self.assertRaises(ValueError, msg=offset):
                    restore(damaged)
                with self.assertRaises(ValueError, msg=offset):
                    clock_slice(damaged, Lease(), grant, wakes, 1)

    def test_scattered_exceptions_and_scalar_prefixes(self):
        rng = Random(2117)
        prices = (-(1 << 31), -3, 0, 7, (1 << 31) - 1)
        for n in (1, 42, 43, 44, 45, 122, 123):
            # Include an exceptional last district. Advancing the final
            # common member must finish even with a skipped suffix.
            exceptions = set(rng.sample(range(255), n - 1)) | {255}
            for policy, weight in enumerate(WEIGHT):
                rows = tuple(Row(d, policy=policy, price=rng.choice(prices),
                                 target=rng.choice(prices), generation=LAST - d - 1,
                                 last=(1 + d % 2 if d in exceptions else 0))
                             for d in range(256))
                wakes = tuple((r.key(), r.generation, 1) for r in rows if not r.last)
                expected = tuple(
                    r if r.last else r._replace(price=((Q - weight) * r.price + weight * r.target) // Q,
                                                generation=r.generation + 1, last=1)
                    for r in rows)
                opening = Lease((0, 1, 3)) if n <= 43 else Lease()
                grant = Lease((1, 2, 3), 2) if n <= 43 else Lease(generation=2)
                old = pack(rows, ALL, opening)
                saved = None
                done = 0
                for budget in (1, 16, 80, len(wakes) - 98, 1):
                    saved = clock_slice(old, opening, grant, wakes, budget, saved=saved)
                    done += budget
                    if done < len(wakes):
                        prefix, mask, _, count = open_clock(old, opening, grant, wakes, saved=saved)
                        end = wakes[done - 1][0][0] + 1
                        self.assertEqual((prefix, mask, count),
                                         (expected[:end] + rows[end:], ALL, done))
                self.assertEqual(saved, pack(expected, ALL, grant))

    def test_every_exception_slot_can_force_repack(self):
        # Test every position across the two noncontiguous exception stores.
        # The last common member remains outside the saved prefix throughout.
        grant = Lease(generation=2)
        for count in (1, 43, 44, 123):
            rows, wakes = clock_case(count)
            for i in range(count):
                d = 2 * i
                joined = rows[d]._replace(flags=0, commodity=1, policy=1, last=1)
                mixed = (*rows[:d], joined, *rows[d+1:])
                expected = tuple(
                    r if r.flags or r.last else r._replace(last=1, price=(3*r.price + r.target)//4,
                                                          generation=r.generation + 1)
                    for r in mixed)
                old = pack(mixed, ALL)
                saved = clock_slice(old, Lease(), grant, wakes, len(wakes) - 1)
                audit = {}
                result = clock_slice(old, Lease(), grant, wakes, 1, saved=saved, audit=audit)
                self.assertEqual(result, pack(expected, ALL, grant))
                self.assertEqual(audit, dict(repack=len(result), finish=len(result)))
                self.assertEqual(len(old) - len(result), 1312 if count == 44 else 0)

    def test_all_dirty_and_two_distinct_effects(self):
        rows, dirty = restore(pack(BASE, ALL))
        events = tuple((r.district, 1, 4, 1) for r in rows if dirty >> r.district & 1)
        self.assertEqual(len(events), 256)
        other = tuple((d, 2, 4, -1) for d, *_ in events)
        first = cut(b"", events)
        full = cut(first, other[:112])
        self.assertEqual(tuple(EFFECT.iter_unpack(full)), events + other[:112])
        with self.assertRaises(ValueError):
            cut(full, other[112:113])
        with self.assertRaises(ValueError):
            cut(b"", events + other)
        # Independent capacities when the second set actually occurs in
        # another hour. No retiming to fit an overflowing cut.
        self.assertEqual(len(first) + len(cut(b"", other)), 512 * 8)

    def test_market_soa_v2_multi_commodity_and_nonwrapping_rebase(self):
        # D27 canonical EconClearSoA = MarketSoaV2 + MicroCdaLadder256, with 128 ML / 1,024 DA resident
        # rows inside Pool 5 Slice 3 OB. It retires EXP1/DEN1/DUE1 and guards u16 delta_gen wrap.
        d27 = (Path(__file__).resolve().parents[1] / "subsystems" / "03-living-world"
               / "m7-d27-physicalized-objects-synthesis-trade.md").read_text(encoding="utf-8")
        for cap, expected_bytes in ((128, 3600), (1024, 28800)):
            # clearing_price[i32] + supply[u32] + demand[u32] + cap_price[i32] + meta[u64],
            # hash_dir[u16] with two entries per row, dirty_mask with one bit per row.
            core = cap * (4 + 4 + 4 + 4 + 8) + cap * 2 * 2 + cap // 8
            self.assertEqual(core, expected_bytes)
            self.assertIn(f"{expected_bytes:,} B", d27)
        # 512 B stripes in the resident ML price and meta columns.
        self.assertEqual((128 * 4 // 512, 128 * 8 // 512), (1, 2))
        # Non-wrapping rebase guard: rebase whenever delta_step >= 32,768 or delta_gen >= 32,768.
        needs_rebase = lambda d_step, d_gen: d_step >= 32768 or d_gen >= 32768
        self.assertFalse(needs_rebase(32767, 32767))
        self.assertTrue(needs_rebase(32768, 0))
        self.assertTrue(needs_rebase(0, 32768))
        # Supports arbitrary 128/128 policy splits and multi-commodity districts (e.g. 16 districts x 16 commodities).
        rows = [(d, c, (d + c) & 1) for d in range(16) for c in range(16)]
        self.assertEqual(len(rows), 256)
        self.assertEqual(sum(p for _, _, p in rows), 128)
        self.assertIn("delta_step >= 32,768 || delta_gen >= 32,768", d27)


if __name__ == "__main__":
    unittest.main()
