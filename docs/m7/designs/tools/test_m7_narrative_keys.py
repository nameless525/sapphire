"""D37/D41/D35 offline migration of one Ward Guide panel and quest.

The source and target manifests, graph linter and quiet cut are trusted inputs.
Tuples stand for checked simulation definitions. This is not a v4 reader.
"""
from dataclasses import dataclass, replace
from itertools import permutations
from struct import Struct
import unittest

if __package__:
    from . import test_m7_dialogue_quest as link
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_dialogue_quest as link


d = link.dialogue
LEGACY = (("ward_lit", "again"), ("always", "light_ward"), ("always", "close"))
KEYS = (("repeat", d.REPEAT), ("light", d.LIGHT), ("leave", d.LEAVE))
LAST = Struct("<Q")  # D37 dice: LastRoll64
NONE = bytes(LAST.size)
FULL = 1 << 15


def unpack_roll(record):
    """LastRoll64: roll 0-15, bonus 16-30, dc 31-41, sides 42-51, kind 52-59, zero 60-63."""
    if not isinstance(record, bytes) or len(record) != LAST.size:
        raise ValueError("size")
    word, = LAST.unpack(record)
    roll, sides, kind = word & 0xFFFF, word >> 42 & 0x3FF, word >> 52 & 0xFF
    bonus, dc = ((word >> 16 & 0x7FFF) ^ 0x4000) - 0x4000, ((word >> 31 & 0x7FF) ^ 0x400) - 0x400
    if word and (word >> 60 or kind != 1 or not 2 <= sides <= 1000 or abs(bonus) > 9000 or abs(dc) > 1000):
        raise ValueError("malformed result")
    return roll, bonus, dc, sides


def read_roll(record):
    """One supported check kind. Reject noncanonical session or deferred bytes."""
    roll, bonus, dc, sides = unpack_roll(record)
    if not sides:
        return None
    n = min(max(sides - (dc - bonus) + 1, 0), sides)
    count = (65536 * n + sides // 2) // sides
    return roll, count, roll < count


def validate_choices(rows):
    ids = {row[1] for row in rows}
    if (len(ids) != len(rows) or any(type(n) is not int or not 0 < n < 2**32 for n in ids)
            or len({row[0] for row in rows}) != len(rows) or any(not row[0] for row in rows)):
        raise ValueError("invalid durable choice key or ID")


def stamp(source, pinned, assignments):
    """One explicit assignment per original unfiltered row, before any edit."""
    if source != pinned or len(assignments) != len(source) or any(len(row) != 2 for row in source):
        raise ValueError("expected the pinned, unkeyed source")
    validate_choices(assignments)
    return tuple((key, number, *row) for row, (key, number) in zip(source, assignments))


@dataclass(frozen=True)
class Release:
    documents: tuple = ("ward_guide", "watch")
    nodes: tuple = (("greet", 2), ("ask", 0), ("light_ward", 1), ("again", 0), ("farewell", 0))
    choices: tuple = stamp(LEGACY, LEGACY, KEYS)
    objectives: tuple = tuple((f"task{i}", 1) for i in range(31)) + (("light", 2, "ask", "light"),)
    branches: tuple = tuple((f"group{i}",) for i in range(16))
    sim_code: int = 1


OLD = Release()
EDIT = replace(OLD, nodes=OLD.nodes[::-1], choices=OLD.choices[::-1],
               objectives=OLD.objectives[::-1], branches=OLD.branches[::-1])


def positions(before, after, limit):
    """Map the old ordinal through a scoped key. Compare semantics only after lookup."""
    if max(len(before), len(after)) > limit:
        raise ValueError("oversized table")
    target = {row[0]: i for i, row in enumerate(after)}
    if len(target) != len(after) or not all(target):
        raise ValueError("ambiguous table")
    result = []
    for row in before:
        i = target.pop(row[0], None)
        if i is None or after[i] != row:
            raise ValueError("removed, duplicate or incompatible key")
        result.append(i)
    return tuple(result)


def bits(mask, mapping, *, destination=None):
    """Scatter only set bits through a validated injective mapping."""
    if type(mask) is not int or mask < 0 or mask >> len(mapping):
        raise ValueError("bit outside source")
    if destination is None:  # small branch, offer and objective masks
        result = 0
        while mask:
            result |= 1 << mapping[(mask & -mask).bit_length() - 1]
            mask &= mask - 1
        return result

    # Visited can cover 65,536 nodes. Bound arithmetic to one word even
    # for a completely populated page. Target insertions start unvisited.
    source = mask.to_bytes(8 * ((mask.bit_length() + 63) // 64), "little")
    output = bytearray((destination + 7) // 8)
    for block, (word,) in enumerate(Struct("<Q").iter_unpack(source)):
        while word:
            old = block * 64 + (word & -word).bit_length() - 1
            byte, bit = divmod(mapping[old], 8)
            output[byte] |= 1 << bit
            word &= word - 1
    return int.from_bytes(output, "little")


def unsigned(x, width):
    return type(x) is int and 0 <= x < 1 << width


def turn_valid(turn, nodes):
    return (type(turn) is d.Turn and unsigned(turn.run, 64) and unsigned(turn.epoch, 64)
            and all(unsigned(x, 32) for x in (turn.session, turn.node, turn.revision, turn.turn))
            and turn.node < nodes)


@dataclass(frozen=True)
class Ingress:
    """Immutable projection of the authenticated D40 cut for this one native source."""
    run: int
    epoch: int
    owner: int
    control: int
    first: int
    base: int
    solo: bool
    prior: tuple

    def check(self, rows, turn, source):
        if type(rows) is not tuple or len(rows) > 32:
            raise ValueError("pending capacity")
        if (self.run, self.epoch) != (turn.run, turn.epoch):
            raise ValueError("foreign control cut")
        menu = source.nodes[turn.node][0] == "ask"
        choices = {c[1] for c in source.choices} if menu else {0}
        previous = -1
        for row in rows:
            if type(row) is not bytes or len(row) != d.PENDING.size:
                raise ValueError("pending extent")
            fields = d.PENDING.unpack(row)
            control, choice = fields[0], fields[9]
            if not previous < control < self.control or choice not in choices:
                raise ValueError("invalid pending input")
            epoch, sequence = d.issuance(control, turn.epoch, self.first, self.base, self.solo, self.prior)
            if fields != (control, epoch, 21, sequence, 0, turn.session, turn.node, turn.turn,
                          turn.revision, choice, self.owner, 0, d.CHOICE if menu else d.NEXT, 0):
                raise ValueError("invalid pending binding")
            previous = control


@dataclass(frozen=True)
class Cut:
    release: Release
    turn: d.Turn
    opened: int
    deadline: int
    pending: tuple
    offer: bytes
    notices: tuple
    quest: link.Quest
    visited: int
    completed: int
    failed: int
    # Sparse (objective ordinal, progress, absolute due step) records.
    spans: tuple
    last_roll: bytes
    ingress: Ingress


def capture(world):
    ward, quest = world.ward, world.quest
    return Cut(OLD, ward.at, ward.opened, ward.deadline, tuple(ward.pending),
               world.offer, world.notices, quest, 1 << d.GREET | 1 << ward.at.node,
               1, 2, ((link.OBJECTIVE, quest.progress, 2**48),) if quest.active else (),
               world.last_roll, Ingress(ward.at.run, ward.at.epoch, ward.owner, ward.control,
                                        ward.first, ward.base, ward.solo, ward.prior))


def validate_quest(cut, source):
    """The linked objective needs one saved count and absolute wake while active."""
    q = cut.quest
    n = len(source.objectives)
    if (n > 32 or type(cut.spans) is not tuple or len(cut.spans) > n
            or not unsigned(q.key, 32) or q.key != link.QUEST or not unsigned(q.owner, 2)
            or not unsigned(q.activation, 64)
            or not unsigned(q.disclosure, 64) or not unsigned(q.slot, 6)
            or not unsigned(q.branch, len(source.branches))
            or not all(unsigned(bits, n) for bits in (q.active, cut.completed, cut.failed))
            or q.active & (cut.completed | cut.failed) or cut.completed & cut.failed):
        raise ValueError("invalid quest identity or planes")
    required = sum(1 << i for i, row in enumerate(source.objectives) if row[0] == "light")
    remaining = required & q.active
    for row in cut.spans:
        if type(row) is not tuple or len(row) != 3:
            raise ValueError("invalid objective row")
        i, progress, due = row
        if (not unsigned(i, 5) or not remaining & (1 << i)
                or not unsigned(progress, 32) or not unsigned(due, 64)
                or not unsigned(q.progress, 32) or progress != q.progress
                or not unsigned(q.goal, 32) or progress >= q.goal):
            raise ValueError("invalid objective span")
        remaining ^= 1 << i
    if remaining:
        raise ValueError("missing objective span")


def migrate(cut, source, target):
    """Build a private candidate from the frozen live cut. No handler or panel re-entry."""
    if cut.release != source or source.documents != target.documents:
        raise ValueError("wrong source or document")
    validate_quest(cut, source)
    fork = target != source  # text, locale and camera are outside Release
    if fork and cut.pending:
        raise ValueError("settle or cancel under original release")
    turn, q = cut.turn, cut.quest
    if (not turn_valid(turn, len(source.nodes)) or not unsigned(cut.visited, len(source.nodes))
            or not unsigned(cut.opened, 64)
            or cut.deadline is not None and (not unsigned(cut.deadline, 64)
                                             or not 0 < cut.deadline - cut.opened <= 65535)):
        raise ValueError("invalid session")
    read_roll(cut.last_roll)
    cut.ingress.check(cut.pending, turn, source)
    if fork:
        if turn.revision == 2**32 - 1 or turn.run == 2**64 - 1:
            raise ValueError("exhausted session")
        nodes = positions(source.nodes, target.nodes, 65536)
        choices = positions(source.choices, target.choices, 4)
        objectives = positions(source.objectives, target.objectives, 32)
        branches = positions(source.branches, target.branches, 16)
        validate_choices(target.choices)
        new_turn = turn._replace(run=turn.run + 1, node=nodes[turn.node], revision=turn.revision + 1)
    else:
        # Keep exact identity without allocating a full visited remap.
        choices = range(len(source.choices))
        objectives = range(len(source.objectives))
        branches = range(len(source.branches))
        new_turn = turn

    def objective(i):
        if not unsigned(i, 5) or i >= len(objectives):
            raise ValueError("unknown objective")
        return objectives[i]

    def notice(row):
        if type(row) is not tuple or len(row) not in (5, 7):
            raise ValueError("notification extent")
        kind, run, *payload = row
        if not unsigned(run, 64) or run != turn.run:
            raise ValueError("foreign notification")
        if kind in ("objective_changed", "quest_completed"):
            size = 5 if kind == "objective_changed" else 3
            if (len(payload) != size or not unsigned(payload[0], 32) or payload[0] != q.key
                    or not all(unsigned(x, 64) for x in payload[1:3])):
                raise ValueError("foreign quest")
            # A detached notice can refer to a previous activation.
            if kind == "quest_completed":
                return kind, new_turn.run, *payload
            if payload[4] not in ("progress", "completed", "failed"):
                raise ValueError("unknown outcome")
            payload[3] = objective(payload[3])
        elif kind in ("dialogue_choice", "skill_check_rolled"):
            if (len(payload) != 3 or not unsigned(payload[0], 32) or payload[0] != turn.session
                    or not unsigned(payload[1], 32) or payload[1] > turn.turn):
                raise ValueError("foreign turn")
            if kind == "skill_check_rolled":
                if read_roll(payload[2]) is None:
                    raise ValueError("missing roll")
            elif not unsigned(payload[2], 32) or payload[2] not in {r[1] for r in source.choices}:
                raise ValueError("foreign choice")
        else:
            raise ValueError("unsupported notification")
        return kind, new_turn.run, *payload

    offer = cut.offer
    if not isinstance(offer, bytes) or len(offer) != link.OFFER.size:
        raise ValueError("offer size")
    if offer != link.EMPTY:
        activation, disclosure, key, branch, mask = link.OFFER.unpack(offer)
        offered = tuple(row[0] for i, row in enumerate(source.choices) if mask & (1 << i))
        if key != q.key or offered != ("light",) or source.nodes[turn.node][0] != "ask":
            raise ValueError("foreign offer")
        # Never regenerate from today's activation, locks or visible choices.
        offer = link.OFFER.pack(activation, disclosure, key, bits(branch, branches), bits(mask, choices))
    if type(cut.notices) is not tuple or len(cut.notices) > 14:
        raise ValueError("notification capacity")
    notices = tuple(map(notice, cut.notices))
    if not fork:
        return cut
    spans = [(objective(i), progress, due) for i, progress, due in cut.spans]
    return replace(cut, release=target, turn=new_turn,
                   ingress=replace(cut.ingress, run=new_turn.run),
                   visited=bits(cut.visited, nodes, destination=len(target.nodes)),
                   quest=replace(q, active=bits(q.active, objectives), branch=bits(q.branch, branches)),
                   completed=bits(cut.completed, objectives), failed=bits(cut.failed, objectives),
                   spans=tuple(sorted(spans)),
                   notices=notices, offer=offer)


class NarrativeKeys(unittest.TestCase):
    def setUp(self):
        self.world = link.offered(link.Quest(goal=2))
        self.ward = self.world.ward
        self.ward.deadline = self.ward.gameplay + 17
        self.light = self.ward.release(self.ward.owner)[0]

    def test_one_time_import_requires_original_panel_even_for_identical_rows(self):
        twins = LEGACY[-1:] * 2
        rows = stamp(twins, twins, KEYS[:2])
        self.assertEqual(tuple(r[:2] for r in rows), KEYS[:2])
        for current, pin, keys in ((rows, rows, KEYS[:2]), (LEGACY[::-1], LEGACY, KEYS),
                                   (twins, twins, (KEYS[0], KEYS[0])),
                                   (LEGACY, LEGACY, KEYS[1:])):
            with self.assertRaises(ValueError):
                stamp(current, pin, keys)

    def test_move_open_panel_and_insert_without_new_credit(self):
        cut = capture(self.world)
        self.assertEqual(tuple(r[1] for r in OLD.choices), link.DOCUMENT)
        extra = ("later", 81, "always", "close")
        for rows in permutations(OLD.choices + (extra,)):
            target = replace(EDIT, choices=rows)
            out = migrate(cut, OLD, target)
            self.assertEqual(out.turn, cut.turn._replace(run=11, node=3, revision=9))
            self.assertEqual((out.opened, out.deadline, out.visited), (cut.opened, cut.deadline, 24))
            self.assertEqual((out.quest.active, out.completed, out.failed, out.quest.branch),
                             (1, 1 << 31, 1 << 30, 1))
            a, disclosure, key, locks, mask = link.OFFER.unpack(out.offer)
            self.assertEqual((a, disclosure, key, locks), (cut.quest.activation, cut.quest.disclosure,
                                                          cut.quest.key, 1))
            self.assertEqual(mask, 1 << rows.index(OLD.choices[1]))
            self.assertEqual(migrate(replace(cut, offer=link.EMPTY), OLD, target).offer, link.EMPTY)

    def test_insert_dormant_objective_does_not_inherit_status_or_wake(self):
        first, second, *_, linked = OLD.objectives
        old = replace(OLD, objectives=(first, second, linked))
        cut = replace(capture(self.world), release=old, quest=replace(self.world.quest, active=4),
                      spans=((2, 0, 2**48),))
        new = replace(old, objectives=(second, linked, ("optional", 3), first))
        out = migrate(cut, old, new)
        self.assertEqual((out.quest.active, out.completed, out.failed), (2, 8, 1))
        self.assertEqual(out.spans, ((1, 0, 2**48),))
        with self.assertRaisesRegex(ValueError, "incompatible"):
            migrate(cut, old, replace(old, objectives=(first, second, ("light", 3, "ask", "light"))))

    def test_stale_offer_keeps_original_activation_and_branch(self):
        cut = capture(self.world)
        restarted = replace(cut.quest, activation=cut.quest.activation + 1, disclosure=7, branch=1)
        out = migrate(replace(cut, quest=restarted), OLD, EDIT)
        self.assertEqual(link.OFFER.unpack(out.offer)[:4],
                         (cut.quest.activation, cut.quest.disclosure, cut.quest.key, 1))
        self.assertEqual(out.quest.branch, 1 << 15)

    def test_code_fork_requires_fresh_activation_on_unchanged_menu(self):
        out = migrate(capture(self.world), OLD, replace(OLD, sim_code=2))
        self.ward.at = out.turn
        self.assertEqual(self.ward.step(self.light, rate=0), ["refuse"])
        fresh = self.ward.release(self.ward.owner)[0]
        self.assertEqual(fresh.choice, self.light.choice)
        self.assertEqual(self.ward.step(fresh, rate=0), [])
        self.assertEqual(link.settle(self.world).quest.progress, 1)

    def test_paused_input_blocks_table_or_sim_code_fork_until_original_commit(self):
        self.ward.step(self.light, rate=0)
        cut = capture(self.world)
        self.assertIs(migrate(cut, OLD, replace(OLD)), cut)  # presentation-only edit
        for target in (EDIT, replace(OLD, sim_code=2)):
            with self.assertRaisesRegex(ValueError, "original release"):
                migrate(cut, OLD, target)
        self.assertEqual(cut.pending, tuple(self.ward.pending))
        committed = capture(link.settle(self.world))
        out = migrate(committed, OLD, EDIT)
        self.assertEqual(out.spans, ((0, 1, 2**48),))
        self.assertEqual(out.notices, (("dialogue_choice", 11, 7, cut.turn.turn, d.LIGHT),
                                       ("objective_changed", 11, link.QUEST, cut.quest.activation,
                                        cut.quest.disclosure, 0, "progress")))
        self.assertEqual(out.offer, link.EMPTY)
        self.assertNotEqual(self.light.target, out.turn)

    def test_rekey_keeps_original_press_until_one_confirmed_settlement(self):
        self.world = replace(self.world, quest=replace(self.world.quest, progress=1))
        w = self.ward
        w.base = 2**32 - 4  # last whole group of this epoch
        w.phase = 19
        w.deadline = w.gameplay + 1
        light, _ = w.release(w.owner)
        w.step(light, rate=0)
        original, = w.pending
        with self.assertRaisesRegex(ValueError, "invalid sequence cut"):
            w.rekey(2**32 - 3)
        for i in range(32):
            w.rekey(0)
            self.assertEqual(w.pending, [original])
            self.assertEqual(len(w.prior), 1)
            if i < 31:
                for _ in range(4):
                    w.step(rate=0)
        self.assertEqual(w.step(light, rate=0), ["refuse"])  # old activation is not fresh
        _, leave = w.release(w.owner)
        w.step(leave, rate=0)
        cut = capture(self.world)
        self.assertIs(migrate(cut, OLD, OLD), cut)
        self.assertEqual(link.MATCH.unpack(link.freeze(self.world))[:3],
                         (2**32, 2**32 - 1, light.target.epoch))
        self.assertEqual(d.PENDING.unpack(cut.pending[-1])[1], w.at.epoch)
        trial = link.settle(self.world)
        self.assertEqual((trial.quest.progress, trial.prizes, trial.ward.at.node), (2, 1, d.LIT))
        self.assertEqual([row[0] for row in trial.notices], ["dialogue_choice", "quest_completed"])
        self.assertEqual((trial.ward.prior, trial.ward.pending), ((), []))
        self.assertEqual(trial.ward.events[-1], (w.control, d.LIT))
        self.assertIs(link.settle(trial), trial)
        self.assertEqual(capture(self.world), cut)
        # Loss of the recipient cancels both original and successor inputs.
        retired, outcomes = link.lose_recipient(self.world)
        self.assertEqual(outcomes, ["cancel", "cancel"])
        self.assertEqual((retired.ward.prior, retired.ward.mutex, retired.offer), ((), False, link.EMPTY))
        self.assertEqual((retired.prizes, retired.notices, retired.quest.progress), (0, (), 1))
        self.assertIs(link.settle(retired), retired)
        self.assertEqual(capture(self.world), cut)

    def test_pending_rekeys_full_bank_and_gap_before_winning_press(self):
        w = self.ward
        w.ward_lit = True
        repeat, light, _ = w.release(w.owner)
        w.step(repeat, rate=0)
        w.rekey(0)
        for _ in range(4):  # no pin for an epoch with no submissions
            w.step(rate=0)
        for n in range(31):
            w.rekey(0)
            repeat, light, _ = w.release(w.owner)
            w.step(repeat if n < 30 else light, rate=0)
            for _ in range(3):
                w.step(rate=0)
        w.rekey(0)
        self.assertEqual(len(w.prior), 32)
        w.ward_lit = False  # valid saved presses may now be hidden
        cut = capture(self.world)
        self.assertIs(migrate(cut, OLD, OLD), cut)
        for turn in (w.at._replace(run=w.at.run + 1), w.at._replace(epoch=w.at.epoch + 1)):
            with self.assertRaisesRegex(ValueError, "foreign control cut"):
                migrate(replace(cut, turn=turn), OLD, OLD)
        self.assertEqual(link.MATCH.unpack(link.freeze(self.world))[:3],
                         (w.control - 4, 0, w.at.epoch - 1))
        self.assertEqual(link.settle(self.world).quest.progress, 1)
        for position, value in ((0, 2**32 + 1), (1, w.at.epoch), (3, 17)):
            fields = list(d.PENDING.unpack(cut.pending[0]))
            fields[position] = value
            bad = replace(cut, pending=(d.PENDING.pack(*fields), *cut.pending[1:]))
            with self.assertRaises(ValueError):
                migrate(bad, OLD, OLD)

    def test_same_release_restores_all_rows_before_returning(self):
        w = self.ward
        w.step(self.light, rate=0)
        w.step(w.release(w.owner)[1], rate=0)
        cut = capture(self.world)
        self.assertIs(migrate(cut, OLD, OLD), cut)
        for malformed in (cut.pending[::-1], cut.pending * 2, (b"",), list(cut.pending)):
            with self.assertRaises(ValueError):
                migrate(replace(cut, pending=malformed), OLD, OLD)
        for i in range(14):
            fields = list(d.PENDING.unpack(cut.pending[-1]))
            fields[i] ^= 1
            pending = (cut.pending[0], d.PENDING.pack(*fields))
            with self.assertRaises(ValueError):
                migrate(replace(cut, pending=pending), OLD, OLD)
        self.assertEqual(capture(self.world), cut)

    def test_wrong_pin_reuse_or_ambiguous_delete_leaves_original_intact(self):
        cut = capture(self.world)
        repeat, light, leave = OLD.choices
        for target in (replace(EDIT, documents=("other", "watch")),
                       replace(EDIT, nodes=EDIT.nodes[:-1]),
                       replace(EDIT, objectives=EDIT.objectives[1:]),
                       replace(EDIT, branches=EDIT.branches[1:]),
                       replace(EDIT, choices=(repeat, leave, ("clone", 88, *light[2:]))),
                       replace(EDIT, choices=OLD.choices + (light,)),
                       replace(EDIT, choices=OLD.choices + (("copy", *light[1:]),)),
                       replace(EDIT, choices=(repeat, leave, (*light[:2], "always", "close")))):
            with self.assertRaises(ValueError):
                migrate(cut, OLD, target)
        with self.assertRaises(ValueError):
            migrate(cut, EDIT, EDIT)
        self.assertEqual(capture(self.world), cut)

    def test_sparse_visited_words_and_dense_insertions(self):
        class Mapping:
            probes = 0

            def __len__(self):
                return 65536

            def __getitem__(self, old):
                self.probes += 1
                return 65535 - old

        mapping = Mapping()
        source = sum(1 << i for i in range(255, 65536, 256))
        expected = int.from_bytes((b"\x01" + bytes(31)) * 256, "little")
        self.assertEqual(bits(source, mapping, destination=65536), expected)
        self.assertEqual(mapping.probes, 256)
        for size in (0, 1, 8, 9, 63, 64, 65, 255, 256, 65535):
            shift = range(size, 0, -1)
            mask = (1 << size) - 1
            self.assertEqual(bits(mask, shift, destination=size + 1), mask << 1)
            self.assertRaises(ValueError, bits, mask + 1, shift, destination=size + 1)
        for shift in permutations(range(5)):
            for mask in range(32):
                expected = sum(1 << i for j, i in enumerate(shift) if mask >> j & 1)
                self.assertEqual(bits(mask, shift), expected)
                self.assertEqual(bits(mask, shift, destination=5), expected)

    def test_invalid_sparse_records_and_deferred_outcomes_fail_atomically(self):
        cut = capture(self.world)
        notice = ("objective_changed", cut.turn.run, cut.quest.key, cut.quest.activation,
                  cut.quest.disclosure, link.OBJECTIVE, "progress")
        for bad in (replace(cut, visited=-1), replace(cut, visited=1 << len(OLD.nodes)),
                    replace(cut, last_roll=b""), replace(cut, notices=((),)),
                    replace(cut, notices=(notice,) * 15), replace(cut, deadline=cut.opened),
                    replace(cut, spans=cut.spans * 2), replace(cut, spans=((0, 1, 1),)),
                    replace(cut, spans=((link.OBJECTIVE, 1, 2**64),)),
                    replace(cut, spans=((link.OBJECTIVE, 1, 1),)),
                    replace(cut, notices=((notice[0], 10.0, *notice[2:]),)),
                    replace(cut, notices=((notice[0], notice[1], 71.0, *notice[3:]),)),
                    replace(cut, notices=(("dialogue_choice", 10, 7.0, 1, d.LIGHT),)),
                    replace(cut, deadline=cut.opened + 65536),
                    replace(cut, turn=cut.turn._replace(turn=2**32)),
                    replace(cut, offer=cut.offer[:-1]),
                    replace(cut, notices=((*notice[:-1], "unknown"),)),
                    replace(cut, notices=((*notice[:3], -1, *notice[4:]),))):
            for target in (OLD, EDIT):
                with self.assertRaises(ValueError):
                    migrate(bad, OLD, target)
        self.assertEqual(capture(self.world), cut)

    def test_same_release_and_fork_both_require_the_active_wake(self):
        cut = capture(self.world)
        for target in (OLD, EDIT):
            for bad in (replace(cut, spans=()), replace(cut, spans=cut.spans * 2),
                        replace(cut, spans=iter(cut.spans)), replace(cut, spans=(list(cut.spans[0]),)),
                        replace(cut, quest=replace(cut.quest, activation=True)),
                        replace(cut, quest=replace(cut.quest, slot=127)),
                        replace(cut, quest=replace(cut.quest, disclosure=2**64))):
                with self.assertRaises(ValueError):
                    migrate(bad, OLD, target)
        restored = migrate(migrate(cut, OLD, EDIT), EDIT, OLD)
        self.assertEqual(restored.spans, cut.spans)
        self.assertEqual(restored.quest, cut.quest)
        self.assertEqual(capture(self.world), cut)


if __name__ == "__main__":
    unittest.main()
