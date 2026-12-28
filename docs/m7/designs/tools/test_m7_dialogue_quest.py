"""D37 native quest credit on the ordinary Ward Guide choice. One linked edge."""
from copy import copy, deepcopy
from dataclasses import dataclass, replace
from struct import Struct
import unittest

if __package__:
    from . import test_m7_dialogue_normal as dialogue
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_dialogue_normal as dialogue


SUB = Struct("<IH")
OFFER = Struct("<QQIHH")
MATCH = Struct("<5Q5I2H")
EMPTY = bytes(OFFER.size)
# ObjEventSub6: u32 with quest slot u9, objective u5, next row u11, has_next u1
# and flags u6, then the event key u16. A route is the low 14 bits.
SLOT_BITS, ROUTE_BITS = 9, 14
MOBILE_SLOTS, DESKTOP_SLOTS = 64, 512

# Signed ROM for the hidden-first variant. Only LIGHT has a quest dependency.
ASSET, QUEST, OBJECTIVE, EVENT = 16, 71, 31, 62
KEYS = {(ASSET, dialogue.ASK, dialogue.LIGHT): EVENT}
DOCUMENT = (dialogue.REPEAT, dialogue.LIGHT, dialogue.LEAVE)


@dataclass(frozen=True)
class Quest:
    key: int = QUEST
    activation: int = 2**53 + 7
    disclosure: int = 2**48 + 1
    branch: int = 0x8000
    owner: int = 2
    slot: int = 63
    slots: int = MOBILE_SLOTS  # active rows in this profile
    active: int = 1 << OBJECTIVE
    progress: int = 0
    goal: int = 1

    def eligible(self, owner):
        """Reject numeric aliases before comparing a live prefix with wire fields."""
        return (all(type(n) is int for n in
                    (self.key, self.owner, self.slot, self.slots, self.activation, self.disclosure,
                     self.branch, self.active, self.progress, self.goal))
                and self.key == QUEST and self.owner == owner and self.slots in (MOBILE_SLOTS, DESKTOP_SLOTS)
                and 0 <= self.slot < self.slots
                and 0 <= self.activation < 2**64 and 0 <= self.disclosure < 2**64
                and 0 <= self.branch < 2**16 and 0 <= self.active < 2**32
                and bool(self.active & (1 << OBJECTIVE))
                and 0 <= self.progress < self.goal < 2**32)


@dataclass(frozen=True)
class World:
    ward: dialogue.Ward
    quest: Quest
    offer: bytes
    asset: int = ASSET
    prizes: int = 0
    notices: tuple = ()
    delivered: int = 0
    last_roll: bytes = bytes(8)


def binding(ward, quest, asset):
    """Save one immutable offer at panel entry. Zero mask means absent."""
    if type(asset) is not int or not quest.eligible(ward.owner):
        return EMPTY
    enabled = {button.choice for button in ward.release(ward.owner)}
    mask = sum(1 << i for i, choice in enumerate(DOCUMENT)
               if choice in enabled and (asset, ward.at.node, choice) in KEYS)
    if not mask:
        return EMPTY
    return OFFER.pack(quest.activation, quest.disclosure, quest.key, quest.branch, mask)


def offered(quest=Quest()):
    ward = dialogue.Ward()
    ward.menu = DOCUMENT
    ward.step()
    ward.step()
    ward.step(*ward.release(ward.owner))
    return World(ward, quest, binding(ward, quest, ASSET))


def freeze(world):
    """Read the confirmed native command and pinned panel, never a hook payload."""
    w = world.ward
    if w.at.node != dialogue.ASK or world.offer == EMPTY:
        return None
    winner = w.winner(w.pending)
    return None if winner is None else _match_winner(world, winner[0])


def _match_winner(world, index):
    """Use only the winning index from this same immutable pending prefix."""
    w, q = world.ward, world.quest
    if (w.at.node != dialogue.ASK or type(world.offer) is not bytes or len(world.offer) != OFFER.size
            or type(world.asset) is not int or not q.eligible(w.owner)):
        return None
    row = dialogue.PENDING.unpack(w.pending[index])
    control, epoch, _, sequence, _, session, node, turn, revision, choice, slot, _, kind, _ = row
    if ((epoch, sequence) != w.source(control) or
            (session, node, turn, revision, slot, kind) != (
                w.at.session, w.at.node, w.at.turn, w.at.revision, w.owner, dialogue.CHOICE)):
        return None
    event = KEYS.get((world.asset, node, choice))
    if event is None:
        return None
    activation, disclosure, key, branch, mask = OFFER.unpack(world.offer)
    if ((activation, disclosure, key, branch) != (q.activation, q.disclosure, q.key, q.branch)
            or mask != 1 << DOCUMENT.index(choice)):
        return None
    # Packed positions may change before event entry. Resolve the active local
    # route under the same manifest and keep it through the final prefix check.
    # eligible() already checked the slot against the active capacity.
    subscription = SUB.pack(q.slot | (OBJECTIVE << SLOT_BITS), EVENT)  # last row of its chain
    word, ordinal = SUB.unpack(subscription)
    route = word & ((1 << ROUTE_BITS) - 1)
    if ordinal != event:
        return None
    return MATCH.pack(control, sequence, epoch, activation, disclosure, session, turn,
                      choice, key, event, branch, route)


def private_ward(w):
    """Isolate mutable containers. Turns, D40 interval pins and rows are immutable."""
    trial = copy(w)
    trial.pending, trial.events, trial.protected = w.pending.copy(), w.events.copy(), w.protected.copy()
    return trial


def lose_recipient(world):
    """Confirmed retirement on a no-carry control, independent of optional quest credit."""
    trial = private_ward(world.ward)
    outcomes = trial.step(rate=0, valid=False)
    return replace(world, ward=trial, offer=EMPTY), outcomes


def settle(world, *, held=0, scratch=64, reward=True, undo=True, effect=None):
    """Stage the ordinary walk privately. On failure return the rollback image."""
    w = world.ward
    if (not w.pending or w.at.node != dialogue.ASK or world.offer == EMPTY
            or undo is not True or type(held) is not int or held < 0 or type(scratch) is not int
            or len(world.notices) + held + 2 > 14 or scratch < MATCH.size):
        return world
    trial = private_ward(w)
    outcomes = trial.step()
    if "commit" not in outcomes:
        return world
    match = _match_winner(world, outcomes.index("commit"))
    if match is None:
        return world
    # The original session, manifest and command stay pinned. Check the
    # changing quest prefix after any earlier effects in this private walk.
    q = world.quest if effect is None else effect(world.quest)
    _, _, _, activation, disclosure, _, _, choice, key, _, branch, route = MATCH.unpack(match)
    if (type(q) is not Quest or not q.eligible(w.owner) or (q.goal, q.slots) != (world.quest.goal, world.quest.slots)
            or (activation, disclosure, key, branch) != (q.activation, q.disclosure, q.key, q.branch)
            or route != q.slot | (OBJECTIVE << SLOT_BITS)):
        return world
    terminal = q.progress + 1 == q.goal
    at = world.ward.at
    subject = at.run, key, activation, disclosure
    change = (("quest_completed", *subject) if terminal else
              ("objective_changed", *subject, OBJECTIVE, "progress"))
    notices = (("dialogue_choice", at.run, at.session, at.turn, choice), change)
    if terminal and reward is not True:
        return world
    return replace(world, ward=trial, offer=EMPTY, prizes=world.prizes + terminal,
                   quest=replace(q, progress=q.progress + 1, active=0 if terminal else q.active),
                   notices=world.notices + notices)


def dispatch(world):
    return replace(world, delivered=world.delivered + len(world.notices), notices=()), world.notices


class DialogueQuestTests(unittest.TestCase):
    def press(self, world):
        w = world.ward
        light, leave = w.release(w.owner)
        self.assertEqual((light.choice, leave.choice), (dialogue.LIGHT, dialogue.LEAVE))
        self.assertEqual(w.step(light, light, rate=0), [])
        self.assertEqual(len(w.pending), 1)
        return world

    def test_exact_offer_and_owner(self):
        before = offered()
        self.assertEqual(OFFER.unpack(before.offer)[-1], 2)  # first visible, second in ROM
        self.assertIs(settle(before), before)  # an ordinary hook has no decision
        self.press(before)
        self.assertIsNone(freeze(replace(before, asset=17)))
        for field in ("epoch", "session", "node", "turn", "revision"):
            changed = deepcopy(before)
            changed.ward.at = changed.ward.at._replace(**{field: 77})
            self.assertIsNone(freeze(changed))
        for index, value in ((9, 0), (9, 1), (9, dialogue.LEAVE), (10, 1), (12, dialogue.NEXT)):
            changed = deepcopy(before)
            row = list(dialogue.PENDING.unpack(changed.ward.pending[0]))
            row[index] = value
            changed.ward.pending[0] = dialogue.PENDING.pack(*row)
            self.assertIsNone(freeze(changed))
        before.ward.protected.add(dialogue.LIGHT)
        self.assertIsNone(freeze(before))

    def test_unavailable_and_changed_prefix(self):
        for change in (dict(active=0), dict(key=72), dict(owner=1), dict(progress=1)):
            missing = offered(replace(Quest(), **change))
            self.assertEqual(missing.offer, EMPTY)
            # A later start cannot create credit on a previously open panel.
            self.assertIsNone(freeze(self.press(replace(missing, quest=Quest()))))
        before = self.press(offered())
        for change in (dict(activation=2**53 + 8), dict(activation=7), dict(active=0),
                       dict(branch=0), dict(disclosure=1), dict(owner=1), dict(key=72),
                       dict(progress=1)):
            prefix = replace(before, quest=replace(Quest(), **change))
            self.assertIs(settle(prefix), prefix)
            self.assertIs(settle(before, effect=lambda q: replace(q, **change)), before)
        self.assertFalse(before.ward.ward_lit or before.ward.met_guide)
        restart = replace(Quest(), activation=Quest().activation + 1)
        saved = deepcopy(replace(before, quest=restart))
        self.assertNotEqual(saved.offer, binding(saved.ward, saved.quest, saved.asset))
        self.assertIs(settle(saved), saved)  # restore cannot remint the old offer

    def test_whole_group_capacity(self):
        before = self.press(offered())
        image = deepcopy(vars(before.ward))
        for limits in (dict(held=14), dict(held=13), dict(held=-1), dict(scratch=63),
                       dict(reward=False), dict(undo=False), dict(scratch=float("nan")),
                       dict(reward=1), dict(undo=1)):
            self.assertIs(settle(before, **limits), before)
            self.assertEqual(vars(before.ward), image)
        paid = settle(before, held=12)
        self.assertTrue(paid.ward.ward_lit and paid.ward.met_guide)
        self.assertEqual((paid.ward.at.node, paid.quest.progress, paid.prizes), (dialogue.LIT, 1, 1))
        self.assertEqual([n[0] for n in paid.notices], ["dialogue_choice", "quest_completed"])
        self.assertEqual(paid.offer, EMPTY)

    def test_noncanonical_quest_fields_cannot_authorize_a_prize(self):
        before = self.press(offered())
        for change in (dict(owner=2.0), dict(active=-1), dict(active=3 << 31),
                       dict(progress=False), dict(goal=True), dict(branch=32768.0),
                       dict(key=71.0), dict(slot=63.0), dict(slots=128), dict(slots=64.0)):
            invalid = replace(before.quest, **change)
            self.assertIsNone(freeze(replace(before, quest=invalid)))
            self.assertIs(settle(before, effect=lambda _: invalid), before)
        self.assertIs(settle(before, effect=lambda q: replace(q, goal=2)), before)
        self.assertEqual(settle(before).prizes, 1)

    def test_stale_rows_before_and_after_the_winner(self):
        world = offered()
        w = world.ward
        w.ward_lit = True
        repeat, light, leave = w.release(w.owner)
        for press in (repeat, light, leave):
            w.step(press, rate=0)
        self.assertIsNone(freeze(world))  # earlier enabled unlinked choice wins
        w.ward_lit = False
        self.assertEqual(MATCH.unpack(freeze(world))[0], w.control - 2)
        self.assertEqual(deepcopy(w).step(), ["stale", "commit", "stale"])
        paid = settle(world)
        self.assertEqual((paid.prizes, paid.ward.at.node), (1, dialogue.LIT))
        self.assertFalse(paid.ward.pending)
        self.assertIs(settle(paid), paid)

    def test_slot_high_bits_cannot_alias_the_objective(self):
        # Without the range check, slots 511 and 1,023 produce one route.
        self.assertEqual(511 | (OBJECTIVE << SLOT_BITS), 1023 | (OBJECTIVE << SLOT_BITS))
        for slots, last in ((MOBILE_SLOTS, 63), (DESKTOP_SLOTS, 511)):
            before = self.press(offered(replace(Quest(), slot=last, slots=slots)))
            route = MATCH.unpack(freeze(before))[-1]
            self.assertEqual((route & 511, route >> SLOT_BITS), (last, OBJECTIVE))
            self.assertEqual(settle(before).prizes, 1)
            for alias in (last + 1, last | slots, last | 512, last - slots):
                bad = replace(before.quest, slot=alias)
                self.assertEqual(offered(bad).offer, EMPTY)
                self.assertIsNone(freeze(replace(before, quest=bad)))
                self.assertIs(settle(before, effect=lambda _: bad), before)
        # A slot in range is still a different route on the final prefix.
        self.assertIs(settle(before, effect=lambda q: replace(q, slot=510)), before)

    def test_restore_duplicate_and_restart(self):
        continuing = settle(self.press(offered(Quest(goal=2))))
        self.assertEqual((continuing.quest.progress, continuing.prizes, continuing.notices[-1][0]),
                         (1, 0, "objective_changed"))
        before = self.press(offered())
        restored = replace(deepcopy(before), offer=OFFER.pack(*OFFER.unpack(before.offer)))
        paid = settle(restored)
        replay = settle(before)
        self.assertEqual(vars(paid.ward), vars(replay.ward))
        self.assertEqual(replace(paid, ward=replay.ward), replay)
        self.assertEqual((paid.prizes, paid.quest.active), (1, 0))
        self.assertIs(settle(paid), paid)
        duplicate = deepcopy(paid)
        duplicate.ward.pending = before.ward.pending.copy()
        self.assertIs(settle(duplicate), duplicate)
        restarted = replace(deepcopy(paid), quest=Quest(activation=paid.quest.activation + 1))
        after, events = dispatch(restarted)
        self.assertEqual(events[-1], ("quest_completed", before.ward.at.run, QUEST, 2**53 + 7, 2**48 + 1))
        self.assertEqual((after.prizes, after.quest.progress), (1, 0))
        self.assertEqual(dispatch(after), (after, ()))
        self.assertIs(settle(after), after)

    def test_layout(self):
        self.assertEqual((SUB.size, OFFER.size, MATCH.size), (6, 24, 64))
        for blocks, sessions, padding, size in ((1, 4, 20, 448), (8, 32, 244, 3584)):
            start = blocks * (192 + 128)
            cursor = start + sessions * OFFER.size
            self.assertEqual((start % 64, cursor % 8), (0, 0))
            self.assertEqual(cursor + 8 + 4 + padding, size)


if __name__ == "__main__":
    unittest.main()
