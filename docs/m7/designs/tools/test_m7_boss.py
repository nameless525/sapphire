"""Offline D35–37 oracle for HP observations, graph ownership and quest credit."""

from dataclasses import dataclass, replace
from struct import Struct, calcsize
import unittest

U64_MAX = (1 << 64) - 1
CAP = 14
REFERENCE = Struct("<HHIQQQ")


@dataclass(frozen=True)
class Boss:
    birth: int = 1
    encounter: int = 22
    role: str = "bell"
    revision: int = 3
    node: str = "steady"
    serial: int = 0
    hp: int = 60
    cursor: int = 0

    def owner(self):
        return self.birth, self.encounter, self.role, self.revision, self.node, self.serial


@dataclass(frozen=True)
class Quest:
    run: int = 7
    key: str = "silence"
    activation: int = 1
    branch: int = 2
    role: str = "bell"
    active: bool = True

    def subject(self):
        return self.run, self.key, self.activation


@dataclass(frozen=True)
class World:
    boss: Boss = Boss()
    quest: Quest = Quest()
    rewards: tuple = ()
    pending: tuple = ()
    next_sequence: int = 1
    delivered: int = 0


def phase(hp, maximum, cuts=(500, 0)):
    if not maximum:
        return 0
    return sum(1000 * min(hp, maximum) <= cut * maximum for cut in cuts)


def advance_phase(cursor, hp, maximum, cuts=(500, 0)):
    """High water only, on the pinned descending table. Never use for current HP UI."""
    if (type(cursor) is not int or not 0 <= cursor <= len(cuts)
            or any(type(n) is not int or not 0 <= n < 2**32 for n in (hp, maximum))):
        raise ValueError("phase cursor")
    if maximum:
        health = 1000 * min(hp, maximum)
        while cursor < len(cuts) and health <= cuts[cursor] * maximum:
            cursor += 1
    return cursor


def resolve(boss, hits, listen=True, *, limit=None):
    """Ordered overlay. None refuses the whole optional group before staging excess facts."""
    hp, cursor = boss.hp, boss.cursor
    facts = []
    if not hp:
        return boss, facts
    for damage in hits:
        if damage <= 0:
            continue
        before = hp
        hp = max(0, hp - damage)
        crossed = advance_phase(cursor, hp, 100)
        observe = crossed > cursor and listen
        if limit is not None and len(facts) + 1 + observe + (not hp) > limit:
            return None
        facts.append(("hit", ("player", boss.birth), before - hp))
        if observe:
            facts.append(("phase", boss.birth, crossed, hp))
        cursor = crossed
        if not hp:
            facts.append(("defeat", boss.birth))
            break
    return replace(boss, hp=hp, cursor=cursor), facts


def knell(boss, facts):
    for kind, actor, *words in facts:
        if kind == "phase" and words[0] == 1 and words[1] > 0:
            if actor == boss.birth and boss.hp > 0:
                return ("tolling", "phase_shift")
    return ()


def proposal(opening, elapsed=0, limb=False):
    if opening.hp and opening.node == "steady":
        for enabled, node in ((limb, "rupture"), (elapsed >= 60, "timeout"),
                              (opening.hp <= 50, "low")):
            if enabled:
                return opening.owner(), node
    return None


def graph(boss, proposals):
    if not boss.hp or boss.serial == U64_MAX:
        return boss, ()
    opening = boss.owner()
    for candidate in proposals:
        if candidate and candidate[0] == opening:
            updated = replace(boss, node=candidate[1], serial=boss.serial + 1)
            return updated, (("boss_phase", boss.birth, boss.node, updated.node),)
    return boss, ()


def exact(boss, quest):
    if quest.active and boss.role == quest.role:
        return boss.owner(), quest


def credit(world, matches):
    """Each match is frozen before the first objective changes."""
    notices = []
    for match in matches:
        if match and match == exact(world.boss, world.quest) and not world.boss.hp:
            subject = world.quest.subject()
            world = replace(world, quest=replace(world.quest, active=False),
                            rewards=world.rewards + (subject,))
            notices.append(("quest_completed", subject))
    return world, notices


def damage(world, hits, *, after_cut, held=0, work=100, can_pay=True):
    room = min(CAP - len(world.pending) - held, U64_MAX - world.next_sequence)
    overlay = resolve(world.boss, hits, limit=min(work, room) if after_cut else work)
    if overlay is None:
        return world, ()
    boss, facts = overlay
    staged = replace(world, boss=boss)
    changes = []
    if world.boss.hp and not boss.hp:
        # Two matching subscriptions to the same one-kill objective.
        match = exact(boss, world.quest)
        staged, changes = credit(staged, [match, match])
    if ((len(facts) if after_cut else 0) + len(changes) > room
            or len(facts) + len(changes) > work or (changes and not can_pay)):
        return world, ()
    deferred = facts + changes if after_cut else changes
    rows = tuple(enumerate(deferred, world.next_sequence))
    return replace(staged, pending=world.pending + rows,
                   next_sequence=world.next_sequence + len(rows)), (() if after_cut else tuple(facts))


def dispatch(world, carry=True):
    if not carry or not world.pending:
        return world, ()
    delivered = world.delivered
    seen = []
    for sequence, event in world.pending:
        if sequence <= delivered:
            continue
        kind, subject, *_ = event
        if (kind == "quest_completed" or subject == world.boss.birth
                or (kind == "hit" and subject[1] == world.boss.birth)):
            seen.append(event)
        delivered = sequence
    return replace(world, pending=(), delivered=delivered), tuple(seen)


def restore_frontier(saved, payload):
    """One producer, one cut, synthetic IDL and already authenticated owner records."""
    count = len(saved.pending)
    if (count > CAP or len(payload) != count * REFERENCE.size
            or not 0 <= saved.delivered < saved.next_sequence <= U64_MAX
            or saved.next_sequence - saved.delivered != count + 1):
        raise ValueError("frontier bounds")
    schema = {"hit": (1, 120), "phase": (2, 121), "defeat": (3, 122),
              "quest_completed": (4, 140)}
    for i, ((seq, event), ref) in enumerate(zip(saved.pending, REFERENCE.iter_unpack(payload))):
        kind, bit = schema[event[0]]
        if seq != saved.delivered + i + 1 or ref != (0x8000 | kind, bit, 7, 100, 99, seq):
            raise ValueError("crossed reference")
        if event[0] == "quest_completed" and event[1] not in saved.rewards:
            raise ValueError("missing terminal reward")
    return saved


class BossTests(unittest.TestCase):
    def test_pinned_cursor_matches_short_circuit_reference(self):
        class Probes(tuple):
            count = 0

            def __getitem__(self, i):
                self.count += 1
                return super().__getitem__(i)

        cuts = (999, 875, 750, 625, 500, 375, 250, 0)
        full, remaining = Probes(cuts), Probes(cuts)
        cursor = 0
        for hp in reversed(range(1000)):
            # M6 phase_of starts at the first cut and stops on first miss.
            expected = 0
            while expected < len(full) and hp * 1000 <= full[expected] * 1000:
                expected += 1
            cursor = advance_phase(cursor, hp, 1000, remaining)
            self.assertEqual(cursor, expected)
        self.assertEqual((full.count, remaining.count), (5381, 1007))
        for table in ((), (500, 0), (750, 500, 250, 0), cuts):
            for maximum in (0, 1, 3, 99, 1000, 2**32 - 1):
                for hp in (0, 1, maximum // 2, maximum, 2**32 - 1):
                    for saved in range(len(table) + 1):
                        self.assertEqual(advance_phase(saved, hp, maximum, table),
                                         max(saved, phase(hp, maximum, table)))
        for invalid in (-1, len(cuts) + 1, False, 0.0):
            self.assertRaises(ValueError, advance_phase, invalid, 1, 100, cuts)
        for invalid in (-1, 2**32, True, 1.0):
            self.assertRaises(ValueError, advance_phase, 0, invalid, 100, cuts)
            self.assertRaises(ValueError, advance_phase, 0, 1, invalid, cuts)

    def test_lethal_group_requires_exact_saved_references(self):
        start = (1 << 48) + 1
        before = World(next_sequence=start, delivered=start - 1)
        saved, _ = damage(before, [60], after_cut=True)
        wire = b"".join(REFERENCE.pack(0x8001 + i, bit, 7, 100, 99, start + i)
                        for i, bit in enumerate((120, 121, 122, 140)))
        self.assertEqual(dispatch(restore_frontier(saved, wire)), dispatch(saved))
        for damaged in (wire[:-1], wire + wire[:32], wire[:32] + wire[:96],
                        wire[32:] + wire[:32]):
            with self.assertRaises(ValueError):
                restore_frontier(saved, damaged)
        for i in range(len(wire)):
            bad = bytearray(wire)
            bad[i] ^= 1
            with self.assertRaises(ValueError):
                restore_frontier(saved, bad)
        for crossed in (replace(saved, rewards=()), replace(saved, delivered=start),
                        replace(saved, pending=saved.pending[::-1]),
                        replace(saved, next_sequence=start + 3)):
            with self.assertRaises(ValueError):
                restore_frontier(crossed, wire)

    def test_optional_preflight_stops_at_first_provable_overflow(self):
        def batch():
            yield from (1,) * 14
            self.fail("read past the first unfunded hit")

        # Ten hits cross 50 HP once, so hit 14 alone would require row 15.
        world = World()
        self.assertEqual(damage(world, batch(), after_cut=True), (world, ()))
        self.assertEqual(len(damage(world, [1] * 13, after_cut=True)[0].pending), CAP)
        # Immediate facts are charged to work but do not consume deferred credits.
        self.assertEqual(len(damage(world, [1] * 14, after_cut=False, held=CAP)[1]), 15)

    def test_cannot_chain_proposals_or_wrap_the_transition_serial(self):
        boss = Boss(serial=U64_MAX - 1)
        moved = replace(boss, node="low", serial=U64_MAX)
        first = boss.owner(), "low"
        second = moved.owner(), "scripted"
        self.assertEqual(graph(boss, [second, first, second]),
                         (moved, (("boss_phase", 1, "steady", "low"),)))
        self.assertEqual(graph(moved, [second]), (moved, ()))
        ordinary = Boss()
        later = replace(ordinary, node="low", serial=1)
        self.assertEqual(graph(ordinary, [(ordinary.owner(), "low"),
                                         (later.owner(), "scripted")])[0], later)

    def test_last_representable_next_cursor_or_no_mutation(self):
        for after_cut, count in ((True, 4), (False, 1)):
            for room in range(count + 1):
                before = World(next_sequence=U64_MAX - room, delivered=U64_MAX - room - 1)
                result = damage(before, [60], after_cut=after_cut)
                if room < count:
                    self.assertEqual(result, (before, ()))
                    continue
                saved, _ = result
                self.assertEqual(saved.next_sequence, U64_MAX)
                self.assertEqual(saved.rewards, (before.quest.subject(),))
                self.assertEqual(dispatch(saved)[0].delivered, U64_MAX - 1)

    def test_g1_final_sample_versus_per_hit(self):
        boss, facts = resolve(Boss(), [15, 45, 10])
        self.assertEqual(phase(boss.hp, 100), 2)  # G1 gathers once.
        self.assertEqual([f[2:] for f in facts if f[0] == "phase"], [(1, 45), (2, 0)])
        self.assertEqual(sum(f[0] == "defeat" for f in facts), 1)
        self.assertEqual(knell(boss, facts), ())
        self.assertIsNone(proposal(boss, elapsed=60, limb=True))
        self.assertEqual(resolve(Boss(), [60])[1][1], ("phase", 1, 2, 0))
        maximum = 2**32 - 1
        self.assertEqual(phase(maximum // 2, maximum), 1)
        self.assertEqual(phase(maximum // 2 + 1, maximum), 0)
        self.assertEqual(phase(0, 0), 0)

    def test_healing_reload_and_two_bosses(self):
        for listen in (True, False):
            first, facts = resolve(Boss(), [10], listen)
            self.assertEqual(knell(first, facts), ("tolling", "phase_shift") if listen else ())
            restored = Boss(**vars(replace(first, hp=80)))
            first, later = resolve(restored, [35])
            self.assertEqual([f[0] for f in later], ["hit"])
            other, observations = resolve(Boss(birth=2), [15])
            self.assertFalse(knell(first, observations))
            self.assertEqual(knell(other, observations), ("tolling", "phase_shift"))

    def test_automatic_and_explicit_compete_at_one_opening(self):
        start = Boss()
        wounded, _ = resolve(start, [15])
        self.assertFalse(proposal(start))
        automatic = proposal(wounded, elapsed=60, limb=True)
        explicit = (wounded.owner(), "scripted")
        moved, events = graph(wounded, [automatic, explicit, explicit])
        self.assertEqual(events, (("boss_phase", 1, "steady", "rupture"),))
        self.assertEqual(moved.serial, 1)
        manual, manual_events = graph(wounded, [explicit, explicit])
        self.assertEqual(manual.node, "scripted")
        self.assertEqual(len(manual_events), 1)
        self.assertEqual(proposal(wounded)[1], "low")
        self.assertEqual(proposal(start, elapsed=60)[1], "timeout")
        for stale in [moved, replace(wounded, hp=0), replace(wounded, birth=2),
                      replace(wounded, revision=4), replace(wounded, serial=1)]:
            self.assertEqual(graph(stale, [automatic, explicit]), (stale, ()))
        # A single confirmed receipt emits one cue pair. A late join starts at that cut.
        receipt = moved.owner()
        for initial, expected in [(0, 1), (1, 0)]:
            released = initial
            cues = []
            for replay in (receipt, receipt):
                if replay[-1] > released:
                    cues.append(("telegraph", "stinger"))
                    released = replay[-1]
            self.assertEqual(len(cues), expected)

    def test_cutoff_and_credit_exhaustion(self):
        world = World()
        now, facts = damage(world, [15], after_cut=False)
        self.assertEqual(knell(now.boss, facts), ("tolling", "phase_shift"))
        self.assertFalse(now.pending)
        late, facts = damage(world, [15], after_cut=True)
        self.assertFalse(facts)
        self.assertEqual(dispatch(late, carry=False), (late, ()))
        settled, events = dispatch(late)
        self.assertEqual(knell(late.boss, events), ("tolling", "phase_shift"))
        self.assertEqual(dispatch(settled), (settled, ()))
        for options in (dict(held=11), dict(held=10, work=3), dict(can_pay=False)):
            self.assertEqual(damage(world, [60], after_cut=True, **options), (world, ()))
        paid, _ = damage(world, [60], after_cut=True, held=10, work=4)
        self.assertEqual(len(paid.pending), 4)
        self.assertEqual(paid.pending[0][1][1], ("player", 1))
        self.assertEqual(paid.pending[-1][1], ("quest_completed", world.quest.subject()))
        self.assertEqual(damage(world, [60], after_cut=False, held=14), (world, ()))
        self.assertEqual(len(damage(world, [60], after_cut=False, held=13)[0].pending), 1)

    def test_simultaneous_s1_death_and_prior_4a_crossing(self):
        # A previously deferred crossing is already eligible when S1 kills the boss.
        old, _ = damage(World(), [15], after_cut=True)
        opening = proposal(old.boss)
        ready, prior = dispatch(old)
        defeated, current = damage(ready, [45], after_cut=False)
        self.assertEqual([f[2:] for f in prior + current if f[0] == "phase"],
                         [(1, 45), (2, 0)])
        self.assertFalse(knell(defeated.boss, prior + current))
        self.assertEqual(graph(defeated.boss, [opening]), (defeated.boss, ()))
        self.assertEqual(dispatch(defeated)[1], (("quest_completed", old.quest.subject()),))
        self.assertEqual(dispatch(old)[1], prior)  # Whole-step retry from original cursor.

    def test_stale_branch_rollback_reuse_and_late_join(self):
        before = World(quest=Quest(activation=2**48 + 1))
        after, _ = damage(before, [60], after_cut=True)
        restored = World(**vars(before))
        self.assertEqual(damage(restored, [60], after_cut=True)[0], after)
        self.assertTrue(before.quest.active)
        self.assertEqual(after.rewards, (before.quest.subject(),))
        old = exact(after.boss, before.quest)
        restart = replace(before.quest, activation=before.quest.activation + 1)
        for changed in (restart, replace(before.quest, branch=3), replace(before.quest, run=8)):
            stale = replace(after, quest=changed)
            self.assertEqual(credit(stale, [old]), (stale, []))
        rebound = replace(after, boss=Boss(birth=2), quest=restart)
        settled, events = dispatch(World(**vars(rebound)))
        self.assertEqual(events, (("quest_completed", before.quest.subject()),))
        self.assertEqual(settled.quest, restart)
        self.assertEqual(settled.rewards, after.rewards)
        self.assertEqual(dispatch(replace(settled, pending=after.pending)), (settled, ()))
        self.assertEqual(dispatch(World(**vars(settled))), (settled, ()))

    def test_native_layout_limits(self):
        self.assertEqual(calcsize("<7Q2I") + 192, 256)
        self.assertEqual(calcsize("<6Q3I2H"), 64)
        self.assertEqual(4 * (calcsize("<5Q6Q2H3I6I") + calcsize("<2HI6I")), 640)
        for cursor in range(9):
            flags = (cursor << 12) | 0xabc
            self.assertEqual(((flags & 0xf000) | 0xfff) >> 12, cursor)


if __name__ == "__main__":
    unittest.main()
