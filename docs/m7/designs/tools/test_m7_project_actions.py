"""D35/D40 project presses. Synthetic signed routes, one primary under test."""
from collections import ChainMap
from dataclasses import dataclass, field, replace
from pathlib import Path
from struct import Struct, pack
import sys
import unittest

if __package__:
    from . import test_m7_authority as so6, test_m7_cinema as cinema
    from . import test_m7_coop_actions as rpc
    from .test_m7_handoff import Control, Reader, batch, commands, group_start, require
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_authority as so6, test_m7_cinema as cinema
    import test_m7_coop_actions as rpc
    from test_m7_handoff import Control, Reader, batch, commands, group_start, require


# Fixture ordinals are assigned by the project, independent of local map IDs.
KEY = 7
WHISTLE = bytes((KEY, 0))
PROJECT = 0x152
SOLO = 0x150
SIM = 0x0A008000
LISTENERS = (("bird", 4), ("scout", 1))
GRANTS = {listener: SIM for listener in LISTENERS}
EMPTY = rpc.EMPTY
CURRENT = object()
DEFERRED = Struct("<HHIQQQ")
# Synthetic kinds, producer base and rally bit. Only action_pressed bit 202 is assigned.
KINDS = {"whistle": (1, 202), "rally": (2, 203)}


def reserve_callbacks(per_slot, other):
    """Profile admission. Mutually exclusive routes share a slot's worst fan-out."""
    def count(value):
        require(type(value) is int and 0 <= value <= 14, "deferred callback capacity")
        return value

    total = count(other)
    for routes in per_slot:
        total = count(total + max(map(count, routes), default=0))
    return total


def unsigned(value, bits=64):
    return type(value) is int and 0 <= value < 1 << bits


def primary(owner):
    return (type(owner) is tuple and len(owner) == 3 and unsigned(owner[0])
            and unsigned(owner[1], 32) and owner[1] != 0 and unsigned(owner[2], 32))


def declaration(listener):
    return (type(listener) is tuple and len(listener) == 2 and type(listener[0]) is str
            and bool(listener[0]) and unsigned(listener[1]))


def declarations(listeners):
    return type(listeners) is tuple and all(map(declaration, listeners))


@dataclass(frozen=True)
class Registry:
    slot: int = 0
    first: int = 0  # t, before the neutral prefix
    base: int = 0
    project_opt_in: bool = False
    c0: int = 0
    run: int = rpc.RUN
    epoch: int = rpc.EPOCH
    owner: tuple = rpc.OWNER
    listeners: tuple = LISTENERS
    authority: int = 1

    def __post_init__(self):
        require(unsigned(self.slot) and self.slot in (0, rpc.SLOT)
                and type(self.project_opt_in) is bool and unsigned(self.authority)
                and unsigned(self.run) and unsigned(self.epoch) and unsigned(self.base, 32)
                and unsigned(self.first) and unsigned(self.c0) and self.first <= self.c0,
                "registry binding")
        require(primary(self.owner), "primary owner")
        require(declarations(self.listeners), "listener declarations")
        require(len(set(self.listeners)) == len(self.listeners), "duplicate declaration")
        enabled = self.listeners if self.slot == 0 or self.project_opt_in else self.listeners[:1]
        reserve_callbacks(((len(enabled),),), 0)

    def sequence(self, control):
        require(type(control) is int and self.c0 <= control < 2**64 - 1, "control")
        if self.slot == 0:  # solo fixture
            return 0
        # Recheck a complete group even on replay or a restored early row.
        end = self.c0 + ((control - self.c0) | 3)
        require(end < 2**64 - 1 and self.base + (end - self.first) < 2**32, "row sequence")
        return self.base + (control - self.first)

    def resolve(self, tag, payload):
        require(type(tag) is int and type(payload) is bytes, "command binding")
        if tag == rpc.CANONICAL and self.slot == rpc.SLOT:
            require(len(payload) == 2 and payload[0] == 0 and payload[1] < len(rpc.VARIANTS),
                    "rally pair")
            return ("rally", rpc.VARIANTS[payload[1]]), self.listeners[:1]
        require(payload == WHISTLE and ((self.slot == 0 and tag == SOLO)
                or (self.slot == rpc.SLOT and self.project_opt_in and tag == PROJECT)),
                "unsigned project route")
        return ("whistle",), self.listeners

    def record(self, control, command):
        tag, payload = command
        self.resolve(tag, payload)
        seq = self.sequence(control)
        return rpc.PENDING.pack(self.run, self.epoch, control, *self.owner, seq, tag, *payload)

    def admit(self, control, command, log):
        return self._admit(control, command, rpc._retry_index(log))

    def _admit(self, control, command, log):
        record = self.record(control, command)
        # Both routes use rally's H14 identity. The solo sequence field stays
        # zero in the recording even after 2^32 distinct local input indices.
        index = self.sequence(control) if self.slot else control
        identity = self.run, self.epoch, self.slot, "StageScript", "coop", index
        row = control, commands((command,))[4:]
        if identity in log:
            old = log[identity]
            require(type(old) is tuple and len(old) == 2 and type(old[0]) is int
                    and type(old[1]) is bytes and old == row, "conflicting retry")
            return None
        log[identity] = row
        return record

    def check_successor(self, successor):
        require(type(successor) is Registry and successor.run == self.run
                and successor.epoch > self.epoch and successor.first == successor.c0,
                "reset predecessor")
        group_start(successor.first, self.c0)

    def eligible(self, source, event):
        return (source.owner == self.owner and source.slot == self.slot
                and source.authority == self.authority
                and (event[0] != "whistle" or self.slot == 0 or self.project_opt_in))


LOCAL = Registry()
PEER = Registry(slot=rpc.SLOT, base=rpc.BASE, project_opt_in=True, c0=rpc.LEAD)
PRESS = pack("<BH", 52, 2) + WHISTLE
RALLY = rpc.group().reliable[-5:]
extension = rpc.extension


def solo(data, log):
    """Replay a neutral-motion solo batch carrying one project press."""
    require(type(data) is bytes, "solo batch")
    reader = Reader(data)
    control = reader.word(8)
    require(reader.word(4) == 0, "unexpected boundary")
    reader.word(8)  # opening gameplay tick
    require(reader.word(1) < 20 and reader.word(1) == 1 and reader.word(4) == 0,
            "solo clock, presence or sequence")
    require(reader.word(1) == 0, "unexpected motion")
    command, = reader.records(SOLO)
    reader.end()
    return LOCAL.admit(control, command, log)


def receive(wire, log, *, sender=rpc.SLOT, registry=PEER, number=rpc.GROUP,
            channel=(rpc.RUN, rpc.EPOCH)):
    """One expected live group. Only script commands are signed for these lists."""
    require(type(registry) is Registry and type(sender) is int and sender == registry.slot == rpc.SLOT
            and type(channel) is tuple and len(channel) == 2 and all(map(unsigned, channel))
            and channel == (registry.run, registry.epoch) and unsigned(number, 32),
            "sender or stale channel")
    first = registry.c0 + 4 * number
    registry.sequence(first + 3)  # refuse a partial final group
    # At most four new rows. Probe older identities without cloning the history.
    log = rpc._retry_index(log)
    delta = {}
    staged = ChainMap(delta, log)
    records = []
    for i, compact, payload in rpc.decode(wire, number):
        tag = {rpc.TAG: rpc.CANONICAL, rpc.PROJECT_TAG: PROJECT}.get(compact)
        require(tag is not None, "unknown command")
        records.append(registry._admit(first + i, (tag, payload), staged))
    log.update(delta)  # no partial publication before ACK
    return tuple(records)


@dataclass(frozen=True)
class _Continuity:
    """Earliest surviving ordinal for each route in one verified chain."""
    history: tuple
    current: Registry
    rally: int = 0
    whistle: int = 0

    @classmethod
    def verify(cls, history, current, prefix=None):
        require(type(history) is tuple, "registry history")
        # On live reset the caller has just appended prefix.current. Imported
        # chains pay for checking every cut, including revocation then regrant.
        start = rally = whistle = 0
        if prefix is not None:
            start = len(prefix.history)
            rally, whistle = prefix.rally, prefix.whistle
        for i in range(start, len(history)):
            prior = history[i]
            successor = history[i+1] if i+1 < len(history) else current
            require(type(prior) is Registry, "source registry")
            prior.check_successor(successor)
            if not successor.eligible(prior, ("rally",)):
                rally = i+1
            if not successor.eligible(prior, ("whistle",)):
                whistle = i+1
        return cls(history, current, rally, whistle)


@dataclass(frozen=True)
class Order:
    """Independent pinned capture. One occurrence can owe multiple callbacks."""
    source: Registry
    record: bytes
    reference: bytes
    listeners: tuple
    index: int  # Private ordinal in the certified chain, never a wire field.

    @staticmethod
    def deferred(event, slot, control, gameplay):
        kind, bit = KINDS[event[0]]
        # One attempt per slot per control, so producer sequence zero is unique.
        return DEFERRED.pack(0x8000 | kind, bit, 40 + slot, control, gameplay, 0)


@dataclass(frozen=True)
class State:
    control: int = rpc.CONTROL
    registry: Registry = PEER
    timeline: cinema.Run = cinema.Run(held=0)
    pending: bytes = EMPTY
    calls: tuple = ()
    outcomes: tuple = ()
    history: tuple = ()
    cancellations: tuple = ()  # Boundary settlements, independent of a control receipt.

    order: Order = None  # Original capture kept separately from the roster bytes.
    _cuts: _Continuity = field(default=None, repr=False, compare=False)

    def __post_init__(self):
        require(type(self.registry) is Registry and unsigned(self.control) and self.registry.first <= self.control
                and unsigned(self.timeline.clock.steps), "active registry or clock")
        if (type(self._cuts) is not _Continuity or self._cuts.history is not self.history
                or self._cuts.current is not self.registry):
            object.__setattr__(self, "_cuts", _Continuity.verify(self.history, self.registry))

    def restore(self, pending, references, reservations):
        """Join saved sections to this checkpoint's verified capture ledger."""
        require(type(pending) is bytes and type(references) is tuple
                and declarations(reservations), "saved sections")
        if self.order is None:
            require(pending == EMPTY and not references and not reservations, "orphan order")
        else:
            self.source(pending)
            require(len(references) == 1 and type(references[0]) is bytes
                    and references[0] == self.order.reference and reservations == self.order.listeners,
                    "deferred references or reservations")
        return replace(self, pending=pending)

    def source(self, record, *, fresh=False):
        require(type(fresh) is bool and type(record) is bytes and len(record) == rpc.PENDING.size,
                "pending record")
        run, epoch, c, generation, actor, birth, sequence, tag, key, variant = rpc.PENDING.unpack(record)
        require(c == self.control if fresh else c < self.control, "saved time")
        registry = self.registry
        if not fresh:
            order = self.order
            stop = len(self.history)
            require(type(order) is Order and type(order.index) is int and 0 <= order.index <= stop,
                    "missing source registry")
            if order.index < stop:
                registry = self.history[order.index]
                successor = self.history[order.index+1] if order.index+1 < stop else self.registry
                require(c < successor.first, "stale epoch")
        require((registry.run, registry.epoch) == (run, epoch), "source epoch")
        require(registry.owner == (generation, actor, birth) and sequence == registry.sequence(c),
                "saved binding")
        event, listeners = registry.resolve(tag, bytes((key, variant)))
        if not fresh:
            earliest = self._cuts.whistle if event[0] == "whistle" else self._cuts.rally
            require(order.index >= earliest, "cancelled order")
            reference = Order.deferred(event, registry.slot, c, self.timeline.clock.steps)
            require((order.source is registry or type(order.source) is Registry and order.source == registry)
                    and type(order.record) is bytes and order.record == record
                    and type(order.reference) is bytes and order.reference == reference
                    and (order.listeners is listeners
                         or declarations(order.listeners) and order.listeners == listeners),
                    "crossed pending order")
        return registry, (event, listeners)

    @property
    def reserved(self):
        """Per-listener obligations charged to the pinned pending record."""
        binding = self.pending_binding()
        return binding[1][1] if binding else ()

    def pending_binding(self):
        require(type(self.pending) is bytes and (self.pending == EMPTY) == (self.order is None),
                "missing pending order")
        return self.source(self.pending) if self.order is not None else None

    def reset(self, successor, *, rollover=False):
        """Certified roster reset or pure sequence rollover before any successor row."""
        require(type(successor) is Registry and successor.first == self.control
                and type(rollover) is bool, "reset predecessor")
        binding = self.pending_binding()
        history = self.history + (self.registry,)
        cuts = _Continuity.verify(history, successor, self._cuts)
        timeline = self.timeline
        if rollover:
            require(successor == replace(self.registry, epoch=successor.epoch, base=successor.base,
                                         first=self.control, c0=self.control), "changed rollover")
        else:
            # H13 resets the shared rate on a roster cut. Preserve the phase.
            timeline = timeline._replace(clock=timeline.clock._replace(rate=20))
        state = replace(self, registry=successor, history=history, _cuts=cuts, timeline=timeline)
        if binding:
            source, (event, _) = binding
            if not successor.eligible(source, event):
                # Release the old obligation even when the run stops at this cut.
                settlement = (successor.epoch, self.control, self.pending)
                state = replace(state, pending=EMPTY, order=None,
                                cancellations=self.cancellations + (settlement,))
        return state

    def replay(self, data, successor=None):
        """Neutral co-op batch with slot 0 and the signed script sender."""
        require(type(data) is bytes, "co-op batch")
        reader = Reader(data)
        require(reader.word(8) == self.control, "control index")
        before = reader.records(1)
        state = self
        if successor is not None:
            require(type(successor) is Registry and before == ((1, pack("<Q", successor.epoch)),),
                    "reset record")
            state = self.reset(successor)
        else:
            require(not before, "unexpected reset")
        clock = state.timeline.clock
        require((reader.word(8), reader.word(1)) == (clock.steps, clock.phase), "opening clock")
        # Slot 0 uses base zero, slot 2 uses its authenticated base.
        require(reader.word(1) == 5 and reader.word(4) == state.control - state.registry.first
                and reader.word(4) == state.registry.sequence(state.control), "sources")
        require(reader.word(1) == 0, "unexpected motion")
        items = reader.records(PROJECT, rpc.CANONICAL)
        reader.end()
        require(len(items) <= 1, "duplicate script source")
        return state.step(state.registry.record(state.control, items[0]) if items else None)

    def step(self, entry=None, *, agreed=True, owner=CURRENT, allowed=True,
             grants=GRANTS, rate=None):
        require(type(agreed) is bool and type(allowed) is bool and self.control < 2**64 - 1,
                "delivery flags or control")
        require(owner is CURRENT or owner is None or primary(owner), "current owner")
        if not agreed and (entry is not None or self.pending != EMPTY
                           or rate is not None or self.timeline.rate != 20):
            raise BlockingIOError("complete prefix required")
        order = self.order
        pending, calls, outcomes = self.pending, self.calls, self.outcomes
        binding = self.pending_binding()
        # Reserve against the opening slot, even if this carry will free it.
        if entry is not None:
            fresh = self.source(entry, fresh=True)
            if pending != EMPTY:
                outcomes += ((self.control, "busy"),)
            else:
                pending = entry
                binding = fresh
                source, (event, listeners) = fresh
                ref = Order.deferred(event, source.slot, self.control, self.timeline.clock.steps)
                order = Order(source, entry, ref, listeners, len(self.history))
        timeline = self.timeline.apply(cinema.Control(rate_change=rate))
        held = self.timeline.real or self.timeline.held  # includes closing row
        carry = timeline.clock.steps > self.timeline.clock.steps
        if pending != EMPTY:
            source, (event, signed) = binding
            valid = (not held and allowed and self.registry.eligible(source, event)
                     and (owner is CURRENT or owner == source.owner))
            if not valid or carry:
                require(type(grants) is dict and all(declaration(key) and unsigned(mask, 32)
                                                      for key, mask in grants.items()),
                        "listener grant")
                current = self.registry.listeners
                if event[0] == "rally":
                    current = current[:1]
                targets = [who for who in signed if valid and who in current
                           and grants.get(who, 0) & SIM == SIM]
                calls += tuple((who, source.slot, *event) for who in targets)
                outcomes += ((self.control, "delivered" if targets else "cancelled"),)
                pending, order = EMPTY, None
        return replace(self, control=self.control + 1, timeline=timeline,
                       pending=pending, order=order, calls=calls, outcomes=outcomes)


class ProjectActions(unittest.TestCase):
    def test_solo_full_control_identity_and_canonical_replay(self):
        log = {}
        for c in (41, 2**32 + 41):
            row = Control(c, ((0, 0),), commands=((SOLO, WHISTLE),))
            data = batch(row)
            self.assertEqual(data[21:], bytes.fromhex("01 00000000 00 08000000 5001 02000000 0700"))
            entry = solo(data, log)
            self.assertIsNone(solo(data, log))
            self.assertEqual(rpc.PENDING.unpack(entry), (17, 6, c, 70, 81, 12, 0, SOLO, KEY, 0))
            state = State(c, LOCAL).step(entry).step()
            self.assertEqual(state.calls, tuple((who, 0, "whistle") for who in LISTENERS))
            self.assertEqual(state.outcomes, ((c, "delivered"),))
        self.assertEqual(len(log), 2)
        for sources in ((), ((1, 0),), ((0, 1),), ((0, 0), (2, 0))):
            self.assertRaises(ValueError, solo, batch(replace(row, sources=sources)), {})
        for command in ((rpc.CANONICAL, b"\0\0"), (PROJECT, WHISTLE), (SOLO, b"\x07\x01")):
            self.assertRaises(ValueError, LOCAL.admit, 42, command, log)
        self.assertRaises(ValueError, receive, extension(PRESS), {}, registry=LOCAL, sender=0)

    def test_shared_identity_wire_and_credit(self):
        wire = extension(PRESS)
        full = extension(PRESS, RALLY, PRESS, RALLY, mask=15)
        self.assertEqual((len(wire.reliable), len(full.reliable)), (15, 36))
        self.assertEqual([rpc.PENDING.unpack(row)[2] for row in receive(full, {})], [41, 42, 43, 44])
        log = {}
        entry, = receive(wire, log)
        self.assertEqual(len(entry), 48)
        self.assertEqual(next(iter(log.values())), (41, bytes.fromhex("5201 02000000 0700")))
        self.assertEqual(receive(wire, log), (None,))
        with self.assertRaisesRegex(ValueError, "conflict"):
            rpc.receive(rpc.group(), log)
        log.clear()
        rpc.receive(rpc.group(), log)
        with self.assertRaisesRegex(ValueError, "conflict"):
            receive(wire, log)
        shifted = replace(PEER, first=2**32 + 23, c0=2**32 + 40)
        last, = receive(extension(PRESS, mask=8), {}, registry=shifted)
        self.assertEqual(rpc.PENDING.unpack(last), (17, 6, shifted.first + 44, 70, 81, 12,
                                                    344, PROJECT, KEY, 0))

    def test_group_work_scales_with_new_rows_and_rolls_back_on_late_conflict(self):
        class History(dict):
            def copy(self):
                raise AssertionError("copied historical input")

            def items(self):
                raise AssertionError("rescanned historical input")

            def __iter__(self):
                raise AssertionError("iterated historical input")

            def update(self, delta):
                self.writes = len(delta)
                super().update(delta)

        rows = {(rpc.RUN, rpc.EPOCH-1, rpc.SLOT, "StageScript", "coop", rpc.BASE+i):
                (i, commands(((PROJECT, WHISTLE),))[4:]) for i in range(4096)}
        log = rpc.RetryLog(rows)
        # Instrument the private index after the single restore pass.
        data = log._rows = History(log._rows)
        full = extension(PRESS, PRESS, PRESS, RALLY, mask=15)
        receive(extension(RALLY, mask=8), log)
        self.assertEqual(data.writes, 1)
        with self.assertRaisesRegex(ValueError, "conflict"):
            receive(extension(PRESS, PRESS, PRESS, PRESS, mask=15), log)
        self.assertEqual(len(data), 4097)
        self.assertIsNone(receive(full, log)[-1])
        self.assertEqual((data.writes, len(data)), (3, 4100))
        self.assertEqual(receive(full, log), (None,) * 4)
        self.assertEqual(data.writes, 0)

    def test_restored_retry_keys_shared_with_rally_and_solo(self):
        wire = extension(PRESS, RALLY, mask=9)
        raw = {}
        receive(wire, raw)
        key, row = tuple(raw.items())[-1]
        for i in (0, 1, 2, 5):
            alias = key[:i] + (float(key[i]),) + key[i+1:]
            old = {alias: row}
            self.assertRaises(ValueError, receive, wire, old)
            self.assertEqual(len(old), 1)  # first press remains unpublished
            self.assertRaises(ValueError, rpc.RetryLog, old)
        shared = rpc.RetryLog({})
        rpc.receive(rpc.group(), shared)
        self.assertEqual(receive(extension(RALLY), shared), (None,))
        self.assertRaisesRegex(ValueError, "conflict", receive, extension(PRESS), shared)
        command = SOLO, WHISTLE
        local = {}
        LOCAL.admit(0, command, local)
        (key, row), = local.items()
        self.assertRaises(ValueError, LOCAL.admit, 0, command, {key[:-1]+(False,): row})

    def test_pre_ack_refusals_are_atomic(self):
        log = {}
        for bad in (PRESS[:-1], PRESS+b"x", PRESS+RALLY, RALLY+PRESS, PRESS+PRESS,
                    PRESS[:3]+b"\0\0", PRESS[:-1]+b"\1", b"\xff"+PRESS[1:],
                    PRESS[:1]+b"\1"+PRESS[2:]):
            self.assertRaises(ValueError, receive, extension(RALLY, bad, mask=3), log)
            self.assertFalse(log)
        for kwargs in (dict(sender=0), dict(sender=1), dict(sender=None),
                       dict(registry=replace(PEER, project_opt_in=False)),
                       dict(registry=replace(PEER, base=2**32-44))):
            self.assertRaises(ValueError, receive, extension(PRESS), log, **kwargs)
            self.assertFalse(log)
        last = 2**64 - 1
        self.assertRaises(ValueError, LOCAL.record, last, (SOLO, WHISTLE))
        end = replace(PEER, first=last-4, c0=last-4, base=2**32-4)
        final, = receive(extension(PRESS, mask=8, number=0), {}, registry=end, number=0)
        self.assertEqual(rpc.PENDING.unpack(final)[2], last-1)
        overflow = replace(end, first=last-3, c0=last-3)
        self.assertRaises(ValueError, receive, extension(PRESS, number=0), log,
                          registry=overflow, number=0)
        self.assertFalse(log)

    def test_identity_is_exact_before_ack_and_dispatch(self):
        class Alias(int):
            pass

        wire = extension(PRESS)
        log = {}
        for changes in (dict(sender=2.0), dict(sender=Alias(2)), dict(channel=(17., 6)),
                        dict(channel=(17, 6.)), dict(channel=[17, 6]), dict(number=6.0),
                        dict(registry=object())):
            self.assertRaises(ValueError, receive, wire, log, **changes)
            self.assertFalse(log)
        for changes in (dict(slot=2.0), dict(authority=True), dict(run=17.), dict(epoch=6.),
                        dict(project_opt_in=1), dict(first=False), dict(base=2**32),
                        dict(owner=list(rpc.OWNER)), dict(owner=(70, 81., 12)),
                        dict(owner=(70, 81, 2**32)), dict(listeners=list(LISTENERS)),
                        dict(listeners=(["bird", 4],)), dict(listeners=(("scout", True),))):
            self.assertRaises(ValueError, replace, PEER, **changes)
        entry, = receive(wire, log)
        key, (control, blob) = next(iter(log.items()))
        for old in ((float(control), blob), (control, bytearray(blob))):
            self.assertRaises(ValueError, receive, wire, {key: old})
        for changes in (dict(owner=(70., 81, 12)), dict(owner=(70, 81, Alias(12))),
                        dict(agreed=1), dict(allowed=1), dict(grants={("scout", True): SIM}),
                        dict(grants={LISTENERS[0]: -1})):
            self.assertRaises(ValueError, State().step, entry, **changes)

    def test_late_buffer_reuse_cannot_rebind_an_order(self):
        before = State(timeline=cinema.Run(held=0, clock=cinema.State(rate=0)))
        storage = bytearray(receive(extension(PRESS), {})[0])
        for alias in (storage, memoryview(storage), memoryview(storage).toreadonly()):
            self.assertRaises(ValueError, before.step, alias)
        sealed = before.step(bytes(storage))
        refs = (sealed.order.reference,)
        self.assertRaises(ValueError, sealed.restore, storage, refs, LISTENERS)
        self.assertRaises(ValueError, sealed.restore, sealed.pending, (bytearray(refs[0]),), LISTENERS)
        self.assertRaises(ValueError, sealed.restore, sealed.pending, refs, (LISTENERS[0], ("scout", True)))
        self.assertRaises(ValueError, replace(sealed, pending=storage).step)
        self.assertRaises(ValueError, replace(before, pending=bytearray(EMPTY)).step)
        restored = sealed.restore(bytes(storage), refs, LISTENERS)
        storage[:] = receive(extension(RALLY), {})[0]
        self.assertRaises(ValueError, sealed.restore, bytes(storage), refs, LISTENERS)
        self.assertEqual(restored.reserved, LISTENERS)
        self.assertEqual(restored.step(rate=20).step().calls,
                         tuple((who, rpc.SLOT, "whistle") for who in LISTENERS))

    def test_capture_rechecked_even_when_saved_sections_agree(self):
        entry, = receive(extension(PRESS), {})
        state = State(timeline=cinema.Run(held=0, clock=cinema.State(rate=0))).step(entry)
        other, = receive(extension(RALLY), {})
        for changes in (dict(record=bytearray(entry)), dict(record=other),
                        dict(reference=bytearray(state.order.reference)),
                        dict(reference=bytes(DEFERRED.size)), dict(listeners=LISTENERS[:1]),
                        dict(listeners=(LISTENERS[0], ("scout", True))),
                        dict(index=False), dict(index=-1), dict(index=1)):
            order = replace(state.order, **changes)
            broken = replace(state, order=order)
            self.assertRaises(ValueError, broken.restore, bytes(order.record),
                              (bytes(order.reference),), order.listeners)
            self.assertRaises(ValueError, replace(broken, pending=bytes(order.record)).step)

    def test_history_pins_the_cut_and_rejects_intervening_revocation(self):
        prior = replace(PEER, epoch=7, first=45, c0=45, base=0)
        current = replace(prior, epoch=8, first=49, c0=49)
        opening = State(48, prior, cinema.Run(held=0, clock=cinema.State(rate=0)), history=(PEER,))
        entry = prior.record(48, (PROJECT, WHISTLE))
        cut = opening.step(entry).reset(current, rollover=True)
        self.assertEqual(cut.order.index, 1)
        self.assertIs(cut.step().history, cut.history)
        for index in (0, True, 1., 2, 3):
            self.assertRaises(ValueError, replace(cut, order=replace(cut.order, index=index)).step)
        for bad in ((prior, PEER), (PEER, PEER), (PEER, replace(prior, run=18)), [PEER, prior]):
            self.assertRaises(ValueError, replace, cut, history=bad)
        crossed = prior.record(49, (PROJECT, WHISTLE))
        late = replace(cut.step(), order=replace(cut.order, record=crossed), pending=crossed)
        with self.assertRaisesRegex(ValueError, "stale epoch"):
            late.step()
        old = State(44, timeline=opening.timeline).step(PEER.record(44, (PROJECT, WHISTLE)))
        for changes in (dict(authority=2), dict(owner=(71, 81, 12)), dict(project_opt_in=False)):
            revived = replace(old, control=49, registry=current, history=(PEER, replace(prior, **changes)))
            with self.assertRaisesRegex(ValueError, "cancelled order"):
                revived.restore(old.pending, (old.order.reference,), LISTENERS)
            with self.assertRaisesRegex(ValueError, "cancelled order"):
                revived.step()
        # Withdrawing project opt-in leaves the independent rally route valid.
        rally = PEER.record(44, (rpc.CANONICAL, b"\0\0"))
        held = State(44, timeline=opening.timeline).step(rally)
        retained = replace(held, control=49, registry=current,
                           history=(PEER, replace(prior, project_opt_in=False)))
        loaded = retained.restore(rally, (held.order.reference,), LISTENERS[:1])
        self.assertEqual(loaded.step(rate=20).step().calls, ((LISTENERS[0], 2, "rally", "here"),))

    def test_remap_credit_pause_restore_and_correction(self):
        pad = rpc.Local(route=rpc.WHISTLE)
        pad.mask = 2
        pad.report("X", True)
        self.assertIsNone(pad.capture(links=((113, 0, False), (114, 0, False))))
        self.assertEqual(pad.refusals, ["cmd_ring_full"])
        self.assertIsNone(pad.capture())  # no retry with fresh credit
        pad.report("X", False)
        pad.report("X", True)
        lease = pad.capture()
        pad.invalidate(binding="Y")
        self.assertIsNone(pad.seal(lease))
        pad.report("Y", True)
        wire = pad.seal(pad.capture())
        pad.invalidate(binding="X", focus="menu")
        entry, = receive(wire, {})
        before = State(43, timeline=cinema.Run(held=0, clock=cinema.State(phase=19)))
        predicted = before.step(agreed=False).step(agreed=False)
        opening = before.step(rate=0)  # late pause on 43 replaces both predictions
        self.assertRaises(BlockingIOError, opening.step, entry, agreed=False)
        paused = opening.step(entry).step(rate=1)
        self.assertNotEqual(paused.timeline.clock.steps, predicted.timeline.clock.steps)
        self.assertEqual((paused.pending, paused.calls, paused.outcomes), (entry, (), ()))
        restored = paused.restore(bytes(bytearray(paused.pending)), (paused.order.reference,), paused.reserved)
        self.assertRaises(BlockingIOError, restored.step, agreed=False)
        live = restored.step().step()
        self.assertEqual(live, opening.step(entry).step(rate=1).step().step())
        self.assertEqual(live.outcomes, ((46, "delivered"),))
        self.assertEqual(live.calls, tuple((who, 2, "whistle") for who in LISTENERS))
        for i in (0, 8, 16, 24, 32, 36, 40, 44, 46, 47):
            bad = bytearray(entry)
            bad[i] ^= 1
            self.assertRaises(ValueError, replace(restored, pending=bytes(bad)).step)

    def test_restore_joins_the_exact_capture_not_merely_a_legal_route(self):
        gameplay = 2**40 + 19
        clock = cinema.State(steps=gameplay, rate=0)
        state = State(44, timeline=cinema.Run(held=0, clock=clock))
        entry = PEER.record(44, (PROJECT, WHISTLE))
        old = state.step(entry)
        successor = replace(PEER, epoch=7, c0=45, first=45, base=0)
        paused = old.reset(successor, rollover=True).step()
        refs = (paused.order.reference,)
        self.assertEqual(DEFERRED.unpack(refs[0]), (0x8001, 202, 42, 44, gameplay, 0))
        loaded = paused.restore(entry, refs, LISTENERS)
        self.assertEqual(loaded, paused)
        for offset in (0, 2, 4, 8, 16, 24):
            raw = bytearray(refs[0])
            raw[offset] ^= 1
            self.assertRaises(ValueError, paused.restore, entry, (bytes(raw),), LISTENERS)
        for pointers, listeners in (((), LISTENERS), (refs * 2, LISTENERS),
                                    (refs, LISTENERS[:1]), (refs, LISTENERS[::-1])):
            self.assertRaises(ValueError, paused.restore, entry, pointers, listeners)
        for crossed in (EMPTY, PEER.record(43, (PROJECT, WHISTLE)),
                        PEER.record(44, (rpc.CANONICAL, b"\0\1")),
                        successor.record(45, (PROJECT, WHISTLE))):
            self.assertRaises(ValueError, paused.restore, crossed, refs, LISTENERS)
        settled = loaded.step(rate=20).step()
        self.assertEqual(settled.calls, tuple((who, 2, "whistle") for who in LISTENERS))
        self.assertEqual(settled.restore(EMPTY, (), ()), settled)
        self.assertRaises(ValueError, settled.restore, entry, refs, LISTENERS)
        self.assertRaises(ValueError, replace, PEER, owner=(70, 0, 12))
        self.assertRaises(ValueError, replace, PEER, listeners=LISTENERS * 2)

    def test_mapped_rows_round_trip_from_both_routes(self):
        for route, compact, canonical in ((rpc.RALLY, RALLY, rpc.CANONICAL),
                                          (rpc.WHISTLE, PRESS, PROJECT)):
            # Four independent groups, one gesture at each possible position.
            controls = []
            for i in range(4):
                log = {}
                pad = rpc.Local(sample=24+i, route=route)
                pad.report("X", True)
                wire = pad.seal(pad.capture())
                self.assertEqual((wire.source[6], wire.reliable[10:]), (1 << i, compact))
                entry, = receive(wire, log)
                self.assertEqual(rpc.PENDING.unpack(entry)[2:8],
                                 (41+i, *rpc.OWNER, 341+i, canonical))
                if route == rpc.RALLY:
                    self.assertEqual(rpc.receive(wire, {}), entry)
                self.assertEqual(receive(wire, log), (None,))
                controls.append(next(iter(log.values()))[0])
            self.assertEqual(controls, [41, 42, 43, 44])

    def test_paused_order_across_certified_reset_and_replay(self):
        old = replace(PEER, run=2**40+17, epoch=2**32+6)
        new = replace(old, first=45, c0=45, base=0, epoch=old.epoch+1)
        pad = rpc.Local(sample=27, route=rpc.WHISTLE)
        pad.report("X", True)
        log = {}
        a, = receive(pad.seal(pad.capture()), log, registry=old, channel=(old.run, old.epoch))
        wire = rpc.group(number=0)
        self.assertRaises(ValueError, receive, wire, log, registry=new, number=0,
                          channel=(old.run, old.epoch))
        b, = receive(wire, log, registry=new, number=0, channel=(new.run, new.epoch))
        self.assertEqual(rpc.PENDING.unpack(b)[:7], (new.run, new.epoch, 45, *new.owner, 0))
        before = State(44, old, cinema.Run(held=0, clock=cinema.State(rate=0, phase=19)))
        cut = before.step(a).reset(new)
        self.assertEqual((cut.pending, cut.control, cut.history), (a, 45, (old,)))
        self.assertEqual(cut.timeline.clock, cinema.State(rate=20, phase=19))
        rollover = before.step(a).reset(new, rollover=True)
        self.assertEqual(rollover.step().pending, a)
        self.assertEqual(rollover.step(rate=1).step().outcomes, ((46, "delivered"),))
        self.assertRaises(ValueError, before.step(a).reset, replace(new, authority=2), rollover=True)
        self.assertRaises(ValueError, replace(cut, history=()).step)
        self.assertRaises(ValueError, replace(cut, pending=old.record(45, (PROJECT, WHISTLE)),
                                             control=46).step)
        self.assertRaises(ValueError, cut.step, old.record(45, (PROJECT, WHISTLE)))
        self.assertRaises(ValueError, before.step(a).reset, replace(new, c0=62))
        self.assertRaises(ValueError, before.reset, replace(new, first=44, c0=44))
        self.assertRaises(ValueError, cut.reset, new)

        # Rebuild the two batches from the admitted H14 log. No device or
        # receiver state is consulted during the independent replay.
        def recorded(c, host_seq, seq, boundary=()):
            row = batch(Control(c, ((0, host_seq), (2, seq)), before=boundary,
                                gameplay=0, remainder=19))
            command = next(blob for control, blob in log.values() if control == c)
            return row[:-4] + pack("<I", len(command)) + command

        prior = recorded(44, 44, 344)
        following = recorded(45, 0, 0, ((1, pack("<Q", new.epoch)),))
        log.clear()
        restored = before.replay(prior)
        self.assertEqual(restored.pending, a)
        self.assertRaises(ValueError, restored.replay, following)
        self.assertRaises(ValueError, restored.replay, following, replace(new, base=1))
        replayed = restored.replay(following, new)
        self.assertEqual(replayed, cut.step(b))
        settled = replayed.step()
        self.assertEqual(settled.outcomes, ((45, "busy"), (45, "delivered")))
        self.assertEqual(settled.calls, tuple((who, 2, "whistle") for who in LISTENERS))
        self.assertEqual(settled.pending, EMPTY)

    def test_reset_cancels_before_reuse_and_never_redirects_listeners(self):
        a = PEER.record(44, (PROJECT, WHISTLE))
        before = State(44, timeline=cinema.Run(held=0, clock=cinema.State(rate=0)))
        paused = before.step(a, rate=20)
        new = replace(PEER, epoch=7, first=45, c0=45, base=0)
        for change in (dict(owner=(71, 81, 12)), dict(owner=(70, 82, 12)),
                       dict(owner=(70, 81, 13)), dict(authority=2), dict(project_opt_in=False)):
            successor = replace(new, **change)
            cut = paused.reset(successor)
            self.assertEqual((cut.timeline, cut.pending, cut.calls), (paused.timeline, EMPTY, ()))
            self.assertFalse(cut.reserved)
            self.assertEqual(cut.cancellations, ((7, 45, a),))
            done = cut.step(successor.record(45, (rpc.CANONICAL, b"\0\1")))
            self.assertEqual(done.outcomes, ((45, "delivered"),))
            self.assertEqual(done.calls, ((LISTENERS[0], 2, "rally", "wait"),))
        current = (("bird", 5), LISTENERS[1], ("new", 1))
        cut = paused.reset(replace(new, listeners=current))
        done = cut.step(grants={who: SIM for who in (*LISTENERS, *current)})
        self.assertEqual(done.calls, ((LISTENERS[1], 2, "whistle"),))

    def test_profile_reserves_worst_route_once_per_slot(self):
        rally, whistle = (len(PEER.resolve(tag, payload)[1])
                          for tag, payload in ((rpc.CANONICAL, b"\0\0"), (PROJECT, WHISTLE)))
        per_slot = ((rally, whistle),) * 4
        self.assertEqual(reserve_callbacks(per_slot, 6), 14)
        self.assertRaises(ValueError, reserve_callbacks, per_slot, 7)
        self.assertRaises(ValueError, reserve_callbacks, ((4,),) * 4, 0)
        self.assertEqual(reserve_callbacks(((), (0, 14)), 0), 14)
        self.assertRaises(ValueError, reserve_callbacks, ((16,),), -2)
        for bad in (-1, False, 0.0):
            self.assertRaises(ValueError, reserve_callbacks, ((bad, 1),), 0)
            self.assertRaises(ValueError, reserve_callbacks, ((1,),), bad)
        self.assertRaises(ValueError, replace, PEER, listeners=tuple(("bird", i) for i in range(15)))

    def test_paused_slot_outlives_transport_window(self):
        # Verified groups may still need replay storage and confirmed execution.
        # Keep the original action alive across reuse of its transport cell.
        state = State(timeline=cinema.Run(held=0, clock=cinema.State(rate=0)))
        window, repair, replay = {}, set(), {}
        log = {}

        def admit(number):
            require(number % 8 not in window, "no group credit")
            wire = (extension(PRESS, number=number) if number == rpc.GROUP
                    else rpc.group(mask=0, number=number))
            repair.add(number)
            entries = receive(wire, log, number=number)
            window[number % 8] = (number, entries)  # parser credit released
            repair.remove(number)  # all recipients verified the prefix

        for number in range(6, 14):
            admit(number)
        self.assertRaisesRegex(ValueError, "credit", admit, 14)
        self.assertFalse(repair)
        entry, = window[6][1]
        for number in range(6, 18):
            cell = number % 8
            group, entries = window[cell]
            self.assertEqual(group, number)
            for offset in range(4):
                c = state.control
                command = entries[0] if entries and offset == 0 else None
                # Copy the canonical row to funded replay storage before retirement.
                items = ((rpc.PENDING.unpack(command)[7], command[-2:]),) if command else ()
                replay[c] = batch(Control(c, ((0, c), (2, PEER.sequence(c))),
                                          gameplay=0, remainder=0, commands=items))
                state = state.step(command)
                self.assertEqual((state.pending, state.reserved), (entry, LISTENERS))
            del window[cell]  # execution confirmed and replay copy complete
            if number + 8 < 18:
                admit(number + 8)
        self.assertFalse(window)
        self.assertEqual((len(replay), len(log), len(state.pending), state.calls), (48, 1, 48, ()))
        rebuilt = State(timeline=cinema.Run(held=0, clock=cinema.State(rate=0)))
        for data in replay.values():
            rebuilt = rebuilt.replay(data)
        self.assertEqual(rebuilt, state)
        resumed = rebuilt.step(rate=20).step().step()
        self.assertEqual(resumed.outcomes, ((90, "delivered"),))
        self.assertEqual(resumed.calls, tuple((who, 2, "whistle") for who in LISTENERS))
        self.assertEqual((resumed.pending, resumed.reserved), (EMPTY, ()))

    def test_slow_rate_reserves_through_nineteen_no_carry_rows(self):
        entry, = receive(extension(PRESS), {})
        state = State(timeline=cinema.Run(held=0, clock=cinema.State(rate=1)))
        for i in range(19):
            state = state.step(entry if i == 0 else None)
            self.assertEqual((state.calls, state.pending, state.reserved), ((), entry, LISTENERS))
        self.assertEqual(state.step().step().outcomes, ((60, "delivered"),))

    def test_shared_slot_busy_even_on_settling_carry(self):
        for first, second, expected in ((PRESS, RALLY, ("whistle",)), (RALLY, PRESS, ("rally", "here"))):
            a, b = receive(extension(first, second, mask=3), {})
            opening = State(timeline=cinema.Run(held=0, clock=cinema.State(rate=0)))
            done = opening.step(a, rate=20).step(b).step()
            self.assertEqual(done.outcomes, ((42, "busy"), (42, "delivered")))
            self.assertEqual(done.pending, EMPTY)
            self.assertEqual({call[2:] for call in done.calls}, {expected})

    def test_timeline_holds_cancel_through_closing_control(self):
        first, closing, fresh = receive(extension(PRESS, PRESS, PRESS, mask=7), {})
        prior = PEER.record(40, (PROJECT, WHISTLE))
        for timeline in (cinema.Run(held=0, real=2), cinema.Run(held=2)):
            opening = State(40, timeline=cinema.Run(held=0, clock=cinema.State(rate=0)))
            queued = replace(opening.step(prior), timeline=timeline).step().step().step()
            self.assertEqual((queued.calls, queued.outcomes), ((), ((41, "cancelled"),)))
            held = State(timeline=timeline).step(first).step(closing)
            self.assertEqual((held.timeline.real, held.timeline.held), (0, 0))
            self.assertEqual(held.timeline.clock.steps, 0 if timeline.real else 2)
            self.assertEqual(held.outcomes, ((41, "cancelled"), (42, "cancelled")))
            self.assertEqual((held.pending, held.step().calls), (EMPTY, ()))
            self.assertEqual(held.step(fresh).outcomes[-1], (43, "delivered"))

    def test_revocation_owner_loss_and_listener_reuse(self):
        entry, = receive(extension(PRESS), {})
        opening = State()
        paused = State(timeline=cinema.Run(held=0, clock=cinema.State(rate=0))).step(entry)
        for changes in (dict(owner=None), dict(owner=(71, 81, 12)), dict(owner=(70, 82, 12)),
                        dict(owner=(70, 81, 13)), dict(allowed=False)):
            self.assertEqual(opening.step(entry, **changes).outcomes, ((41, "cancelled"),))
            done = paused.step(rate=20, **changes).step()
            self.assertEqual((done.calls, done.outcomes), ((), ((42, "cancelled"),)))
        for bit in (15, 25, 27):
            grants = {("bird", 5): SIM, ("scout", 1): SIM ^ (1 << bit)}
            self.assertEqual(paused.step(rate=20).step(grants=grants).outcomes, ((43, "cancelled"),))
            grants[("bird", 4)] = SIM
            self.assertEqual(opening.step(entry, grants=grants).calls, ((("bird", 4), 2, "whistle"),))

    def test_authenticated_script_source_cannot_supply_consent(self):
        log = {}
        receive(extension(PRESS), log)
        origin = next(iter(log))[3]
        self.assertEqual(origin, "StageScript")
        self.assertIsNotNone(so6.commit(so6.LIVE, so6.SCOPE, (so6.A, so6.B)))
        for decisions in ((so6.A._replace(origin=origin), so6.B),
                          (so6.A, so6.B._replace(origin=origin))):
            self.assertIsNone(so6.commit(so6.LIVE, so6.SCOPE, decisions))


if __name__ == "__main__":
    unittest.main()
