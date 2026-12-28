"""D37 v5 neutral native controls. Ward Guide graph, synthetic IDs and timing.

One confirmed session. Authentication, predicate evaluation and hostile-hit
results are inputs to the model. Protected paths require separate H12 decisions.
"""
from bisect import bisect_left
from dataclasses import dataclass, replace
from struct import Struct, calcsize, pack
from typing import Optional
import unittest

if __package__:
    from . import test_m7_action_envelope as wire
    from .test_m7_cinema import Turn, Vote
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_action_envelope as wire
    from test_m7_cinema import Turn, Vote


GREET, ASK, LIT, AGAIN, FAREWELL = range(5)
LIGHT, REPEAT, LEAVE = 911, 72, 404  # document order differs from numeric order
MIN_STEPS = {GREET: 2, ASK: 0, LIT: 1, FAREWELL: 0}
PENDING = Struct("<5Q5I4B")
CHOICE, NEXT = 1, 2


def issuance(control, epoch, first, base, solo, prior):
    """Resolve the original D40 interval, even across empty rekeys."""
    if control < first and prior:
        # Ordered by exclusive end. No interval for a cut without new rows.
        i = bisect_left(prior, (control + 1,))
        if i < len(prior):
            _, first, epoch, base = prior[i]
    if not first <= control < 2**64:
        raise ValueError("control outside epoch")
    sequence = control if solo else base + (control - first)
    if not solo and sequence >= 2**32:
        raise ValueError("need sequence cut")
    return epoch, sequence


@dataclass(frozen=True)
class Button:
    target: Turn
    owner: int
    deadline: Optional[int] = None
    choice: Optional[int] = None

    @property
    def kind(self):
        return NEXT if self.choice is None else CHOICE

    def canonical(self):
        t = self.target
        return (type(t) is Turn and type(self.owner) is int and 0 <= self.owner < 4
                and all(type(x) is int and 0 <= x < 2**64 for x in (t.run, t.epoch))
                and all(type(x) is int and 0 <= x < 2**32
                        for x in (t.session, t.node, t.turn, t.revision))
                and (self.choice is None or type(self.choice) is int and 0 < self.choice < 2**32)
                and (self.deadline is None or type(self.deadline) is int and 0 <= self.deadline < 2**64))

    def encode(self):
        if not self.canonical():
            raise ValueError("button binding")
        t = self.target
        body = pack("<4I", t.session, t.node, t.turn, t.revision)
        if self.choice is not None:
            body += pack("<I", self.choice)
        if self.deadline is not None:
            body += pack("<Q", self.deadline)
        # Fixture tags. Both operations share one native source per owner.
        return 64 + 4 * self.kind + self.owner, body


class Ward:
    def __init__(self, owner=wire.SLOT, *, solo=False, base=17):
        if (type(solo) is not bool or type(owner) is not int or not 0 <= owner < 4
                or (solo and owner != 0) or type(base) is not int or not 0 <= base < 2**32):
            raise ValueError("binding")
        self.owner = owner
        self.solo, self.base = solo, 0 if solo else base
        self.at = Turn(node=GREET)
        self.control = self.first = 2**32 - 3
        self.prior = ()  # projections of pinned D40 records, not new wire fields
        self.gameplay = self.opened = self.phase = 0
        self.deadline = None
        self.mutex = True
        self.ward_lit = self.met_guide = False
        self.menu = (LIGHT, REPEAT, LEAVE)
        self.protected = set()  # maximum class over the entire continuation
        self.pending, self.events = [], []

    def release(self, slot):
        """Only the owner's enabled controls. No cached menu or local VO clock."""
        if (not self.mutex or type(slot) is not int or slot != self.owner
                or self.gameplay - self.opened < MIN_STEPS[self.at.node]):
            return ()
        button = Button(self.at, slot, self.deadline)
        if self.at.node != ASK:
            return () if None in self.protected else (button,)
        return tuple(replace(button, choice=c) for c in self.menu
                     if c not in self.protected and (c != REPEAT or self.ward_lit))

    def _enter(self, node):
        if node == AGAIN:
            node = FAREWELL if self.met_guide else GREET
        if node == LIT:
            self.met_guide = True
        self.mutex = node is not None
        if self.mutex:
            self.at = self.at._replace(node=node, turn=self.at.turn + 1)
            self.opened = self.gameplay
        self.deadline = None
        self.events.append((self.control, node))

    def rekey(self, base):
        """Fixture with t = c0. The caller certifies an unchanged binding and a drained group."""
        span = self.control - self.first
        if (self.solo or span <= 0 or span % 4 or self.base + span > 2**32
                or self.at.epoch >= 2**64 - 1 or type(base) is not int or not 0 <= base <= 2**32 - 4):
            raise ValueError("invalid sequence cut")
        if self.pending and PENDING.unpack(self.pending[-1])[0] >= self.first:
            self.prior += ((self.control, self.first, self.at.epoch, self.base),)
        self.at = self.at._replace(epoch=self.at.epoch + 1)
        self.first, self.base = self.control, base

    def source(self, control):
        return issuance(control, self.at.epoch, self.first, self.base, self.solo, self.prior)

    def _pack(self, edge, control):
        t = edge.target
        epoch, sequence = self.source(control)
        return PENDING.pack(control, epoch, 21, sequence, 0, t.session, t.node, t.turn,
                            t.revision, edge.choice or 0, self.owner, 0, edge.kind, 0)

    def winner(self, rows, *, current=False):
        """One session and one outstanding turn. Any accepted edge retires it."""
        if not rows:
            return None
        if len(rows) > 32:
            raise ValueError("pending capacity")
        menu = {button.choice or 0: button for button in self.release(self.owner)}
        previous = (self.prior[0][1] if self.prior else self.first) - 1
        selected = None
        for i, row in enumerate(rows):
            if type(row) is not bytes or len(row) != PENDING.size:
                raise ValueError("pending extent")
            fields = PENDING.unpack(row)
            original = fields[0]
            if not previous < original < self.control + int(current):
                raise ValueError("pending control order")
            previous = original
            if selected is None:
                button = menu.get(fields[9])
                if button is not None and self._pack(button, original) == row:
                    selected = i, button
        return selected

    def step(self, *edges, rate=20, valid=True):
        """One confirmed control. Identical retries collapse before enqueue."""
        outcomes = []
        if type(rate) is not int or rate not in (0, 1, 20) or type(valid) is not bool:
            raise ValueError("invalid control")
        if (type(self.phase) is not int or not 0 <= self.phase < 20
                or type(self.gameplay) is not int or not 0 <= self.gameplay < 2**64):
            raise ValueError("invalid clock")
        carry, phase = divmod(self.phase + rate, 20)
        if carry and self.gameplay == 2**64 - 1:
            raise ValueError("need next gameplay step")
        if type(self.control) is not int or not self.first <= self.control < 2**64 - 1:
            raise ValueError("need next control")
        if len(edges) > 1 and any(edge != edges[0] for edge in edges[1:]):
            raise ValueError("conflicting retry")
        if not valid:  # binding lost or speaker invalidated before use
            self.mutex = False
            outcomes.extend(["cancel"] * len(self.pending))
            self.pending.clear()
            self.prior = ()
        rows = self.pending.copy()
        if edges:
            edge = edges[0]
            if (len(self.pending) >= 32
                    or not all(type(item) is Button and item.canonical() for item in edges)
                    or edge not in self.release(self.owner)):
                outcomes.append("refuse")
            else:
                rows.append(self._pack(edge, self.control))

        chosen = self.winner(rows, current=len(rows) > len(self.pending)) if carry else None
        if chosen:
            index, action = chosen
            node = ({GREET: ASK, LIT: AGAIN, FAREWELL: None}[self.at.node]
                    if action.kind == NEXT else
                    {LIGHT: LIT, REPEAT: AGAIN, LEAVE: None}[action.choice])
            if node is not None and self.at.turn >= 2**32 - 1:
                raise ValueError("need next turn")
        self.pending = rows
        self.phase = phase
        if carry:
            self.gameplay += 1
            if chosen:
                if action.choice == LIGHT:
                    self.ward_lit = True
                self._enter(node)
            outcomes.extend("commit" if chosen and i == index else "stale"
                            for i in range(len(rows)))
            self.pending.clear()
            self.prior = ()
            if self.mutex and self.deadline == self.gameplay:  # inclusive, after input
                self._enter(None)
        self.control += 1
        return outcomes


class OrdinaryDialogue(unittest.TestCase):
    def panel(self):
        w = Ward()
        w.step()
        w.step()
        w.step(*w.release(w.owner))
        self.assertEqual(w.at.node, ASK)
        return w

    def test_unskippable_greeting_waits_for_owner(self):
        for rate, controls in ((1, 40), (20, 2)):
            w = Ward(owner=0, solo=True)
            self.assertEqual(w.step(Button(w.at, 0), rate=0), ["refuse"])
            for _ in range(controls):
                self.assertFalse(w.release(0))
                w.step(rate=rate)
            self.assertEqual(w.step(Vote(0, w.at, kind="LineSkip")), ["refuse"])
            self.assertEqual((w.gameplay, w.at.node, w.events), (3, GREET, []))
            self.assertEqual(w.step(*w.release(0), rate=0), [])
            self.assertEqual(PENDING.unpack(w.pending[0])[3], w.control - 1)
            self.assertEqual(w.step(), ["commit"])
            self.assertEqual(w.at.node, ASK)

    def test_clock_and_exact_owner_rejections_are_atomic(self):
        w = Ward(owner=1)
        w.step()
        w.step()
        edge, = w.release(1)
        self.assertFalse(w.release(True))
        for bad in (replace(edge, owner=True), replace(edge, target=w.at._replace(node=False))):
            self.assertEqual(w.step(edge, bad, rate=0), ["refuse"])
            self.assertRaises(ValueError, bad.encode)
        w.step(edge, rate=0)
        w.gameplay = 2**64 - 1
        before = w.control, w.at, tuple(w.pending), w.mutex
        for rate in (20, 21, -1, 1.0, True, 19):
            self.assertRaises(ValueError, w.step, valid=False, rate=rate)
        self.assertRaises(ValueError, w.step, valid=0, rate=0)
        self.assertEqual((w.control, w.at, tuple(w.pending), w.mutex), before)

    def test_coop_slot_zero_is_not_solo(self):
        # D40 checks all four rows of the group before transport. Exercise
        # the per-command sequence after admission, including the last u32.
        w = Ward(owner=0, base=2**32 - 4)
        w.step()
        w.step()
        (edge,) = w.release(0)
        w.step(edge, rate=0)
        self.assertEqual(PENDING.unpack(w.pending[0])[3], 2**32 - 2)
        self.assertEqual(w.step(edge, rate=0), [])
        self.assertEqual(PENDING.unpack(w.pending[1])[3], 2**32 - 1)
        original = list(w.pending)
        with self.assertRaisesRegex(ValueError, "sequence cut"):
            w.step(edge)
        self.assertEqual(w.pending, original)
        self.assertEqual(w.control, 2**32 + 1)
        with self.assertRaisesRegex(ValueError, "outside epoch"):
            w._pack(edge, w.first - 1)
        with self.assertRaisesRegex(ValueError, "binding"):
            Ward(owner=1, solo=True)

        w = Ward(owner=0)
        w.step()
        w.step()
        w.step(*w.release(0), rate=0)
        self.assertEqual(PENDING.unpack(w.pending[0])[3], 19)
        self.assertEqual(w.step(), ["commit"])

    def test_walk_to_completion(self):
        w = self.panel()
        light, leave = w.release(w.owner)
        self.assertEqual((light.choice, leave.choice), (LIGHT, LEAVE))
        self.assertEqual(w.step(light, light, rate=0), [])
        self.assertEqual(w.step(leave, rate=1), [])
        self.assertFalse(w.ward_lit or w.met_guide)
        self.assertEqual(w.step(), ["commit", "stale"])
        self.assertTrue(w.ward_lit and w.met_guide and w.mutex)
        self.assertFalse(w.release(w.owner))
        w.step()
        w.step(*w.release(w.owner))
        w.step(*w.release(w.owner))
        self.assertFalse(w.mutex)
        self.assertEqual(w.events, [(2**32 - 1, ASK), (2**32 + 2, LIT),
                                    (2**32 + 4, FAREWELL), (2**32 + 5, None)])

    def test_skip_script_and_protected_rows_cannot_supply_next(self):
        w = Ward()
        w.step()
        w.step()
        for field in (2, 4, 9, 11, 12, 13):  # source, proof, choice, origin, kind, path
            w.step(*w.release(w.owner), rate=0)
            row = list(PENDING.unpack(w.pending[0]))
            row[field] = 0 if field == 12 else row[field] ^ 1
            w.pending[0] = PENDING.pack(*row)
            self.assertEqual(w.step(), ["stale"])
        self.assertEqual(w.at.node, GREET)

    def test_refilter_never_reinterprets_a_slot(self):
        w = self.panel()
        w.menu = (REPEAT, LIGHT, LEAVE)  # hidden-first variant
        first, _ = w.release(w.owner)
        w.step(first, rate=0)
        w.ward_lit = True
        self.assertEqual(w.release(w.owner)[0].choice, REPEAT)
        self.assertEqual(w.step(), ["commit"])
        self.assertEqual(w.at.node, LIT)

        w = self.panel()
        w.ward_lit = True
        _, repeat, _ = w.release(w.owner)
        w.step(repeat, rate=0)
        w.ward_lit = False
        self.assertEqual(w.step(), ["stale"])
        self.assertEqual(w.at.node, ASK)
        self.assertTrue(w.mutex)

    def test_bound_activation_and_cancellation(self):
        w = self.panel()
        light, leave = w.release(w.owner)
        self.assertFalse(w.release(0))
        with self.assertRaises(ValueError):
            w.step(light, leave)
        for field in w.at._fields:
            changed = w.at._replace(**{field: getattr(w.at, field) + 1})
            self.assertEqual(w.step(replace(light, target=changed)), ["refuse"])
        for bad in (replace(light, choice=None), replace(light, choice=REPEAT),
                    replace(light, owner=0), replace(light, deadline=100)):
            self.assertEqual(w.step(bad), ["refuse"])
        w.step(light, rate=0)
        w.protected.add(LIGHT)
        self.assertEqual(w.step(), ["stale"])
        self.assertEqual(w.step(light), ["refuse"])
        w.step(leave, rate=0)
        self.assertEqual(w.step(valid=False), ["cancel"])
        self.assertFalse(w.mutex or w.ward_lit or w.pending)

    def test_deadline_and_storage(self):
        self.assertEqual((calcsize("<3Q6I7I8s12s"), PENDING.size), (96, 64))
        w = self.panel()
        w.deadline = w.gameplay + 1
        light, _ = w.release(w.owner)
        self.assertEqual(w.step(replace(light, deadline=None), rate=0), ["refuse"])
        w.step(light, rate=0)
        self.assertEqual(w.step(), ["commit"])
        self.assertEqual(w.at.node, LIT)

    def test_turn_and_control_exhaustion_leave_the_panel_intact(self):
        w = self.panel()
        w.at = w.at._replace(turn=2**32 - 1)
        light, leave = w.release(w.owner)
        before = (w.gameplay, w.control, w.at)
        with self.assertRaisesRegex(ValueError, "next turn"):
            w.step(light)
        self.assertEqual((w.gameplay, w.control, w.at), before)
        self.assertFalse(w.pending or w.ward_lit)
        self.assertEqual(w.step(leave), ["commit"])  # close needs no new turn
        w = Ward(owner=0, solo=True)
        w.control = 2**64 - 2
        w.step()
        with self.assertRaisesRegex(ValueError, "next control"):
            w.step()
        self.assertEqual((w.control, w.gameplay), (2**64 - 1, 1))

    def test_corrupt_pending_order_never_settles_a_prefix(self):
        for corruption in ("swap", "duplicate", "future", "mutable"):
            w = self.panel()
            light, leave = w.release(w.owner)
            w.step(light, rate=0)
            w.step(leave, rate=0)
            if corruption == "swap":
                w.pending.reverse()
            elif corruption == "duplicate":
                w.pending[1] = w.pending[0]
            elif corruption == "mutable":
                w.pending[1] = bytearray(w.pending[1])
            else:
                w.pending[1] = w._pack(leave, w.control)
            before = (w.gameplay, w.control, w.at, tuple(w.pending))
            with self.assertRaisesRegex(ValueError, "pending extent" if corruption == "mutable"
                                        else "pending control order"):
                w.step()
            self.assertEqual((w.gameplay, w.control, w.at, tuple(w.pending)), before)

    def test_d40_one_command_projection(self):
        for choice, deadline, size in ((None, None, 29), (None, 59, 37),
                                       (LEAVE, None, 33), (LEAVE, 59, 41)):
            edge = Button(Turn(node=ASK if choice else GREET), wire.SLOT, deadline, choice)
            tag, body = edge.encode()
            expected = pack("<4I", 7, ASK if choice else GREET, 9, 8)
            expected += pack("<I", LEAVE) if choice else b""
            expected += pack("<Q", 59) if deadline else b""
            self.assertEqual(body, expected)
            registry = {tag: (256 + tag, (0, 21), {body})}
            record = wire.frame(wire.GROUP, wire.entry(tag, body))
            self.assertEqual((len(record), wire.lane(len(record))), (size, "short"))
            _, commands = wire.decode(1, record, registry=registry)[0]
            self.assertEqual(commands[4:], pack("<HI", 256 + tag, size - 13) + body)
            for bad in (body[:-1], body + b"\0"):
                with self.assertRaises(ValueError):
                    wire.decode(1, wire.frame(wire.GROUP, wire.entry(tag, bad)), registry=registry)


if __name__ == "__main__":
    unittest.main()
