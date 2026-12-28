"""D24 WS5 storage boundaries and deterministic work counters, not device timing."""
from bisect import bisect_left
from dataclasses import dataclass, replace
from hashlib import sha256
from struct import Struct
import unittest


OP = Struct("<III")
SLICE = Struct("<IIQ")
PINS = Struct("<QQQQ")
RANGE_PINS = Struct("<QQ")
# Project only the WS5 counts, target and cut membership. Other fields are zero
# in this fixture, including the private key and the two derived probe counts.
CONTROL = Struct("<68xHHQ16xII24x")
# Head and tail of the deferred ring. A compact image rotates the ring to head zero.
FIFO = Struct("<104xHH20x")
INSTALL, DEFERRED = 12, 20  # install_batch and deferred_fifo rows of PromoEvictOp12.
# Installs a tick, read from the saved simulation profile and never from the local
# device. A Mobile-High peer in a MobileCompact25k session uses 8.
PROFILE_CAPS = {"DesktopAAA": 10, "MobileHigh100k": 10, "MobileCompact25k": 8}
CAP = PROFILE_CAPS["DesktopAAA"]  # Default of the fixtures below.
MESO = 1 << 31
U32_MAX = (1 << 32) - 1
U64_MAX = (1 << 64) - 1
POISON = U32_MAX  # Citizen ID only. The last ActorId is usable.


def advance(issued, demand):
    if not 0 <= issued <= issued + demand <= U32_MAX:
        raise ValueError("exhaustion")
    return issued + demand


def actors(live, capacity, issued, requests, *, queued=()):
    """Projected S0 table in ActorId order. Rows are (ActorId, entity slot)."""
    available = set(range(capacity)) - {slot for _, slot in live}
    last = advance(issued, len(requests))
    retired, append = set(), []
    for actor_id, outgoing in enumerate(requests, issued + 1):
        if outgoing is None:
            if not available:
                raise ValueError("pool full")
            slot = min(available)
            available.remove(slot)
        else:
            if outgoing not in live or outgoing in retired or outgoing[0] in queued:
                raise ValueError("stale or contested replacement")
            retired.add(outgoing)
            _, slot = outgoing
        append.append((actor_id, slot))
    return tuple(row for row in live if row not in retired) + tuple(append), last


def check_bindings(residents, revisions):
    """Walk the independent opening slots, including vacancies and survivors."""
    if len(revisions) != len(residents) or any(type(slot) is not int for slot in revisions):
        raise ValueError("revision coverage")
    for slot in range(1, len(residents) + 1):
        pins = revisions.get(slot)
        if (not isinstance(pins, tuple) or len(pins) != 4
                or any(type(pin) is not int or not 0 <= pin <= U64_MAX for pin in pins)):
            raise ValueError("revision")
        if (slot - 1) % 64 == 0:
            generation = pins[1]
        if pins[1] != generation or generation > U32_MAX:
            raise ValueError("block generation")


def reserve(groups, residents, revisions, *, cap=CAP):
    """Micro queue codec, also used in isolation by the resident map oracle.

    Requests arrive in admission order. The first `cap` rows are the install batch,
    sorted by Micro slot. Later rows stay in admission order in the deferred FIFO.
    """
    check_bindings(residents, revisions)
    if type(cap) is not int or cap not in PROFILE_CAPS.values():
        raise ValueError("profile cap")
    slots, ids = set(), set()
    opening = set(residents) - {0}
    rows = {}
    for group in groups:
        for incoming, outgoing, slot, pins in group:
            op = incoming, outgoing, slot
            if op in rows and rows[op] == pins:
                continue
            if not 1 <= slot <= len(residents) or residents[slot - 1] != outgoing:
                raise ValueError("occupant")
            changed = {incoming, outgoing} - {0}
            if (incoming == outgoing or incoming in opening
                    or any(not 0 < key < POISON for key in changed)):
                raise ValueError("identity")
            if slot in slots or changed & ids:
                raise ValueError("conflict")
            if (not pins or revisions.get(slot) != pins or len(pins) != 4
                    or any(not 0 <= pin <= U64_MAX for pin in pins)):
                raise ValueError("revision")
            advance(pins[1], 1)
            if len(rows) == cap + DEFERRED:
                raise ValueError("transition capacity")
            slots.add(slot)
            ids.update(changed)
            rows[op] = pins
    # Decisions and slots are fixed. Use one order for the map budget and wire.
    ordered = list(rows)
    ordered[:cap] = sorted(ordered[:cap], key=lambda op: op[2])
    return (b"".join(OP.pack(*op) for op in ordered),
            b"".join(PINS.pack(*rows[op]) for op in ordered))


def unpack_queue(ops, pins):
    if len(ops) % OP.size or len(pins) != len(ops) // OP.size * PINS.size:
        raise ValueError("cut")
    return [(*row, rev) for row, rev in zip(OP.iter_unpack(ops), PINS.iter_unpack(pins))]


def step(game, residents, pending, revisions, *, carry, cap=CAP):
    """Install the batch, then refill it from the FIFO head for the next target."""
    if pending is None:
        check_bindings(residents, revisions)
        return residents, pending, revisions
    target, ops, pins = pending
    # game is the gameplay index reached by this edge. A paused edge
    # preserves the opening plan for the next positive step.
    if not 0 < target <= U64_MAX or target != game + (0 if carry else 1):
        raise ValueError("cut")
    restored = unpack_queue(ops, pins)
    if reserve([restored], residents, revisions, cap=cap) != (ops, pins):
        raise ValueError("duplicate or out-of-order transition")
    if not carry:
        return residents, pending, revisions
    result = list(residents)
    batch, deferred = restored[:cap], restored[cap:]
    for incoming, _, slot, _ in batch:
        result[slot - 1] = incoming
    changed = {(slot - 1) // 64 for _, _, slot, _ in batch}
    rebound = dict(revisions)
    for slot, (source, generation, evidence, lease) in revisions.items():
        if (slot - 1) // 64 in changed:
            rebound[slot] = (source, advance(generation, 1), evidence, lease)
    if not deferred:
        return tuple(result), None, rebound
    # Deferred rows keep their source, evidence and lease pins. Refresh only the block
    # generation that this same commit advanced, then sort the rows that enter the batch.
    if target == U64_MAX:
        raise ValueError("target")
    waiting = []
    for *op, (source, generation, evidence, lease) in deferred:
        if (op[2] - 1) // 64 in changed:
            generation = advance(generation, 1)
        waiting.append((*op, (source, generation, evidence, lease)))
    return (tuple(result), (target + 1, *reserve([waiting], result, rebound, cap=cap)), rebound)


def check_range(first, count):
    end = first + count
    if (first < MESO or count <= 0 or end > POISON
            or first >> 15 != (end - 1) >> 15):
        raise ValueError("range")
    return end


def overlaps(ids, first, end):
    i = bisect_left(ids, first)
    return i < len(ids) and ids[i] < end


def check_cut(rows, residents):
    ids = sorted(key for key in residents if key)
    if len(ids) != len(set(ids)) or any(not 0 < key < POISON for key in ids):
        raise ValueError("resident identity")
    previous = MESO
    generations = {}
    for first, count, owner, revision, generation in sorted(rows):
        end = check_range(first, count)
        if first < previous or overlaps(ids, first, end):
            raise ValueError("ownership overlap")
        if (not 0 < owner <= U64_MAX or not 0 <= revision <= U64_MAX
                or not 0 <= generation <= U64_MAX
                or generations.setdefault(owner, generation) != generation):
            raise ValueError("range pins")
        previous = end
    return ids


@dataclass(frozen=True)
class Backing:
    """Independent owner records after arbitration and full-binding deduplication.

    Each lease is (first, count, owner, range revision, owner generation).
    A Micro record binds (incoming, outgoing, slot, pins) to the exact incoming
    source and outgoing destination leases. A bulk record binds (first, count)
    to its two leases. None means no bulk lease on that side.
    `micro` is the install batch. `deferred` holds the FIFO rows without leases, since
    neither cut moves them. Both are in admission order, and rows wait only behind a
    full batch.
    """
    target: int
    opening: tuple
    projected: tuple
    micro: tuple = ()
    bulk: tuple = ()
    deferred: tuple = ()
    cap: int = CAP


def check_transfers(backing, before, after):
    """Sweep all endpoints. No population-sized expansion of ranges."""
    issued = []
    for first, count, src, dst in backing.bulk:
        end = check_range(first, count)
        if src == dst or overlaps(before, first, end) or overlaps(after, first, end):
            raise ValueError("bulk transfer")
        issued.append((first, end, src, dst))
    for incoming, outgoing, _, _, src, dst in backing.micro:
        if (not incoming and src is not None) or (not outgoing and dst is not None):
            raise ValueError("absent side")
        if incoming:
            issued.append((incoming, incoming + 1, src, None))
        if outgoing:
            issued.append((outgoing, outgoing + 1, None, dst))
    cuts = (backing.opening, backing.projected)
    edges = {x for rows in cuts for first, n, *_ in rows for x in (first, first + n)}
    for first, end, *_ in issued:
        edges.update((first, end))
    touched, fragments = set(), []
    for x in sorted(edges):
        old, new = (next((r for r in rows if r[0] <= x < r[0] + r[1]), None)
                    for rows in cuts)
        moves = [(a, b) for lo, hi, a, b in issued if lo <= x < hi]
        if moves:
            if moves != [(old, new)]:
                raise ValueError("transfer binding")
            touched.update((old, new))
        elif old != new:
            if not old or not new or (old[2], old[4]) != (new[2], new[4]):
                raise ValueError("range coverage")
            if old[:3] == new[:3]:
                raise ValueError("partial renewal")
            fragments.append((old, new))
    # Repartition only as a consequence of a backed split or merge.
    if any(old not in touched and new not in touched for old, new in fragments):
        raise ValueError("unbacked fragment")


def encode(target, opening, projected, ops=b"", pins=b"", *, cap=CAP):
    """Canonical compact save projection of the fixed arrays and their pins."""
    rows = sorted(set(opening).union(projected))
    if len(rows) > 32:
        raise ValueError("slice capacity")
    masks = [sum(1 << i for i, row in enumerate(rows) if row in cut)
             for cut in (opening, projected)]
    count = len(ops) // OP.size
    header = bytearray(CONTROL.pack(count, len(rows), target, *masks))
    header[104:108] = FIFO.pack(0, max(0, count - cap))[104:108]
    leases = b"".join(SLICE.pack(*row[:3]) for row in rows)
    revisions = b"".join(RANGE_PINS.pack(*row[3:]) for row in rows)
    return bytes(header) + leases + ops + pins + revisions


@dataclass(frozen=True)
class World:
    residents: tuple
    revisions: dict
    image: bytes
    gameplay: int  # Independent closing clock from the saved cut.
    carried: tuple = None  # (target, ops, pins) refilled by the last install.


def live(residents, revisions, rows, *, gameplay, carried=None, cap=CAP):
    check_bindings(residents, revisions)
    check_cut(rows, residents)
    image = encode(*((carried[0], rows, rows, *carried[1:]) if carried else (0, rows, rows)), cap=cap)
    return World(residents, revisions, image, gameplay, carried)


def prepare(world, backing):
    """Rebuild both images privately from paid records at S3, restore and S0."""
    if not 0 <= world.gameplay < U64_MAX or backing.target != world.gameplay + 1:
        raise ValueError("target")
    before = check_cut(backing.opening, world.residents)
    requests = [record[:4] for record in backing.micro] + list(backing.deferred)
    if len(backing.micro) != min(backing.cap, len(requests)):
        raise ValueError("install batch")
    # Rows that waited keep their place. New requests join behind them.
    waited = unpack_queue(*world.carried[1:]) if world.carried else []
    if world.carried and world.carried[0] != backing.target or requests[:len(waited)] != waited:
        raise ValueError("carried queue")
    ops, pins = reserve([requests], world.residents, world.revisions, cap=backing.cap)
    if len(ops) != len(requests) * OP.size:
        raise ValueError("duplicate binding")
    pending = (backing.target, ops, pins)
    residents, carried, revisions = step(backing.target, world.residents, pending,
                                         world.revisions, carry=True, cap=backing.cap)
    after = check_cut(backing.projected, residents)
    image = encode(backing.target, backing.opening, backing.projected, ops, pins, cap=backing.cap)
    check_transfers(backing, before, after)
    installed = live(residents, revisions, backing.projected, gameplay=backing.target,
                     carried=carried, cap=backing.cap)
    return replace(world, image=image), installed


def seal(world, backing):
    opening = live(world.residents, world.revisions, backing.opening, gameplay=world.gameplay,
                   carried=world.carried, cap=backing.cap)
    if world.image != opening.image:
        raise ValueError("opening backing")
    return prepare(world, backing)[0]


def restore(world, backing, *, install_at=None):
    # Byte equality also verifies counts, canonical order, unused mask bits,
    # queue keys and full-width pins. A paused restore keeps the predecessor.
    paused, installed = prepare(world, backing)
    if world.image != paused.image:
        raise ValueError("sealed backing")
    if install_at is None:
        return paused
    if install_at != backing.target:
        raise ValueError("cut")
    return installed


def reverse(world, preimage, backing):
    if restore(preimage, backing, install_at=backing.target) != world:
        raise ValueError("edge")
    return preimage


@dataclass(frozen=True)
class HeldPlan:
    """D31 scalar jump with a sealed install. One operator per extra booking."""
    world: World
    gameplay: int
    remaining: int
    now: int = 0

    def jump(self, plan, end, crossings):
        if (not isinstance(self.now, int) or not isinstance(end, int)
                or not 0 <= self.now <= end or self.gameplay != self.world.gameplay):
            raise ValueError("calendar cut")
        held = restore(self.world, plan)
        remaining = self.remaining
        # Input is the exact ordered occurrence stream. No S0 or S3 here.
        for instant, kind, value in crossings:
            if not self.now < instant <= end:
                continue
            if kind == "lease":
                if value not in plan.opening:
                    raise ValueError("uninstalled range")
            elif kind == "resident":
                if not value or value not in held.residents:
                    raise ValueError("uninstalled resident")
            elif kind == "booking":
                if value not in plan.micro or remaining <= 0:
                    raise ValueError("unfunded opening")
                remaining -= 1
            elif kind == "revision":
                slot, pins = value
                updated = replace(held, revisions={**held.revisions, slot: pins})
                held = restore(updated, plan)
            else:
                raise ValueError("unknown crossing")
        return HeldPlan(held, self.gameplay, remaining, end)


def sieve(size, hand, eligible, visited, budget):
    """Return zero-based victim, hand, visits, probes, and speculative bit clears."""
    probes = clears = 0
    staged = visited
    for _ in range(2):
        cursor, left = hand, size
        while left:
            if probes == budget:
                return None, hand, visited, probes, clears
            probes += 1
            width = min(64 - cursor % 64, size - cursor, left)
            word = (eligible >> cursor) & ((1 << width) - 1)
            ready = word & ~(staged >> cursor)
            if ready:
                width = (ready & -ready).bit_length() - 1
            passed = word & ((1 << width) - 1)
            staged &= ~(passed << cursor)
            clears += bin(passed).count("1")
            if ready:
                victim = cursor + width
                return victim, (victim + 1) % size, staged, probes, clears
            cursor = (cursor + width) % size
            left -= width
        if not clears:
            break
    return None, hand, visited, probes, clears


class PromotionTests(unittest.TestCase):
    def setUp(self):
        self.residents = tuple(range(1, 34))
        self.pins = {i: ((1 << 32) + i, 2, 23, 41) for i in self.residents}
        self.swaps = [(MESO + i, i, i, self.pins[i]) for i in self.residents]

    def test_four_anchors_share_one_queue(self):
        a = self.swaps
        groups = [a[:8], a[8:16], a[16:24], a[24:30]]
        ops, pins = reserve(groups + [a[:8]], self.residents, self.pins)
        self.assertEqual((len(ops), len(pins)), (360, 960))
        groups[-1] = a[24:31]
        count = sum(map(len, groups))
        self.assertEqual((4 + count, count, count * OP.size), (35, 31, 372))
        with self.assertRaisesRegex(ValueError, "transition capacity"):
            reserve(groups, self.residents, self.pins)

    def test_worker_order_is_not_the_sealed_transition_order(self):
        expected = reserve([self.swaps[:CAP]], self.residents, self.pins)
        for workers in (1, 2, 3, 4, 8):
            groups = [self.swaps[i:CAP:workers][::-1] for i in range(workers)]
            self.assertEqual(reserve(groups[::-1], self.residents, self.pins), expected)
        ops, pins = expected
        # Rotate both columns together. Occupants and pins still match.
        changed = (44, ops[OP.size:] + ops[:OP.size], pins[PINS.size:] + pins[:PINS.size])
        with self.assertRaisesRegex(ValueError, "out-of-order"):
            step(44, self.residents, changed, self.pins, carry=True)
        slots = (1, 256, 257)
        residents = tuple(range(1, 258))
        revisions = {i: (i, 2, 23, 41) for i in residents}
        drains = [(0, i, i, revisions[i]) for i in reversed(slots)]
        ops, _ = reserve([drains], residents, revisions)
        self.assertEqual(tuple(slot for _, _, slot in OP.iter_unpack(ops)), slots)

    def test_fifo_keeps_admission_order_and_installs_one_capped_batch_a_tick(self):
        # 65 slots cross a block edge. Admission order is not slot order.
        residents = tuple(range(1, 66))
        revisions = {i: ((1 << 32) + i, 2, 23, 41) for i in residents}
        slots = [65, *range(40, 9, -1)]
        self.assertEqual(len(slots), INSTALL + DEFERRED)
        rows = [(MESO + i, i, i, revisions[i]) for i in slots]
        self.assertLessEqual(max(PROFILE_CAPS.values()), INSTALL)
        for cap in (8, 10):
            admitted = rows[:cap + DEFERRED]
            queue = reserve([admitted], residents, revisions, cap=cap)
            packed = [row[2] for row in OP.iter_unpack(queue[0])]
            self.assertEqual(packed[:cap], sorted(slots[:cap]))
            self.assertEqual(packed[cap:], slots[cap:cap + DEFERRED])
            state, game = (residents, (44, *queue), revisions), 44
            waiting, generation = [row[2] for row in admitted], 2
            while state[1]:
                # The hold before each install keeps the refilled batch unchanged.
                self.assertEqual(step(game - 1, *state, carry=False, cap=cap), state)
                before, state = state, step(game, *state, carry=True, cap=cap)
                batch, waiting = waiting[:cap], waiting[cap:]
                expected = list(before[0])
                for slot in batch:
                    expected[slot - 1] = MESO + slot
                self.assertEqual(state[0], tuple(expected))
                generation += 1
                self.assertEqual(state[2][1][1], generation)
                if waiting:
                    target, ops, pins = state[1]
                    self.assertEqual(target, game + 1)
                    now = [row[2] for row in OP.iter_unpack(ops)]
                    self.assertEqual(now, sorted(waiting[:cap]) + waiting[cap:])
                    # Only the block generation of a waiting row moved.
                    for slot, row in zip(now, PINS.iter_unpack(pins)):
                        self.assertEqual(row, ((1 << 32) + slot, generation, 23, 41))
                game += 1
            self.assertEqual(state[0], tuple(MESO + i if i in slots[:cap + DEFERRED] else i
                                             for i in residents))
            self.assertEqual(game - 44, -(-len(admitted) // cap))
            self.assertEqual(state[2][65][1], 3)  # Block two changed once.
            # A FIFO sorted by slot is another admission order, not this queue.
            deferred = sorted(unpack_queue(*queue)[cap:], key=lambda row: row[2])
            resorted = reserve([admitted[:cap] + deferred], residents, revisions, cap=cap)
            self.assertNotEqual(resorted, queue)
            with self.assertRaisesRegex(ValueError, "transition capacity"):
                reserve([rows[:cap + DEFERRED + 1]], residents, revisions, cap=cap)
        # No profile has 12, although the batch array has 12 rows.
        for cap in (0, 1, 7, 9, 11, 12, 13, True, 8.0):
            with self.assertRaisesRegex(ValueError, "profile cap"):
                reserve([rows[:1]], residents, revisions, cap=cap)
        with self.assertRaisesRegex(ValueError, "target"):
            step(U64_MAX, residents, (U64_MAX, *reserve([rows[:CAP + DEFERRED]], residents, revisions)),
                 revisions, carry=True)

    def test_deferred_rows_survive_the_sealed_image_and_the_next_install(self):
        slots = tuple(range(20, 0, -1))
        residents = tuple(range(1, 21))
        # Each incoming resident leaves a paid single-row lease of its own.
        home = {i: (MESO + 64 + i, 1, 100 + i, 1, 2) for i in slots}
        rows = tuple((MESO + 64 + i, 0, i, self.pins[i], home[i], None) for i in slots)
        vacant = live((0,) * 20, {i: self.pins[i] for i in residents}, tuple(home.values()), gameplay=43)
        first = Backing(44, tuple(home.values()), tuple(home[i] for i in slots[CAP:]),
                        micro=rows[:CAP], deferred=tuple(row[:4] for row in rows[CAP:]))
        sealed = seal(vacant, first)
        self.assertEqual(CONTROL.unpack_from(sealed.image)[:3], (20, 20, 44))
        self.assertEqual(FIFO.unpack_from(sealed.image), (0, 10))
        self.assertEqual(restore(sealed, first), sealed)
        middle = restore(sealed, first, install_at=44)
        self.assertEqual(middle.residents, (0,) * 10 + tuple(MESO + 64 + i for i in range(11, 21)))
        self.assertEqual(middle.carried[0], 45)
        self.assertEqual(CONTROL.unpack_from(middle.image), (10, 10, 45, 1023, 1023))
        self.assertEqual(FIFO.unpack_from(middle.image), (0, 0))
        self.assertEqual(reverse(middle, sealed, first), sealed)
        # The ten rows that waited install next, with refreshed pins and new leases.
        carried = unpack_queue(*middle.carried[1:])
        self.assertEqual([row[2] for row in carried], list(range(1, 11)))
        last = tuple((*row, home[row[2]], None) for row in carried)
        second = Backing(45, first.projected, (), micro=last)
        done = restore(seal(middle, second), second, install_at=45)
        self.assertEqual(done.residents, tuple(MESO + 64 + i for i in residents))
        self.assertIsNone(done.carried)
        for bad, message in ((replace(second, micro=last[1:], projected=(home[1],)), "carried"),
                             (replace(second, micro=last[::-1]), "carried"),
                             (replace(second, micro=last[:9], deferred=(last[9][:4],)), "install batch"),
                             (replace(second, target=46), "target")):
            with self.assertRaisesRegex(ValueError, message):
                seal(middle, bad)

    def burst(self, cap, workers, *, resume=False):
        """Promote 40 citizens on one peer. Returns the residents and each tick's digest.

        The producers keep every row that does not fit in cap + 20 and offer it again,
        in admission order and with the pins that are current then.
        """
        first, count = MESO + 64, 40
        home = (first, count, 100, 1, 2)
        slots = [i * 23 % 65 + 1 for i in range(count)]  # Two blocks, no slot order.
        blank = {i: ((1 << 32) + i, 2, 23, 41) for i in range(1, 66)}
        world, kept = live((0,) * 65, blank, (home,), gameplay=43, cap=cap), list(range(count))
        digests, admitted = [], []
        while kept or world.carried:
            waited = unpack_queue(*world.carried[1:]) if world.carried else []
            room = cap + DEFERRED - len(waited)
            # Workers finish in any order. Admission order decides, not completion.
            shards = [kept[:room][i::workers] for i in range(workers)]
            offered = sorted(key for shard in shards[::-1] for key in shard)
            kept = kept[room:]
            admitted.append(len(offered))
            requests = waited + [(first + key, 0, slots[key], world.revisions[slots[key]])
                                 for key in offered]
            # Citizens leave the bulk lease in admission order, so its rest stays one range.
            left = tuple((start + cap, n - cap, owner, revision + 1, generation)
                         for start, n, owner, revision, generation in (home,) if n > cap)
            plan = Backing(world.gameplay + 1, (home,), left, deferred=tuple(requests[cap:]),
                           micro=tuple((*row, home, None) for row in requests[:cap]), cap=cap)
            sealed = seal(world, plan)
            if resume:  # Save and load between the seal and the install.
                sealed = restore(replace(sealed, image=bytes(bytearray(sealed.image))), plan)
            world = restore(sealed, plan, install_at=plan.target)
            digests.append(sha256(sealed.image + world.image + repr(world.residents).encode()).hexdigest())
            home, = left or (None,)
        self.assertEqual(world.residents, tuple(
            first + slots.index(slot) if slot in slots else 0 for slot in range(1, 66)))
        return digests, admitted

    def test_two_devices_of_one_profile_agree_over_a_burst_of_forty_promotions(self):
        for profile, ticks, admitted in (("DesktopAAA", 4, [30, 10, 0, 0]),
                                         ("MobileHigh100k", 4, [30, 10, 0, 0]),
                                         ("MobileCompact25k", 5, [28, 8, 4, 0, 0])):
            cap = PROFILE_CAPS[profile]
            # DH against DL, or MH against ML in a MobileCompact25k session.
            wide = self.burst(cap, 8)
            self.assertEqual(wide, self.burst(cap, 3, resume=True))
            self.assertEqual((len(wide[0]), wide[1]), (ticks, admitted))
        # A cap taken from the device splits the session at the first seal.
        self.assertNotEqual(self.burst(10, 8)[0][0], self.burst(8, 8)[0][0])
        # The queue itself never takes the whole burst.
        opening, pins = (0,) * 40, {i: (i, 2, 23, 41) for i in range(1, 41)}
        rows = [(MESO + i, 0, i, pins[i]) for i in pins]
        for cap in (8, 10):
            with self.assertRaisesRegex(ValueError, "transition capacity"):
                reserve([rows], opening, pins, cap=cap)

    def test_fill_drain_and_conflicts(self):
        fill = (MESO, 0, 1, self.pins[1])
        drain = (0, 2, 2, self.pins[2])
        opening = (0, 2)
        pins = {i: self.pins[i] for i in (1, 2)}
        self.assertEqual(len(reserve([[fill, drain]], opening, pins)[0]), 24)
        for other in ((MESO, 2, 2, self.pins[2]), (MESO + 1, 0, 1, self.pins[1]),
                      (MESO, 0, 1, self.pins[2]), (0, 3, 2, self.pins[2]),
                      (POISON, 2, 2, self.pins[2]), (0, 0, 0, self.pins[1])):
            with self.assertRaises(ValueError):
                reserve([[fill], [other]], opening, pins)

    def test_paused_cut_and_stale_last_pin(self):
        before = self.residents
        pending = (44, *reserve([self.swaps[:2]], before, self.pins))
        state = before, pending, self.pins
        for _ in range(19):
            state = step(43, *state, carry=False)
        self.assertEqual(state, (before, pending, self.pins))
        stale = dict(self.pins)
        stale[2] = (2, 2, 23, 41)  # Same low word, different generation.
        with self.assertRaisesRegex(ValueError, "revision"):
            step(44, before, pending, stale, carry=True)
        with self.assertRaisesRegex(ValueError, "cut"):
            step(45, *state, carry=True)
        result = step(44, *state, carry=True)
        self.assertEqual(result[:2], ((MESO + 1, MESO + 2, *before[2:]), None))
        self.assertEqual(step(45, *result, carry=True), result)

    def test_one_generation_per_block_and_stale_survivor(self):
        opening = tuple(range(1, 66))
        pins = {i: (i, U32_MAX - 1, 23, 41) for i in opening}
        swaps = [(MESO + i, i, i, pins[i]) for i in (1, 64)]
        pending = (2, *reserve([swaps], opening, pins))
        after, _, fresh = step(2, opening, pending, pins, carry=True)
        self.assertEqual([fresh[i][1] for i in (1, 2, 64, 65)], [U32_MAX] * 3 + [U32_MAX - 1])
        with self.assertRaisesRegex(ValueError, "revision"):
            reserve([[(MESO + 2, 2, 2, pins[2])]], after, fresh)
        with self.assertRaisesRegex(ValueError, "exhaustion"):
            reserve([[(MESO + 2, 2, 2, fresh[2])]], after, fresh)
        mixed = dict(pins)
        mixed[64] = (64, 3, 23, 41)
        with self.assertRaisesRegex(ValueError, "block generation"):
            reserve([[swaps[0], (MESO + 64, 64, 64, mixed[64])]], opening, mixed)
        # The partial final block can be unchanged and vacant.
        vacant = (*opening[:-1], 0)
        for bad in ({i: pins[i] for i in opening[:-1]},
                    {**pins, 65: (65, 1 << 32, 23, 41)}):
            with self.assertRaises(ValueError):
                step(2, vacant, pending, bad, carry=True)
        self.assertEqual(step(2, vacant, pending, pins, carry=True)[2][65], pins[65])

    def test_full_actor_table_and_last_spawn(self):
        live = ((7, 1), (13, 0))
        with self.assertRaisesRegex(ValueError, "pool full"):
            actors(live, 2, 13, (None,), queued=(7,))
        with self.assertRaisesRegex(ValueError, "contested"):
            actors(live, 2, 13, ((7, 1),), queued=(7,))
        self.assertEqual(actors(live, 3, 13, (None,)), ((*live, (14, 2)), 14))
        with self.assertRaisesRegex(ValueError, "exhaustion"):
            actors(live, 2, U32_MAX - 1, live)
        after, issued = actors(live, 2, U32_MAX - 1, ((7, 1),))
        self.assertEqual(after, ((13, 0), (U32_MAX, 1)))
        with self.assertRaisesRegex(ValueError, "exhaustion"):
            actors(after, 2, issued, ((13, 0),))
        with self.assertRaisesRegex(ValueError, "stale"):
            actors(((13, 0), (14, 1)), 2, 14, ((7, 1),))
        for requests in (((7, 1), (7, 1)), ((7, 0),)):
            with self.assertRaisesRegex(ValueError, "contested"):
                actors(live, 2, 13, requests)

    def test_witness_masks_after_slot_replacement(self):
        # The fixture keeps entity and controller slots equal. ActorId order
        # diverges from both after replacement, even with no vacancies.
        for size, full, other in ((32, 24, 25), (256, 256, 65)):
            before = tuple((i + 1, i) for i in range(size))
            after, issued = actors(before, size, size, (before[0],))
            clear = {other, issued}
            words = [0] * ((size + 63) // 64)
            for actor, slot in after:
                if actor in clear:
                    words[slot // 64] |= 1 << (slot % 64)
            self.assertEqual(words, [1 | (1 << 24)] if size == 32 else [1, 1, 0, 0])

            def witnesses(roster):
                if roster != after:
                    raise ValueError("stale mask")
                return {a for a, s in roster if s < full and words[s // 64] >> (s % 64) & 1}

            expected = {actor for actor, slot in after if actor in clear and slot < full}
            self.assertEqual(witnesses(after), expected)
            self.assertRaises(ValueError, witnesses, before)
            by_rank = {actor for actor, _ in after[:full] if actor in clear}
            if size == 32:
                self.assertEqual((by_rank, expected), ({25}, {33}))
            else:
                self.assertEqual(after[63], (65, 64))

    def test_long_campaign_preflight(self):
        per_year = 365 * 86400 * 60 // 15
        for demand in (40 * per_year, 4 * 10 * per_year):
            self.assertEqual(demand, 5_045_760_000)
            with self.assertRaisesRegex(ValueError, "exhaustion"):
                advance(0, demand)

    def test_army_and_refugee_leases(self):
        armies = tuple((MESO + i * 4, 4, i + 1, 3, 5) for i in range(32))
        refugee = (MESO + 128, 3, 100, 8, 9)

        def muster(rows, lease):
            backing = Backing(3, rows, rows + (lease,), bulk=((*lease[:2], None, lease),))
            return seal(live((), {}, rows, gameplay=2), backing)

        saved = muster(armies[:-1], refugee).image
        self.assertEqual(len(saved), CONTROL.size + 512 + 512)
        self.assertEqual(CONTROL.unpack_from(saved), (0, 32, 3, U32_MAX >> 1, U32_MAX))
        with self.assertRaisesRegex(ValueError, "slice capacity"):
            muster(armies, refugee)
        with self.assertRaisesRegex(ValueError, "overlap"):
            muster(armies[:1], (MESO + 2, 4, 100, 8, 9))
        for first, count in ((MESO - 1, 1), (MESO, 0), (MESO + 32767, 2), (POISON - 1, 2)):
            with self.assertRaisesRegex(ValueError, "range"):
                muster(armies[:1], (first, count, 100, 8, 9))

    def split(self, unchanged=0):
        army = (MESO, 4, 7, 2**32 + 8, 2**32 + 9)
        left = (MESO, 1, 7, 10, army[4])
        right = (MESO + 2, 2, 7, 11, army[4])
        others = tuple((MESO + 4 + i, 1, 100 + i, 1, 2) for i in range(unchanged))
        fill = (MESO + 1, 0, 1, self.pins[1], army, None)
        backing = Backing(44, (army,) + others, (right, left) + others, (fill,))
        return live((0, 2), {i: self.pins[i] for i in (1, 2)}, backing.opening, gameplay=43), backing

    def test_seal_restore_and_install_use_the_independent_gameplay_clock(self):
        world, plan = self.split()
        sealed = seal(world, plan)
        for wrong in (42, 44, U64_MAX):
            with self.assertRaisesRegex(ValueError, "target"):
                seal(replace(world, gameplay=wrong), plan)
            # Even a mutually consistent queue, backing and install argument
            # cannot override a mismatched saved gameplay cut.
            for install in (None, 44):
                with self.assertRaisesRegex(ValueError, "target"):
                    restore(replace(sealed, gameplay=wrong), plan, install_at=install)
        last = replace(plan, target=U64_MAX)
        paused = seal(replace(world, gameplay=U64_MAX - 1), last)
        self.assertEqual(restore(paused, last).gameplay, U64_MAX - 1)
        installed = restore(paused, last, install_at=U64_MAX)
        self.assertEqual(installed.gameplay, U64_MAX)
        with self.assertRaisesRegex(ValueError, "target"):
            seal(installed, Backing(0, last.projected, last.projected))

    def test_pinned_split_pause_restore_demotion_and_reverse(self):
        world, b = self.split()
        paused = seal(world, b)
        self.assertEqual(CONTROL.size, 128)
        self.assertEqual(CONTROL.unpack_from(paused.image), (1, 3, 44, 2, 5))
        self.assertEqual(paused.image[96:104], bytes.fromhex("02000000 05000000"))
        self.assertEqual(len(paused.image), 128 + 3 * (16 + 16) + 12 + 32)
        self.assertEqual(seal(world, replace(b, projected=b.projected[::-1])), paused)
        saved = replace(paused, image=bytes(bytearray(paused.image)))
        for _ in range(19):
            saved = restore(saved, b)
        self.assertEqual(saved, paused)
        self.assertEqual(saved.residents, (0, 2))
        with self.assertRaisesRegex(ValueError, "cut"):
            restore(saved, b, install_at=45)
        promoted = restore(saved, b, install_at=44)
        self.assertEqual(promoted.residents, (MESO + 1, 2))
        self.assertEqual(CONTROL.unpack_from(promoted.image), (0, 2, 0, 3, 3))
        self.assertEqual(promoted.revisions[2][1], 3)
        with self.assertRaises(ValueError):
            restore(promoted, b, install_at=44)
        merged = (MESO, 4, 7, 12, b.opening[0][4])
        drain = (0, MESO + 1, 1, promoted.revisions[1], None, merged)
        back = Backing(45, b.projected, (merged,), (drain,))
        demoting = seal(promoted, back)
        demoted = restore(demoting, back, install_at=45)
        self.assertEqual(demoted.residents, world.residents)
        self.assertEqual(CONTROL.unpack_from(demoted.image), (0, 1, 0, 1, 1))
        self.assertEqual(reverse(demoted, demoting, back), demoting)
        self.assertEqual(reverse(promoted, saved, b), paused)
        with self.assertRaisesRegex(ValueError, "edge"):
            reverse(demoted, saved, b)

    def test_unchanged_rows_shared_pinned_predecessor_counts_until_install(self):
        world, b = self.split(29)
        full = seal(world, b)
        self.assertEqual(CONTROL.unpack_from(full.image), (1, 32, 44, U32_MAX ^ 5, U32_MAX ^ 2))
        self.assertEqual(CONTROL.unpack_from(restore(full, b, install_at=44).image)[1], 31)
        world, b = self.split(30)
        with self.assertRaisesRegex(ValueError, "slice capacity"):
            seal(world, b)
        self.assertEqual(world.residents, (0, 2))
        self.assertEqual(CONTROL.unpack_from(world.image)[1], 31)

    def test_calendar_jump_cannot_install_or_refill_a_sealed_plan(self):
        world, plan = self.split(29)
        fill, = plan.micro
        held = HeldPlan(seal(world, plan), 43, 1)
        arrivals = [(1, "lease", plan.opening[0]), (2, "booking", fill),
                    (3, "resident", 2), (4, "lease", plan.opening[0])]
        whole = held.jump(plan, 4, arrivals)
        half = held.jump(plan, 2, arrivals)
        resumed = replace(half, world=restore(half.world, plan))
        self.assertEqual(resumed.jump(plan, 4, arrivals), whole)
        self.assertEqual(whole, HeldPlan(held.world, 43, 0, 4))
        self.assertEqual(CONTROL.unpack_from(whole.world.image)[1:3], (32, 44))
        for event, message in ((("resident", fill[0]), "uninstalled resident"),
                               (("lease", plan.projected[0]), "uninstalled range"),
                               (("booking", fill), "unfunded opening")):
            with self.assertRaisesRegex(ValueError, message):
                resumed.jump(plan, 3, [(3, *event)])
        with self.assertRaisesRegex(ValueError, "unfunded opening"):
            held.jump(plan, 1, [(1, "booking", (MESO + 7, *fill[1:]))])
        for game in (42, 44, U64_MAX):
            with self.assertRaisesRegex(ValueError, "calendar cut"):
                replace(held, gameplay=game).jump(plan, 4, arrivals)
        with self.assertRaisesRegex(ValueError, "calendar cut"):
            held.jump(plan, 1.5, arrivals)
        # Reverting a pin later cannot make the intermediate crossing lawful.
        original = world.revisions[1]
        changed = (*original[:2], original[2] + 2**32, original[3])
        with self.assertRaisesRegex(ValueError, "revision"):
            held.jump(plan, 4, [(1, "revision", (1, changed)), (3, "revision", (1, original))])
        self.assertEqual(held, HeldPlan(seal(world, plan), 43, 1))
        installed = restore(whole.world, plan, install_at=44)
        self.assertEqual(installed.residents, (fill[0], 2))
        self.assertEqual(CONTROL.unpack_from(installed.image)[1:3], (31, 0))

    def test_reject_double_ownership_holes_and_unbacked_changes(self):
        world, b = self.split()
        right, left = b.projected
        fill, = b.micro
        for bad in (replace(b, projected=b.opening),  # Old range still owns incoming ID.
                    replace(b, projected=(left,)),  # Unpaid loss of the right fragment.
                    replace(b, projected=(left, right, right)),
                    replace(b, projected=(left, (MESO + 2, 2, 9, 11, right[4]))),
                    replace(b, micro=()),
                    replace(b, micro=(fill, fill)),
                    replace(b, micro=((*fill[:4], None, None),)),
                    replace(b, micro=((*fill[:4], left, None),)),
                    replace(b, micro=((*fill[:5], left),)),
                    replace(b, micro=(), projected=((MESO, 2, *left[2:]), right))):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                seal(world, bad)
        for residents in ((MESO + 1, 2), (2, 2), (0, POISON)):
            with self.assertRaises(ValueError):
                live(residents, world.revisions, b.opening, gameplay=world.gameplay)

    def test_stale_full_width_pins_and_torn_cut_publish_nothing(self):
        world, b = self.split()
        sealed = seal(world, b)
        installed = restore(sealed, b, install_at=b.target)
        # The queue and its pins remain byte-for-byte valid. Slot 2 survives.
        for bad in ({1: self.pins[1]}, {**world.revisions, 3: self.pins[3]},
                    {1: self.pins[1], 3: self.pins[2]},
                    {1: self.pins[1], 2: (2, 1, 23, 41)}):
            damaged = replace(sealed, revisions=bad)
            with self.assertRaises(ValueError):
                seal(replace(world, revisions=bad), b)
            for at in (None, b.target):
                with self.assertRaises(ValueError):
                    restore(damaged, b, install_at=at)
            with self.assertRaises(ValueError):
                reverse(installed, damaged, b)
        army, = b.opening
        fill, = b.micro
        stale = (*army[:3], 8, army[4])  # Same low word.
        expired = tuple((*r[:4], 9) for r in b.opening + b.projected)
        for bad in (replace(b, opening=(stale,), micro=((*fill[:4], stale, None),)),
                    replace(b, opening=expired[:1], projected=expired[1:],
                            micro=((*fill[:4], expired[0], None),)),
                    replace(b, micro=((*fill[:4], stale, None),))):
            with self.assertRaises(ValueError):
                restore(sealed, bad, install_at=44)
        for offset in (68, 70, 72, 96, 100, 103, 128 + 8, 128 + 48, 128 + 60, -1):
            data = bytearray(sealed.image)
            data[offset] ^= 0x80
            with self.assertRaisesRegex(ValueError, "sealed backing"):
                restore(replace(sealed, image=bytes(data)), b)
        self.assertEqual(sealed, seal(world, b))
        self.assertEqual(sealed.revisions[1][1], 2)

    def test_mixed_bulk_and_micro_require_exact_keyed_coverage(self):
        world, b = self.split()
        army, = b.opening
        right, left = b.projected
        displaced = (*right[:2], 100, 17, 18)
        move = (MESO + 2, 2, army, displaced)
        mixed = replace(b, projected=(displaced, left), bulk=(move,))
        closing = restore(seal(world, mixed), mixed, install_at=44)
        self.assertEqual(closing.residents, (MESO + 1, 2))
        for bulk in ((move, move), ((MESO + 2, 1, army, displaced),),
                     ((MESO + 1, 3, army, displaced),), ((MESO + 2, 2, right, displaced),)):
            with self.assertRaises(ValueError):
                seal(world, replace(mixed, bulk=bulk))
        # Equal bytes for the lease alone cannot coalesce different pins.
        renewed = (*army[:3], 42, army[4])
        renewal = Backing(44, (army,), (renewed,), bulk=((MESO, 4, army, renewed),))
        self.assertEqual(CONTROL.unpack_from(seal(world, renewal).image), (0, 2, 44, 2, 1))
        with self.assertRaisesRegex(ValueError, "partial renewal"):
            seal(world, replace(renewal, bulk=((MESO, 1, army, renewed),)))

    def test_swap_cannot_retarget_slot_pins_or_exchange_bulk_owners(self):
        world, b = self.split()
        army, = b.opening
        returnee = (MESO + 8, 1, 100, 23, 29)
        world = replace(world, residents=(returnee[0], 2))
        swap = (MESO + 1, returnee[0], 1, world.revisions[1], army, returnee)
        b = replace(b, projected=(*b.projected, returnee), micro=(swap,))
        saved = seal(world, b)
        self.assertEqual(restore(saved, b, install_at=44).residents, (MESO + 1, 2))
        for src, dst in ((returnee, army), (army, None), (None, returnee)):
            with self.assertRaisesRegex(ValueError, "transfer binding"):
                seal(world, replace(b, micro=((*swap[:4], src, dst),)))
        # Two individually valid requests differ only in the incoming ID.
        other = (MESO + 9, *swap[1:4], None, returnee)
        changed = replace(b, projected=(army, returnee), micro=(other,))
        saved = seal(world, changed)
        retargeted = replace(changed, micro=((MESO + 10, *other[1:]),))
        self.assertNotEqual(seal(world, retargeted), saved)
        with self.assertRaisesRegex(ValueError, "sealed backing"):
            restore(saved, retargeted, install_at=44)

    def test_sieve_wrap_tail_revisit_and_exhaustion(self):
        for size, words in ((25_000, 391), (100_000, 1563)):
            # A set padding bit must never be chosen, even on a full miss.
            self.assertEqual(sieve(size, 0, 1 << size, 0, 4000), (None, 0, 0, words, 0))
            self.assertEqual(sieve(size, 7, 0, 0, 4000)[3], words + 1)
            last = 1 << (size - 1)
            self.assertEqual(sieve(size, 0, last, last, 2 * words),
                             (size - 1, 0, 0, 2 * words, 1))
            self.assertEqual(sieve(size, 0, last, last, 2 * words - 1),
                             (None, 0, last, 2 * words - 1, 1))
            self.assertEqual(sieve(size, size - 1, last | 1, last, 2), (0, 1, 0, 2, 1))

    def test_sieve_matches_scalar_clock(self):
        for size in (1, 63, 64, 65, 129):
            for hand in range(size):
                for eligible in (1, (1 << size) - 1, 9 << (size // 2)):
                    visits = (1 << size) - 2
                    for i in range(2 * size):
                        victim = (hand + i) % size
                        bit = 1 << victim
                        if eligible & bit:
                            if not visits & bit:
                                break
                            visits ^= bit
                    self.assertEqual(sieve(size, hand, eligible, (1 << size) - 2, 20)[:3],
                                     (victim, (victim + 1) % size, visits))

    def test_storage_and_short_path_estimates(self):
        self.assertEqual(128 + 512 * 24 + 512 * 2 + 2048 + 32 * (SLICE.size + OP.size), 16384)
        pins = 32 * (PINS.size + RANGE_PINS.size)
        self.assertEqual(pins, 1536)
        for pool, shadow, remaining, staging in ((57344, 8192, 31232, 38912),
                                                 (97280, 32768, 46592, 78848)):
            self.assertEqual(pool - pins - shadow - 16384, remaining)
            self.assertEqual(pool - pins - 12800 - 4096, staging)
        # Integer tenths of nanoseconds for the idealized word scan.
        for size, ns10, short_ns in ((25000, 3128, 180), (100000, 12504, 110)):
            self.assertEqual(sieve(size, 0, 0, 0, 2000)[3] * 8, ns10)
            self.assertGreater(ns10, 10 * short_ns)
        for block, victim, total, cap in ((320, 110, 13760, 10000), (570, 180, 24000, 12000)):
            self.assertEqual(32 * (block + victim), total)
            self.assertGreater(total, cap)


if __name__ == "__main__":
    unittest.main()
