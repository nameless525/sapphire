"""D36. Exercise the gameplay status wheel at the S0/S1 transaction boundary."""

from dataclasses import dataclass, field, replace
import unittest

if __package__:
    from .test_m7_adventure import StatusWheel
    from .test_m7_boss import Boss, phase, proposal
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_adventure import StatusWheel
    from test_m7_boss import Boss, phase, proposal


# Actor keys include their generation. The reactor has a turn hold, and
# counters an eligible cast unless independently frozen or already defeated.
CASTER, REACTOR, TARGET, RESERVE = (1, 4), (2, 7), (3, 1), (4, 6)
POISON = REACTOR, RESERVE, 1
WRAP = 65536


def lives(caster=100, reactor=1):
    # All four fixture actors use the same pinned [500, 0] cuts, no healing.
    return {CASTER: caster, REACTOR: reactor, TARGET: 100, RESERVE: 100}


@dataclass(frozen=True)
class World:
    step: int = WRAP - 1
    remainder: int = 0
    hp: dict = field(default_factory=lives)
    rows: tuple = ()
    pending: tuple = ()
    blocked: tuple = ()
    ap: int = 4
    reaction: bool = True
    binding: tuple = CASTER
    handoff: str = ""


def control(world, rate=20, *, install=None, cast=False, swap=False,
            contacts=(), refresh=None, abort=False):
    """One proposed cast for one AP, one interrupt, and ordered S1 contacts."""
    carry, remainder = divmod(world.remainder + rate, 20)
    if not carry:
        return replace(world, remainder=remainder), ()

    blocked = world.blocked if install is None else install
    hp = world.hp.copy()
    facts, pending = [], []
    ap, reaction = world.ap, world.reaction

    def hit(source, owner, amount):
        before = hp.get(owner, 0)
        if source not in hp or not before:
            return
        hp[owner] = after = max(0, before - amount)
        facts.append(("hit", source, owner, before - after))
        if phase(after, 100) > phase(before, 100):
            facts.append(("phase", owner, phase(after, 100), after))
        if not after:
            facts.append(("defeat", owner))

    def deliver(due, key, damage):
        owner, source, _ = key
        if source not in hp or not hp.get(owner):
            return
        if owner in blocked:
            pending.append((due, key, damage))
        else:
            hit(source, owner, damage)

    # Cold rebuild from the checkpoint. Outstanding damage owns its original
    # magnitude independently of edits or expiry of the originating row.
    for occurrence in sorted(world.pending):
        deliver(*occurrence)
    wheel = StatusWheel(world.step, world.rows)
    for due, key in wheel.step():
        deliver(due, key, 1)

    # Intents and Party read the private results. No replacement receives
    # this cast. The counter spends a reaction only on execution.
    handoff = world.handoff
    if world.binding == CASTER and hp[CASTER] and CASTER not in blocked:
        if cast and hp[TARGET] and ap:
            if reaction and hp[REACTOR] and REACTOR not in blocked:
                reaction = False
                hit(REACTOR, CASTER, 1)
            else:
                ap -= 1
                facts.append(("cast", CASTER, TARGET))
        if swap and hp[CASTER]:
            handoff = "optional"

    for contact in contacts:
        hit(*contact)
    if refresh:
        key, duration, period = refresh
        wheel.edit(key, duration, refresh=period)

    # Commit the sealed overlay once. Retirement is a 4a consequence.
    binding = world.binding
    if binding and not hp[binding]:
        binding, handoff = (), "mandatory"
    if abort:
        return world, ()
    return World(step=wheel.now, remainder=remainder, hp=hp, rows=tuple(sorted(wheel.rows.items())),
                 pending=tuple(pending), blocked=blocked, ap=ap, reaction=reaction,
                 binding=binding, handoff=handoff), tuple(facts)


class StatusMaturity(unittest.TestCase):
    def test_low_zero_kills_turn_held_reactor_before_counter_and_contact(self):
        world = World(rows=((POISON, (0, 16, 16)),))
        after, facts = control(world, cast=True, contacts=[(CASTER, REACTOR, 8)])
        self.assertEqual((after.ap, after.reaction), (3, True))
        self.assertEqual(facts, (("hit", RESERVE, REACTOR, 1),
                                 ("phase", REACTOR, 2, 0), ("defeat", REACTOR),
                                 ("cast", CASTER, TARGET)))

    def test_expiry_wins_tie_then_refresh_starts_a_new_phase(self):
        for expiry in (0, 1):
            world = World(rows=((POISON, (0, expiry, 16)),), hp=lives(reactor=2))
            after, facts = control(world, cast=True, refresh=(POISON, 12, 5))
            self.assertEqual(after.rows, ((POISON, (5, 12, 5)),))
            self.assertEqual(after.hp[REACTOR], 2 - expiry)
            self.assertEqual((after.ap, after.reaction), (4, False))
            self.assertEqual(facts[-1], ("hit", REACTOR, CASTER, 1))
            self.assertEqual(facts[:-1], (("hit", RESERVE, REACTOR, 1),) if expiry else ())

    def test_defeat_vetoes_swap_and_cast_without_transferring_attribution(self):
        key = CASTER, TARGET, 2
        world = World(rows=((key, (0, 1, 16)),), hp=lives(caster=1))
        after, facts = control(world, cast=True, swap=True, contacts=[(RESERVE, CASTER, 1)])
        self.assertEqual((after.ap, after.reaction, after.binding, after.handoff),
                         (4, True, (), "mandatory"))
        self.assertEqual(facts, (("hit", TARGET, CASTER, 1),
                                 ("phase", CASTER, 2, 0), ("defeat", CASTER)))
        alive, _ = control(replace(world, rows=()), swap=True)
        self.assertEqual(alive.handoff, "optional")

    def test_debt_survives_expiry_pause_restore_and_retry(self):
        world = World(step=WRAP - 2, rows=((POISON, (65535, 0, 1)),))
        held, facts = control(world, install=(REACTOR,))
        self.assertEqual((facts, held.pending), ((), ((65535, POISON, 1),)))
        expired, facts = control(held)
        self.assertEqual((expired.rows, expired.pending, facts), ((), held.pending, ()))
        for rate in [0] * 3 + [1] * 19:
            expired, facts = control(expired, rate, install=(), cast=True)
            self.assertEqual((expired.step, expired.pending, facts), (WRAP, held.pending, ()))
        saved = replace(expired, hp=expired.hp.copy())
        self.assertEqual(control(saved, 1, install=(), cast=True, abort=True), (expired, ()))
        result, facts = control(saved, 1, install=(), cast=True)
        self.assertEqual((result.pending, result.ap, result.reaction), ((), 3, True))
        self.assertEqual((result, facts), control(expired, 1, install=(), cast=True))
        self.assertEqual([f[0] for f in facts], ["hit", "phase", "defeat", "cast"])
        self.assertEqual(control(result)[1], ())

    def test_roll_back_joint_debt_and_wheel_drain(self):
        world = World(pending=((65535, POISON, 1),), hp=lives(reactor=2),
                      blocked=(REACTOR,), rows=((POISON, (0, 31, 16)),))
        attempt = replace(world, hp=world.hp.copy())
        self.assertEqual(control(attempt, install=(), cast=True, abort=True), (world, ()))
        retry = control(attempt, install=(), cast=True)
        self.assertEqual(retry, control(world, install=(), cast=True))
        result, facts = retry
        self.assertEqual([f[0] for f in facts], ["hit", "hit", "phase", "defeat", "cast"])
        self.assertEqual((result.ap, result.reaction, result.pending), (3, True, ()))
        self.assertEqual(control(result)[1], ())

    def test_oldest_first_then_stable_tuple_then_reaction_then_s1(self):
        early, late = (TARGET, CASTER, 1), (TARGET, RESERVE, 2)
        stale = TARGET, (RESERVE[0], RESERVE[1] - 1), 2
        rows = ((late, (0, 15, 16)), (early, (0, 15, 16)))
        debt = ((65535, early, 3), (65534, late, 51), (65533, stale, 100))
        start = World(rows=rows, pending=debt)
        opts = dict(cast=True, contacts=[(CASTER, TARGET, 50)])
        result, facts = control(start, **opts)
        self.assertEqual(control(replace(start, rows=rows[::-1], pending=debt[::-1]), **opts),
                         (result, facts))
        self.assertEqual(facts, (("hit", RESERVE, TARGET, 51), ("phase", TARGET, 1, 49),
                                 ("hit", CASTER, TARGET, 3), ("hit", CASTER, TARGET, 1),
                                 ("hit", RESERVE, TARGET, 1), ("hit", REACTOR, CASTER, 1),
                                 ("hit", CASTER, TARGET, 44), ("phase", TARGET, 2, 0),
                                 ("defeat", TARGET)))
        self.assertEqual((result.ap, result.reaction, result.pending), (4, False, ()))

    def test_cb5_uses_previous_publication_but_cast_needs_live_target(self):
        key = TARGET, RESERVE, 2
        start = World(pending=((65535, key, 51),), blocked=(TARGET,))
        after, _ = control(start, install=())
        self.assertIsNone(proposal(Boss(hp=start.hp[TARGET])))
        self.assertEqual(proposal(Boss(hp=after.hp[TARGET]))[1], "low")
        dead, facts = control(replace(after, pending=((WRAP, key, 49),)), cast=True)
        self.assertEqual((dead.ap, dead.reaction), (4, True))
        self.assertEqual(facts[-1], ("defeat", TARGET))


if __name__ == "__main__":
    unittest.main()
